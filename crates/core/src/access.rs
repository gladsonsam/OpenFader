//! Access roles: per-strip allow/deny + fader caps, enforced in a wrapper.
//!
//! [`Role`]s: [`Role::Admin`] and [`Role::Engineer`] have full mix access
//! (distinct types today for audit/UI gating; same enforcement), while
//! [`Role::Musician`] is restricted to an allow-list of strips, may not
//! touch main LR or recall scenes, and may not rename. Their sends use the
//! mixer's full range. Strip faders, which set the main mix, need their own
//! right ([`Policy::with_main_faders`]) and are then capped at
//! [`MUSICIAN_MAX_DB`] on the connected mixer's own scale. The master level
//! and mute of a mix that is their own ([`Policy::with_own_mixes`]) are free;
//! the channels that feed it are then closed, as they sound in every mix.
//!
//! Enforcement lives in [`CheckedDriver`], which wraps any
//! [`MixerDriver`] and rejects disallowed writes with an error. Reads are
//! never blocked.

use std::collections::HashSet;

use crate::{MixerDriver, MixerInfo, MixerSnapshot, ParamValue, StripId};

/// Main mix ceiling for [`Role::Musician`], on strip faders. Sends have none.
pub const MUSICIAN_MAX_DB: f32 = -10.0;

/// Canonical v2 sends and the v1 aux/FX ids in the shared parameter catalogue.
pub fn send_field(field: &str) -> Option<(&str, u16, &str)> {
    let (head, leaf) = field.split_once('_')?;
    let family = ["send", "aux", "fx"]
        .into_iter()
        .find(|&prefix| head.starts_with(prefix))?;
    let number = head[family.len()..].parse().ok()?;
    let recognized = match family {
        "send" => matches!(
            leaf,
            "level" | "mute" | "pan" | "tap" | "grpon" | "on" | "pre"
        ),
        "aux" | "fx" => matches!(leaf, "level" | "mute" | "pan"),
        _ => false,
    };
    (number != 0 && recognized).then_some((family, number, leaf))
}

/// The strip fader position a write asks for, which the role limit applies to.
/// A send level only has to be a number: the driver knows its range.
pub fn fader_level(field: &str, value: &ParamValue) -> anyhow::Result<Option<f32>> {
    let send = matches!(send_field(field), Some((_, _, "level")));
    if !send && field != "fader" {
        return Ok(None);
    }
    let ParamValue::Float(level) = *value else {
        anyhow::bail!("level must be numeric");
    };
    anyhow::ensure!(level.is_finite(), "level must be finite");
    if send {
        return Ok(None);
    }
    crate::validate_fader(level).map(Some)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Admin,
    Engineer,
    Musician,
}

/// Enforced access policy for one operator.
#[derive(Clone, Debug)]
pub struct Policy {
    pub role: Role,
    /// `None` = all strips allowed; `Some(set)` = allow-list of strip ids.
    pub allowed_strips: Option<HashSet<u16>>,
    pub allow_main: bool,
    /// Move the faders of allowed strips, which sets the main mix. Sends and
    /// mutes do not need it.
    pub allow_main_faders: bool,
    pub allow_rename: bool,
    pub allow_recall: bool,
    /// Desk file upload (scenes/shows to the desk). Reads (download) are
    /// never blocked; only the mutating upload is gated.
    pub allow_files: bool,
    /// Highest strip fader position; sends are not limited. `None` until a
    /// mixer gives the position of the role's limit; every fader change is
    /// refused meanwhile.
    pub max_fader: Option<f32>,
    /// Mix buses whose level and mute are open without `allow_main`. Nothing
    /// else of these buses is. With one, only sends and permitted faders of
    /// the allowed strips are open; see [`Self::allow_channel`].
    pub own_mixes: HashSet<u16>,
    /// Mixes and effects that have no strip on this mixer and may be fed, by
    /// the key of the send destination.
    pub destinations: HashSet<String>,
    /// Those of `destinations` that are an own mix, as in `own_mixes`.
    pub own_destinations: HashSet<String>,
}

