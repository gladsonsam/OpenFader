//! One key per rack effect that takes it out and brings it back, by the insert
//! switches of the strips that hold it.
use super::*;
use openfader_core::effect_inserts::{self, TakenOut};

pub(in crate::output_misc) type Taken = (u64, TakenOut);

/// A strip that holds an effect: its key, its name and its insert switch.
struct Holder {
    target: String,
    name: String,
    on: bool,
}

impl Matrix {
    /// Which strips hold an effect. None while some of it is unknown, because
    /// an unknown strip could be one of them.
    fn holders(&self, slot: u8) -> Option<Vec<Holder>> {
        let inserted = *self.values.get(&format!("/fx/{slot}/insert"))? == 1;
        let mut found = Vec::new();
        for (target, name, root) in targets() {
            let effect = *self.values.get(&insert::insert_sel(&root))?;
            let on = *self.values.get(&insert::insert_on(&root))? == 1;
            if inserted && effect != 0 && slot_for(&root, effect) == slot {
                let name = name.replace("Channel ", "Ch ");
                found.push(Holder { target, name, on });
            }
        }
        Some(found)
    }

    fn effect_key(&self, slot: u8, generation: u64) -> Option<DestinationControl> {
        let holders = self.holders(slot).filter(|held| !held.is_empty())?;
        let mut members = Vec::new();
        for (target, _, root) in targets() {
            if holders.iter().any(|held| held.target == target) {
                // A linked partner switches with it.
                for root in self.members(&root, 0)? {
                    let key = target_key(&root);
                    if !members.contains(&key) {
                        members.push(key);
                    }
                }
            }
        }
        let inserts: Vec<_> = holders
            .into_iter()
            .map(|held| (held.target, held.name, held.on))
            .collect();
        let mut row = effect_inserts::control(slot, &inserts, generation, self.revision, true);
        row.members = members;
        Some(row)
    }
}

impl XAirDriver {
    pub(crate) fn effect_key_controls(&self) -> Vec<DestinationControl> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        if !self.connected.load(Ordering::Acquire) {
            return Vec::new();
        }
        let cache = self.output_misc.lock().unwrap();
        let Some(matrix) = cache.matrix.as_ref() else {
            return Vec::new();
        };
        if cache.generation != generation {
            return Vec::new();
        }
        (fx::SLOT_MIN..=fx::SLOT_MAX)
            .filter_map(|slot| matrix.effect_key(slot, generation))
            .collect()
    }

    /// The switches of the strips that hold this effect now.
    fn held_switches(&self, slot: u8, generation: u64) -> Result<Vec<(String, bool)>> {
        let cache = self.output_misc.lock().unwrap();
        ensure!(cache.generation == generation, "Insert session changed");
        let matrix = cache.matrix.as_ref().context("Insert unavailable")?;
        let held = matrix.holders(slot).context("Insert unavailable")?;
        Ok(held
            .into_iter()
            .map(|held| (held.target, held.on))
            .collect())
    }

    pub(crate) async fn set_effect_key_checked(
        &self,
        target: &str,
        value: f32,
        expected: f32,
        snapshot: &[DestinationControl],
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<DestinationControl> {
        const CHANGED: &str = "Insert changed. Reopen control.";
        // One key at a time, over all the switches it stands for.
        let _lane = self.effect_key_write.lock().await;
        let slot = (fx::SLOT_MIN..=fx::SLOT_MAX)
            .find(|slot| openfader_core::strip_key("fx", (*slot).into()) == target)
            .context("FX slot unavailable")?;
        let current = || {
            let rows = self.effect_key_controls();
            rows.into_iter().find(|row| row.target == target)
        };
        let row = current().context("No strip holds this effect")?;
        ensure!(snapshot == std::slice::from_ref(&row), CHANGED);
        ensure!(row.allows_value(value), "Invalid insert state");
        ensure!(
            row.current
                .as_ref()
                .is_some_and(|now| now.value == expected),
            CHANGED
        );
        let generation = row.generation.context(CHANGED)?;
        let on = value != 0.;
        let held = self.held_switches(slot, generation)?;
        let same = |now: &[(String, bool)]| {
            now.iter()
                .map(|(name, _)| name)
                .eq(held.iter().map(|(name, _)| name))
        };
        let plan = {
            let mut cache = self.output_misc.lock().unwrap();
            if cache.taken.0 != generation {
                cache.taken = (generation, TakenOut::default());
            }
            cache.taken.1.plan(slot, &held, on)
        };
        for strip in &plan {
            let now = self.held_switches(slot, generation)?;
            ensure!(same(&now), CHANGED);
            // The switch of a linked partner follows by itself.
            if now.iter().any(|(name, is)| name == strip && *is == on) {
                continue;
            }
            let rows: Vec<_> = self
                .misc_controls()
                .into_iter()
                .filter(|row| row.target == *strip)
                .collect();
            let (value, before) = (f32::from(on), f32::from(!on));
            self.set_misc_control(strip, "insert_on", value, before, &rows, check)
                .await?;
        }
        let now = self.held_switches(slot, generation)?;
        ensure!(same(&now) && now.iter().any(|(_, is)| *is) == on, CHANGED);
        self.output_misc
            .lock()
            .unwrap()
            .taken
            .1
            .done(slot, &held, on);
        current().context(CHANGED)
    }
}
