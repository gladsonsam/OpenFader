//! A control-health reply proves reachability, never a master level.
//! Keep the independent fader and mute gates on the same barrier as reads.
use super::*;
use openfader_core::StripKind;

type Field = (u16, String);

pub(super) struct MasterRecovery {
    pub(super) since: Instant,
    pollable: bool,
    next_poll: Instant,
    pending: BTreeMap<Field, Instant>,
    // A provider may expose its masters as ordinary strips, separate
    // master controls, or both. Aliases must share one ordering fence.
    aliases: HashMap<u16, (u16, &'static str)>,
}

impl MasterRecovery {
    pub(super) fn new(driver: &dyn DynDriver, since: Instant) -> Self {
        let mut pending = BTreeMap::new();
        for (family, count) in [
            ("main", 1),
            ("bus", driver.bus_count()),
            ("subgroup", driver.subgroup_count()),
        ] {
            for index in 0..count {
                for field in ["fader", "mute"] {
                    pending.insert((u16::from(index), format!("_{family}_{field}")), since);
                }
            }
        }
        let mut aliases = HashMap::new();
        for family in driver.topology() {
            let (prefix, count) = match family.kind {
                StripKind::Main => ("main", 1),
                StripKind::Bus => ("bus", usize::from(driver.bus_count())),
                _ => continue,
            };
            for offset in 0..family.count.min(count) {
                aliases.insert((family.first + offset) as u16, (offset as u16, prefix));
            }
        }
        Self {
            since,
            pollable: driver.readback_confirms_writes(),
            next_poll: since,
            pending,
            aliases,
        }
    }

    pub(super) fn fields(&self) -> impl Iterator<Item = (u16, &str)> {
        self.pending
            .keys()
            .flat_map(|(ch, id)| std::iter::once((*ch, id.as_str())).chain(self.canonical(*ch, id)))
    }

    fn key(&self, ch: u16, id: &str) -> Option<Field> {
        if matches!(id, "fader" | "mute") {
            let &(index, family) = self.aliases.get(&ch)?;
            Some((index, format!("_{family}_{id}")))
        } else {
            group_updates::master_field(id).map(|_| (ch, id.into()))
        }
    }

    pub(super) fn canonical(&self, index: u16, id: &str) -> Option<(u16, &'static str)> {
        let (family, field) = group_updates::master_field(id)?;
        self.aliases.iter().find_map(|(&ch, &(i, f))| {
            (index == i && family == f)
                .then_some((ch, if field == "mute" { "mute" } else { "fader" }))
        })
    }

    pub(super) fn observe(
        &mut self,
        ch: u16,
        id: &str,
        value: &ParamValue,
        received: Instant,
        started: Option<Instant>,
    ) -> Result<Option<Field>, ()> {
        let Some(key) = self.key(ch, id) else {
            return Ok(None);
        };
        if started.unwrap_or(received) < self.since
            || (started.is_some() && !self.pollable)
            || !match value {
                ParamValue::Float(v) => v.is_finite() && key.1.ends_with("_fader"),
                ParamValue::Bool(_) => key.1.ends_with("_mute"),
                _ => false,
            }
        {
            return Err(());
        }
        self.pending.remove(&key);
        Ok((!id.starts_with('_')).then_some(key))
    }

    pub(super) fn reads(&self) -> Vec<Field> {
        if self.pollable {
            self.pending.keys().cloned().collect()
        } else {
            Vec::new()
        }
    }

    /// Each retry occupies one of the normal poller's slots. Space retries
    /// even on a single-slot transport and leave push-only caches untouched.
    pub(super) fn next_read(&mut self) -> Option<Field> {
        let now = Instant::now();
        if !self.pollable || now < self.next_poll {
            return None;
        }
        let (key, due) = self
            .pending
            .iter_mut()
            .filter(|(_, due)| **due <= now)
            .min_by_key(|(_, due)| **due)?;
        self.next_poll = now + Duration::from_millis(200);
        *due = now + Duration::from_secs(1);
        Some(key.clone())
    }

    pub(super) fn filter(&self, event: &mut Event, sampled: Instant) -> bool {
        let stale = sampled < self.since;
        let missing = |i, id: &str| stale || self.pending.contains_key(&(i, id.into()));
        match event {
            Event::State {
                main_fader, strips, ..
            } => {
                if missing(0, "_main_fader") {
                    *main_fader = None;
                }
                // Legacy rows cannot represent absent fields. The normal
                // params stream keeps the per-field verified values.
                if stale
                    || self
                        .pending
                        .keys()
                        .any(|(i, id)| self.canonical(*i, id).is_some())
                {
                    strips.clear();
                }
            }
            Event::Main { fader, muted } => {
                if missing(0, "_main_fader") {
                    *fader = None;
                }
                if missing(0, "_main_mute") {
                    *muted = None;
                }
                return fader.is_some() || muted.is_some();
            }
            Event::Bus {
                bus, fader, muted, ..
            }
            | Event::Subgroup {
                group: bus,
                fader,
                muted,
                ..
            } => {
                let (i, fader, muted) = (u16::from(*bus), *fader, *muted);
                let family = if matches!(event, Event::Bus { .. }) {
                    "bus"
                } else {
                    "subgroup"
                };
                let fader = (!missing(i, &format!("_{family}_fader"))).then_some(fader);
                let muted = (!missing(i, &format!("_{family}_mute"))).then_some(muted);
                if fader.is_none() && muted.is_none() {
                    return false;
                }
                if fader.is_none() || muted.is_none() {
                    *event = Event::Master {
                        target: format!("{family}/{:02}", i + 1),
                        fader,
                        muted,
                    };
                }
            }
            Event::Param { ch, field, .. }
                if self
                    .key(*ch, field)
                    .is_some_and(|key| stale || self.pending.contains_key(&key)) =>
            {
                return false
            }
            _ => {}
        }
        true
    }
}

impl Engine {
    pub(super) fn master_edit_ready(&self, cmd: &Cmd) -> bool {
        let sync = self.sync_state.lock().unwrap();
        let Some(recovery) = &sync.master_recovery else {
            return true;
        };
        if recovery.pending.is_empty() {
            return true;
        }
        let strip = |ch, key: &Option<String>, field: &str| {
            self.resolve_strip(ch, key.as_deref())
                .ok()
                .and_then(|ch| recovery.key(ch, field))
        };
        let field = match cmd {
            Cmd::Fader { ch, key, .. } => strip(*ch, key, "fader"),
            Cmd::Mute { ch, key, .. } => strip(*ch, key, "mute"),
            Cmd::Param { ch, key, field, .. } | Cmd::ParamGuarded { ch, key, field, .. } => {
                strip(*ch, key, field)
            }
            _ => self.group_write_field(cmd),
        };
        !field.is_some_and(|field| recovery.pending.contains_key(&field))
    }
}
