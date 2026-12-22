//! FX slot queries and commands.
use super::*;

/// Effect index and 0-based parameters of a stored rack row.
pub fn scene_parameters(
    fx_type: &str,
    params: &std::collections::BTreeMap<String, f32>,
) -> anyhow::Result<(u8, Vec<(u8, f32)>)> {
    let effect = fx::fx_effect_index(fx_type)
        .ok_or_else(|| anyhow::anyhow!("xair: unknown FX type {fx_type:?}"))?;
    let mut values = std::collections::BTreeMap::new();
    for (id, value) in params {
        let idx = openfader_core::fx::parse_par_id(id)
            .ok_or_else(|| anyhow::anyhow!("xair: invalid FX parameter {id:?}"))?;
        fx::check_value(*value)?;
        anyhow::ensure!(
            fx::fx_param_def(effect, idx + 1).is_some(),
            "xair: {id} unavailable for {fx_type}"
        );
        anyhow::ensure!(
            values.insert(idx, *value).is_none(),
            "Duplicate FX parameter"
        );
    }
    Ok((effect, values.into_iter().collect()))
}

impl XAirDriver {
    /// Load the stored effect, wait until the mixer reports it, then send its
    /// parameters.
    pub async fn apply_fx_row(
        &self,
        slot: u8,
        fx_type: &str,
        params: &std::collections::BTreeMap<String, f32>,
    ) -> anyhow::Result<()> {
        let (effect, values) = scene_parameters(fx_type, params)?;
        if self.get_fx_type(slot).await? != effect {
            self.set_fx_type(slot, effect).await?;
            let mut confirmed = false;
            for _ in 0..20 {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                if self.get_fx_type(slot).await? == effect {
                    confirmed = true;
                    break;
                }
            }
            anyhow::ensure!(
                confirmed,
                "xair: FX {slot} type change unconfirmed; parameters were not sent"
            );
        }
        for (idx, value) in values {
            self.set_fx_param_checked(slot, idx, value, Some(effect))
                .await?;
        }
        Ok(())
    }

    /// Single-query FX param read when the loaded effect index is already
    /// known (connect burst / poller fast path): skips the per-param
    /// `/fx/N/type` re-query in the trait `get_fx_param`. `None`
    /// (unknown/unreadable type) falls back to raw decode, exactly like
    /// the two-query path.
    pub async fn get_fx_param_with_type(
        &self,
        slot: u8,
        param: u8,
        effect: Option<u8>,
    ) -> anyhow::Result<f32> {
        let addr = fx::fx_param(slot, param)?;
        let guard = self.session().await?;
        let session = guard.as_ref().unwrap();
        let def = effect.and_then(|t| fx::fx_param_def(t, param + 1));
        let reply = session.query(&addr).await?;
        fx::parse_fx_param(&reply.args, def.as_ref())
    }

    /// Loaded effect-type index for one FX slot (`/fx/N/type`, int
    /// `0..=60`; see [`crate::fx`]). The type-select write path is
    /// rig-verified (owner XR18 FW 1.20, 2026-10-19: slot 4 swept
    /// 60→0/7/26/59/30/56→60 round-trip) — see [`Self::set_fx_type`].
    /// Out-of-range slots bail locally, never hitting the desk.
    pub async fn get_fx_type(&self, slot: u8) -> anyhow::Result<u8> {
        let addr = fx::fx_type(slot)?;
        let guard = self.session().await?;
        let reply = guard.as_ref().unwrap().query(&addr).await?;
        fx::parse_fx_type(&reply.args)
    }

    /// Select the loaded effect for one FX slot (`/fx/N/type`, int
    /// `0..=60`): 61 firmware types, one more than the app table's 0..=59.
    /// Rig-verified on the owner XR18 (FW 1.20, 2026-10-19 — slot-4 sweep,
    /// restored bit-exact). Type swaps are state-changing on a live desk;
    /// loopback-only callers treat this like any other verified write.
    /// Out-of-range slots/types bail locally, never hitting the desk.
    pub async fn set_fx_type(&self, slot: u8, effect: u8) -> anyhow::Result<()> {
        let addr = fx::fx_type(slot)?;
        let arg = fx::fx_type_to_arg(effect)?;
        let _lane = self.fx_slot_write.lock().await;
        let session = self.session().await?.as_ref().unwrap().clone();
        self.send_fx_route(&session, fx_routes::Change::Slot(slot), &addr, arg, &|| {
            Ok(())
        })
        .await
    }