impl Policy {
    pub fn admin() -> Self {
        Self {
            role: Role::Admin,
            allowed_strips: None,
            allow_main: true,
            allow_main_faders: true,
            allow_rename: true,
            allow_recall: true,
            allow_files: true,
            max_fader: Some(1.0),
            own_mixes: HashSet::new(),
            destinations: HashSet::new(),
            own_destinations: HashSet::new(),
        }
    }

    /// Full mix access today (same enforcement as admin); a distinct role
    /// so UIs/audit trails can tell operators apart later.
    pub fn engineer() -> Self {
        Self {
            role: Role::Engineer,
            ..Self::admin()
        }
    }

    pub fn musician(allowed: impl IntoIterator<Item = u16>) -> Self {
        Self {
            role: Role::Musician,
            allowed_strips: Some(allowed.into_iter().collect()),
            allow_main: false,
            allow_main_faders: false,
            allow_rename: false,
            allow_recall: false,
            allow_files: false,
            max_fader: None,
            own_mixes: HashSet::new(),
            destinations: HashSet::new(),
            own_destinations: HashSet::new(),
        }
    }

    /// Allow or refuse moving the allowed strips' faders.
    pub fn with_main_faders(mut self, allowed: bool) -> Self {
        self.allow_main_faders = allowed;
        self
    }

    /// Open the level and mute of these mix buses.
    pub fn with_own_mixes(mut self, buses: impl IntoIterator<Item = u16>) -> Self {
        self.own_mixes = buses.into_iter().collect();
        self
    }

    /// Allow feeding these destinations without a strip. With `true` it is an
    /// own mix, whose level and mute are open too.
    pub fn with_destinations(mut self, given: impl IntoIterator<Item = (String, bool)>) -> Self {
        for (key, own) in given {
            if own {
                self.own_destinations.insert(key.clone());
            }
            self.destinations.insert(key);
        }
        self
    }

    /// Whether every one of these destinations without a strip may be fed.
    pub fn feeds(&self, keys: &[String]) -> bool {
        !keys.is_empty() && keys.iter().all(|key| self.destinations.contains(key))
    }

    /// As [`Self::owns_mixes`], for mixes without a strip.
    pub fn owns_destinations(&self, keys: &[String]) -> bool {
        !keys.is_empty() && keys.iter().all(|key| self.own_destinations.contains(key))
    }

    /// Whether every one of `buses` is an own mix. A write to a linked pair
    /// changes both, so both have to be.
    pub fn owns_mixes(&self, buses: &[StripId]) -> bool {
        !buses.is_empty() && buses.iter().all(|bus| self.own_mixes.contains(&bus.0))
    }

    /// Level (`Some`) or mute (`None`) of a mix bus and all that moves with it.
    pub fn allow_mix_master(&self, buses: &[StripId], level: Option<f32>) -> anyhow::Result<()> {
        if self.owns_mixes(buses) {
            return Ok(());
        }
        match level {
            Some(level) => self.allow_master_fader(level)?,
            None => self.allow_master_mute()?,
        }
        for bus in buses {
            match level {
                Some(level) => self.allow_fader(*bus, level)?,
                None => self.allow_mute(*bus)?,
            }
        }
        Ok(())
    }

    /// Place the role's fader limit on one mixer's scale. Strip faders and
    /// sends share that scale in every driver.
    pub fn with_level_limit(mut self, position: impl FnOnce(f32) -> anyhow::Result<f32>) -> Self {
        if self.role == Role::Musician {
            self.max_fader = position(MUSICIAN_MAX_DB)
                .and_then(crate::validate_fader)
                .ok();
        }
        self
    }

