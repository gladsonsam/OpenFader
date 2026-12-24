//! Correlated input processor capture/write results, separate from preamp guards.
mod group;
pub(crate) use group::ProcessorGroups;
mod pair;
use super::*;
impl Engine {
    pub(super) fn input_processor_context(
        &self,
        ch: u16,
        processor: &str,
        epoch: u64,
    ) -> anyhow::Result<Value> {
        let Event::Caps {
            driver,
            params,
            topology,
            stereo_pairs,
            input_processor_guard,
            channel_processing_guard,
            guarded_processor_targets,
            ..
        } = self.caps_message()
        else {
            unreachable!()
        };
        anyhow::ensure!(
            input_processor_guard,
            "Guarded input processor recall unavailable for this provider"
        );
        anyhow::ensure!(
            processor != "channel_processing" || channel_processing_guard,
            "Guarded channel processing unavailable for this provider"
        );
        let key = self.active_strip_key(ch);
        if let Some(targets) = &guarded_processor_targets {
            let native_topology = self.driver_topology(&driver);
            let mut processors = std::collections::BTreeSet::new();
            for target in targets {
                anyhow::ensure!(
                    matches!(
                        target.processor.as_str(),
                        "eq" | "gate" | "compressor" | "channel_processing"
                    ) && processors.insert(&target.processor),
                    "Invalid or duplicate guarded processor descriptor"
                );
                let mut keys = std::collections::BTreeSet::new();
                for strip_key in &target.strip_keys {
                    let canonical =
                        openfader_core::strip_index_for_key(&native_topology, strip_key).and_then(
                            |index| openfader_core::strip_key_for_index(&native_topology, index),
                        );
                    anyhow::ensure!(
                        keys.insert(strip_key) && canonical.as_ref() == Some(strip_key),
                        "Invalid or duplicate guarded processor strip key"
                    );
                }
            }
            anyhow::ensure!(
                targets.iter().any(|target| target.processor == processor
                    && key
                        .as_ref()
                        .is_some_and(|key| target.strip_keys.contains(key))),
                "Guarded processor unavailable for this strip"
            );
        }
        let params: Vec<_> = params
            .into_iter()
            .filter(|p| openfader_core::input_processors::member(processor, &p.id))
            .collect();
        anyhow::ensure!(!params.is_empty(), "Input processor catalogue unavailable");
        Ok(
            json!({"driver":driver,"epoch":epoch,"key":key,"params":params,"topology":topology,"stereo_pairs":stereo_pairs,"guarded_processor_targets":guarded_processor_targets}),
        )
    }
    fn processor_members(&self, ch: u16) -> Vec<u16> {
        self.active_drv()
            .stereo_pairs()
            .into_iter()
            .find(|p| p.contains(&ch))
            .map(Vec::from)
            .unwrap_or_else(|| vec![ch])
    }

