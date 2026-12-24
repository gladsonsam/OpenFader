//! Channel, bus, main, and auxiliary surface operations.
use super::*;

impl XAirDriver {
    // The published socket generation changes under the session lock. The
    // lifecycle counter advances earlier, as soon as replacement starts.
    // Require both at the actual send, after any lane or socket wait.
    fn surface_generation(&self) -> u64 {
        self.health_session.lock().unwrap().0
    }

    fn check_surface_generation(&self, generation: u64) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.surface_generation() == generation
                && self
                    .connection_generation
                    .load(std::sync::atomic::Ordering::Acquire)
                    == generation,
            "Mixer connection changed"
        );
        Ok(())
    }

    async fn send_surface(
        &self,
        generation: u64,
        address: &str,
        value: OscType,
    ) -> anyhow::Result<()> {
        let guard = self.session().await?;
        guard
            .as_ref()
            .unwrap()
            .send_checked(address, vec![value], &|| {
                self.check_surface_generation(generation)
            })
            .await
    }

    pub async fn set_surface_checked(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        check: &(dyn Fn(&[StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let generation = self.surface_generation();
        let (kind, root) = strip_root(strip.0)?;
        let input = kind == openfader_core::StripKind::In && self.linked_control(param).is_some();
        let shared = if input {
            self.input_link_window.share(
                strip,
                self.connection_generation
                    .load(std::sync::atomic::Ordering::Acquire),
            )
        } else {
            None
        };
        let _dispatch = if shared.is_some() {
            None
        } else {
            Some(self.bus_dispatch.read().await)
        };
        let master = self.fx_master_slot(strip);
        anyhow::ensure!(
            input || kind == openfader_core::StripKind::Bus || master.is_some(),
            "unsupported strip"
        );
        let (address, argument) = match (param, value) {
            ("fader", ParamValue::Float(value)) => (
                strip_mix_fader(&root),
                osc::fader_arg(openfader_core::validate_fader(value)?),
            ),
            ("mute", ParamValue::Bool(muted)) => (strip_mix_on(&root), osc::on_arg(muted)),
            _ => anyhow::bail!("unsupported checked strip control"),
        };
        let current_members = || {
            if let Some(slot) = master {
                self.fx_send_revision(slot)?;
                Ok(vec![strip])
            } else if input {
                anyhow::ensure!(self.known_model(), "input profile changed");
                self.direct_control_members(strip, param)
            } else {
                self.current_bus_control_members(strip)?
                    .ok_or_else(|| anyhow::anyhow!("bus topology changed"))
            }
        };
        let members = current_members()?;
        check(&members)?;
        let mut lanes = Vec::new();
        if input {
            for member in &members {
                lanes.push(self.input_mix_lanes[usize::from(member.0)].ordinary().await);
            }
        }
        let session = self.session().await?;
        session
            .as_ref()
            .unwrap()
            .send_checked(&address, vec![argument], &|| {
                self.check_surface_generation(generation)?;
                anyhow::ensure!(members == current_members()?, "strip links changed");
                check(&members)
            })
            .await
    }

    /// Stereo aux return strip (`/rtn/aux`, hardware-verified present,
    /// baseline §2). Kept as explicit methods — not a `StripId` — so the
    /// 0..16 channel range maps 1:1 to wire `/ch/01..16` with no phantom
    /// strips (T3).
    pub async fn get_aux_fader(&self) -> anyhow::Result<f32> {
        let session = self.live_session().await?;
        let reply = session.query(addrs::RTN_AUX_FADER).await?;
        osc::fader_value(&reply)
    }

    pub async fn set_aux_fader(&self, value: f32) -> anyhow::Result<()> {
        let strip = strip_of_root("/rtn/aux").ok_or_else(|| anyhow::anyhow!("Aux unavailable"))?;
        self.driver_set_fader(StripId(strip), value).await
    }

    pub async fn get_aux_mute(&self) -> anyhow::Result<bool> {
        let session = self.live_session().await?;
        let reply = session.query(addrs::RTN_AUX_ON).await?;
        osc::mute_is_muted(&reply)
    }

    pub async fn set_aux_mute(&self, muted: bool) -> anyhow::Result<()> {
        let strip = strip_of_root("/rtn/aux").ok_or_else(|| anyhow::anyhow!("Aux unavailable"))?;
        self.driver_set_mute(StripId(strip), muted).await
    }

    pub async fn get_aux_name(&self) -> anyhow::Result<String> {
        let session = self.live_session().await?;
        let reply = session.query(addrs::RTN_AUX_NAME).await?;
        Ok(osc::string_args(&reply)
            .first()
            .cloned()
            .unwrap_or_default())
    }

    pub async fn set_aux_name(&self, name: &str) -> anyhow::Result<()> {
        self.send_one(addrs::RTN_AUX_NAME, OscType::String(name.to_string()))
            .await
    }

    pub(super) async fn driver_set_fader(&self, strip: StripId, value: f32) -> anyhow::Result<()> {
        let value = openfader_core::validate_fader(value)?;
        let generation = self.surface_generation();
        let (kind, root) = strip_root(strip.0)?;
        let _input_lane = self.input_mix_lane(strip, kind).await?;
        self.send_surface(generation, &strip_mix_fader(&root), osc::fader_arg(value))
            .await
    }

    pub(super) async fn driver_get_fader(&self, strip: StripId) -> anyhow::Result<f32> {
        let (_, root) = strip_root(strip.0)?;
        let session = self.live_session().await?;
        let addr = strip_mix_fader(&root);
        let reply = session.query(&addr).await?;
        osc::fader_value(&reply)
    }

    pub(super) async fn driver_set_mute(&self, strip: StripId, muted: bool) -> anyhow::Result<()> {
        let generation = self.surface_generation();
        let (kind, root) = strip_root(strip.0)?;
        let _input_lane = self.input_mix_lane(strip, kind).await?;
        let _main_lane = if root == "/lr" {
            Some(self.main_mute_write.lock().await)
        } else {
            None
        };
        self.send_surface(generation, &strip_mix_on(&root), osc::on_arg(muted))
            .await
    }

    pub(super) async fn driver_get_mute(&self, strip: StripId) -> anyhow::Result<bool> {
        let (_, root) = strip_root(strip.0)?;
        let session = self.live_session().await?;
        let addr = strip_mix_on(&root);
        let reply = session.query(&addr).await?;
        osc::mute_is_muted(&reply)
    }

    pub(super) async fn driver_set_name(&self, strip: StripId, name: &str) -> anyhow::Result<()> {
        let generation = self.surface_generation();
        if self.known_model() {
            look::validate_name(name)?;
        }
        let (_, root) = strip_root(strip.0)?;
        self.send_surface(
            generation,
            &strip_config_name(&root),
            OscType::String(name.to_string()),
        )
        .await
    }

    pub(super) async fn driver_get_name(&self, strip: StripId) -> anyhow::Result<String> {
        let (_, root) = strip_root(strip.0)?;
        let session = self.live_session().await?;
        let addr = strip_config_name(&root);
        let reply = session.query(&addr).await?;
        look::name_from_msg(&reply)
    }

    pub(super) async fn driver_set_bus_fader(&self, bus: u8, value: f32) -> anyhow::Result<()> {
        let generation = self.surface_generation();
        let wire = addrs::bus(bus)?;
        self.send_surface(generation, &addrs::bus_fader(wire), osc::fader_arg(value))
            .await
    }

    pub(super) async fn driver_get_bus_fader(&self, bus: u8) -> anyhow::Result<f32> {
        let wire = addrs::bus(bus)?;
        let session = self.live_session().await?;
        let addr = addrs::bus_fader(wire);
        let reply = session.query(&addr).await?;
        osc::fader_value(&reply)
    }

    pub(super) async fn driver_set_bus_mute(&self, bus: u8, muted: bool) -> anyhow::Result<()> {
        if bus >= addrs::MAX_BUS {
            anyhow::bail!("bus {bus} out of range 0..{} (0-based)", addrs::MAX_BUS);
        }
        self.set_mute(StripId(20 + bus as u16), muted).await
    }

    pub(super) async fn driver_get_bus_mute(&self, bus: u8) -> anyhow::Result<bool> {
        if bus >= addrs::MAX_BUS {
            anyhow::bail!("bus {bus} out of range 0..{} (0-based)", addrs::MAX_BUS);
        }
        self.get_mute(StripId(20 + bus as u16)).await
    }

    pub(super) async fn driver_set_main_fader(&self, value: f32) -> anyhow::Result<()> {
        let value = openfader_core::validate_fader(value)?;
        let generation = self.surface_generation();
        self.send_surface(generation, addrs::MAIN_FADER, osc::fader_arg(value))
            .await
    }

    /// Probe the actual control socket without queuing behind unrelated
    /// control timeouts or blocking a guarded release on the session lock.
    pub async fn check_control_health(&self) -> anyhow::Result<()> {
        use std::sync::atomic::Ordering;
        let (generation, weak) = self.health_session.lock().unwrap().clone();
        let current = || {
            self.connected.load(Ordering::Acquire)
                && generation == self.connection_generation.load(Ordering::Acquire)
        };
        let session = weak
            .upgrade()
            .filter(|_| current())
            .ok_or_else(|| anyhow::anyhow!("Control session changed"))?;
        // A health sample is disposable. Leave room for independent checks
        // on successive ticks without changing the ordinary read deadline.
        let reply = session
            .query_health(addrs::MAIN_FADER, std::time::Duration::from_secs(1), |_| true)
            .await?;
        anyhow::ensure!(current(), "Control session changed");
        osc::fader_value(&reply).map(|_| ())
    }

    pub fn session_identity(&self) -> Option<openfader_core::MixerIdentity> {
        self.connected
            .load(std::sync::atomic::Ordering::Acquire)
            .then(|| openfader_core::MixerIdentity {
                model: self.model.read().unwrap().clone(),
                firmware: self.firmware.read().unwrap().clone(),
            })
    }

    pub async fn read_identity(&self) -> anyhow::Result<openfader_core::MixerIdentity> {
        let session = self.health_session.lock().unwrap().1.upgrade();
        let reply = session
            .ok_or_else(|| anyhow::anyhow!("Control session changed"))?
            .query_health(addrs::INFO, std::time::Duration::from_secs(1), |_| true)
            .await?;
        let mut strings = osc::string_args(&reply).into_iter().skip(2);
        Ok(openfader_core::MixerIdentity {
            model: strings.next().unwrap_or_default(),
            firmware: strings.next().unwrap_or_default(),
        })
    }

    /// How long this mixer has left a request without any answer.
    pub fn silent_for(&self) -> std::time::Duration {
        let session = self.health_session.lock().unwrap().1.upgrade();
        session.map_or(std::time::Duration::ZERO, |session| session.silence().silent_for())
    }

    pub fn renew_reports(&self) {
        if let Some(session) = self.health_session.lock().unwrap().1.upgrade() {
            session.renew_reports();
        }
    }

    /// Whether the connection to this mixer cannot work any more.
    pub fn connection_ended(&self) -> bool {
        let session = self.health_session.lock().unwrap().1.upgrade();
        session.is_some_and(|session| session.address_changed())
    }

    pub fn hold_writes(&self, hold: bool) {
        if let Some(session) = self.health_session.lock().unwrap().1.upgrade() {
            session.hold_writes(hold);
        }
    }

    pub(super) async fn driver_get_main_fader(&self) -> anyhow::Result<f32> {
        let session = self.live_session().await?;
        let reply = session.query(addrs::MAIN_FADER).await?;
        osc::fader_value(&reply)
    }

    /// Main LR master mute (`/lr/mix/on`, int `1` = unmuted / `0` = muted,
    /// same polarity as channel `/mix/on`). The leaf answers queries
    /// (rig-verified XR18 FW 1.20, 2026-10-18: reads `1`).
    pub(super) async fn driver_set_main_mute(&self, muted: bool) -> anyhow::Result<()> {
        let generation = self.surface_generation();
        let _main_lane = self.main_mute_write.lock().await;
        self.send_surface(generation, addrs::MAIN_ON, osc::on_arg(muted))
            .await
    }

    pub(super) async fn driver_get_main_mute(&self) -> anyhow::Result<bool> {
        let session = self.live_session().await?;
        let reply = session.query(addrs::MAIN_ON).await?;
        osc::mute_is_muted(&reply)
    }
}