    fn check_level(&self, value: f32) -> anyhow::Result<()> {
        let Some(cap) = self.max_fader else {
            anyhow::bail!(
                "role {:?}: this mixer has no known level scale, so faders cannot be changed",
                self.role
            );
        };
        anyhow::ensure!(
            value <= cap,
            "role {:?}: fader {value} exceeds cap {cap}",
            self.role
        );
        Ok(())
    }

    /// Pre-write check for strip-targeted commands (`fader`/`mute`/`param`).
    ///
    /// The engine (`openfader-engine`) calls these per connected client so one
    /// session can host several roles; [`CheckedDriver`] uses the same paths.
    /// Reads are never blocked.
    pub fn allow_strip(&self, strip: StripId) -> anyhow::Result<()> {
        if let Some(allowed) = &self.allowed_strips {
            if !allowed.contains(&strip.0) {
                anyhow::bail!("role {:?}: strip {} not allowed", self.role, strip.0);
            }
        }
        Ok(())
    }

    /// What a channel is in itself, such as mute, gain, EQ and its input,
    /// is heard in every mix. Who was given a mix of their own changes that
    /// mix only.
    pub fn allow_channel(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.role != Role::Musician
                || self.own_mixes.is_empty() && self.own_destinations.is_empty(),
            "role {:?}: only the levels of the own mix can be changed",
            self.role
        );
        Ok(())
    }

    /// Which input feeds a channel is the wiring of the whole stage.
    pub fn allow_patch(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.role != Role::Musician,
            "role {:?}: choosing inputs is blocked",
            self.role
        );
        Ok(())
    }

    /// Any change to the strip itself. For its sends and its fader see
    /// [`Self::allow_source`].
    pub fn allow_direct_edit(
        &self,
        strip: StripId,
        topology: impl FnOnce() -> Vec<crate::StripFamily>,
    ) -> anyhow::Result<()> {
        self.allow_source(strip, topology)?;
        self.allow_channel()
    }

    /// Being allowed to feed a destination does not grant access to the
    /// master itself. Resolve direct controls against the live topology,
    /// including when a master is addressed via an ordinary strip command.
    pub fn allow_source(
        &self,
        strip: StripId,
        topology: impl FnOnce() -> Vec<crate::StripFamily>,
    ) -> anyhow::Result<()> {
        self.allow_strip(strip)?;
        if !self.allow_main {
            let families = topology();
            let kind = families
                .iter()
                .find(|family| family.contains(usize::from(strip.0)))
                .map(|family| family.kind);
            if !matches!(kind, Some(crate::StripKind::In | crate::StripKind::Ret)) {
                self.allow_master()?;
            }
        }
        Ok(())
    }

    /// Whether anything of the strip in the main mix is open: its mute or its
    /// fader. Each write is still checked by [`Self::allow_mute`] or
    /// [`Self::allow_fader`].
    pub fn allow_main_mix(
        &self,
        strip: StripId,
        topology: impl FnOnce() -> Vec<crate::StripFamily>,
    ) -> anyhow::Result<()> {
        self.allow_source(strip, topology)?;
        if self.allow_main_faders {
            return Ok(());
        }
        self.allow_channel()
    }

    pub fn allow_fader(&self, strip: StripId, value: f32) -> anyhow::Result<()> {
        self.allow_strip(strip)?;
        anyhow::ensure!(
            self.allow_main_faders,
            "role {:?}: main mix faders are locked",
            self.role
        );
        self.check_level(value)
    }

    /// Unmuting a strip exposes the level it already has. This needs no right
    /// to move the fader, but the level must be within the role's limit.
    pub fn allow_unmute_at(&self, strip: StripId, value: f32) -> anyhow::Result<()> {
        self.allow_mute(strip)?;
        self.check_level(value)
    }

    pub fn allow_mute(&self, strip: StripId) -> anyhow::Result<()> {
        self.allow_strip(strip)?;
        self.allow_channel()
    }

    pub fn allow_rename(&self, strip: StripId) -> anyhow::Result<()> {
        self.allow_strip(strip)?;
        if !self.allow_rename {
            anyhow::bail!("role {:?}: renaming strips not allowed", self.role);
        }
        Ok(())
    }

    pub fn allow_main(&self, value: f32) -> anyhow::Result<()> {
        if !self.allow_main {
            anyhow::bail!("role {:?}: main LR is blocked", self.role);
        }
        self.check_level(value)
    }

    /// Replacing a shared session or mutating its scene library can affect
    /// every strip, including controls outside a personal mix.
    pub fn allow_shared_change(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            matches!(self.role, Role::Admin | Role::Engineer)
                && self.allowed_strips.is_none()
                && self.allow_main
                && self.allow_recall
                && self.allow_rename
                && self.max_fader == Some(1.0),
            "role {:?}: shared mixer and library changes are blocked",
            self.role
        );
        Ok(())
    }

    pub fn allow_recall(&self) -> anyhow::Result<()> {
        if !self.allow_recall {
            anyhow::bail!("role {:?}: scene recall is blocked", self.role);
        }
        Ok(())
    }

    /// Master-section gate: mix-bus / subgroup / mute-group masters are
    /// shared mixes, so restricted roles (no `allow_main`) cannot touch
    /// them even when their own strips are allowed.
    pub fn allow_master(&self) -> anyhow::Result<()> {
        if !self.allow_main {
            anyhow::bail!("role {:?}: masters are blocked", self.role);
        }
        Ok(())
    }

    /// Master fader write (bus / subgroup): master gate plus the fader cap.
    pub fn allow_master_fader(&self, value: f32) -> anyhow::Result<()> {
        self.allow_master()?;
        self.check_level(value)
    }

    pub fn allow_master_mute(&self) -> anyhow::Result<()> {
        self.allow_master()
    }

    /// Group-membership write scoped to one strip: the strip must be
    /// allowed AND the role must hold the master gate (membership changes
    /// what the shared group masters sum).
    pub fn allow_assign(&self, strip: StripId) -> anyhow::Result<()> {
        self.allow_strip(strip)?;
        self.allow_master()
    }

    /// Desk file-upload gate (scenes/shows to the desk). Downloads are
    /// reads and are never blocked.
    pub fn allow_upload(&self) -> anyhow::Result<()> {
        if !self.allow_files {
            anyhow::bail!("role {:?}: file upload is blocked", self.role);
        }
        Ok(())
    }
}