    /// FX slot insert switch (`/fx/N/insert`, int `1` = inserted).
    /// Rig-verified answering on the owner XR18 (FW 1.20, 2026-10-19:
    /// `/fx/4/insert` = 1 matches its container). Out-of-range slots bail
    /// locally, never hitting the desk.
    pub async fn get_fx_insert(&self, slot: u8) -> anyhow::Result<bool> {
        let addr = fx::fx_insert(slot)?;
        let guard = self.session().await?;
        anyhow::ensure!(self.known_model(), "FX insert mode unavailable");
        let reply = guard.as_ref().unwrap().query(&addr).await?;
        fx_insert::parse_mode(&reply.args)
            .ok_or_else(|| anyhow::anyhow!("FX {slot} insert mode requires an integer 0 or 1"))
    }

    /// Select insert mode for one FX slot. Same verified leaf as
    /// [`Self::get_fx_insert`]; out-of-range slots bail locally.
    pub async fn set_fx_insert(&self, slot: u8, inserted: bool) -> anyhow::Result<()> {
        let addr = fx::fx_insert(slot)?;
        let _lane = self.fx_slot_write.lock().await;
        let session = self.session().await?.as_ref().unwrap().clone();
        anyhow::ensure!(self.known_model(), "FX insert mode unavailable");
        self.send_fx_route(
            &session,
            fx_routes::Change::Slot(slot),
            &addr,
            codec::bool_arg(inserted),
            &|| Ok(()),
        )
        .await
    }

    pub(super) async fn driver_set_fx_param(
        &self,
        slot: u8,
        param: u8,
        value: f32,
    ) -> anyhow::Result<()> {
        // The low-level rack API also addresses raw slots for diagnostics.
        self.write_fx_param(slot, param, value, None, false).await
    }

    /// Live controls and recall only write parameters of the loaded effect.
    /// A snapshot additionally binds the effect captured for that slot.
    pub async fn set_fx_param_checked(
        &self,
        slot: u8,
        param: u8,
        value: f32,
        expected_effect: Option<u8>,
    ) -> anyhow::Result<()> {
        self.write_fx_param(slot, param, value, expected_effect, true)
            .await
    }

    async fn write_fx_param(
        &self,
        slot: u8,
        param: u8,
        value: f32,
        expected_effect: Option<u8>,
        require_registered: bool,
    ) -> anyhow::Result<()> {
        // 0-based trait index; the wire is 1-based on both axes (`fx`).
        // Validated BEFORE any I/O so out-of-range never hits the desk.
        // Bit-exact on hardware (baseline §6 row 5) — no fader epsilon here.
        let addr = fx::fx_param(slot, param)?;
        let value = fx::check_value(value)?;
        let _lane = self.fx_slot_write.lock().await;
        let guard = self.session().await?;
        let session = guard.as_ref().unwrap();
        let effect = fx::parse_fx_type(&session.query(&fx::fx_type(slot)?).await?.args)?;
        anyhow::ensure!(
            expected_effect.is_none_or(|expected| expected == effect),
            "xair: FX {slot} type changed during snapshot recall"
        );
        let def = fx::fx_param_def(effect, param + 1);
        anyhow::ensure!(
            !require_registered || def.is_some(),
            "FX {slot} parameter {} unavailable for the loaded effect",
            param + 1
        );
        let arg = Self::fx_parameter_arg(effect, param + 1, value, def)?;
        session.send(&addr, vec![arg]).await
    }

    pub(super) fn fx_parameter_arg(
        effect: u8,
        par: u8,
        value: f32,
        def: Option<fx::FxParamDef>,
    ) -> anyhow::Result<OscType> {
        Ok(match def.and_then(|def| def.options) {
            Some(options) if options.len() >= 2 => {
                let steps = options.len() - 1;
                let index = (value * steps as f32).round();
                // Combinator band locks have two choices but are registered
                // as linear positions and transmit normalized OSC floats.
                if let Some(position) = fx::fx_position_def(effect, par) {
                    anyhow::ensure!(position.steps as usize == steps, "FX choice scale mismatch");
                    OscType::Float(index / steps as f32)
                } else {
                    OscType::Int(index as i32)
                }
            }
            Some(_) => anyhow::bail!("xair: invalid FX enum metadata"),
            None => OscType::Float(value),
        })
    }

    pub(super) async fn driver_get_fx_param(&self, slot: u8, param: u8) -> anyhow::Result<f32> {
        // Loaded effect selects the par def (enum pars reply as INT option
        // indices on hardware — see `crate::fx`). A missing/unparseable
        // type falls back to raw decode (`None` def); plain floats stay
        // bit-exact either way (baseline §6 row 5).
        let effect = match self
            .session()
            .await?
            .as_ref()
            .unwrap()
            .query(&fx::fx_type(slot)?)
            .await
        {
            Ok(treply) => fx::parse_fx_type(&treply.args).ok(),
            Err(_) => None,
        };
        self.get_fx_param_with_type(slot, param, effect).await
    }
}
