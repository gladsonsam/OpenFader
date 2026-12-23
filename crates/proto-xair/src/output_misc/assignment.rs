//! Strip inserts. The selector belongs to one strip. Bypass follows
//! the dynamics link on an input or bus pair. Neither leaf changes the
//! rack's Send/Insert bit nor evicts any other selected strip.
use super::*;
mod effect_key;
pub(super) use effect_key::Taken;
mod recall;
use anyhow::{ensure, Context, Result};

const DYN: &str = "/config/linkcfg/dyn";
const CHANNELS: &str = "/config/chlink";
const BUSES: &str = "/config/buslink";

#[derive(Clone, Default)]
pub(super) struct Matrix {
    revision: u64,
    // A rack review binds all strip owners, but its own mode change must
    // not count again here when the matrix sees the slot echo.
    owner_revision: u64,
    observed: Option<Instant>,
    values: BTreeMap<String, i32>,
    received: Arc<tokio::sync::Notify>,
}

fn pair(root: &str) -> Option<(String, String)> {
    let (kind, n) = root.rsplit_once('/')?;
    let n: u8 = n.parse().ok()?;
    let first = n - (n - 1) % 2;
    let other = if n == first { n + 1 } else { n - 1 };
    let (base, peer) = match kind {
        "/ch" => (CHANNELS, format!("/ch/{other:02}")),
        "/bus" => (BUSES, format!("/bus/{other}")),
        _ => return None,
    };
    Some((format!("{base}/{first}-{}", first + 1), peer))
}

fn max_selector(root: &str) -> i32 {
    if root == "/lr" {
        i32::from(fx::SLOT_MAX)
    } else {
        insert::INSERT_SEL_MAX
    }
}

fn slot_for(root: &str, selector: i32) -> u8 {
    if root == "/lr" {
        selector as u8
    } else {
        (selector as u8).div_ceil(2)
    }
}

fn flag(value: Option<&OscType>, max: i32) -> Option<i32> {
    match value {
        Some(OscType::Int(i)) if (0..=max).contains(i) => Some(*i),
        _ => None,
    }
}