/// [`MixerDriver`] wrapper enforcing a [`Policy`]. Reads pass through;
/// disallowed writes fail.
pub struct CheckedDriver<'a, D: MixerDriver> {
    inner: &'a D,
    policy: Policy,
}

impl<'a, D: MixerDriver> CheckedDriver<'a, D> {
    pub fn new(inner: &'a D, policy: Policy) -> Self {
        let policy = policy.with_level_limit(|db| inner.send_level_position(db));
        Self { inner, policy }
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    fn allow_native_processor_recall(
        &self,
        snapshot: &crate::native_processor::NativeProcessorSnapshot,
    ) -> anyhow::Result<()> {
        self.policy.allow_recall()?;
        let topology = self.inner.topology();
        for block in &snapshot.blocks {
            let index = crate::strip_index_for_key(&topology, &block.strip_key)
                .ok_or_else(|| anyhow::anyhow!("native processor target unavailable"))?;
            self.policy.allow_strip(StripId(u16::try_from(index)?))?;
        }
        Ok(())
    }

    async fn check_edit(
        &self,
        strip: StripId,
        field: &str,
        value: &ParamValue,
    ) -> anyhow::Result<()> {
        let level = fader_level(field, value)?;
        let check = |id| {
            if field == "fader" || send_field(field).is_some() {
                self.policy.allow_source(id, || self.inner.topology())?;
            } else {
                self.policy
                    .allow_direct_edit(id, || self.inner.topology())?;
            }
            if let Some(level) = level {
                self.policy.allow_fader(id, level)?;
            }
            match field {
                "name" => self.policy.allow_rename(id),
                "lr_assign" | "link" => self.policy.allow_assign(id),
                id_field if id_field.starts_with("dca") => self.policy.allow_assign(id),
                _ => Ok(()),
            }
        };
        check(strip)?;
        for member in self.inner.control_members(strip, field).await? {
            check(member)?;
        }
        Ok(())
    }
}

impl<D: MixerDriver + Sync> MixerDriver for CheckedDriver<'_, D> {
    fn console_controls_capability(&self) -> crate::console_controls::ConsoleControlsCapability {
        self.inner.console_controls_capability()
    }
    async fn console_controls_node(
        &self,
        path: &str,
    ) -> anyhow::Result<crate::console_controls::ConsoleControlNode> {
        self.inner.console_controls_node(path).await
    }
    async fn console_control_write(
        &self,
        request: &crate::console_controls::ConsoleControlWrite,
        check: crate::native_library::Check<'_>,
    ) -> anyhow::Result<crate::console_controls::ConsoleControlResult> {
        let allowed = || {
            check()
                && self.policy.allow_recall().is_ok()
                && self.policy.allow_main(1.).is_ok()
                && self.policy.allow_upload().is_ok()
                && (0..self.inner.strip_count()).all(|ch| {
                    let Ok(ch) = u16::try_from(ch) else {
                        return false;
                    };
                    self.policy.allow_assign(StripId(ch)).is_ok()
                        && self.policy.allow_rename(StripId(ch)).is_ok()
                        && self.policy.allow_fader(StripId(ch), 1.).is_ok()
                })
        };
        anyhow::ensure!(allowed(), "Native console edits require full mixer access");
        self.inner.console_control_write(request, &allowed).await
    }
    fn send_level_position(&self, db: f32) -> anyhow::Result<f32> {
        self.inner.send_level_position(db)
    }
    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn factory_processor_presets(&self) -> Vec<serde_json::Value> {
        self.inner.factory_processor_presets()
    }
    fn input_processor_guard(&self) -> bool {
        self.inner.input_processor_guard()
    }
    fn channel_processing_guard(&self) -> bool {
        self.inner.channel_processing_guard()
    }
    async fn input_processor(
        &self,
        strip: StripId,
        processor: &str,
        write: Option<(&str, ParamValue)>,
        expected: Option<&serde_json::Value>,
        check: crate::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<serde_json::Value> {
        self.policy
            .allow_direct_edit(strip, || self.inner.topology())?;
        for partner in self
            .inner
            .stereo_pairs()
            .into_iter()
            .find(|p| p.contains(&strip.0))
            .into_iter()
            .flatten()
        {
            self.policy.allow_strip(StripId(partner))?;
        }
        self.inner
            .input_processor(strip, processor, write, expected, check)
            .await
    }
    fn destination_controls(&self) -> Vec<crate::destinations::DestinationControl> {
        self.inner.destination_controls()
    }

    fn output_relationships(&self) -> Vec<crate::output_relationships::OutputRelationship> {
        self.inner.output_relationships()
    }

    async fn set_output_link_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[crate::destinations::DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<crate::destinations::DestinationControl> {
        self.policy.allow_master()?;
        self.inner
            .set_output_link_guarded(target, control, value, expected, snapshot, context)
            .await
    }

    async fn set_output_master_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        relationship: Option<&crate::output_relationships::OutputRelationship>,
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<bool> {
        self.policy.allow_master()?;
        if control == "fader" {
            self.policy.allow_master_fader(value)?;
        }
        self.inner
            .set_output_master_guarded(target, control, value, relationship, context)
            .await
    }

    async fn set_destination_control_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[crate::destinations::DestinationControl],
    ) -> anyhow::Result<Option<crate::destinations::DestinationControl>> {
        self.policy.allow_master()?;
        self.inner
            .set_destination_control_guarded(target, control, value, expected, snapshot)
            .await
    }

    async fn set_destination_control(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
    ) -> anyhow::Result<()> {
        self.policy.allow_master()?;
        self.inner
            .set_destination_control(target, control, value, expected)
            .await
    }

    fn legacy_native_processor_required(
        &self,
        field: &str,
        value: &crate::ParamValue,
    ) -> anyhow::Result<Option<crate::native_processor::NativeProcessorDomain>> {
        self.inner.legacy_native_processor_required(field, value)
    }
    async fn capture_native_processors(
        &self,
        check: crate::native_library::Check<'_>,
    ) -> anyhow::Result<Option<crate::native_processor::NativeProcessorSnapshot>> {
        self.inner.capture_native_processors(check).await
    }
    fn validate_native_processors(
        &self,
        snapshot: &crate::native_processor::NativeProcessorSnapshot,
    ) -> anyhow::Result<()> {
        self.inner.validate_native_processors(snapshot)
    }
    async fn revalidate_captured_native_processors(
        &self,
        snapshot: &crate::native_processor::NativeProcessorSnapshot,
        check: crate::native_library::Check<'_>,
    ) -> anyhow::Result<()> {
        self.inner
            .revalidate_captured_native_processors(snapshot, check)
            .await
    }
    async fn preflight_native_processors(
        &self,
        snapshot: &crate::native_processor::NativeProcessorSnapshot,
        check: crate::native_library::Check<'_>,
    ) -> anyhow::Result<()> {
        self.allow_native_processor_recall(snapshot)?;
        self.inner
            .preflight_native_processors(snapshot, check)
            .await
    }
    async fn recall_native_processors(
        &self,
        snapshot: &crate::native_processor::NativeProcessorSnapshot,
        check: crate::native_library::Check<'_>,
    ) -> anyhow::Result<()> {
        self.allow_native_processor_recall(snapshot)?;
        self.inner.recall_native_processors(snapshot, check).await
    }

    fn param_kind_ranges(&self) -> &'static [crate::params::ParamKindRange] {
        self.inner.param_kind_ranges()
    }

