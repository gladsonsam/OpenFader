use super::*;
use futures::FutureExt;

pub(super) fn master_field(param: &str) -> Option<(&str, &str)> {
    let (family, field) = param.strip_prefix('_')?.rsplit_once('_')?;
    (matches!(family, "main" | "bus" | "subgroup") && matches!(field, "fader" | "mute"))
        .then_some((family, field))
}

impl Engine {
    /// Called under the connection barrier. Only desk-observed cache values
    /// participate. Command echoes never prove membership or a master mute.
    /// A mixer that does not return our own changes has no other proof, so
    /// there the driver says what was sent.
    pub(super) fn group_mute_sources(&self) -> Vec<crate::protocol::GroupMuteSources> {
        let driver = self.active_drv();
        let policy = driver.group_mute_policy();
        if !policy.dcas && !policy.mute_groups {
            return Vec::new();
        }
        let topology = driver.topology();
        let cache = self.param_cache.read().unwrap();
        let name = driver.name();
        let sent = !driver.readback_confirms_writes();
        let active = |ch, field: &str| match cache.get(&ch).and_then(|v| v.get(field)) {
            Some(value) => value.as_bool() == Some(true),
            None if sent => matches!(
                self.read_param(name, StripId(ch), field).now_or_never(),
                Some(Ok(ParamValue::Bool(true)))
            ),
            None => false,
        };
        let groups = (0..driver.mute_group_count())
            .filter(|&group| policy.mute_groups && active(u16::from(group), "_mute_group"))
            .map(|group| (group, format!("_mg{}", u16::from(group) + 1)))
            .collect::<Vec<_>>();
        let dcas = topology
            .iter()
            .filter(|family| policy.dcas && family.kind == openfader_core::StripKind::Dca)
            .flat_map(|family| family.first..family.first + family.count)
            .enumerate()
            .filter(|&(_, ch)| active(ch as u16, "mute"))
            .map(|(i, ch)| (ch as u16, format!("dca{}_assign", i + 1)))
            .collect::<Vec<_>>();
        if groups.is_empty() && dcas.is_empty() {
            return Vec::new();
        }
        let mut rows = Vec::new();
        for ch in topology
            .iter()
            .flat_map(|family| family.first..family.first + family.count)
        {
            let ch = ch as u16;
            let groups = groups
                .iter()
                .filter(|(_, f)| active(ch, f))
                .map(|(g, _)| *g)
                .collect::<Vec<_>>();
            let dcas = dcas
                .iter()
                .filter(|(_, f)| active(ch, f))
                .map(|(d, _)| *d)
                .collect::<Vec<_>>();
            if !groups.is_empty() || !dcas.is_empty() {
                rows.push(crate::protocol::GroupMuteSources { ch, dcas, groups });
            }
        }
        rows
    }

    pub(super) fn group_mutes_message(&self, epoch: u64) -> Option<Event> {
        let rows = self.group_mute_sources();
        (!rows.is_empty()).then_some(Event::GroupMutes { epoch, rows })
    }

    /// Some desks rewrite member switches on group changes. Re-read both
    /// directions, including a final soft release, via the normal bounded
    /// poll lane. Never write an inferred switch state back to the mixer.
    pub(super) fn refresh_group_mutes(&self, ch: u16, field: &str, after_write: bool) {
        let master = field == "_mute_group";
        if !master && !field.starts_with("_mg") {
            return;
        }
        let driver = self.active_drv();
        let kinds = driver.group_mute_policy().refresh_members;
        if kinds.is_empty() {
            return;
        }
        let mut members = HashSet::new();
        if master {
            let assignment = format!("_mg{}", ch + 1);
            let cache = self.param_cache.read().unwrap();
            for family in driver.topology().iter().filter(|f| kinds.contains(&f.kind)) {
                for strip in family.first..family.first + family.count {
                    let index = strip as u16;
                    if cache
                        .get(&index)
                        .and_then(|v| v.get(&assignment))
                        .and_then(Value::as_bool)
                        != Some(false)
                    {
                        members.insert(index);
                    }
                }
            }
        } else {
            members.insert(ch);
        }
        let name = driver.name();
        let mut queue = self.focus_queue.write().unwrap();
        queue.retain(|(d, index, id, _)| {
            d != name
                || !((id == "mute" && members.contains(index))
                    || (after_write && ch == *index && field == id))
        });
        for member in members {
            queue.push_front((name.into(), member, "mute".into(), String::new()));
        }
        if after_write {
            queue.push_front((name.into(), ch, field.into(), String::new()));
        }
    }