impl Matrix {
    pub(super) fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.owner_revision = self.owner_revision.wrapping_add(1);
        self.observed = None;
        self.values.clear();
        self.received.notify_waiters();
    }

    fn put(&mut self, path: String, next: Option<i32>) {
        if self.values.get(&path).copied() != next {
            self.revision = self.revision.wrapping_add(1);
            if path.ends_with("/insert/on") || path.ends_with("/insert/sel") {
                self.owner_revision = self.owner_revision.wrapping_add(1);
            }
            match next {
                Some(n) => {
                    self.values.insert(path, n);
                }
                None => {
                    self.values.remove(&path);
                }
            }
        }
    }

    // Called only by the ordered receive task. Parent replies and leaf pushes
    // share a revision, so a changed-and-restored peer invalidates a picker.
    pub(super) fn observe(&mut self, msg: &OscMessage, at: Instant) {
        let path = msg.addr.as_str();
        let args = msg.args.as_slice();
        let one = || if let [v] = args { Some(v) } else { None };
        match path {
            CHANNELS | BUSES => {
                let count = if path == CHANNELS { 8 } else { 3 };
                for i in 0..count {
                    let key = format!("{path}/{}-{}", i * 2 + 1, i * 2 + 2);
                    self.put(key, flag(args.get(i).filter(|_| args.len() == count), 1));
                }
            }
            "/config/linkcfg" => {
                let index = link_policy::IDS.iter().position(|id| *id == "dyn").unwrap();
                self.put(
                    DYN.into(),
                    flag(
                        args.get(index)
                            .filter(|_| args.len() == link_policy::IDS.len()),
                        1,
                    ),
                );
            }
            DYN => self.put(path.into(), flag(one(), 1)),
            _ if path.starts_with("/config/chlink/") || path.starts_with("/config/buslink/") => {
                if (0..if path.starts_with(CHANNELS) { 8 } else { 3 }).any(|n| {
                    let base = if path.starts_with(CHANNELS) {
                        CHANNELS
                    } else {
                        BUSES
                    };
                    path == format!("{base}/{}-{}", n * 2 + 1, n * 2 + 2)
                }) {
                    self.put(path.into(), flag(one(), 1));
                }
            }
            _ if path.starts_with("/fx/") && !path.contains("/par") => {
                let Some(slot) = (fx::SLOT_MIN..=fx::SLOT_MAX).find(|s| {
                    let base = format!("/fx/{s}");
                    path == base
                        || path == format!("{base}/insert")
                        || path == format!("{base}/type")
                }) else {
                    return;
                };
                let root = format!("/fx/{slot}");
                if path == root {
                    self.put(
                        format!("{root}/type"),
                        flag(
                            args.first().filter(|_| args.len() == 2),
                            i32::from(fx::FX_TYPE_MAX),
                        ),
                    );
                    self.put(
                        format!("{root}/insert"),
                        flag(args.get(1).filter(|_| args.len() == 2), 1),
                    );
                } else {
                    let max = if path.ends_with("/type") {
                        i32::from(fx::FX_TYPE_MAX)
                    } else {
                        1
                    };
                    self.put(path.into(), flag(one(), max));
                }
            }
            _ => {
                let Some((root, leaf)) = path.split_once("/insert") else {
                    return;
                };
                if !fx_routes::insert_roots().any(|s| s == root) {
                    return;
                }
                match leaf {
                    "" => {
                        self.put(
                            insert::insert_on(root),
                            flag(args.first().filter(|_| args.len() == 2), 1),
                        );
                        self.put(
                            insert::insert_sel(root),
                            flag(args.get(1).filter(|_| args.len() == 2), max_selector(root)),
                        );
                    }
                    "/on" => self.put(path.into(), flag(one(), 1)),
                    "/sel" => self.put(path.into(), flag(one(), max_selector(root))),
                    _ => return,
                }
            }
        }
        self.observed = Some(at);
        self.received.notify_waiters();
    }

    fn members(&self, root: &str, index: usize) -> Option<Vec<String>> {
        let mut result = vec![root.to_owned()];
        if index == 0 {
            if let Some((link, peer)) = pair(root) {
                if *self.values.get(&link)? == 1 && *self.values.get(DYN)? == 1 {
                    result.push(peer);
                }
            }
        }
        Some(result)
    }

    fn label(&self, root: &str, selector: i32) -> String {
        if selector == 0 {
            return "None".into();
        }
        let slot = slot_for(root, selector);
        let side = if root == "/lr" {
            ""
        } else if selector % 2 == 1 {
            " A"
        } else {
            " B"
        };
        let mode = match self.values.get(&format!("/fx/{slot}/insert")) {
            Some(1) => "Insert",
            Some(0) => "Send",
            _ => "—",
        };
        format!("FX {slot}{side} · {mode}")
    }
}

fn target_key(root: &str) -> String {
    match root.strip_prefix("/bus/") {
        Some(n) => format!("bus/{n:0>2}"),
        None if root == "/lr" => "main".into(),
        _ => root.trim_start_matches('/').to_owned(),
    }
}

impl Matrix {
    pub(super) fn fill(&self, row: &mut DestinationControl, root: &str, index: usize) {
        let members = self.members(root, index);
        row.revision = Some(self.revision);
        row.current = members.as_ref().and_then(|roots| {
            let value = *self.values.get(&address(root, index))?;
            for member in roots {
                self.values.get(&insert::insert_sel(member))?;
                self.values.get(&insert::insert_on(member))?;
            }
            Some(DestinationValue {
                value: value as f32,
                verified: true,
            })
        });
        row.members = members
            .unwrap_or_default()
            .iter()
            .map(|r| target_key(r))
            .collect();
        if index == 1 {
            row.gesture = Some(if root == "/lr" {
                "insert_source"
            } else {
                "insert_source_pairs"
            });
            for choice in &mut row.choices {
                choice.label = self.label(root, choice.value as i32);
            }
        } else {
            row.gesture = Some("insert_power");
            row.label = if row.members.len() > 1 {
                "Insert · linked"
            } else {
                "Insert"
            }
            .into();
        }
    }