    fn channel_count(&self) -> usize {
        self.inner.channel_count()
    }

    fn topology(&self) -> Vec<crate::StripFamily> {
        self.inner.topology()
    }

    fn strip_count(&self) -> usize {
        self.inner.strip_count()
    }

    async fn disconnect(&self) -> anyhow::Result<()> {
        self.inner.disconnect().await
    }
    async fn refresh_streams(&self) -> anyhow::Result<()> {
        self.inner.refresh_streams().await
    }
    fn telemetry_timestamps(
        &self,
    ) -> Option<(Option<std::time::Instant>, Option<std::time::Instant>)> {
        self.inner.telemetry_timestamps()
    }

    async fn connect(&self, addr: &str) -> anyhow::Result<()> {
        self.inner.connect(addr).await
    }

    async fn set_fader(&self, strip: StripId, value: f32) -> anyhow::Result<()> {
        self.check_edit(strip, "fader", &ParamValue::Float(value))
            .await?;
        self.inner.set_fader(strip, value).await
    }

    async fn get_fader(&self, strip: StripId) -> anyhow::Result<f32> {
        self.inner.get_fader(strip).await
    }

    async fn set_mute(&self, strip: StripId, muted: bool) -> anyhow::Result<()> {
        self.check_edit(strip, "mute", &ParamValue::Bool(muted))
            .await?;
        self.inner.set_mute(strip, muted).await
    }