    pub(super) fn group_update_event(
        &self,
        ch: u16,
        param: &str,
        pv: &ParamValue,
    ) -> Option<Event> {
        if let Some((family, field)) = master_field(param) {
            let (fader, muted) = match (field, pv) {
                ("fader", ParamValue::Float(value)) if value.is_finite() => (Some(*value), None),
                ("mute", ParamValue::Bool(value)) => (None, Some(*value)),
                _ => return None,
            };
            let target = if family == "main" {
                family.to_string()
            } else {
                format!("{family}/{:02}", ch + 1)
            };
            return Some(Event::Master {
                target,
                fader,
                muted,
            });
        }
        if param == "_mute_group_name" {
            if let ParamValue::Text(name) = pv {
                Some(Event::MuteGroupName {
                    group: ch as u8,
                    name: name.clone(),
                })
            } else {
                None
            }
        } else if param == "_mute_group" {
            pv_bool(pv).map(|muted| Event::MuteGroup {
                group: ch as u8,
                muted,
                key: Some(format!("mgroup/{:02}", ch + 1)),
            })
        } else if let Some(group) = param
            .strip_prefix("_mg")
            .and_then(|s| s.parse::<u8>().ok())
            .filter(|g| *g > 0)
        {
            pv_bool(pv).map(|member| Event::MuteGroupAssign {
                ch,
                group: group - 1,
                member,
                key: self.active_strip_key(ch),
            })
        } else if let Some(group) = param
            .strip_prefix("_sg")
            .and_then(|s| s.parse::<u8>().ok())
            .filter(|g| *g > 0)
        {
            pv_bool(pv).map(|member| Event::SubgroupAssign {
                ch,
                group: group - 1,
                member,
                key: self.active_strip_key(ch),
            })
        } else if param == "solo" {
            pv_bool(pv).map(|soloed| Event::Solo {
                ch,
                soloed,
                key: self.active_strip_key(ch),
            })
        } else {
            None
        }
    }
}