    fn plan(&self, root: &str, index: usize, desired: i32) -> Result<fx_routes::Assignment> {
        let roots = self
            .members(root, index)
            .context("Insert link unavailable")?;
        let mut expected = BTreeMap::new();
        let mut include = |path: String| -> Result<i32> {
            let value = *self
                .values
                .get(&path)
                .context("Insert information unavailable")?;
            expected.insert(path, value);
            Ok(value)
        };
        if index == 0 {
            if let Some((link, _)) = pair(root) {
                if include(link)? == 1 {
                    include(DYN.into())?;
                }
            }
        }
        let mut writes = Vec::new();
        let mut slots = Vec::new();
        for member in roots {
            let on = include(insert::insert_on(&member))?;
            let sel = include(insert::insert_sel(&member))?;
            let before = if index == 0 { on } else { sel };
            if before != desired {
                writes.push(address(&member, index));
            }
            if desired != 0 {
                let selector = if index == 1 { desired } else { sel };
                let slot = slot_for(&member, selector);
                // The slot mode is separate even when the insert is On.
                // Never assume the peer leg has the same assignment.
                if slot != 0 && !slots.contains(&slot) {
                    include(fx::fx_insert(slot)?)?;
                    include(fx::fx_type(slot)?)?;
                    slots.push(slot);
                }
            }
        }
        ensure!(
            writes.iter().any(|p| *p == address(root, index)),
            "Insert unchanged"
        );
        Ok(fx_routes::Assignment {
            expected,
            writes,
            slots,
        })
    }
}

impl Matrix {
    /// A selector can appear on several strips at once. Only report a
    /// complete list, distinguishing each strip's bypass from rack mode.
    fn owner_labels(&self) -> Option<[String; fx::SLOT_MAX as usize]> {
        let mut owners: [Vec<String>; fx::SLOT_MAX as usize] = Default::default();
        for (_, name, root) in targets() {
            let sel = *self.values.get(&insert::insert_sel(&root))?;
            let on = *self.values.get(&insert::insert_on(&root))?;
            if sel == 0 {
                continue;
            }
            let slot = slot_for(&root, sel);
            let side = if root == "/lr" {
                ""
            } else if sel % 2 == 1 {
                " A"
            } else {
                " B"
            };
            let bypass = if on == 0 { " (off)" } else { "" };
            let name = name.replace("Channel ", "Ch ");
            owners[usize::from(slot - 1)].push(format!("{name}{side}{bypass}"));
        }
        Some(owners.map(|labels| labels.join(" · ")))
    }
}

impl XAirDriver {
    pub(crate) fn insert_owners(
        &self,
        generation: u64,
    ) -> Option<(u64, Option<[String; fx::SLOT_MAX as usize]>)> {
        let cache = self.output_misc.lock().unwrap();
        let matrix = cache.matrix.as_ref()?;
        (generation == cache.generation).then(|| (matrix.owner_revision, matrix.owner_labels()))
    }

    pub(crate) fn insert_assignment_revisions(&self, generation: u64) -> Result<(u64, u64)> {
        let cache = self.output_misc.lock().unwrap();
        ensure!(generation == cache.generation, "Insert session changed");
        let matrix = cache
            .matrix
            .as_ref()
            .context("Insert assignments unavailable")?;
        Ok((matrix.revision, matrix.owner_revision))
    }

    pub(crate) fn insert_mode_owners(
        &self,
        generation: u64,
        session: &OscSession,
    ) -> Result<(u64, fx_routes::ModeOwners)> {
        let cache = self.output_misc.lock().unwrap();
        ensure!(generation == cache.generation, "Insert session changed");
        let matrix = cache
            .matrix
            .as_ref()
            .context("Insert assignments unavailable")?;
        let owners = fx_routes::ModeOwners::new(session, &matrix.values)?;
        Ok((matrix.owner_revision, owners))
    }