    pub(super) fn input_processor_access(
        &self,
        ch: u16,
        epoch: u64,
        writer: &str,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.reads_suspended.load(Ordering::Acquire)
                && epoch == self.connection_gen.load(Ordering::Acquire),
            "Input connection changed; result uncertain"
        );
        let policy = self.policy_of(writer);
        for member in self.processor_members(ch) {
            policy.allow_direct_edit(StripId(member), || self.active_drv().topology())?;
            anyhow::ensure!(
                self.lock_holder(member)
                    .is_none_or(|holder| holder == writer),
                "Channel or stereo partner is locked"
            );
        }
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn apply_input_processor(
        &self,
        request_id: String,
        epoch: u64,
        ch: u16,
        key: String,
        partner: Option<String>,
        processor: String,
        field: Option<String>,
        value: Option<Value>,
        guard: Option<Value>,
        writer: &str,
        out: &mut Vec<Event>,
    ) -> Event {
        let result: anyhow::Result<Value> = async {
            anyhow::ensure!(
                !request_id.is_empty() && request_id.len() <= 128,
                "Invalid processor request ID"
            );
            let requested = ch;
            let ch = self.resolve_strip(ch, Some(&key))?;
            anyhow::ensure!(
                requested == ch && self.active_strip_key(ch).as_deref() == Some(&key),
                "Input identity changed"
            );
            self.input_processor_access(ch, epoch, writer)?;
            let pair = partner.as_deref().map(|key| {
                self.processor_pair(ch, key, &processor)
            }).transpose()?;
            // Each preset step returns the whole guard for the next step.
            // Bind it to this grant as well as the provider's descriptor.
            let current_context = || -> anyhow::Result<Value> {
                let mut context = self.input_processor_context(ch, &processor, epoch)?;
                let revision = self
                    .client_policy_revision(writer)
                    .ok_or_else(|| anyhow::anyhow!("Input processor client disconnected"))?;
                context["policy_revision"] = json!(revision);
                if let Some(members) = pair {
                    context["pair"] = self.processor_ownership(&members.map(|m|m.0), writer, true)?;
                } else {
                    // A modal can outlive a lock that has already been
                    // released. Pin the same access scope used at dispatch.
                    context["review"] = self.processor_ownership(&self.processor_members(ch), writer, false)?;
                }
                Ok(context)
            };
            let context = current_context()?;
            let mut provider_guard = guard;
            if let Some(g) = provider_guard.as_mut() {
                anyhow::ensure!(
                    // The context alone can be large: it names every choice.
                    openfader_core::input_processors::same_capture(&g["engine_context"], &context)
                        && g.to_string().len() <= 262_144,
                    "Input descriptor, access or session changed"
                );
                g.as_object_mut()
                    .ok_or_else(|| anyhow::anyhow!("Invalid processor guard"))?
                    .remove("engine_context");
            }
            let write = match (&field, &value) {
                (Some(f), Some(v)) => {
                    let pv = json_to_param_value(v)?;
                    self.registry(&self.active_driver()).validate(f, &pv)?;
                    Some((f.as_str(), pv))
                }
                (None, None) => None,
                _ => anyhow::bail!("Incomplete processor write"),
            };
            anyhow::ensure!(
                write.is_none() || provider_guard.is_some(),
                "Processor write requires complete captured block"
            );
            self.input_processor_access(ch, epoch, writer)?;
            let preflight = || {
                self.input_processor_access(ch, epoch, writer)?;
                anyhow::ensure!(
                    current_context()? == context,
                    "Input descriptor or access changed during dispatch or readback; result uncertain"
                );
                Ok(())
            };
            let started = Instant::now();
            let (mut snapshot, receipts, observed) = if let Some(members) = pair {
                let (snapshot, reads) = self.active_drv()
                    .paired_input_processor(members, &processor, write, provider_guard.as_ref(), &preflight)
                    .await?;
                anyhow::ensure!(reads.iter().all(|r| r.received_at >= started), "Stale processor pair");
                (snapshot, reads, started)
            } else {
                let (snapshot, observed) = self.active_drv()
                    .observed_input_processor(StripId(ch), &processor, write, provider_guard.as_ref(), &preflight)
                    .await?;
                anyhow::ensure!(observed >= started, "Stale processor result");
                (snapshot, Vec::new(), observed)
            };
            self.input_processor_access(ch, epoch, writer)?;
            anyhow::ensure!(
                current_context()? == context,
                "Input descriptor or access changed during readback; result uncertain"
            );
            anyhow::ensure!(
                snapshot["provider"] == self.active_driver()
                    && snapshot["ch"] == ch
                    && snapshot["processor"] == processor
                    && snapshot.get("pair").is_some() == pair.is_some(),
                "Processor scope changed"
            );
            snapshot
                .as_object_mut()
                .ok_or_else(|| anyhow::anyhow!("Invalid provider snapshot"))?
                .insert("engine_context".into(), context);
            if let (Some(field), Some(value)) = (field, value) {
                if let Some(members) = pair {
                    self.confirm_processor_pair(members, &snapshot, &field, &value, receipts,
                        provider_guard.as_ref().expect("checked guard"))?;
                    self.note_write(writer);
                    return Ok(snapshot);
                }
                // Provider success requires fresh readback. Publish that state
                // through the existing parameter path for ordinary screens.
                let read = Self::processor_value(&snapshot, &field)?;
                let actual = json_to_param_value(read)?;
                anyhow::ensure!(self.processor_agrees(&field, &actual, &value)?,
                    "Input command accepted without matching readback. Check the mixer.");
                self.publish_processor_values(&field, &[(ch, &actual, observed)])?;
                out.push(Event::Param {
                    ch,
                    field,
                    value: read.clone(),
                    by: Some(writer.into()),
                    key: self.active_strip_key(ch),
                    authority: Some("verified".into()),
                });
                self.note_writer_activity(writer);
            }
            Ok(snapshot)
        }
        .await;
        let (snapshot, message) = match result {
            Ok(s) => (Some(s), None),
            Err(e) => (None, Some(e.to_string())),
        };
        Event::InputProcessorResult {
            request_id,
            epoch,
            snapshot,
            message,
        }
    }
}