    async fn get_mute(&self, strip: StripId) -> anyhow::Result<bool> {
        self.inner.get_mute(strip).await
    }

    async fn set_name(&self, strip: StripId, name: &str) -> anyhow::Result<()> {
        self.check_edit(strip, "name", &ParamValue::Text(name.to_owned()))
            .await?;
        self.inner.set_name(strip, name).await
    }

    async fn get_name(&self, strip: StripId) -> anyhow::Result<String> {
        self.inner.get_name(strip).await
    }

    async fn set_bus_fader(&self, bus: u8, value: f32) -> anyhow::Result<()> {
        self.policy.allow_master_fader(value)?;
        self.inner.set_bus_fader(bus, value).await
    }

    async fn get_bus_fader(&self, bus: u8) -> anyhow::Result<f32> {
        self.inner.get_bus_fader(bus).await
    }

    async fn set_bus_mute(&self, bus: u8, muted: bool) -> anyhow::Result<()> {
        self.policy.allow_master_mute()?;
        self.inner.set_bus_mute(bus, muted).await
    }

    async fn get_bus_mute(&self, bus: u8) -> anyhow::Result<bool> {
        self.inner.get_bus_mute(bus).await
    }

    fn bus_count(&self) -> u8 {
        self.inner.bus_count()
    }