    /// The slot and matrix observers consume the same ordered stream on
    /// different tasks. Neither observer may outrun the other's review.
    pub(crate) async fn await_insert_owners(
        &self,
        generation: u64,
        revision: u64,
        through: Instant,
    ) -> Result<()> {
        let received = {
            let cache = self.output_misc.lock().unwrap();
            cache
                .matrix
                .as_ref()
                .context("Insert assignments unavailable")?
                .received
                .clone()
        };
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let next = received.notified();
                {
                    let cache = self.output_misc.lock().unwrap();
                    let matrix = cache
                        .matrix
                        .as_ref()
                        .context("Insert assignments unavailable")?;
                    ensure!(
                        generation == cache.generation && revision == matrix.owner_revision,
                        "Insert assignments changed. Reopen the control."
                    );
                    if matrix.observed.is_some_and(|at| at >= through) {
                        return Ok(());
                    }
                }
                next.await;
            }
        })
        .await
        .map_err(|_| anyhow::anyhow!("Insert observations are incomplete"))?
    }

    pub(crate) fn guarded_inserts(&self) -> bool {
        self.output_misc.lock().unwrap().matrix.is_some()
    }

    pub(crate) fn reviewed_insert_members(
        &self,
        strip: StripId,
        id: &str,
    ) -> Result<Option<Vec<StripId>>> {
        if !matches!(id, "insert_on" | "insert_sel") {
            return Ok(None);
        }
        let cache = self.output_misc.lock().unwrap();
        let Some(matrix) = &cache.matrix else {
            return Ok(None);
        };
        let (_, root) = strip_root(strip.0)?;
        let roots = matrix
            .members(&root, usize::from(id == "insert_sel"))
            .context("Insert link unavailable")?;
        let members = roots
            .into_iter()
            .map(|r| {
                let index = openfader_core::strip_index_for_key(&XAIR_TOPOLOGY, &target_key(&r))
                    .context("Insert strip unavailable")?;
                Ok(StripId(index as u16))
            })
            .collect::<Result<_>>()?;
        Ok(Some(members))
    }

    pub(super) async fn write_insert(
        &self,
        root: &str,
        index: usize,
        wire: OscType,
        row: &DestinationControl,
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<DestinationControl> {
        let OscType::Int(desired) = wire else {
            anyhow::bail!("Invalid insert setting")
        };
        let generation = self.connection_generation.load(Ordering::Acquire);
        let (revision, plan, received) = {
            let cache = self.output_misc.lock().unwrap();
            let matrix = cache
                .matrix
                .as_ref()
                .context("Insert profile unavailable")?;
            ensure!(
                cache.generation == generation && row.revision == Some(matrix.revision),
                "Insert changed. Reopen control."
            );
            (
                matrix.revision,
                matrix.plan(root, index, desired)?,
                matrix.received.clone(),
            )
        };
        let authorize = || {
            ensure!(
                check() && self.connection_generation.load(Ordering::Acquire) == generation,
                "Insert session or access changed"
            );
            let cache = self.output_misc.lock().unwrap();
            ensure!(
                cache.generation == generation
                    && cache
                        .matrix
                        .as_ref()
                        .is_some_and(|m| m.revision == revision),
                "Insert changed. Reopen control."
            );
            Ok(())
        };
        let session = self.session().await?.as_ref().unwrap().clone();
        let expected_revision = revision.wrapping_add(plan.writes.len() as u64);
        let mut final_values = plan.expected.clone();
        for path in &plan.writes {
            final_values.insert(path.clone(), desired);
        }
        self.send_fx_route(
            &session,
            fx_routes::Change::Assignment(plan),
            &address(root, index),
            wire,
            &authorize,
        )
        .await?;
        // The route lane has independently reread the addressed and coupled
        // leaves. Wait for those observations to reach the ordered cache.
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let next = received.notified();
                tokio::pin!(next);
                next.as_mut().enable();
                ensure!(
                    check() && self.connection_generation.load(Ordering::Acquire) == generation,
                    "Insert access changed"
                );
                let ready = {
                    let cache = self.output_misc.lock().unwrap();
                    let matrix = cache.matrix.as_ref().context("Insert unavailable")?;
                    ensure!(
                        cache.generation == generation && matrix.revision <= expected_revision,
                        "Insert changed elsewhere"
                    );
                    matrix.revision == expected_revision
                        && final_values
                            .iter()
                            .all(|(p, v)| matrix.values.get(p) == Some(v))
                };
                if ready {
                    return self
                        .misc_controls()
                        .into_iter()
                        .find(|current| {
                            current.target == row.target
                                && current.id == row.id
                                && current.revision == Some(expected_revision)
                                && current
                                    .current
                                    .as_ref()
                                    .is_some_and(|v| v.value == desired as f32 && v.verified)
                        })
                        .context("Insert result changed");
                }
                next.await;
            }
        })
        .await
        .context("Insert readback incomplete. Check the mixer.")?
    }
}
