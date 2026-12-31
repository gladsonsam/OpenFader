//! The object-safe driver contract and the macro that forwards to [`MixerDriver`].
use super::*;

/// Object-safe mirror of [`MixerDriver`] plus the engine-only extensions.
/// Extension defaults are honestly unsupported; providers override what they serve.
/// Methods without a default mirror `MixerDriver` and are forwarded by the macro below.
/// The sections keep the same order in every driver file.
#[async_trait::async_trait]
pub trait DynDriver: Send + Sync {
    // ---- Identity and connection ----
    async fn diagnostics(
        &self,
        _offset: usize,
        _limit: usize,
    ) -> anyhow::Result<serde_json::Value> {
        Ok(
            serde_json::json!({"supported": false, "reason": "This provider does not expose raw diagnostics.", "rows": [], "offset": 0, "total": 0}),
        )
    }
    /// Read-only identification, independent of the active mixer session.
    /// New providers implement this and discovery alongside their driver.
    async fn identify(
        &self,
        _ip: IpAddr,
        _budget: std::time::Duration,
    ) -> Option<openfader_transport::discovery::DiscoveredDevice> {
        None
    }
    async fn discover(
        &self,
        _budget: std::time::Duration,
    ) -> Vec<openfader_transport::discovery::DiscoveredDevice> {
        Vec::new()
    }
    fn discovered_name(&self, device: &openfader_transport::discovery::DiscoveredDevice) -> String {
        self.display_name(&device.model)
    }
    /// Read-only control-path liveness, independent of cached display values.
    /// Providers with push caches must override this with a bounded wire query.
    async fn control_health(&self) -> anyhow::Result<()> {
        self.get_main_fader().await.map(|_| ())
    }
    /// The mixer this session was opened with. `None` when the provider cannot
    /// tell, or when its transport ends with the mixer.
    fn session_identity(&self) -> Option<openfader_core::MixerIdentity> {
        None
    }
    /// Ask which mixer answers at the session's address now. Never a cached
    /// value. Required with `session_identity`.
    async fn read_identity(&self) -> anyhow::Result<openfader_core::MixerIdentity> {
        anyhow::bail!("mixer identity unavailable")
    }
    /// Whether [`connect_read_only`](Self::connect_read_only) works for this
    /// provider, so that a person can check their mixer without risk.
    fn can_be_checked(&self) -> bool {
        false
    }
    /// Connect so that the transport refuses everything but reads and
    /// subscriptions. The counts tell what was sent and refused.
    async fn connect_read_only(
        &self,
        _addr: &str,
    ) -> anyhow::Result<Arc<openfader_transport::read_only::Traffic>> {
        anyhow::bail!("{}: no read-only connection", self.name())
    }
    /// The models a show can be prepared for without a connection.
    fn offline_models(&self) -> Vec<OfflineModel> {
        Vec::new()
    }
    /// A new driver, without a connection, that describes this model. Takes
    /// the name the mixer reports about itself.
    fn offline_model(&self, _model: &str) -> Option<(OfflineModel, Arc<dyn DynDriver>)> {
        None
    }
    /// Refuse every write of this session until the mixer is confirmed.
    fn hold_writes(&self, _hold: bool) {}
    /// This device slept, so the mixer may have stopped to report changes. Ask
    /// for them again now, where that is needed.
    fn renew_reports(&self) {}
    /// Nobody looks at the meters now, or somebody does again. A provider that
    /// has to renew its meter streams lets them end meanwhile, unless they are
    /// how it notices that the mixer is gone. Called again and again.
    fn rest_meters(&self, _rest: bool) {}
    /// Whether this session certainly cannot come back: its connection is
    /// closed, or this device has another address now. False when nobody knows.
    fn connection_ended(&self) -> bool {
        false
    }
    /// How long the mixer has left a request without any answer. Zero while
    /// packets come in, or when the provider cannot tell.
    fn silent_for(&self) -> std::time::Duration {
        std::time::Duration::ZERO
    }
    fn name(&self) -> &'static str;
    /// Unsolicited name invalidations, scoped to the driver's dialled address.
    fn mixer_name_changes(
        &self,
    ) -> Option<tokio::sync::watch::Receiver<openfader_core::mixer_name::Change>> {
        None
    }
    async fn mixer_name(
        &self,
        action: &openfader_core::mixer_name::Action,
        authorize: &(dyn Fn() -> bool + Send + Sync),
    ) -> openfader_core::mixer_name::Receipt;
    fn lan_capabilities(&self) -> Option<openfader_core::lan::LanCapabilities> {
        None
    }
    async fn read_lan(&self) -> anyhow::Result<openfader_core::lan::LanSnapshot>;
    async fn write_lan(
        &self,
        expected: openfader_core::lan::LanSnapshot,
        desired: openfader_core::lan::LanConfiguration,
        authorize: &(dyn Fn() -> bool + Send + Sync),
        apply_requested: bool,
    ) -> Result<openfader_core::lan::LanWriteResult, openfader_core::lan::LanWriteError>;
    async fn connect(&self, addr: &str) -> anyhow::Result<()>;
    async fn disconnect(&self) -> anyhow::Result<()>;
    async fn query_info(&self) -> anyhow::Result<MixerInfo>;
    /// Observed console clock rate. None means unknown; shared code must
    /// not infer hardware clocking from the engine's DSP/simulator rate.
    async fn reported_sample_rate(&self) -> Option<u32> {
        None
    }
    /// Hardware desk (linked-desk verify, latency probe, meter kick).
    /// The sim model is not hardware.
    fn is_hardware(&self) -> bool {
        false
    }
    /// Probe-table driver for manual add-by-IP (`None` = no probe table,
    /// an honest error).
    fn probe_table(&self) -> Option<&'static str> {
        None
    }
    /// Whether a discovered device row belongs to this driver (id prefix
    /// plus model substrings; the registry checks drivers in order and the
    /// sim fallback never claims).
    fn claims_device(&self, id: &str, _model: &str) -> bool {
        id.starts_with(&format!("{}-", self.name()))
    }
    /// The model as a person knows it, for the text that the mixer reports.
    fn model_name(&self, model: &str) -> String {
        model.to_string()
    }
    /// Display name for a discovered device.
    fn display_name(&self, model: &str) -> String {
        format!("{} {model}", self.name())
    }
    /// Discovered-device dial address (bare IPs may gain an explicit port
    /// when the desk answers there; other forms pass through untouched).
    fn dial_addr(&self, ip: &str) -> String {
        ip.to_string()
    }
    /// Identify the desk behind strip locks after a successful connect.
    /// Drivers that resolve aliases or sweep ports can return the actual
    /// session peer without a second network request.
    async fn lock_endpoint(&self, addr: &str) -> String {
        if self.is_hardware() {
            self.dial_addr(addr)
        } else {
            String::new()
        }
    }

    /// Reviewed changes to setup the whole mixer shares. List an action the
    /// connected mixer lacks with its reason.
    fn setup_actions(&self) -> Vec<openfader_core::setup_action::SetupAction> {
        Vec::new()
    }
    /// Current settings of an editable action. Never returns a secret.
    async fn read_setup(
        &self,
        _action: &str,
    ) -> anyhow::Result<Vec<openfader_core::setup_action::SetupField>> {
        anyhow::bail!("Setup action unavailable")
    }
    async fn prepare_setup(
        self: Arc<Self>,
        _action: &str,
        _values: &openfader_core::setup_action::Values,
        _check: openfader_core::setup_action::Check<'_>,
    ) -> anyhow::Result<Box<dyn openfader_core::setup_action::PreparedSetup>> {
        anyhow::bail!("Setup action unavailable")
    }

    // ---- Polling and readback proof ----
    /// Timeout budget and concurrency policy for initial master readback.
    fn initial_read_timeout(&self) -> std::time::Duration {
        openfader_transport::session::DEFAULT_QUERY_TIMEOUT
    }
    fn concurrent_initial_master_reads(&self) -> bool {
        false
    }
    fn subscribe_updates(&self) -> Option<tokio::sync::broadcast::Receiver<ParamUpdate>>;
    /// Use confirmed observations for mutation echoes, avoiding a full scan.
    /// Incomplete caches emit no legacy rows; explicit snapshots still read live.
    fn mutation_state_from_observations(&self) -> bool {
        false
    }
    /// Edits survive reconnect in the same in-process editor. This is
    /// permission to verify an existing local value, never to send a write.
    fn retains_offline_edits(&self) -> bool {
        false
    }
    /// Whether this provider's `get_param` reads back genuine desk state
    /// after a write (R2 preset-truth contract).
    ///
    /// `true` (default): the read path is independent of the write path
    /// (live OSC query on X-Air, in-memory model on sim), so a post-write
    /// re-read that agrees with the write is desk evidence and the engine
    /// may cache/broadcast it as `verified`.
    ///
    /// `false`: `get_param` serves the same push cache the writes populate
    /// (DL32S: the desk never echoes own writes and there is no per-param
    /// query, only pushes). Any post-write "agreement" would be our own
    /// optimism, not the desk, so the engine must NOT treat it as
    /// confirmation: `refresh_param` short-circuits to `None` and the write
    /// echo goes out as `accepted` (write ACK, no value proof). Standard
    /// providers keep the default; only push-cache-only drivers override.
    fn readback_confirms_writes(&self) -> bool {
        true
    }
    /// The link needs an explicit hydration pass after connect.
    fn needs_hydration(&self) -> bool {
        false
    }
    /// The mixer reports a change once, without knowing whether it arrived.
    /// Then every value is read again in turn, see `Engine::recheck_tick`.
    fn reports_can_get_lost(&self) -> bool {
        false
    }
    /// Parts of the mixer that [`changed_settings`](Self::changed_settings)
    /// can look at, for a mixer that is polled. Zero when it has no such read.
    fn change_parts(&self) -> usize {
        0
    }
    /// Change hints from the mixer: live connection generation, part numbers,
    /// and whether hints were dropped. Hints only schedule a fresh search.
    fn take_change_hints(&self) -> (u64, Vec<usize>, bool) {
        (0, Vec::new(), false)
    }
    /// Look at one part with a single read and name what changed since the
    /// last look, for the engine to read again. `None` means every setting of
    /// that strip.
    async fn changed_settings(&self, part: usize) -> anyhow::Result<Vec<(StripId, Option<&'static str>)>> {
        anyhow::bail!("part {part} has no change report")
    }
    /// Settings that [`changed_settings`](Self::changed_settings) cannot see.
    /// They are read again all the time for the strips that are open.
    fn unseen_params(&self) -> &'static [&'static str] {
        &[]
    }
    /// Values that only [`changed_settings`](Self::changed_settings) follows.
    /// They are read one by one when that search does not work.
    fn unsearched_parts(&self) -> usize {
        0
    }
    async fn read_unsearched(&self, part: usize) -> anyhow::Result<()> {
        anyhow::bail!("part {part} has no read of its own")
    }
    /// Max concurrent poller queries for one tick.
    fn poll_inflight(&self) -> usize {
        // Rig-measured 2026-10-19 (XR18, routed LAN): 48 sequential
        // queries in 29 ms (~1600 q/s burst), so 4 sequential reads per
        // 50 ms tick (80 q/s average) runs with ~20x headroom; the
        // adaptive EMA still halves the batch while the desk is
        // saturated, so slow venue wifi backs off on its own.
        4
    }
    /// A setting that only its own page shows. The first load leaves it out, so
    /// the mixer is ready sooner. It is read when its strip opens, and for the
    /// other strips right after the load.
    fn param_loads_later(&self, param: &str) -> bool {
        let _ = param;
        false
    }
    /// Reads in flight while a mixer loads after connecting. Nothing else
    /// polls during that time, so a provider can allow more than per tick.
    fn load_inflight(&self) -> usize {
        self.poll_inflight()
    }
    /// Section of the mixer that answers this parameter together with others
    /// in one reply. `None` when it has to be read by itself.
    fn param_section(&self, strip: StripId, param: &str) -> Option<String> {
        let _ = (strip, param);
        None
    }
    /// Read one section from [`DynDriver::param_section`]. Values the reply
    /// does not hold are left out.
    async fn read_section(&self, section: &str) -> anyhow::Result<Vec<(u16, &'static str, ParamValue)>> {
        anyhow::bail!("section {section} not supported")
    }
    /// Focus-lane take cap for one tick (slow links take fewer).
    fn poll_focus_limit(&self, inflight: usize) -> usize {
        inflight
    }
    /// Visible-lane take for the remainder of one tick.
    fn poll_visible_take(&self, rest: usize) -> usize {
        rest
    }
    /// Share of one tick for the levels and mutes on a screen, for a mixer that
    /// does not report them itself.
    fn poll_shown_take(&self, rest: usize) -> usize {
        let _ = rest;
        0
    }
    /// Guaranteed background share of one tick (0 = periodic only).
    fn poll_bg_share(&self, inflight: usize, tick: u64, remaining: usize) -> usize {
        if tick.is_multiple_of(inflight.max(2) as u64) {
            1.min(remaining)
        } else {
            0
        }
    }
    /// The priority lane stays armed across sweeps (slow subscribed links).
    fn prio_always_armed(&self) -> bool {
        false
    }
    /// Extra per-strip ids appended to the essentials/static poll lists.
    fn essentials_extra_ids(&self, kind: StripKind) -> &'static [&'static str] {
        let _ = kind;
        &[]
    }
    /// Static poll rows outside the per-strip plane (group planes, return
    /// switches, ...). Empty when the plane serves none.
    fn static_extra_rows(&self, topo: &[StripFamily]) -> Vec<(u16, &'static str)> {
        let _ = topo;
        Vec::new()
    }

    // ---- Strips and parameter catalogue ----
    fn channel_count(&self) -> usize;
    fn strip_count(&self) -> usize;
    fn topology(&self) -> Vec<StripFamily>;
    /// What the desk calls the strip at `offset`, where the word of its family
    /// and a count from 1 would say something else.
    fn strip_place(&self, _family: &StripFamily, _offset: usize) -> Option<String> {
        None
    }
    fn connected_inputs(&self) -> Option<usize>;
    fn metered_strips(&self, family: &StripFamily) -> usize;
    fn input_level(&self, family: &StripFamily) -> bool;
    fn stereo_pairs(&self) -> Vec<[u16; 2]> {
        Vec::new()
    }
    fn capabilities(&self) -> &'static [&'static str];
    /// Provider-contributed param definitions, merged with the canonical
    /// catalogue at engine boot (see [`RegisteredDriver::param_registry`]);
    /// mirrors [`MixerDriver::param_defs`].
    fn param_defs(&self) -> &'static [ParamDef];
    /// Derived metadata remains readable but must not become a recall write.
    fn param_read_only(&self, _param: &str) -> bool {
        false
    }
    /// Extra source families beyond a parameter's kind-wide scopes. Allows
    /// one named family to opt in without widening a whole shared kind.
    fn extra_param_families(&self, _id: &str) -> &'static [&'static str] {
        &[]
    }
    /// Additional individual sources when a family includes invalid routes.
    fn extra_param_strips(&self, _id: &str) -> Vec<StripId> {
        Vec::new()
    }
    fn param_applies(&self, def: &ParamDef, family: &StripFamily) -> bool {
        openfader_core::params::supports_kind(def, family.kind)
            || self.extra_param_families(def.id).contains(&family.key)
    }
    fn param_applies_at(&self, def: &ParamDef, family: &StripFamily, strip: StripId) -> bool {
        self.param_applies(def, family) || self.extra_param_strips(def.id).contains(&strip)
    }
    fn param_scope_tags(&self, def: &ParamDef) -> Vec<String> {
        let mut tags: Vec<_> = def.scopes.iter().map(|kind| kind.as_str().to_string())
            .chain(self.extra_param_families(def.id).iter().map(|key| format!("family:{key}")))
            .collect();
        let extra = self.extra_param_strips(def.id);
        if !extra.is_empty() {
            let topology = self.topology();
            tags.extend(extra.into_iter().filter_map(|id|
                openfader_core::strip_key_for_index(&topology, usize::from(id.0))
                    .map(|key| format!("strip:{key}"))));
        }
        tags
    }
    fn family_scope_tags(&self, family: &StripFamily) -> Vec<String> {
        let mut tags = vec![family.kind.as_str().to_string()];
        if self.capabilities().iter().any(|id| self.extra_param_families(id).contains(&family.key)) {
            tags.push(format!("family:{}", family.key));
        }
        tags
    }
    /// Driver-specific canonical range overrides, merged into this
    /// provider's [`ParamRegistry`]
    /// at boot (see [`RegisteredDriver::param_registry`]); mirrors
    /// [`MixerDriver::param_range_overrides`].
    fn param_range_overrides(&self) -> &'static [(&'static str, f32, f32)];
    fn param_kind_ranges(&self) -> &'static [openfader_core::params::ParamKindRange];
    /// Optional exact static strip applicability for catalogue parameters.
    fn param_applicable_strips(&self, _param: &str) -> Option<Vec<u16>> {
        None
    }
    /// The other main output that this switch sends a strip to, by its key.
    fn param_assigns_to(&self, _param: &str) -> Option<&'static str> {
        None
    }
    /// Another number whenever the patch of the mixer gives a strip or a send
    /// other settings than the catalogue that was sent.
    fn catalogue_revision(&self) -> u64 {
        0
    }
    fn param_presentations(&self) -> &'static [openfader_core::params::ParamPresentation];
    fn param_label_overrides(&self) -> Vec<(&'static str, String)>;
    fn param_swatches(&self, param: &str) -> &'static [openfader_core::params::ParamSwatch];
    fn param_symbols(&self, param: &str) -> &'static [openfader_core::params::ParamSymbol];
    fn param_text_rules(&self, param: &str) -> Option<openfader_core::params::ParamTextRules>;
    fn param_numeric_display(&self, param: &str) -> Option<(f32, f32, &'static str)>;
    fn swatch_inverted(&self, _param: &str, _value: f32) -> bool {
        false
    }
    /// Optional native reset value for a numeric control on this profile.
    fn param_numeric_default(&self, _param: &str) -> Option<f32> {
        None
    }
    /// Optional uniform increment in native engineering units, starting at min.
    fn param_step(&self, _param: &str) -> Option<f32> {
        None
    }
    /// Increments and ranges that only hold while a condition does, such as
    /// those of one kind of source. Nothing where they are not known.
    fn param_steps_while(&self, _param: &str) -> Vec<openfader_core::params::ParamSteps> {
        Vec::new()
    }
    /// Number of native intervals and whether spacing is logarithmic.
    /// Grid positions are ordered by increasing engineering value.
    fn param_grid(&self, _param: &str) -> Option<(u16, bool)> {
        None
    }
    /// Steps of the normalized strip levels, where the rounding is known.
    fn fader_grid(&self) -> Option<openfader_core::FaderGrid> {
        None
    }
    /// Piecewise uniform native detents, starting at the registered minimum.
    /// Each run supplies its upper endpoint and number of intervals.
    fn param_detents(&self, _param: &str) -> Vec<(f32, u16)> {
        Vec::new()
    }
    fn bus_count(&self) -> u8;
    /// Scope restrictions applied to this provider's param registry
    /// (`(param id, allowed strip kinds)`; empty = none).
    fn scope_restrictions(&self) -> Vec<(&'static str, &'static [StripKind])> {
        Vec::new()
    }

    // ---- Parameter reads and writes ----
    /// Stored companion fields that bind a local-scene write to its source.
    fn param_write_context(&self, _param: &str) -> &'static [&'static str] {
        &[]
    }
    /// The value a write left in the state of a mixer that never answers its
    /// own writes, where that can be a step next to the one that was asked for.
    async fn written_value(&self, _strip: StripId, _param: &str) -> Option<ParamValue> {
        None
    }
    /// Semantic comparison for a structured provider value after a genuine
    /// desk read. None retains the canonical numeric/bool/text comparison.
    fn param_readback_equivalent(
        &self,
        _param: &str,
        _read: &ParamValue,
        _written: &ParamValue,
    ) -> Option<bool> {
        None
    }
    /// Settings of a strip that belong to the input it plays, so that every
    /// strip on that input shares them.
    fn input_params(&self) -> &'static [&'static str] {
        &["gain", "phantom"]
    }
    /// Whether this switch and another one of the input cannot both be on.
    fn param_excludes(&self, _param: &str) -> bool {
        false
    }
    fn param_dependents(&self, _param: &str) -> &'static [&'static str] {
        &[]
    }
    async fn get_param_display(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        self.get_param(strip, param).await
    }
    async fn set_param_guarded(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        expected: &BTreeMap<String, ParamValue>,
    ) -> anyhow::Result<()> {
        for (id, wanted) in expected {
            anyhow::ensure!(
                self.get_param_display(strip, id).await? == *wanted,
                "Setting changed. Reopen the control."
            );
        }
        self.set_param(strip, param, value).await
    }
    /// Recheck authorization immediately before a provider dispatches a
    /// shared control. Providers with shared state invoke this under their
    /// serialization lane with the freshly resolved affected members.
    async fn set_param_guarded_checked(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        expected: &BTreeMap<String, ParamValue>,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        check(&[strip])?;
        self.set_param_guarded(strip, param, value, expected).await
    }
    /// The same write as part of a scene recall. A driver may send it again
    /// once it has proved that the network lost it.
    async fn recall_param_guarded_checked(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        expected: &BTreeMap<String, ParamValue>,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        self.set_param_guarded_checked(strip, param, value, expected, check).await
    }
    async fn set_param(&self, strip: StripId, param: &str, value: ParamValue)
        -> anyhow::Result<()>;
    async fn get_param(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue>;

    // ---- Levels, mutes and names ----
    /// Whether Main has a mute of its own.
    fn main_mute_available(&self) -> bool {
        true
    }
    fn main_level_profile(&self) -> Option<openfader_core::local_group::MainLevelProfile> {
        None
    }
    async fn prepare_main_level(
        self: Arc<Self>,
        _strips: &[StripId],
        _check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedMainLevel>> {
        anyhow::bail!("Main level unavailable")
    }
    fn guarded_bus_writes(&self) -> bool {
        false
    }
    async fn set_fader(&self, strip: StripId, value: f32) -> anyhow::Result<()>;
    async fn get_fader(&self, strip: StripId) -> anyhow::Result<f32>;
    async fn set_mute(&self, strip: StripId, muted: bool) -> anyhow::Result<()>;
    async fn get_mute(&self, strip: StripId) -> anyhow::Result<bool>;
    async fn set_name(&self, strip: StripId, name: &str) -> anyhow::Result<()>;
    async fn get_name(&self, strip: StripId) -> anyhow::Result<String>;
    async fn set_bus_fader(&self, bus: u8, value: f32) -> anyhow::Result<()>;
    async fn get_bus_fader(&self, bus: u8) -> anyhow::Result<f32>;
    async fn set_bus_mute(&self, bus: u8, muted: bool) -> anyhow::Result<()>;
    async fn get_bus_mute(&self, bus: u8) -> anyhow::Result<bool>;
    async fn set_main_fader(&self, value: f32) -> anyhow::Result<()>;
    async fn get_main_fader(&self) -> anyhow::Result<f32>;
    async fn set_main_mute(&self, muted: bool) -> anyhow::Result<()>;
    async fn get_main_mute(&self) -> anyhow::Result<bool>;

    // ---- Stereo links ----
    fn input_link_preview(&self) -> bool {
        false
    }
    async fn prepare_input_link(
        self: Arc<Self>,
        _strip: StripId,
        _linked: bool,
        _check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Box<dyn PreparedInputLink>> {
        anyhow::bail!("Stereo pair review unavailable")
    }
    fn linked_control(&self, _param: &str) -> Option<openfader_core::params::LinkedControl> {
        None
    }
    /// Applicable witnesses required from each participant before an edit.
    fn linked_edit_fields(&self, _param: &str) -> &'static [&'static str] {
        &[]
    }
    /// Numeric coordinates that may share this gesture and access scope.
    fn linked_edit_group(&self, _param: &str) -> &'static [&'static str] {
        &[]
    }
    fn linked_readbacks(&self, _strip: StripId, _param: &str) -> Vec<(StripId, String)> {
        Vec::new()
    }
    /// All strips affected by a shared linked control. Providers keep
    /// independent input controls local; the engine checks every member
    /// before any write. An unavailable link state must fail closed.
    async fn control_members(&self, strip: StripId, param: &str) -> anyhow::Result<Vec<StripId>>;
    /// Ask the mixer now for what [`control_members`](Self::control_members)
    /// goes by. Only for a driver that takes an answer of some seconds ago,
    /// which is not enough for what was compared before.
    async fn renew_members(&self, _controls: &[(StripId, &str)]) -> anyhow::Result<()> {
        Ok(())
    }
    fn current_control_members(
        &self,
        _strip: StripId,
        _param: &str,
    ) -> anyhow::Result<Option<Vec<StripId>>> {
        Ok(None)
    }
    async fn set_stereo_link(
        &self,
        source: StripId,
        linked: bool,
    ) -> anyhow::Result<Vec<(StripId, String, ParamValue)>>;
    fn capture_input_links_with_global(&self) -> bool {
        false
    }
    fn guarded_link_writes(&self) -> bool {
        false
    }
    /// Explicit output relationships; empty means this provider has not opted in.
    fn output_relationships(&self)
        -> Vec<openfader_core::output_relationships::OutputRelationship>;
    /// Link writes require provider-local relationship and session guards.
    async fn set_output_link_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[openfader_core::destinations::DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl>;
    /// Faders retain the core protocol scale; mute uses 0/1.
    /// False means unhandled, permitting the caller's existing legacy path.
    async fn set_output_master_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        relationship: Option<&openfader_core::output_relationships::OutputRelationship>,
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<bool>;
    async fn read_link_settings(
        &self,
    ) -> anyhow::Result<Option<openfader_core::link_settings::StereoLinkSettings>>;

    // ---- Preamps and gain compensation ----
    fn gain_compensation_targets(&self) -> Vec<String> {
        Vec::new()
    }
    fn gain_eligibility(&self) -> Option<GainEligibility> {
        None
    }
    /// Additional controls require explicit selection and full mix access.
    fn gain_alternatives(&self) -> Vec<GainEligibility> {
        Vec::new()
    }
    async fn prepare_gain_compensation(
        self: Arc<Self>,
        _strip: StripId,
        _field: Option<&str>,
        _all_monitors: bool,
        _check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedGainCompensation>> {
        anyhow::bail!("Gain compensation unavailable")
    }
    fn guarded_preamp_writes(&self) -> bool {
        false
    }
    /// Validate provider-owned approval fields before command-specific
    /// dispatch can consume or discard context. No transport I/O.
    fn validate_live_param_context(
        &self,
        _param: &str,
        _expected: &BTreeMap<String, ParamValue>,
    ) -> anyhow::Result<()> {
        Ok(())
    }
    /// An interactive edit must carry this provider's observed physical
    /// preamp scope and the old value. Scene recalls have their own context.
    fn live_preamp_guard(&self, _param: &str) -> Option<&'static str> {
        None
    }
    /// An independent gain may already have exact evidence under the
    /// provider's route lock. None means refresh normally, never resend.
    async fn write_live_gain(
        &self, strip: StripId, value: ParamValue, expected: &BTreeMap<String, ParamValue>,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Option<(std::time::Instant, ParamValue)>> {
        self.set_param_guarded_checked(strip, "gain", value, expected, check).await?;
        Ok(None)
    }
    /// An interrupted control stream may hide source or link changes.
    fn expire_preamp_guards(&self) {}
    /// Fields invalidated together by provider preamp updates.
    fn preamp_invalidation_fields(&self, _source: bool) -> &'static [&'static str] {
        &[]
    }
    /// Number of input strips addressed by provider preamp invalidations.
    fn preamp_invalidation_count(&self) -> usize {
        0
    }

    // ---- Channel processing ----
    /// Explicit opt-in, limited to linear dB fields with an exact native grid
    /// or a step of its own for groups.
    fn processor_group_fields(&self) -> &'static [&'static str] { &[] }
    /// The step of a common change, in dB, for a field that takes any value.
    fn processor_group_step(&self, _field: &str) -> Option<f32> { None }
    async fn prepare_processor_input(
        self: Arc<Self>,
        _strip: StripId,
        _field: &str,
        _check: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<Box<dyn PreparedProcessorInput>> {
        anyhow::bail!("Processor groups unavailable")
    }
    /// Optional per-channel automix gain parameter used by telemetry.
    fn automix_gain_param(&self) -> Option<&'static str> {
        None
    }
    fn legacy_native_processor_required(
        &self,
        field: &str,
        value: &ParamValue,
    ) -> anyhow::Result<Option<openfader_core::native_processor::NativeProcessorDomain>>;
    async fn capture_native_processors(
        &self,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<Option<openfader_core::native_processor::NativeProcessorSnapshot>>;
    fn validate_native_processors(
        &self,
        snapshot: &openfader_core::native_processor::NativeProcessorSnapshot,
    ) -> anyhow::Result<()>;
    async fn revalidate_captured_native_processors(
        &self,
        snapshot: &openfader_core::native_processor::NativeProcessorSnapshot,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<()>;
    async fn preflight_native_processors(
        &self,
        snapshot: &openfader_core::native_processor::NativeProcessorSnapshot,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<()>;
    async fn recall_native_processors(
        &self,
        snapshot: &openfader_core::native_processor::NativeProcessorSnapshot,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<()>;
    /// Optional exact guarded processor targets keyed by processor id.
    fn guarded_processor_targets(
        &self,
    ) -> Option<Vec<openfader_core::input_processors::GuardedProcessorTargets>> {
        None
    }
    fn factory_processor_presets(&self) -> Vec<serde_json::Value>;
    /// Fail closed unless the provider serializes writes and fresh independent
    /// readback, checking the entire captured block and observed revisions.
    fn input_processor_guard(&self) -> bool;
    /// A paired preset must explicitly support the complete block and
    /// return independently timestamped measurements for both participants.
    /// Without a `linked_control` for the field the recall sets both sides.
    fn paired_preset_field(&self, _field: &str) -> bool {
        false
    }
    /// Combined DSP recall also changes bypass switches and must verify
    /// all processor blocks against one guard for both members.
    fn paired_channel_guard(&self) -> bool {
        false
    }
    async fn paired_input_processor(
        &self,
        _members: [StripId; 2],
        _processor: &str,
        _write: Option<(&str, ParamValue)>,
        _expected: Option<&serde_json::Value>,
        _check: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<(serde_json::Value, Vec<openfader_core::ParamUpdate>)> {
        anyhow::bail!("Paired processor presets unavailable on this mixer")
    }
    /// Optional gain-only feedback review. The measured band, native grid
    /// and complete processor snapshot are never provided by a client.
    fn feedback_eq_available(&self) -> bool {
        false
    }
    fn feedback_observation(&self, _writer: &str) -> Option<openfader_core::AudioSpectrum> {
        None
    }
    fn feedback_gain(
        &self,
        _strip: StripId,
        _bounds: [f32; 2],
        _capture: &serde_json::Value,
    ) -> anyhow::Result<openfader_core::input_processors::FeedbackGain> {
        anyhow::bail!("Feedback gain review unavailable")
    }
    async fn feedback_gain_checked(
        &self,
        _strip: StripId,
        _gain: &openfader_core::input_processors::FeedbackGain,
        _restore: bool,
        _expected: &serde_json::Value,
        _check: openfader_core::input_processors::RecallCheck<'_>,
        _dispatch: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<serde_json::Value> {
        anyhow::bail!("Guarded feedback gain change unavailable")
    }
    /// Complete EQ/filter/gate/compressor block, including enable flags.
    /// Identity, preamps, sources, mix levels and assignments are excluded.
    fn channel_processing_guard(&self) -> bool;
    /// Bind a guarded result to its observation, never to the later time
    /// it reaches the engine. A provider without wire timestamps must defer
    /// to any different observation made after it began its operation.
    async fn observed_input_processor(
        &self,
        strip: StripId,
        processor: &str,
        write: Option<(&str, ParamValue)>,
        expected: Option<&serde_json::Value>,
        check: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<(serde_json::Value, std::time::Instant)> {
        let started = std::time::Instant::now();
        let result = self.input_processor(strip, processor, write, expected, check).await?;
        Ok((result, started))
    }
    async fn input_processor(
        &self,
        strip: StripId,
        processor: &str,
        write: Option<(&str, ParamValue)>,
        expected: Option<&serde_json::Value>,
        check: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<serde_json::Value>;
    async fn read_automix_settings(&self) -> anyhow::Result<Option<[bool; 4]>>;

    // ---- Sends and mixes ----
    fn mix_copy_capabilities(&self) -> Option<openfader_core::mix_copy::Capabilities> {
        None
    }
    async fn mix_copy_preview(
        &self,
        _selection: &openfader_core::mix_copy::Selection,
        _check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<openfader_core::mix_copy::Plan> {
        anyhow::bail!("Mix copy unavailable for this provider")
    }
    /// Recheck the entire plan before writing, check authorization at
    /// dispatch, and record only fresh, independently verified fields.
    async fn mix_copy_apply(
        &self,
        _selection: &openfader_core::mix_copy::Selection,
        _plan: &openfader_core::mix_copy::Plan,
        _mute_destination: bool,
        _check: openfader_core::mix_copy::Check<'_>,
        _progress: &mut openfader_core::mix_copy::CopyProgress,
    ) -> anyhow::Result<()> {
        anyhow::bail!("Mix copy unavailable for this provider")
    }
    /// Internal groups adjust individual sends only. A provider must supply
    /// the exact common relative steps and guard the entire physical scope.
    fn send_tap_batch_capabilities(&self) -> Option<openfader_core::send_tap_batch::Capabilities> {
        None
    }
    async fn send_tap_batch_preview(
        &self,
        _selection: &openfader_core::send_tap_batch::Selection,
        _check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<openfader_core::send_tap_batch::Review> {
        anyhow::bail!("Batch send taps unavailable for this provider")
    }
    async fn send_tap_batch_apply(
        &self,
        _selection: &openfader_core::send_tap_batch::Selection,
        _review: &openfader_core::send_tap_batch::Review,
        _mute_destination: bool,
        _check: openfader_core::mix_copy::Check<'_>,
        _progress: &mut openfader_core::mix_copy::CopyProgress,
    ) -> anyhow::Result<()> {
        anyhow::bail!("Batch send taps unavailable for this provider")
    }
    /// The second element is the provider's explicit off value in dB.
    fn target_mix_capabilities(&self) -> Option<(openfader_core::monitor_group::Capabilities, f32)> {
        None
    }
    /// Physical detents in travel order, including the distinct silent end.
    /// This describes the scale only. Each edit still needs a live capture.
    fn target_mix_grid(&self) -> anyhow::Result<Vec<openfader_core::monitor_group::Target>> {
        anyhow::bail!("Send positions unavailable for this provider")
    }
    /// Whether the mixer also takes and shows levels between those.
    fn target_mix_any_level(&self) -> bool {
        false
    }
    async fn prepare_target_mix(
        self: Arc<Self>,
        _selection: &openfader_core::monitor_group::Selection,
        _check: openfader_core::mix_copy::Check<'_>,
        _deadline: std::time::Instant,
    ) -> anyhow::Result<Box<dyn PreparedTargetMix>> {
        anyhow::bail!("Target mix unavailable for this provider")
    }
    fn monitor_group_capabilities(&self) -> Option<openfader_core::monitor_group::Capabilities> {
        None
    }
    async fn monitor_group_capture(
        &self,
        _selection: &openfader_core::monitor_group::Selection,
        _check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<openfader_core::monitor_group::Capture> {
        anyhow::bail!("Monitor groups unavailable for this provider")
    }
    async fn monitor_group_move(
        &self,
        _selection: &openfader_core::monitor_group::Selection,
        _capture: &openfader_core::monitor_group::Capture,
        _step: &openfader_core::monitor_group::Step,
        _check: openfader_core::mix_copy::Check<'_>,
        _progress: &mut openfader_core::mix_copy::Progress,
    ) -> anyhow::Result<()> {
        anyhow::bail!("Monitor groups unavailable for this provider")
    }
    /// Some(empty) guards the live source and destination pairing only.
    /// Other rows also require these per-send leaves on each participant.
    fn send_edit_fields(&self, _param: &str) -> Option<&'static [&'static str]> {
        None
    }
    fn send_assignment(&self, _field: &str, _value: &ParamValue, _expected: Option<&std::collections::BTreeMap<String, ParamValue>>) -> bool {
        false
    }
    fn guarded_send_writes(&self) -> bool {
        false
    }
    fn fader_law(&self) -> Option<openfader_core::FaderLaw> {
        None
    }
    fn send_level_position(&self, db: f32) -> anyhow::Result<f32>;
    fn canonical_send_field<'a>(&self, field: &'a str) -> std::borrow::Cow<'a, str> {
        std::borrow::Cow::Borrowed(field)
    }
    fn send_destination(&self, _slot: u16) -> Option<SendDestination> {
        None
    }
    /// A mode-dependent send declares its active rack control and value.
    /// Individually scoped sources may also bind a shared assignment revision.
    fn send_mode_control(&self, _slot: u16) -> Option<(&'static str, i32, Option<&'static str>)> {
        None
    }
    /// Compare this view again inside the checked dispatch, after any wait.
    fn interactive_send_context(&self, _strip: StripId, _field: &str) -> anyhow::Result<Option<String>> {
        Ok(None)
    }
    /// A provider can share a strip's access scope with a send without
    /// opting into that strip's sends-on-faders workflow.
    fn send_access_master(&self, dest: &SendDestination) -> Option<String> {
        dest.master_key.clone()
    }
    fn destination_controls(&self) -> Vec<openfader_core::destinations::DestinationControl>;
    async fn set_destination_control_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[openfader_core::destinations::DestinationControl],
    ) -> anyhow::Result<Option<openfader_core::destinations::DestinationControl>>;
    async fn set_destination_control(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
    ) -> anyhow::Result<()>;

    // ---- Groups ----
    fn local_group_profile(&self) -> Option<openfader_core::local_group::Profile> {
        None
    }
    async fn local_group_targets(&self, _strips: &[StripId]) -> anyhow::Result<Vec<StripId>> {
        anyhow::bail!("Input groups unavailable")
    }
    async fn local_group_pairs(&self, _strips: &[StripId]) -> anyhow::Result<Vec<[StripId; 2]>> {
        Ok(Vec::new())
    }
    async fn prepare_paired_local_group(
        self: Arc<Self>,
        _strips: &[StripId],
        _pairs: &[[StripId; 2]],
        _check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedLocalGroup>> {
        anyhow::bail!("Paired groups unavailable")
    }
    async fn prepare_local_group(
        self: Arc<Self>,
        _strips: &[StripId],
        _check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedLocalGroup>> {
        anyhow::bail!("Input groups unavailable")
    }
    fn subgroup_count(&self) -> u8;
    fn mute_group_count(&self) -> u8;
    fn guarded_mute_group_writes(&self) -> bool {
        false
    }
    async fn set_guarded_mute_group(
        &self,
        _row: &openfader_core::destinations::DestinationControl,
        _value: f32,
        _check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl> {
        anyhow::bail!("Guarded mute groups unsupported")
    }
    async fn set_subgroup_fader(&self, group: u8, value: f32) -> anyhow::Result<()>;
    async fn get_subgroup_fader(&self, group: u8) -> anyhow::Result<f32>;
    async fn set_subgroup_mute(&self, group: u8, muted: bool) -> anyhow::Result<()>;
    async fn get_subgroup_mute(&self, group: u8) -> anyhow::Result<bool>;
    async fn set_subgroup_assign(&self, ch: StripId, group: u8, member: bool)
        -> anyhow::Result<()>;
    async fn get_subgroup_assign(&self, ch: StripId, group: u8) -> anyhow::Result<bool>;
    async fn set_mute_group(&self, group: u8, muted: bool) -> anyhow::Result<()>;
    async fn get_mute_group_name(&self, group: u8) -> anyhow::Result<String>;
    async fn get_mute_group(&self, group: u8) -> anyhow::Result<bool>;
    async fn set_mute_group_assign(
        &self,
        ch: StripId,
        group: u8,
        member: bool,
    ) -> anyhow::Result<()>;
    /// Return socket-timestamped membership observations when the provider
    /// can verify the full mask. Other providers retain their existing echo.
    async fn set_mute_group_assign_checked(
        &self,
        ch: StripId,
        group: u8,
        member: bool,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Option<Vec<ParamUpdate>>> {
        check(&[ch])?;
        self.set_mute_group_assign(ch, group, member).await?;
        Ok(None)
    }
    async fn get_mute_group_assign(&self, ch: StripId, group: u8) -> anyhow::Result<bool>;
    /// (mute-group assign, subgroup assign) support behind `caps.groups`.
    fn group_assign_caps(&self) -> (bool, bool) {
        (false, false)
    }
    fn group_mute_policy(&self) -> GroupMutePolicy {
        GroupMutePolicy::default()
    }
    /// A provider can opt into atomic whole-mask local snapshot handling.
    fn mute_group_snapshot_supported(&self) -> bool {
        false
    }
    fn mute_group_snapshot_applies(&self, _kind: StripKind) -> bool {
        false
    }
    async fn snapshot_mute_group_mask(&self, _strip: StripId) -> anyhow::Result<u32> {
        anyhow::bail!("{}: mute-group snapshot unsupported", self.name())
    }
    async fn restore_mute_group_mask(
        &self,
        _strip: StripId,
        _mask: u32,
        _check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        anyhow::bail!("{}: mute-group snapshot unsupported", self.name())
    }
    async fn restore_mute_group_master(
        &self,
        _group: u8,
        _muted: bool,
        _check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        anyhow::bail!("{}: mute-group snapshot unsupported", self.name())
    }
    /// Bulk subgroup-assign snapshot: ((strip, group), member) pairs, or
    /// `None` when the driver has no bulk source (the engine falls back to
    /// per-strip `get_subgroup_assign` reads). In-memory drivers serve this
    /// from one lock acquisition instead of ~strips × groups awaits.
    fn sub_assign_bulk(&self) -> Option<std::collections::HashMap<(u16, u8), bool>> {
        None
    }
    /// Bulk mute-group-assign snapshot, mirroring
    /// [`sub_assign_bulk`](DynDriver::sub_assign_bulk).
    fn mg_assign_bulk(&self) -> Option<std::collections::HashMap<(u16, u8), bool>> {
        None
    }
    /// Desk-proven mute-group master for verification paths (`read_param`
    /// `_mute_group`, poll/refresh): withholds own-write-pending values.
    /// Default forwards to the display getter (providers with genuine
    /// readback); push-cache-only drivers override to their verified read.
    /// Display/snapshot/health paths keep using [`get_mute_group`](Self::get_mute_group)
    /// (continuity, no proof claimed).
    async fn get_mute_group_verified(&self, group: u8) -> anyhow::Result<bool> {
        self.get_mute_group(group).await
    }
    /// Desk-proven mute-group assign for verification paths (`read_param`
    /// `_mgN`): withholds own-write-pending words. Same default/override
    /// contract as [`get_mute_group_verified`](Self::get_mute_group_verified).
    async fn get_mute_group_assign_verified(&self, ch: StripId, group: u8) -> anyhow::Result<bool> {
        self.get_mute_group_assign(ch, group).await
    }

    // ---- Solo and monitoring ----
    /// Fresh complete monitor inventory; None means unsupported, incomplete reads error.
    /// Independent OSC reads cannot form an atomic snapshot during desk edits.
    async fn read_monitor_settings(
        &self,
    ) -> anyhow::Result<Option<Vec<openfader_core::destinations::DestinationControl>>>;
    async fn set_target_solo(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[openfader_core::destinations::DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl>;
    async fn set_guarded_solo(
        &self,
        _row: &openfader_core::destinations::DestinationControl,
        _value: f32,
        _writer: &str,
        _epoch: u64,
        _context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl> {
        anyhow::bail!("Guarded solo unsupported")
    }
    /// Only an independently confirmed acquisition can provide a release guard.
    async fn owned_key_listen(
        &self,
        _writer: &str,
        _epoch: u64,
    ) -> Option<openfader_core::destinations::DestinationControl> {
        None
    }
    async fn set_key_listen_guarded(
        &self,
        _row: &openfader_core::destinations::DestinationControl,
        _value: f32,
        _writer: &str,
        _epoch: u64,
        _context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl> {
        anyhow::bail!("key listen unsupported")
    }
    async fn set_solo(&self, strip: StripId, soloed: bool) -> anyhow::Result<()>;
    async fn set_solo_checked(
        &self,
        strip: StripId,
        soloed: bool,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        check(&[strip])?;
        self.set_solo(strip, soloed).await
    }
    async fn get_solo(&self, strip: StripId) -> anyhow::Result<bool>;
    /// Verification/poll read: push-cache providers must withhold own writes.
    async fn get_solo_verified(&self, strip: StripId) -> anyhow::Result<bool> {
        self.get_solo(strip).await
    }
    /// Live solo bank in one query where the driver has one (default loops
    /// `get_solo`). `channels` entries, index `i` = strip `i` soloed;
    /// unreadable strips read back unsoloed, never fail the snapshot.
    async fn solo_bank(&self, channels: usize) -> anyhow::Result<Vec<bool>> {
        let mut out = Vec::with_capacity(channels);
        for ch in 0..channels as u16 {
            out.push(self.get_solo(StripId(ch)).await.unwrap_or(false));
        }
        Ok(out)
    }
    /// Sparse solo snapshot, preserving the legacy bank for other drivers.
    async fn solo_states(&self, channels: usize) -> anyhow::Result<Vec<(StripId, bool)>> {
        if let Some(known) = self.solo_bulk() {
            let mut known: Vec<_> = known.into_iter().collect();
            known.sort_unstable();
            return Ok(known.into_iter().map(|(ch, on)| (StripId(ch), on)).collect());
        }
        Ok(self
            .solo_bank(channels)
            .await?
            .into_iter()
            .enumerate()
            .map(|(i, value)| (StripId(i as u16), value))
            .collect())
    }
    /// Bulk solo snapshot: strip -> soloed, or `None` for the per-strip
    /// `get_solo` fallback. Memory-solo drivers serve this from one lock.
    fn solo_bulk(&self) -> Option<std::collections::HashMap<u16, bool>> {
        None
    }
    /// Solos live in the desk: the snapshot re-reads the live solo bank
    /// (cached alongside). Drivers with memory solos serve them from the
    /// membership scan instead.
    fn live_solo_bank(&self) -> bool {
        false
    }
    /// Advertised clear-solo coverage; unknown providers withhold the action.
    fn clear_solo_scope(&self) -> Option<&'static str> {
        None
    }
    /// Desk fire-and-forget clear-solo.
    async fn clear_solo(&self) -> anyhow::Result<()> {
        anyhow::bail!("{}: clear solo not supported", self.name())
    }

    // ---- Input routing ----
    /// Parameters whose recall depends on a physical selector. Pin their
    /// current values and account for only the changes planned by this recall.
    fn route_guarded_params(&self) -> &'static [&'static str] {
        &[]
    }
    async fn scene_route_param_context(
        &self,
        _strip: StripId,
        _param: &str,
        _changes: &[SceneRouteChange],
        _desired: Option<&serde_json::Value>,
    ) -> anyhow::Result<BTreeMap<String, ParamValue>> {
        anyhow::bail!("guarded source context unavailable")
    }
    async fn set_routing_control_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[openfader_core::destinations::DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl>;
    /// Patch one input strip (returns the desk label); routing-capable
    /// drivers only.
    fn patch_set(&self, strip: StripId, group: &str, index: u8) -> anyhow::Result<String> {
        let _ = (strip, group, index);
        anyhow::bail!("{}: routing patch not supported", self.name())
    }
    /// Clear one input strip's patch; routing-capable drivers only.
    fn patch_clear(&self, strip: StripId) -> anyhow::Result<()> {
        let _ = strip;
        anyhow::bail!("{}: routing patch not supported", self.name())
    }
    /// Routing groups behind `caps.routing` (empty = no routing plane).
    fn routing_groups(&self) -> Vec<RoutingGroup> {
        Vec::new()
    }
    /// Preserve provider-defined legacy target aliases at the write guard.
    fn canonical_routing_target<'a>(&self, target: &'a str) -> &'a str {
        target
    }
    fn routing_control(&self, _target: &str) -> &str {
        "source"
    }
    fn routing_planes(&self) -> Vec<crate::protocol::RoutingPlaneCaps> {
        routing::input_planes(self)
    }
    /// The socket behind each input source, by source group, where the mixer lets
    /// one choose what feeds its inputs.
    fn source_sockets(&self) -> BTreeMap<String, Vec<String>> {
        BTreeMap::new()
    }
    /// Stable IDs of the outputs in `routing_planes`. Sampled on every meter
    /// tick, so a provider whose IDs are fixed should not rebuild the planes.
    fn output_destination_ids(&self) -> Vec<String> {
        routing::output_ids(self.routing_planes())
    }
    fn routing_targets(&self) -> Vec<RoutingTarget> {
        if self.routing_groups().is_empty() {
            Vec::new()
        } else {
            vec![RoutingTarget {
                key: "",
                label: "Input",
                clearable: true,
            }]
        }
    }
    async fn routing_source(&self, strip: StripId, target: &str) -> anyhow::Result<String> {
        anyhow::ensure!(target.is_empty(), "unknown routing target {target:?}");
        match self.get_param(strip, "source").await? {
            ParamValue::Text(label) => Ok(label),
            _ => anyhow::bail!("routing source is not a label"),
        }
    }
    /// Whether input patch writes require a current opaque route guard.
    fn input_patch_requires_guard(&self) -> bool {
        false
    }
    /// Validate a displayed row against its captured provider route state.
    fn input_route_guard_matches(
        &self,
        _target: &str,
        _group: &str,
        _index: u8,
        _guard: &serde_json::Value,
    ) -> bool {
        true
    }
    /// Providers with coupled selectors can restore them as one ordered
    /// plan. Other rows retain the ordinary guarded patch path.
    async fn restore_coupled_inputs(
        &self,
        _routes: &std::collections::BTreeMap<u16, Vec<SceneRouteChange>>,
        _check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Vec<u16>> {
        Ok(Vec::new())
    }
    /// Legacy typed selector adapter, available only for providers implementing it.
    fn selector_change(
        &self,
        _expected: crate::engine::selector_session::InputRouteSelectors,
        _desired: crate::engine::selector_session::InputRouteSelectors,
    ) -> anyhow::Result<(&'static str, Option<(&'static str, u8)>)> {
        anyhow::bail!("input selector unsupported")
    }
    /// Optional provider-owned opaque input-route state for guarded commands.
    async fn input_route_guard(
        &self,
        _strip: StripId,
    ) -> anyhow::Result<Option<serde_json::Value>> {
        Ok(None)
    }
    async fn input_routes_bulk(
        &self,
    ) -> Option<std::collections::HashMap<(u16, String), (String, serde_json::Value)>> {
        None
    }
    async fn patch_target_guarded(
        &self,
        strip: StripId,
        target: &str,
        source: Option<(&str, u8)>,
        _guard: Option<&serde_json::Value>,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<RoutingPatch> {
        check(&[strip])?;
        match source {
            Some((group, index)) => self.patch_target_set(strip, target, group, index).await,
            None => self.patch_target_clear(strip, target).await,
        }
    }
    async fn patch_target_set(
        &self,
        strip: StripId,
        target: &str,
        group: &str,
        index: u8,
    ) -> anyhow::Result<RoutingPatch> {
        anyhow::ensure!(target.is_empty(), "unknown routing target {target:?}");
        self.patch_set(strip, group, index)
            .map(|label| RoutingPatch { label, param: None })
    }
    async fn patch_target_clear(
        &self,
        strip: StripId,
        target: &str,
    ) -> anyhow::Result<RoutingPatch> {
        anyhow::ensure!(target.is_empty(), "unknown routing target {target:?}");
        self.patch_clear(strip).map(|()| RoutingPatch {
            label: "-".to_string(),
            param: None,
        })
    }
    /// Param changes that also invalidate the routing frame.
    fn routing_param_ids(&self) -> &'static [&'static str] {
        &[]
    }
    /// Bulk `source`-param snapshot: strip -> raw text value, or `None`
    /// for the per-strip `get_param` fallback. The engine still applies
    /// the `parse_source` filter, so unpatched strips stay silent.
    fn source_bulk(&self) -> Option<std::collections::HashMap<u16, String>> {
        None
    }
    /// Strip families served by the existing input patch contracts.
    fn routing_strip_kind(&self, kind: StripKind) -> bool {
        kind == StripKind::In
    }

    // ---- Output routing and processing ----
    /// Fresh complete per-target GEQ inventory; None means unsupported.
    async fn read_output_geq(
        &self,
        target: &str,
    ) -> anyhow::Result<Option<Vec<openfader_core::destinations::DestinationControl>>>;
    async fn read_output_taps(
        &self,
    ) -> anyhow::Result<Option<Vec<openfader_core::routing::OutputTapState>>>;
    /// Source-bound physical tap recall; unsupported providers reject it.
    async fn set_output_tap_guarded(
        &self,
        desired: &openfader_core::routing::OutputTapState,
        expected: f32,
        snapshot: &[openfader_core::destinations::DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl>;
    async fn set_output_processor_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[openfader_core::destinations::DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<Option<openfader_core::destinations::DestinationControl>>;
    /// Read the outputs again where [`output_route`](Self::output_route) can be
    /// some seconds old. True when it is up to date afterwards.
    async fn refresh_output_routes(&self) -> anyhow::Result<bool> {
        Ok(false)
    }
    /// The source of one output now, for a write that follows at once.
    async fn read_output_route(&self, id: &str) -> anyhow::Result<openfader_core::routing::RouteState> {
        self.output_route(id)
    }
    fn output_route(&self, _id: &str) -> anyhow::Result<openfader_core::routing::RouteState> {
        anyhow::bail!("Output routing unsupported")
    }
    async fn set_output_route(
        &self,
        _id: &str,
        _source: &str,
        _expected: &openfader_core::routing::RouteState,
        _context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<()> {
        anyhow::bail!("Output routing unsupported")
    }

    // ---- FX ----
    fn guarded_insert_fields(&self) -> &'static [&'static str] {
        &[]
    }
    fn factory_fx_presets(&self) -> Vec<openfader_core::fx::FxFactoryPreset>;
    /// Targets with a currently witnessed, provider-owned native reset recipe.
    fn fx_reset_targets(&self) -> Vec<String>;
    async fn reset_fx_guarded(
        &self,
        target: &str,
        snapshot: &[openfader_core::destinations::DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<()>;
    async fn apply_fx_preset_guarded(
        &self,
        target: &str,
        values: &openfader_core::fx::FxPresetValues,
        snapshot: &[openfader_core::destinations::DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<()>;
    async fn set_fx_control_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[openfader_core::destinations::DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl>;
    async fn get_fx_param(&self, slot: u8, param: u8) -> anyhow::Result<f32>;
    /// Single-query FX param read with an already-known effect index
    /// (xair: skips the per-param type re-query; default: ignores the hint
    /// and pays the two-query cost).
    async fn get_fx_param_with_type(
        &self,
        slot: u8,
        param: u8,
        effect: Option<u8>,
    ) -> anyhow::Result<f32> {
        let _ = effect;
        self.get_fx_param(slot, param).await
    }
    /// Whether [`read_fx_slot`](Self::read_fx_slot) works.
    fn reads_fx_together(&self) -> bool {
        false
    }
    /// All values of this effect as `(index, value)`. One whose reply got lost
    /// is left out. An error when the slot holds another effect.
    async fn read_fx_slot(&self, _slot: u8, _effect: u8) -> anyhow::Result<Vec<(u8, f32)>> {
        anyhow::bail!("{}: effects are read value by value", self.name())
    }
    /// FX rack flavor behind the `FxSetType`/`FxParam`/recall write paths.
    fn fx_flavor(&self) -> FxFlavor {
        FxFlavor::None
    }
    /// FX slot count behind `caps.fx` and slot range checks.
    fn fx_slot_count(&self) -> usize {
        0
    }
    /// Whether the mixer keeps each slot's effect type fixed.
    fn fx_fixed_types(&self) -> bool {
        false
    }
    /// Keys of the strips that always bring back the sound of this effect.
    fn fx_return_strips(&self, _slot: u8) -> Vec<String> {
        Vec::new()
    }
    /// Explicit association for supplemental controls on a numbered rack.
    fn fx_control_target(&self, _slot: u8) -> Option<String> {
        None
    }
    /// A provider can publish an atomic algorithm, parameter and edit-token
    /// snapshot. Legacy racks continue to use the normal FX cache.
    fn guarded_fx_parameters(&self) -> bool {
        false
    }
    /// Retire rack observations after a connection interruption, even if
    /// the same transport and engine epoch are still in use.
    fn expire_fx_guards(&self) {}
    /// The provider can use this poll to rebuild an incomplete slot.
    /// False keeps the ordinary per-parameter refresh path.
    async fn repair_fx_slot(&self, _slot: u8) -> bool { false }
    fn fx_edit_view(&self, _slot: u8, _epoch: u64) -> Option<openfader_core::fx::edit::View> {
        None
    }
    fn fx_edit_members(&self, _slot: u8) -> Option<Vec<String>> {
        None
    }
    async fn fx_edit(
        &self,
        _edit: &openfader_core::fx::edit::Edit,
        _check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<openfader_core::fx::edit::Receipt> {
        anyhow::bail!("Guarded FX parameters unavailable.")
    }
    /// Preset writes need a dispatch-only stop check, separate from the
    /// access and connection checks that must also hold during readback.
    async fn fx_preset_write(
        &self,
        _edit: &openfader_core::fx::edit::Edit,
        _check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
        _before_send: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<openfader_core::fx::edit::Receipt> {
        anyhow::bail!("Guarded FX preset writes unavailable.")
    }
    async fn fx_replace(
        &self,
        _edit: &openfader_core::fx::edit::Replace,
        _check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<u64> {
        anyhow::bail!("Guarded FX replacement unavailable.")
    }
    /// Load a stored preset into a numbered slot, or its defaults for None.
    async fn load_fx_slot(
        &self,
        _seen: &openfader_core::fx::edit::Slot,
        _values: Option<&openfader_core::fx::FxPresetValues>,
        _check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        anyhow::bail!("FX presets unavailable for this slot.")
    }
    /// Whether numbered snapshots can read and restore a slot insert switch.
    fn fx_insert_supported(&self) -> bool {
        false
    }
    async fn get_fx_insert(&self, _slot: u8) -> anyhow::Result<bool> {
        anyhow::bail!("{}: FX insert unavailable", self.name())
    }
    async fn set_fx_insert(&self, _slot: u8, _enabled: bool) -> anyhow::Result<()> {
        anyhow::bail!("{}: FX insert unavailable", self.name())
    }
    /// Design-rack snapshot behind the FX cache (empty unless Design).
    fn fx_snapshot(&self) -> Vec<FxSlotView> {
        Vec::new()
    }
    /// Design-rack type label (Design only).
    fn fx_get_type(&self, slot: u8) -> anyhow::Result<String> {
        let _ = slot;
        anyhow::bail!("{}: fx type select not supported", self.name())
    }
    /// Design-rack type select (Design only).
    async fn fx_set_type(&self, slot: u8, fx_type: &str) -> anyhow::Result<()> {
        let _ = (slot, fx_type);
        anyhow::bail!("{}: fx type select not supported", self.name())
    }
    /// Design-rack on flag (Design only).
    fn fx_set_on(&self, slot: u8, on: bool) -> anyhow::Result<()> {
        let _ = (slot, on);
        anyhow::bail!("{}: fx on/off not supported", self.name())
    }
    /// Design-rack bypass flag (Design only).
    fn fx_set_bypass(&self, slot: u8, bypass: bool) -> anyhow::Result<()> {
        let _ = (slot, bypass);
        anyhow::bail!("{}: fx bypass not supported", self.name())
    }
    /// Design-rack param read by string id (Design only).
    fn fx_get_param_by_id(&self, slot: u8, id: &str) -> anyhow::Result<f32> {
        let _ = (slot, id);
        anyhow::bail!("{}: fx params not supported", self.name())
    }
    /// Design-rack param write by string id (Design only).
    fn fx_set_param_by_id(&self, slot: u8, id: &str, value: f32) -> anyhow::Result<()> {
        let _ = (slot, id, value);
        anyhow::bail!("{}: fx params not supported", self.name())
    }
    /// Loaded desk-native effect-type index for one FX slot (Numbered
    /// racks query the desk; Design racks resolve their in-memory type).
    /// `None` = unknown/unreadable (placeholder rows stay honest).
    async fn fx_type_index(&self, _slot: u8) -> Option<u8> {
        None
    }
    /// `FxParam` write by string id: Design writes the design id,
    /// Numbered parses `parNN`, the rest honestly bail.
    async fn fx_set_param(&self, slot: u8, id: &str, value: f32) -> anyhow::Result<()> {
        let _ = (slot, id, value);
        anyhow::bail!("{}: fx params not supported", self.name())
    }
    /// Apply one scene FX row (Design mirrors the rack, Numbered writes
    /// the numbered params, the rest honestly bail).
    async fn fx_apply_row(
        &self,
        slot: u8,
        fx_type: &str,
        on: bool,
        bypass: bool,
        params: &BTreeMap<String, f32>,
    ) -> anyhow::Result<()> {
        let _ = (slot, fx_type, on, bypass, params);
        anyhow::bail!("{}: fx recall not supported", self.name())
    }
    /// Desk-native FX type name for an effect index (Numbered racks).
    fn fx_type_name(&self, type_index: u8) -> Option<&'static str> {
        let _ = type_index;
        None
    }
    /// Param count for a desk-native effect index (Numbered racks).
    fn fx_type_param_count(&self, type_index: u8) -> Option<usize> {
        let _ = type_index;
        None
    }
    /// Reverse lookup: effect name back to its desk type index (Numbered
    /// racks validate names against the desk table).
    fn fx_type_index_of(&self, fx_type: &str) -> Option<u8> {
        let _ = fx_type;
        None
    }
    /// Slot-aware reverse lookup: effect name back to its desk type index
    /// for one slot. Rack type tables can differ by slot domain, so the
    /// bare [`fx_type_index_of`](DynDriver::fx_type_index_of) answer is
    /// ambiguous there. Defaults to the slot-independent table;
    /// slot-domained racks override.
    fn fx_type_index_for_slot(&self, slot: u8, fx_type: &str) -> Option<u8> {
        let _ = slot;
        self.fx_type_index_of(fx_type)
    }
    /// Slot-aware desk-native FX type name. Rack type tables can differ by
    /// slot domain (X32 slots 1..4 vs 5..8); the bare
    /// [`fx_type_name`](DynDriver::fx_type_name) index is ambiguous there.
    /// Defaults to the slot-independent table; slot-domained racks override.
    fn fx_type_name_for_slot(&self, slot: u8, type_index: u8) -> Option<&'static str> {
        let _ = slot;
        self.fx_type_name(type_index)
    }
    /// Slot-aware param count for a desk-native effect index. Defaults to
    /// the slot-independent table; slot-domained racks override.
    fn fx_type_param_count_for_slot(&self, slot: u8, type_index: u8) -> Option<usize> {
        let _ = slot;
        self.fx_type_param_count(type_index)
    }
    /// Desk-native FX type catalogue behind `caps.fx` (Numbered racks).
    fn fx_type_caps(&self) -> Vec<crate::protocol::FxTypeCaps> {
        Vec::new()
    }

    // ---- Layer actions and mix drafts ----
    /// Opt-in to reading independent input faders and mutes. Connection
    /// and selector revisions are private. A missing revision blocks a row.
    fn mix_draft_connection(&self) -> Option<u64> {
        None
    }
    fn mix_draft_revision(&self, _strip: StripId) -> Option<u64> {
        None
    }
    /// The steps that a draft uses. A mixer that takes any level can still
    /// have them, without steps on its ordinary faders. A level between two
    /// of them is shown as the nearer one, and only sent when it is changed.
    fn mix_draft_grid(&self) -> Option<openfader_core::FaderGrid> {
        self.fader_grid()
    }
    /// A position of a draft, only when it is one of those steps.
    fn mix_draft_level(&self, value: f32) -> Option<openfader_core::layer_action::Number> {
        self.layer_scene_number(openfader_core::layer_action::Control::Fader, value)
    }
    async fn mix_draft_input(
        &self,
        _strip: StripId,
        _check: openfader_core::mix_copy::Check<'_>,
    ) -> Result<openfader_core::layer_action::DraftInput, &'static str> {
        Err("Input unavailable")
    }
    async fn prepare_mix_draft(
        self: Arc<Self>,
        _rows: &[(StripId, openfader_core::layer_action::DraftInput)],
        _check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedMixDraft>> {
        anyhow::bail!("Draft apply unavailable")
    }
    /// Reviewed arranger steps target provider-approved strips. The optional step contains
    /// the expected input states, selected index and explicit desired state.
    /// Call check(true) at dispatch and return fresh readback for every row.
    fn layer_actions_available(&self) -> bool {
        false
    }
    /// An arranger never inherits scene support or raw fader ranges.
    fn layer_action_target(&self, _strip: StripId) -> bool {
        false
    }
    fn layer_level_presets(&self, _strip: StripId) -> Vec<openfader_core::layer_action::Number> {
        Vec::new()
    }
    /// Fresh, provider-confirmed independent inputs for the action picker.
    async fn independent_layer_inputs(&self, _strips: &[StripId]) -> anyhow::Result<Vec<StripId>> {
        anyhow::bail!("Independent inputs unavailable for this provider")
    }
    /// Whether single controls of a saved scene can be recalled as steps.
    fn scene_controls_available(&self) -> bool {
        false
    }
    /// Whether an input of a scene is told by its saved name and source, and
    /// only unlinked inputs take part. Otherwise the saved routing of the
    /// provider and its links decide.
    fn scene_controls_by_name(&self) -> bool {
        false
    }
    /// A scene control may only move to another independent input when
    /// the provider can pin its complete live selectors for every step.
    fn layer_remap_available(&self) -> bool {
        false
    }
    async fn layer_remap_scope(
        &self,
        _strip: StripId,
    ) -> anyhow::Result<openfader_core::layer_action::SceneInput> {
        anyhow::bail!("Scene remapping unavailable")
    }
    /// Omit linked inputs whose saved and live policies are incompatible.
    async fn layer_scene_links(
        &self,
        _strips: &[StripId],
        _saved: &openfader_core::link_settings::StereoLinkSettings,
    ) -> anyhow::Result<openfader_core::layer_action::SceneLinks> {
        anyhow::bail!("Scene input links unavailable for this provider")
    }
    /// Accept only scene positions the current provider can review and
    /// reproduce, with its own units and native control resolution.
    fn layer_scene_number(
        &self,
        _field: openfader_core::layer_action::Control,
        _value: f32,
    ) -> Option<openfader_core::layer_action::Number> {
        None
    }
    async fn layer_controls(
        &self,
        _fields: &[openfader_core::layer_action::Control],
        _strips: &[StripId],
        _scene: Option<&[openfader_core::layer_action::SceneInput]>,
        _step: Option<openfader_core::layer_action::Step<'_>>,
        _check: openfader_core::layer_action::Check<'_>,
    ) -> anyhow::Result<Vec<openfader_core::layer_action::Readback>> {
        anyhow::bail!("Layer actions unavailable for this provider")
    }

    // ---- Scenes ----
    /// Some opts into whole-mask scene recall for both these assignment
    /// parameters and the provider's separate mute-group membership block.
    fn scene_membership_fields(&self) -> Option<&'static [&'static str]> {
        None
    }
    async fn review_scene_memberships(
        &self,
        _fields: &BTreeMap<(u16, String), bool>,
        _mutes: &BTreeMap<u16, u32>,
        _settings: Option<openfader_core::link_settings::StereoLinkSettings>,
        _inputs: &[([u16; 2], bool)],
    ) -> anyhow::Result<Box<dyn SceneMemberships + '_>> {
        anyhow::bail!("Assignment recall unavailable")
    }
    async fn review_scene_inserts(
        &self,
        _requested: &BTreeMap<(u16, String), ParamValue>,
        _settings: Option<openfader_core::link_settings::StereoLinkSettings>,
        _inputs: &[([u16; 2], bool)],
        _rack: &[crate::engine::StoredFx],
    ) -> anyhow::Result<SceneInsertReview> {
        anyhow::bail!("Insert recall unavailable")
    }
    fn guarded_scene_fx(&self) -> bool {
        false
    }
    /// The links a recall relies on, read now. A driver that answers lets a
    /// recall start again after a network fault.
    async fn scene_link_state(
        &self,
    ) -> anyhow::Result<Option<openfader_core::link_settings::SceneLinkState>> {
        Ok(None)
    }
    /// The strips that the mixer mutes and opens together with this one, read
    /// now. For drivers whose strips the recall does not close beforehand.
    async fn mute_members(&self, strip: StripId) -> anyhow::Result<Vec<StripId>> {
        Ok(vec![strip])
    }
    /// Whether somebody changed a stereo link since the recall began.
    fn scene_links_moved(&self) -> bool {
        false
    }
    /// Remember plain writes so the recall can confirm them.
    async fn log_scene_writes(&self, _on: bool) -> anyhow::Result<()> {
        Ok(())
    }
    /// Whether another client changed this setting after the recall wrote it.
    async fn scene_setting_taken(&self, _strip: StripId, _param: &str) -> bool {
        false
    }
    /// Read the remembered writes back and send lost ones again. Returns the
    /// settings (parameter ids) that are still not as written. One that the
    /// mixer only rounded, or may have, is not among them.
    async fn confirm_scene_writes(
        &self,
        _check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Vec<(Option<StripId>, String)>> {
        Ok(Vec::new())
    }
    async fn apply_reviewed_scene_fx(
        &self,
        _row: &crate::engine::StoredFx,
        _guard: &openfader_core::destinations::DestinationControl,
        _check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        anyhow::bail!("Guarded FX recall unavailable")
    }
    /// Read-only identities required to validate a full scene, even where
    /// no writable parameter depends on them for the current source.
    fn scene_strip_context(&self, _kind: StripKind) -> &'static [&'static str] {
        &[]
    }
    /// Whether a parameter is meaningful for this strip's current source.
    /// Errors reject capture; false omits a genuinely inapplicable value.
    async fn capture_param_applicable(
        &self,
        strip: StripId,
        param: &str,
    ) -> anyhow::Result<bool> {
        Ok(self
            .param_applicable_strips(param)
            .is_none_or(|strips| strips.contains(&strip.0)))
    }
    /// A saved setting that has no effect beside the others saved with it.
    /// Recall leaves it alone.
    fn scene_param_inert(
        &self,
        _params: &std::collections::HashMap<String, serde_json::Value>,
        _param: &str,
    ) -> bool {
        false
    }
    /// Fresh capture override for shared/dynamically read-only hardware fields.
    /// None keeps the existing cache/display capture path. An error omits the
    /// value rather than turning unavailable hardware state into a recall write.
    async fn capture_param_override(
        &self,
        _strip: StripId,
        _param: &str,
    ) -> Option<anyhow::Result<ParamValue>> {
        None
    }
    /// Optional local-scene recall group override. Console send numbering and
    /// contributed IDs need not follow the historical bus/FX catalogue split.
    /// Unspecified IDs retain the engine's legacy classification.
    fn param_recall_group(&self, _param: &str) -> Option<&'static str> {
        None
    }
    /// Fit a scene saved on another model of this family. None means every
    /// saved setting must match the connected mixer.
    async fn fit_scene(
        &self,
        _scene: &crate::engine::StoredScene,
        _scope: Option<&crate::engine::RecallScope>,
        _topo: &[openfader_core::StripFamily],
    ) -> anyhow::Result<Option<FittedScene>> {
        Ok(None)
    }
    async fn snapshot(&self) -> anyhow::Result<MixerSnapshot>;
    async fn recall(&self, snapshot: &MixerSnapshot) -> anyhow::Result<()>;
    /// Parse provider-owned scene input routes; unsupported drivers return none.
    fn scene_input_routes(
        &self,
        _routing: &[crate::engine::StoredRoute],
        _strips: &[crate::engine::StoredStrip],
        _topo: &[openfader_core::StripFamily],
    ) -> anyhow::Result<Option<std::collections::BTreeMap<u16, Vec<SceneRouteChange>>>> {
        Ok(None)
    }
    fn scene_input_route_target(&self, _target: &str) -> bool {
        false
    }
    /// A route that decides which preamp a strip plays. A recall sets it
    /// before the gains. An empty target is a strip's own source.
    fn scene_route_feeds_preamp(&self, _target: &str) -> bool {
        false
    }
    /// The mixer tells every client when somebody changes a setting. False
    /// when the engine has to read to notice.
    fn reports_changes(&self) -> bool {
        true
    }
    /// Levels can be read and then moved in small steps, so a recall can take
    /// a chosen time.
    fn fades_scene_levels(&self) -> bool {
        false
    }
    /// A recall can take longer than usual, because a fader that somebody moves
    /// meanwhile can be told from a step of the fade.
    fn follows_hands(&self) -> bool {
        self.fades_scene_levels() && self.reports_changes()
    }
    /// Read every saved setting before the recall and write only those that
    /// differ. For a driver that confirms each write with a read of its own.
    fn scene_reads_first(&self) -> bool {
        false
    }
    /// The physical preamp that a saved strip played. Strips with the same one
    /// share its gain and phantom power.
    fn scene_shared_preamp(&self, _params: &std::collections::HashMap<String, serde_json::Value>) -> Option<i64> {
        None
    }
    /// How many stereo pairs of strips, or routes, a recall may write at the
    /// same time.
    fn scene_strips_at_once(&self) -> usize {
        1
    }
    /// Whether it takes the input sources of several strips at the same time.
    fn scene_sources_together(&self) -> bool {
        false
    }
    /// Routes with the same group can move each other. A recall sets them one
    /// after the other.
    fn scene_route_group<'a>(&self, target: &'a str) -> &'a str {
        target
    }

    // ---- Native library and files ----
    fn scene_file_codec(&self) -> Option<SceneFileCodec> {
        None
    }
    /// Additional file types that have no live capture or comparison path.
    fn offline_scene_codecs(&self) -> &'static [SceneFileCodec] {
        &[]
    }
    /// Optional live source for the provider's offline document codec.
    /// The caller cannot choose a network endpoint, a node or a saved slot.
    fn scene_file_capture_available(&self) -> bool {
        false
    }
    async fn capture_scene_file(
        &self,
        _check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<String> {
        anyhow::bail!("Current mix scene export is unavailable")
    }
    fn file_transfer(&self) -> bool;
    async fn snapshot_history(
        &self,
        cursor: Option<&openfader_core::snapshot_history::SnapshotCursor>,
    ) -> openfader_core::snapshot_history::SnapshotHistoryBatch;
    async fn subscribe_snapshot_history(&self) -> Option<tokio::sync::watch::Receiver<u64>>;
    fn native_library(&self) -> Option<serde_json::Value>;
    async fn native_library_action(
        &self,
        action: &serde_json::Value,
        expected: &serde_json::Value,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<serde_json::Value>;
    /// Read-only native desk snapshot view (see
    /// [`MixerDriver::native_snapshots`]):
    /// `None` = the driver does not model native slots (honest
    /// `unsupported`, never faked). Sync lock-local read, no I/O.
    fn native_snapshots(&self) -> Option<openfader_core::NativeSnapshots>;
    async fn download_file(&self, filename: &str) -> anyhow::Result<Vec<u8>>;
    async fn upload_file(&self, filename: &str, data: &[u8], file_type: u32) -> anyhow::Result<()>;

    // ---- Recording and soundcheck ----
    async fn recorder_descriptor(&self) -> anyhow::Result<Option<RecorderDescriptor>> {
        Ok(None)
    }
    /// Build a fresh provider-owned soundcheck profile, or None when unsupported.
    async fn soundcheck_profile(&self) -> anyhow::Result<Option<SoundcheckProfile>> {
        Ok(None)
    }
    /// Whether [`Self::insert_route`] can send channels through the computer.
    fn routes_inserts(&self) -> bool {
        false
    }
    /// How the channels with the source of capture lane `capture` can hear a
    /// return instead, from a fresh readback. It is not one of `taken`.
    async fn insert_route(
        &self,
        _capture: usize,
        _taken: &[usize],
    ) -> anyhow::Result<InsertRoute> {
        anyhow::bail!("This mixer cannot be switched to the plugins from here.")
    }
    /// A provider may pin the confirmed input state after switching routes,
    /// then revalidate it without network traffic while output is active.
    async fn check_soundcheck_playback(
        &self,
        _driver_state: &mut serde_json::Value,
        _fresh: bool,
    ) -> anyhow::Result<()> {
        Ok(())
    }
    /// Read a provider-owned soundcheck route using its opaque guard state.
    async fn soundcheck_route_read(
        &self,
        _key: &str,
        _driver_state: &serde_json::Value,
        _check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<i32> {
        anyhow::bail!("soundcheck routing unsupported")
    }
    /// Compare and write a route, returning the updated opaque guard state.
    async fn soundcheck_route_write(
        &self,
        _key: &str,
        _driver_state: &serde_json::Value,
        _expected: i32,
        _desired: i32,
        _check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<serde_json::Value> {
        anyhow::bail!("soundcheck routing unsupported")
    }
    /// Fresh provider-owned soundcheck preflight, or None when unsupported.
    async fn soundcheck_readback(&self) -> anyhow::Result<Option<serde_json::Value>> {
        Ok(None)
    }

    // ---- Meters and spectrum ----
    fn meter_taps(&self) -> &'static [&'static str];
    fn poll_meters(&self) -> MeterFrame;
    fn poll_spectrum(&self) -> Vec<openfader_core::AudioSpectrum>;
    /// Fresh complete RTA inventory; None means unsupported.
    async fn read_rta_settings(
        &self,
    ) -> anyhow::Result<Option<Vec<openfader_core::destinations::DestinationControl>>>;
    async fn set_spectrum_target(&self, owner: &str, strip: Option<StripId>) -> anyhow::Result<()>;
    async fn select_spectrum(
        &self,
        owner: &str,
        strip: Option<StripId>,
        action: openfader_core::rta::SpectrumAction,
        authorize: openfader_core::rta::SpectrumAuthorization,
    ) -> anyhow::Result<Option<openfader_core::rta::SpectrumSelection>> {
        anyhow::ensure!(
            matches!(action, openfader_core::rta::SpectrumAction::Follow) && authorize(),
            "Analyzer unavailable"
        );
        self.set_spectrum_target(owner, strip).await?;
        Ok(None)
    }
    fn feedback_spectrum_eligible(&self, _frame: &openfader_core::AudioSpectrum) -> bool {
        true
    }
    async fn refresh_streams(&self) -> anyhow::Result<()>;
    fn telemetry_timestamps(
        &self,
    ) -> Option<(Option<std::time::Instant>, Option<std::time::Instant>)>;
    async fn subscribe_meters(
        &self,
    ) -> anyhow::Result<tokio::sync::broadcast::Receiver<MeterFrame>>;
    /// Explicit slot-to-return associations. Other return strips, such as
    /// stereo aux inputs, cannot be inferred from the strip kind alone.
    fn fx_return_meters(&self) -> BTreeMap<u8, FxReturnMeter> {
        BTreeMap::new()
    }
    /// Per-strip meter taps behind the `taps` frames (`None` = synthesize
    /// from `poll_meters`, like hardware does).
    fn poll_taps(&self) -> Option<Vec<TapLevels>> {
        None
    }
    /// Serves gate/comp GR over the `gate_gr`/`comp_gr` param path.
    fn output_meter_targets(&self) -> Vec<String>;
    fn poll_output_meters(&self) -> Option<openfader_core::OutputMeterSnapshot>;
    fn poll_dynamics_meters(&self) -> Option<Vec<openfader_core::DynamicsMeterFrame>>;
    fn dynamics_meter_channels(&self) -> Option<Vec<u16>>;
    fn dyn_gr(&self) -> bool {
        false
    }
    /// Needs an explicit `subscribe_meters` kick after connect (the meter
    /// blob cache stays silent without it).
    fn wants_meter_subscribe(&self) -> bool {
        false
    }
    /// Explicit demo visualization, never a provider's audio-frequency feed.
    fn demo_spectrum(&self, _ch: usize) -> Option<Vec<f32>> {
        None
    }
    /// Strip count behind GR broadcast.
    fn gr_channel_count(&self) -> usize {
        self.strip_count()
    }

    // ---- Console controls ----
    /// Which destination controls are the monitor, the talkback and the
    /// oscillator of this mixer.
    fn monitor_page(&self) -> openfader_core::shared_controls::MonitorPage {
        Default::default()
    }
    /// Changing a control of this target changes settings of many strips.
    fn control_changes_strips(&self, _target: &str) -> bool {
        false
    }
    fn console_controls_capability(
        &self,
    ) -> openfader_core::console_controls::ConsoleControlsCapability;
    async fn console_controls_node(
        &self,
        path: &str,
    ) -> anyhow::Result<openfader_core::console_controls::ConsoleControlNode>;
    async fn console_control_write(
        &self,
        request: &openfader_core::console_controls::ConsoleControlWrite,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<openfader_core::console_controls::ConsoleControlResult>;
}

/// Implement [`DynDriver`] for one concrete driver: forward the whole
/// [`MixerDriver`] surface (fully-qualified calls dodge inherent-method
/// shadowing, some drivers expose native same-named methods with
/// different signatures) plus the driver-specific `$ext` items. Emitted as
/// a single `#[async_trait]` impl so the attribute sees every `async fn`.
macro_rules! impl_dyn_driver {
    // A driver that keeps its connection in a session slot.
    ($t:ty, session { $($ext:item)* }) => {
        impl_dyn_driver!($t {
            async fn control_health(&self) -> anyhow::Result<()> { self.session.check_health() }
            fn session_identity(&self) -> Option<openfader_core::MixerIdentity> { self.session.identity() }
            async fn read_identity(&self) -> anyhow::Result<openfader_core::MixerIdentity> {
                self.session.read_identity().await
            }
            fn can_be_checked(&self) -> bool { true }
            async fn connect_read_only(&self, addr: &str) -> anyhow::Result<Arc<openfader_transport::read_only::Traffic>> {
                self.session.connect(addr, openfader_transport::read_only::Access::ReadOnly).await
            }
            fn hold_writes(&self, hold: bool) { self.session.hold_writes(hold); }
            fn connection_ended(&self) -> bool { self.session.ended() }
            fn silent_for(&self) -> std::time::Duration { self.session.silent_for() }
            fn is_hardware(&self) -> bool { true }
            $($ext)*
        });
    };
    ($t:ty { $($ext:item)* }) => {
        impl_dyn_driver!(@forward $t { $($ext)* } sync {
            // ---- Identity and connection ----
            name() -> &'static str;
            lan_capabilities() -> Option<openfader_core::lan::LanCapabilities>;

            // ---- Polling and readback proof ----
            subscribe_updates() -> Option<tokio::sync::broadcast::Receiver<ParamUpdate>>;

            // ---- Strips and parameter catalogue ----
            channel_count() -> usize;
            strip_count() -> usize;
            topology() -> Vec<StripFamily>;
            connected_inputs() -> Option<usize>;
            metered_strips(family: &StripFamily) -> usize;
            input_level(family: &StripFamily) -> bool;
            stereo_pairs() -> Vec<[u16; 2]>;
            capabilities() -> &'static [&'static str];
            param_defs() -> &'static [ParamDef];
            param_range_overrides() -> &'static [(&'static str, f32, f32)];
            param_kind_ranges() -> &'static [openfader_core::params::ParamKindRange];
            param_presentations() -> &'static [openfader_core::params::ParamPresentation];
            param_label_overrides() -> Vec<(&'static str, String)>;
            param_swatches(param: &str) -> &'static [openfader_core::params::ParamSwatch];
            param_symbols(param: &str) -> &'static [openfader_core::params::ParamSymbol];
            param_text_rules(param: &str) -> Option<openfader_core::params::ParamTextRules>;
            param_numeric_display(param: &str) -> Option<(f32, f32, &'static str)>;
            bus_count() -> u8;

            // ---- Stereo links ----
            output_relationships() -> Vec<openfader_core::output_relationships::OutputRelationship>;

            // ---- Channel processing ----
            legacy_native_processor_required(field: &str, value: &ParamValue) -> anyhow::Result<Option<openfader_core::native_processor::NativeProcessorDomain>>;
            validate_native_processors(snapshot: &openfader_core::native_processor::NativeProcessorSnapshot) -> anyhow::Result<()>;
            factory_processor_presets() -> Vec<serde_json::Value>;
            input_processor_guard() -> bool;
            channel_processing_guard() -> bool;

            // ---- Sends and mixes ----
            fader_law() -> Option<openfader_core::FaderLaw>;
            send_level_position(db: f32) -> anyhow::Result<f32>;
            destination_controls() -> Vec<openfader_core::destinations::DestinationControl>;

            // ---- Groups ----
            subgroup_count() -> u8;
            mute_group_count() -> u8;

            // ---- FX ----
            factory_fx_presets() -> Vec<openfader_core::fx::FxFactoryPreset>;
            fx_reset_targets() -> Vec<String>;

            // ---- Native library and files ----
            file_transfer() -> bool;
            native_library() -> Option<serde_json::Value>;
            native_snapshots() -> Option<openfader_core::NativeSnapshots>;

            // ---- Meters and spectrum ----
            meter_taps() -> &'static [&'static str];
            poll_meters() -> MeterFrame;
            poll_spectrum() -> Vec<openfader_core::AudioSpectrum>;
            telemetry_timestamps() -> Option<(Option<std::time::Instant>, Option<std::time::Instant>)>;
            output_meter_targets() -> Vec<String>;
            poll_output_meters() -> Option<openfader_core::OutputMeterSnapshot>;
            poll_dynamics_meters() -> Option<Vec<openfader_core::DynamicsMeterFrame>>;
            dynamics_meter_channels() -> Option<Vec<u16>>;

            // ---- Console controls ----
            console_controls_capability() -> openfader_core::console_controls::ConsoleControlsCapability;
        } async {
            // ---- Identity and connection ----
            mixer_name(action: &openfader_core::mixer_name::Action, authorize: &(dyn Fn() -> bool + Send + Sync)) -> openfader_core::mixer_name::Receipt;
            read_lan() -> anyhow::Result<openfader_core::lan::LanSnapshot>;
            write_lan(expected: openfader_core::lan::LanSnapshot, desired: openfader_core::lan::LanConfiguration, authorize: &(dyn Fn() -> bool + Send + Sync), apply_requested: bool) -> Result<openfader_core::lan::LanWriteResult, openfader_core::lan::LanWriteError>;
            connect(addr: &str) -> anyhow::Result<()>;
            disconnect() -> anyhow::Result<()>;
            query_info() -> anyhow::Result<MixerInfo>;

            // ---- Parameter reads and writes ----
            get_param(strip: StripId, param: &str) -> anyhow::Result<ParamValue>;

            // ---- Levels, mutes and names ----
            set_fader(strip: StripId, value: f32) -> anyhow::Result<()>;
            get_fader(strip: StripId) -> anyhow::Result<f32>;
            set_mute(strip: StripId, muted: bool) -> anyhow::Result<()>;
            get_mute(strip: StripId) -> anyhow::Result<bool>;
            set_name(strip: StripId, name: &str) -> anyhow::Result<()>;
            get_name(strip: StripId) -> anyhow::Result<String>;
            set_bus_fader(bus: u8, value: f32) -> anyhow::Result<()>;
            get_bus_fader(bus: u8) -> anyhow::Result<f32>;
            set_bus_mute(bus: u8, muted: bool) -> anyhow::Result<()>;
            get_bus_mute(bus: u8) -> anyhow::Result<bool>;
            set_main_fader(value: f32) -> anyhow::Result<()>;
            get_main_fader() -> anyhow::Result<f32>;
            set_main_mute(muted: bool) -> anyhow::Result<()>;
            get_main_mute() -> anyhow::Result<bool>;

            // ---- Stereo links ----
            control_members(strip: StripId, param: &str) -> anyhow::Result<Vec<StripId>>;
            set_stereo_link(source: StripId, linked: bool) -> anyhow::Result<Vec<(StripId, String, ParamValue)>>;
            set_output_link_guarded(target: &str, control: &str, value: f32, expected: f32, snapshot: &[openfader_core::destinations::DestinationControl], context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<openfader_core::destinations::DestinationControl>;
            set_output_master_guarded(target: &str, control: &str, value: f32, relationship: Option<&openfader_core::output_relationships::OutputRelationship>, context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<bool>;
            read_link_settings() -> anyhow::Result<Option<openfader_core::link_settings::StereoLinkSettings>>;

            // ---- Channel processing ----
            capture_native_processors(check: openfader_core::native_library::Check<'_>) -> anyhow::Result<Option<openfader_core::native_processor::NativeProcessorSnapshot>>;
            revalidate_captured_native_processors(snapshot: &openfader_core::native_processor::NativeProcessorSnapshot, check: openfader_core::native_library::Check<'_>) -> anyhow::Result<()>;
            preflight_native_processors(snapshot: &openfader_core::native_processor::NativeProcessorSnapshot, check: openfader_core::native_library::Check<'_>) -> anyhow::Result<()>;
            recall_native_processors(snapshot: &openfader_core::native_processor::NativeProcessorSnapshot, check: openfader_core::native_library::Check<'_>) -> anyhow::Result<()>;
            input_processor(strip: StripId, processor: &str, write: Option<(&str, ParamValue)>, expected: Option<&serde_json::Value>, check: openfader_core::input_processors::RecallCheck<'_>) -> anyhow::Result<serde_json::Value>;
            read_automix_settings() -> anyhow::Result<Option<[bool; 4]>>;

            // ---- Sends and mixes ----
            set_destination_control_guarded(target: &str, control: &str, value: f32, expected: f32, snapshot: &[openfader_core::destinations::DestinationControl]) -> anyhow::Result<Option<openfader_core::destinations::DestinationControl>>;
            set_destination_control(target: &str, control: &str, value: f32, expected: f32) -> anyhow::Result<()>;

            // ---- Groups ----
            set_subgroup_fader(group: u8, value: f32) -> anyhow::Result<()>;
            get_subgroup_fader(group: u8) -> anyhow::Result<f32>;
            set_subgroup_mute(group: u8, muted: bool) -> anyhow::Result<()>;
            get_subgroup_mute(group: u8) -> anyhow::Result<bool>;
            set_subgroup_assign(ch: StripId, group: u8, member: bool) -> anyhow::Result<()>;
            get_subgroup_assign(ch: StripId, group: u8) -> anyhow::Result<bool>;
            set_mute_group(group: u8, muted: bool) -> anyhow::Result<()>;
            get_mute_group_name(group: u8) -> anyhow::Result<String>;
            get_mute_group(group: u8) -> anyhow::Result<bool>;
            set_mute_group_assign(ch: StripId, group: u8, member: bool) -> anyhow::Result<()>;
            get_mute_group_assign(ch: StripId, group: u8) -> anyhow::Result<bool>;

            // ---- Solo and monitoring ----
            read_monitor_settings() -> anyhow::Result<Option<Vec<openfader_core::destinations::DestinationControl>>>;
            set_target_solo(target: &str, control: &str, value: f32, expected: f32, snapshot: &[openfader_core::destinations::DestinationControl], context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<openfader_core::destinations::DestinationControl>;
            set_solo(strip: StripId, soloed: bool) -> anyhow::Result<()>;
            get_solo(strip: StripId) -> anyhow::Result<bool>;

            // ---- Input routing ----
            set_routing_control_guarded(target: &str, control: &str, value: f32, expected: f32, snapshot: &[openfader_core::destinations::DestinationControl], context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<openfader_core::destinations::DestinationControl>;

            // ---- Output routing and processing ----
            read_output_geq(target: &str) -> anyhow::Result<Option<Vec<openfader_core::destinations::DestinationControl>>>;
            read_output_taps() -> anyhow::Result<Option<Vec<openfader_core::routing::OutputTapState>>>;
            set_output_tap_guarded(desired: &openfader_core::routing::OutputTapState, expected: f32, snapshot: &[openfader_core::destinations::DestinationControl], context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<openfader_core::destinations::DestinationControl>;
            set_output_processor_guarded(target: &str, control: &str, value: f32, expected: f32, snapshot: &[openfader_core::destinations::DestinationControl], context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<Option<openfader_core::destinations::DestinationControl>>;

            // ---- FX ----
            reset_fx_guarded(target: &str, snapshot: &[openfader_core::destinations::DestinationControl], context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<()>;
            apply_fx_preset_guarded(target: &str, values: &openfader_core::fx::FxPresetValues, snapshot: &[openfader_core::destinations::DestinationControl], context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<()>;
            set_fx_control_guarded(target: &str, control: &str, value: f32, expected: f32, snapshot: &[openfader_core::destinations::DestinationControl], context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<openfader_core::destinations::DestinationControl>;
            get_fx_param(slot: u8, param: u8) -> anyhow::Result<f32>;

            // ---- Scenes ----
            snapshot() -> anyhow::Result<MixerSnapshot>;
            recall(snapshot: &MixerSnapshot) -> anyhow::Result<()>;

            // ---- Native library and files ----
            snapshot_history(cursor: Option<&openfader_core::snapshot_history::SnapshotCursor>) -> openfader_core::snapshot_history::SnapshotHistoryBatch;
            subscribe_snapshot_history() -> Option<tokio::sync::watch::Receiver<u64>>;
            native_library_action(action: &serde_json::Value, expected: &serde_json::Value, check: openfader_core::native_library::Check<'_>) -> anyhow::Result<serde_json::Value>;
            download_file(filename: &str) -> anyhow::Result<Vec<u8>>;
            upload_file(filename: &str, data: &[u8], file_type: u32) -> anyhow::Result<()>;

            // ---- Meters and spectrum ----
            read_rta_settings() -> anyhow::Result<Option<Vec<openfader_core::destinations::DestinationControl>>>;
            set_spectrum_target(owner: &str, strip: Option<StripId>) -> anyhow::Result<()>;
            refresh_streams() -> anyhow::Result<()>;
            subscribe_meters() -> anyhow::Result<tokio::sync::broadcast::Receiver<MeterFrame>>;

            // ---- Console controls ----
            console_controls_node(path: &str) -> anyhow::Result<openfader_core::console_controls::ConsoleControlNode>;
            console_control_write(request: &openfader_core::console_controls::ConsoleControlWrite, check: openfader_core::native_library::Check<'_>) -> anyhow::Result<openfader_core::console_controls::ConsoleControlResult>;
        });
    };
    (@forward $t:ty { $($ext:item)* }
        sync { $($f:ident($($a:ident: $at:ty),*) -> $r:ty;)* }
        async { $($af:ident($($aa:ident: $aat:ty),*) -> $ar:ty;)* }) => {
        #[async_trait::async_trait]
        impl DynDriver for $t {
            $(fn $f(&self $(, $a: $at)*) -> $r {
                MixerDriver::$f(self $(, $a)*)
            })*
            $(async fn $af(&self $(, $aa: $aat)*) -> $ar {
                MixerDriver::$af(self $(, $aa)*).await
            })*
            async fn set_param(&self, strip: StripId, param: &str, value: ParamValue) -> anyhow::Result<()> {
                anyhow::ensure!(
                    param != "link" || !DynDriver::guarded_link_writes(self),
                    "Review the stereo pair before changing its link"
                );
                MixerDriver::set_param(self, strip, param, value).await
            }
            $($ext)*
        }
    };
}

pub(super) use impl_dyn_driver;