    fn subgroup_count(&self) -> u8 {
        self.inner.subgroup_count()
    }

    async fn set_subgroup_fader(&self, group: u8, value: f32) -> anyhow::Result<()> {
        self.policy.allow_master_fader(value)?;
        self.inner.set_subgroup_fader(group, value).await
    }

    async fn get_subgroup_fader(&self, group: u8) -> anyhow::Result<f32> {
        self.inner.get_subgroup_fader(group).await
    }

    async fn set_subgroup_mute(&self, group: u8, muted: bool) -> anyhow::Result<()> {
        self.policy.allow_master_mute()?;
        self.inner.set_subgroup_mute(group, muted).await
    }

    async fn get_subgroup_mute(&self, group: u8) -> anyhow::Result<bool> {
        self.inner.get_subgroup_mute(group).await
    }

    async fn set_subgroup_assign(
        &self,
        ch: StripId,
        group: u8,
        member: bool,
    ) -> anyhow::Result<()> {
        self.policy.allow_assign(ch)?;
        self.inner.set_subgroup_assign(ch, group, member).await
    }

    async fn get_subgroup_assign(&self, ch: StripId, group: u8) -> anyhow::Result<bool> {
        self.inner.get_subgroup_assign(ch, group).await
    }

    fn mute_group_count(&self) -> u8 {
        self.inner.mute_group_count()
    }

    async fn set_mute_group(&self, group: u8, muted: bool) -> anyhow::Result<()> {
        self.policy.allow_master_mute()?;
        self.inner.set_mute_group(group, muted).await
    }

    async fn get_mute_group_name(&self, group: u8) -> anyhow::Result<String> {
        self.inner.get_mute_group_name(group).await
    }

    async fn get_mute_group(&self, group: u8) -> anyhow::Result<bool> {
        self.inner.get_mute_group(group).await
    }

    async fn set_mute_group_assign(
        &self,
        ch: StripId,
        group: u8,
        member: bool,
    ) -> anyhow::Result<()> {
        self.policy.allow_assign(ch)?;
        self.inner.set_mute_group_assign(ch, group, member).await
    }

    async fn get_mute_group_assign(&self, ch: StripId, group: u8) -> anyhow::Result<bool> {
        self.inner.get_mute_group_assign(ch, group).await
    }

    fn file_transfer(&self) -> bool {
        self.inner.file_transfer()
    }

    async fn download_file(&self, filename: &str) -> anyhow::Result<Vec<u8>> {
        self.inner.download_file(filename).await
    }

    async fn upload_file(&self, filename: &str, data: &[u8], file_type: u32) -> anyhow::Result<()> {
        self.policy.allow_upload()?;
        self.inner.upload_file(filename, data, file_type).await
    }

    async fn set_main_fader(&self, value: f32) -> anyhow::Result<()> {
        self.policy.allow_main(value)?;
        self.inner.set_main_fader(value).await
    }

