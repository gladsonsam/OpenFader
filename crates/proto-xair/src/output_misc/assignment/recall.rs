//! Preflight the requested insert block against the projected link settings.
//! Simulate exactly the leaves the desk will change, including the second
//! bypass on a coupled pair. A selector never changes the other leg.
use super::*;
use openfader_core::link_settings::StereoLinkSettings;

impl XAirDriver {
    pub async fn review_strip_inserts(
        &self,
        requested: &BTreeMap<(u16, String), ParamValue>,
        settings: Option<StereoLinkSettings>,
        inputs: &[([u16; 2], bool)],
    ) -> Result<Vec<(DestinationControl, f32)>> {
        Ok(self
            .review_scene_insert_block(requested, settings, inputs, &BTreeMap::new())
            .await?
            .0)
    }

    pub async fn review_scene_insert_block(
        &self,
        requested: &BTreeMap<(u16, String), ParamValue>,
        settings: Option<StereoLinkSettings>,
        inputs: &[([u16; 2], bool)],
        rack: &BTreeMap<u8, (u8, Option<bool>)>,
    ) -> Result<(
        Vec<(DestinationControl, f32)>,
        BTreeMap<u8, DestinationControl>,
    )> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        let before = {
            let cache = self.output_misc.lock().unwrap();
            ensure!(cache.generation == generation, "Insert session changed");
            cache.matrix.clone().context("Insert profile unavailable")?
        };
        let mut state = before.clone();
        let mut links = BTreeMap::new();
        if let Some(settings) = settings {
            let dyn_index = link_policy::IDS.iter().position(|s| *s == "dyn").unwrap();
            links.insert(DYN.to_owned(), settings.policies[dyn_index]);
            for (i, on) in settings.bus_links.iter().enumerate() {
                links.insert(format!("{BUSES}/{}-{}", i * 2 + 1, i * 2 + 2), *on);
            }
        }
        for &([a, b], linked) in inputs {
            ensure!(a.is_multiple_of(2) && b == a + 1, "Invalid insert pair");
            links.insert(assignments::channel_link_address(StripId(a))?.1, linked);
        }
        for (path, on) in links {
            ensure!(state.values.contains_key(&path), "Insert link unavailable");
            state.put(path, Some(i32::from(on)));
        }
        let mut changes = Vec::new();
        let mut wanted = BTreeMap::new();
        for ((strip, id), value) in requested {
            let (_, root) = strip_root(*strip)?;
            ensure!(
                fx_routes::insert_roots().any(|r| r == root),
                "Invalid insert target"
            );
            let (index, desired) = match (id.as_str(), value) {
                ("insert_on", ParamValue::Bool(on)) => (0, i32::from(*on)),
                ("insert_sel", ParamValue::Float(sel))
                    if sel.is_finite()
                        && sel.fract() == 0.
                        && (0.0..=max_selector(&root) as f32).contains(sel) =>
                {
                    (1, *sel as i32)
                }
                _ => anyhow::bail!("Invalid saved insert value"),
            };
            let path = address(&root, index);
            wanted.insert(path, desired);
            // Explicit bypass reductions precede selection changes. Activation
            // comes last, without inventing a bypass or an unrequested reset.
            let order = if index == 1 {
                1
            } else if desired == 0 {
                0
            } else {
                2
            };
            changes.push((order, root, index, desired));
        }
        changes.sort();
        let controls = self.misc_controls();
        let mut result = Vec::new();
        let mut proofs = Vec::new();
        for (_, root, index, next) in changes {
            let path = address(&root, index);
            let old = *state
                .values
                .get(&path)
                .context("Insert readback unavailable")?;
            if old == next {
                continue;
            }
            let mut row = controls
                .iter()
                .find(|r| r.target == target_key(&root) && r.id == field_id(index))
                .cloned()
                .context("Insert control unavailable")?;
            state.fill(&mut row, &root, index);
            ensure!(row.current.is_some(), "Incomplete saved insert scope");
            let plan = state.plan(&root, index, next)?;
            for member in &plan.writes {
                ensure!(
                    wanted.get(member) == Some(&next),
                    "Include both linked insert switches with the same setting"
                );
                state.put(member.clone(), Some(next));
            }
            if !plan.slots.is_empty() {
                let slot = if root.starts_with("/ch/") && plan.slots.len() == 1 {
                    Some(plan.slots[0])
                } else {
                    None
                };
                if !proofs.contains(&slot) {
                    proofs.push(slot);
                }
            }
            result.push((row, next as f32));
        }
        ensure!(
            wanted
                .iter()
                .all(|(path, v)| state.values.get(path) == Some(v)),
            "Incompatible linked insert settings"
        );
        let mut guards = BTreeMap::new();
        if !rack.is_empty() {
            // Link and strip moves run first. Bind each FX row to the exact
            // owner revision and labels that those verified moves will leave.
            let labels = state
                .owner_labels()
                .context("Insert assignments unavailable")?;
            let changes = state.owner_revision.wrapping_sub(before.owner_revision);
            let session = self.session().await?.as_ref().unwrap().clone();
            let controls = self.fresh_fx_insert_controls(&session).await?;
            let owners = fx_routes::ModeOwners::new(&session, &before.values)?;
            owners.confirm(&session).await?;
            for (&slot, &(effect, mode)) in rack {
                let target = self.fx_slot_target(slot).context("FX slot unavailable")?;
                let mut guard = controls
                    .iter()
                    .find(|r| r.target == target)
                    .cloned()
                    .context("FX mode unavailable")?;
                let current = guard
                    .current
                    .as_ref()
                    .filter(|v| v.verified)
                    .context("FX mode unconfirmed")?
                    .value
                    == 1.;
                let loaded = *before
                    .values
                    .get(&fx::fx_type(slot)?)
                    .context("FX type unavailable")?;
                ensure!(
                    before.values.get(&fx::fx_insert(slot)?) == Some(&i32::from(current))
                        && guard.target_name.as_deref() == fx::fx_effect_name(loaded as u8)
                        && guard.choices.len() == 2,
                    "FX slot changed during scene review"
                );
                let switching = mode.is_some_and(|m| m != current);
                let mut isolated = Some(slot);
                for root in fx_routes::insert_roots() {
                    let selector = state.values[&insert::insert_sel(&root)];
                    if slot_for(&root, selector) == slot {
                        ensure!(
                            !switching,
                            "FX {slot} is assigned. Review its insert owners first."
                        );
                        if !root.starts_with("/ch/") {
                            isolated = None;
                        }
                    }
                }
                if (switching || loaded != i32::from(effect)) && !proofs.contains(&isolated) {
                    proofs.push(isolated);
                }
                guard.description = labels[usize::from(slot - 1)].clone();
                guard.revision = guard.revision.map(|r| r.wrapping_add(changes));
                guards.insert(slot, guard);
            }
        }
        self.review_insert_routes(&before.values, &proofs).await?;
        let cache = self.output_misc.lock().unwrap();
        ensure!(
            cache.generation == generation
                && cache
                    .matrix
                    .as_ref()
                    .is_some_and(|m| m.revision == before.revision),
            "Insert assignments changed during scene review"
        );
        Ok((result, guards))
    }
}