impl Engine {
    pub(super) fn reconcile_group_event(
        &self,
        event: &mut Event,
        fresh: &dyn Fn(u16, &str) -> Option<Value>,
    ) {
        let number = |index, field: &str| {
            fresh(index, field)
                .and_then(|v| v.as_f64())
                .map(|v| v as f32)
        };
        let boolean = |index, field: &str| fresh(index, field).and_then(|v| v.as_bool());
        match event {
            Event::Main { fader, muted } => {
                if let Some(value) = number(0, "_main_fader") {
                    *fader = Some(value);
                }
                if let Some(value) = boolean(0, "_main_mute") {
                    *muted = Some(value);
                }
            }
            Event::State { main_fader, .. } => {
                if let Some(value) = number(0, "_main_fader") {
                    *main_fader = Some(value);
                }
            }
            Event::Bus {
                bus, fader, muted, ..
            } => {
                if let Some(value) = number(*bus as u16, "_bus_fader") {
                    *fader = value;
                }
                if let Some(value) = boolean(*bus as u16, "_bus_mute") {
                    *muted = value;
                }
            }
            Event::Subgroup {
                group,
                fader,
                muted,
                ..
            } => {
                if let Some(value) = number(*group as u16, "_subgroup_fader") {
                    *fader = value;
                }
                if let Some(value) = boolean(*group as u16, "_subgroup_mute") {
                    *muted = value;
                }
            }
            Event::SubgroupAssign {
                ch, group, member, ..
            } => {
                if let Some(value) = boolean(*ch, &format!("_sg{}", *group + 1)) {
                    *member = value;
                }
            }
            Event::MuteGroup { group, muted, .. } => {
                if let Some(value) = boolean(u16::from(*group), "_mute_group") {
                    *muted = value;
                }
            }
            Event::MuteGroupAssign {
                ch, group, member, ..
            } => {
                if let Some(value) = boolean(*ch, &format!("_mg{}", u16::from(*group) + 1)) {
                    *member = value;
                }
            }
            Event::Master {
                target,
                fader,
                muted,
            } => {
                let address = if target == "main" {
                    Some(("main", 0))
                } else {
                    target.split_once('/').and_then(|(family, index)| {
                        Some((family, index.parse::<u16>().ok()?.checked_sub(1)?))
                    })
                };
                if let Some((family, index)) = address {
                    if fader.is_some() {
                        if let Some(value) = number(index, &format!("_{family}_fader")) {
                            *fader = Some(value);
                        }
                    }
                    if muted.is_some() {
                        if let Some(value) = boolean(index, &format!("_{family}_mute")) {
                            *muted = Some(value);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

impl Engine {
    pub(super) fn partial_masters(sync: &SyncState) -> impl Iterator<Item = Event> + '_ {
        sync.typed
            .values()
            .filter(|event| matches!(event, Event::Master { .. }))
            .cloned()
    }

    pub(super) fn group_write_field(&self, cmd: &Cmd) -> Option<(u16, String)> {
        let (index, field) = match cmd {
            Cmd::MainFader { .. } => (0, "_main_fader".to_string()),
            Cmd::MainMute { .. } => (0, "_main_mute".to_string()),
            Cmd::BusFader { bus, .. } => (*bus as u16, "_bus_fader".to_string()),
            Cmd::BusMute { bus, .. } => (*bus as u16, "_bus_mute".to_string()),
            Cmd::SubgroupFader { group, .. } => (*group as u16, "_subgroup_fader".to_string()),
            Cmd::SubgroupMute { group, .. } => (*group as u16, "_subgroup_mute".to_string()),
            Cmd::MuteGroup { group, .. } => (*group as u16, "_mute_group".to_string()),
            // Its echo is only what was asked. The next read has to be told even
            // where it is what was known before.
            Cmd::Solo { ch, key, .. } => (
                self.resolve_strip(*ch, key.as_deref()).ok()?,
                "solo".to_string(),
            ),
            Cmd::MuteGroupAssign { ch, group, key, .. } => (
                self.resolve_strip(*ch, key.as_deref()).ok()?,
                format!("_mg{}", u16::from(*group) + 1),
            ),
            Cmd::SubgroupAssign { ch, group, key, .. } => (
                self.resolve_strip(*ch, key.as_deref()).ok()?,
                format!("_sg{}", u16::from(*group) + 1),
            ),
            _ => return None,
        };
        Some((index, field))
    }

    /// The strip that a master command writes on a mixer whose masters are
    /// strips. Its known value is out of date after the command.
    fn written_strip(&self, index: u16, field: &str) -> Option<(u16, &'static str)> {
        let own = ["fader", "mute"]
            .into_iter()
            .find(|own| field.starts_with('_') && field.ends_with(own))?;
        Some((self.master_strip(index, field)?, own))
    }

    /// A read that was sent before this moment may still show the value from
    /// before a write. The control would jump back until the next read.
    pub(super) fn ignore_reads_before(&self, index: u16, field: &str, at: Instant) {
        let written = self.written_strip(index, field);
        let mut sync = self.sync_state.lock().unwrap();
        let strip = sync
            .master_recovery
            .as_ref()
            .and_then(|m| m.canonical(index, field))
            .or(written);
        let (index, field) = strip.unwrap_or((index, field));
        let since = sync.unconfirmed.entry((index, field.to_string())).or_insert(at);
        *since = at.max(*since);
    }

    pub(super) fn retire_group_observation(&self, index: u16, field: &str, started: Instant) {
        let written = self.written_strip(index, field);
        let mut sync = self.sync_state.lock().unwrap();
        self.refresh_group_mutes(index, field, true);
        // Recovery coalesces a typed master with its canonical strip.
        // Retire that same observation so attach cannot replay a pre-write
        // fader or mute after a fresh command.
        let strip = sync
            .master_recovery
            .as_ref()
            .and_then(|m| m.canonical(index, field))
            .or(written);
        let (index, field) = strip.unwrap_or((index, field));
        let key = (index, field.to_string());
        if sync.received.get(&key).is_some_and(|(at, _)| *at > started) {
            return;
        }
        sync.revision += 1;
        let revision = sync.revision;
        sync.received.insert(key, (started, revision));
        sync.typed.remove(&format!("{index}/{field}"));
        if strip.is_some() {
            sync.typed.remove(&format!("master/{index}"));
            sync.typed.remove(&format!("master/{index}/{field}"));
        }
        if let Some(values) = self.param_cache.write().unwrap().get_mut(&index) {
            values.remove(field);
        }
    }
}