    async fn get_main_fader(&self) -> anyhow::Result<f32> {
        self.inner.get_main_fader().await
    }

    async fn set_main_mute(&self, muted: bool) -> anyhow::Result<()> {
        self.policy.allow_master_mute()?;
        self.inner.set_main_mute(muted).await
    }

    async fn get_main_mute(&self) -> anyhow::Result<bool> {
        self.inner.get_main_mute().await
    }

    async fn set_solo(&self, strip: StripId, soloed: bool) -> anyhow::Result<()> {
        self.check_edit(strip, "solo", &ParamValue::Bool(soloed))
            .await?;
        self.inner.set_solo(strip, soloed).await
    }

    async fn get_solo(&self, strip: StripId) -> anyhow::Result<bool> {
        self.inner.get_solo(strip).await
    }

    async fn set_param(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
    ) -> anyhow::Result<()> {
        self.check_edit(strip, param, &value).await?;
        self.inner.set_param(strip, param, value).await
    }

    async fn get_param(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        self.inner.get_param(strip, param).await
    }

    async fn snapshot(&self) -> anyhow::Result<MixerSnapshot> {
        self.inner.snapshot().await
    }

    async fn recall(&self, snapshot: &MixerSnapshot) -> anyhow::Result<()> {
        self.policy.allow_recall()?;
        self.inner.recall(snapshot).await
    }

    async fn query_info(&self) -> anyhow::Result<MixerInfo> {
        self.inner.query_info().await
    }

    async fn subscribe_meters(
        &self,
    ) -> anyhow::Result<tokio::sync::broadcast::Receiver<crate::MeterFrame>> {
        self.inner.subscribe_meters().await
    }

    fn output_meter_targets(&self) -> Vec<String> {
        self.inner.output_meter_targets()
    }
    fn poll_output_meters(&self) -> Option<crate::OutputMeterSnapshot> {
        self.inner.poll_output_meters()
    }
    fn poll_meters(&self) -> crate::MeterFrame {
        self.inner.poll_meters()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn musician_cap_matches_minus_10db() {
        let cap = |position: fn(f32) -> anyhow::Result<f32>| {
            Policy::musician([0])
                .with_main_faders(true)
                .with_level_limit(position)
        };
        let policy = cap(|db| Ok((db + 30.0) / 40.0));
        policy.allow_fader(StripId(0), 0.5).unwrap();
        assert!(policy.allow_fader(StripId(0), 0.51).is_err());
        assert!(cap(|_| anyhow::bail!("no scale"))
            .allow_fader(StripId(0), 0.0)
            .is_err());
    }

    #[test]
    fn policy_constructors() {
        let admin = Policy::admin();
        assert!(admin.allow_main && admin.allow_recall && admin.allow_rename);
        assert!(admin.allow_files);
        admin.allow_master().unwrap();
        admin.allow_master_fader(1.0).unwrap();
        admin.allow_upload().unwrap();
        assert_eq!(admin.max_fader, Some(1.0));
        assert!(admin.allowed_strips.is_none());

        let eng = Policy::engineer();
        assert_eq!(eng.role, Role::Engineer);
        assert!(eng.allow_main && eng.allow_recall);

        let mus = Policy::musician([0, 1]);
        assert_eq!(mus.role, Role::Musician);
        assert!(!mus.allow_main && !mus.allow_recall && !mus.allow_rename);
        assert!(!mus.allow_files);
        assert!(mus.allow_master().is_err());
        assert!(mus.allow_master_fader(0.5).is_err());
        assert!(mus.allow_master_mute().is_err());
        assert!(mus.allow_assign(StripId(0)).is_err());
        assert!(mus.allow_upload().is_err());
        assert_eq!(mus.max_fader, None);
        let allowed = mus.allowed_strips.unwrap();
        assert!(allowed.contains(&0) && allowed.contains(&1) && !allowed.contains(&5));
    }
}
