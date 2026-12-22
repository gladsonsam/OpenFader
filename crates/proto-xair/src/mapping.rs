//! Strip addressing, parameter validation, and send identifiers.
use super::*;

/// Parse an `eq{b}_{leaf}` param id into its 1-based band and leaf.
/// Bands 1..=6 parse here; the per-kind band cap (4 on channels/returns,
/// 6 on buses/main) is enforced by [`check_eq_band`] after the kind is
/// known, so out-of-range bands on a desk family error instead of
/// hitting a silent address.
pub(super) fn eq_leaf(param: &str) -> anyhow::Result<(u8, &str)> {
    let rest = param
        .strip_prefix("eq")
        .ok_or_else(|| anyhow::anyhow!("xair: not an eq param {param:?}"))?;
    let (band, leaf) = rest
        .split_once('_')
        .ok_or_else(|| anyhow::anyhow!("xair: unknown param {param:?}"))?;
    let band: u8 = band
        .parse()
        .map_err(|_| anyhow::anyhow!("xair: unknown param {param:?}"))?;
    eq::check_band_wide(band)?;
    Ok((band, leaf))
}

/// Enforce the firmware band count for one strip kind: channels and aux
/// returns carry 4 bands, buses and main LR 6 (`1..n: 4 4 6 6`).
pub(super) fn check_eq_band(kind: openfader_core::StripKind, band: u8) -> anyhow::Result<()> {
    use openfader_core::StripKind as K;
    let max = match kind {
        K::In | K::Ret => 4,
        _ => 6,
    };
    if band < 1 || band > max {
        anyhow::bail!("xair: eq band {band} out of range 1..={max} for {kind:?} strips");
    }
    Ok(())
}

pub(super) fn aux_send(param: &str) -> anyhow::Result<u8> {
    let rest = param
        .strip_prefix("aux")
        .ok_or_else(|| anyhow::anyhow!("xair: not an aux param {param:?}"))?;
    let (n, leaf) = rest
        .split_once('_')
        .ok_or_else(|| anyhow::anyhow!("xair: unknown param {param:?}"))?;
    if leaf != "level" {
        anyhow::bail!("xair: unknown param {param:?}");
    }
    let n: u8 = n
        .parse()
        .map_err(|_| anyhow::anyhow!("xair: unknown param {param:?}"))?;
    if !(1..=mix::AUX_SENDS).contains(&n) {
        anyhow::bail!("xair: unknown param {param:?}");
    }
    Ok(n)
}

/// Parse a generic `send{N}_{leaf}` param id into its send number (1..=10)
/// and leaf (`level|tap|pan|grpon|on`).
pub(super) fn generic_send(param: &str) -> anyhow::Result<(u8, &str)> {
    let rest = param
        .strip_prefix("send")
        .ok_or_else(|| anyhow::anyhow!("xair: unknown param {param:?}"))?;
    let (n, leaf) = rest
        .split_once('_')
        .ok_or_else(|| anyhow::anyhow!("xair: unknown param {param:?}"))?;
    let n: u8 = n
        .parse()
        .map_err(|_| anyhow::anyhow!("xair: unknown param {param:?}"))?;
    if !(1..=mix::AUX_SENDS + mix::FX_SENDS).contains(&n) {
        anyhow::bail!("xair: unknown param {param:?}");
    }
    if !matches!(leaf, "level" | "tap" | "pan" | "grpon" | "on") {
        anyhow::bail!("xair: unknown param {param:?}");
    }
    Ok((n, leaf))
}

pub(super) fn dca_assign(param: &str) -> anyhow::Result<u8> {
    let rest = param
        .strip_prefix("dca")
        .ok_or_else(|| anyhow::anyhow!("xair: not a dca param {param:?}"))?;
    let (n, leaf) = rest
        .split_once('_')
        .ok_or_else(|| anyhow::anyhow!("xair: unknown param {param:?}"))?;
    if leaf != "assign" {
        anyhow::bail!("xair: unknown param {param:?}");
    }
    let n: u8 = n
        .parse()
        .map_err(|_| anyhow::anyhow!("xair: unknown param {param:?}"))?;
    if !(1..=groups::DCA_GROUPS).contains(&n) {
        anyhow::bail!("xair: unknown param {param:?}");
    }
    Ok(n - 1)
}

/// Global strip index to (family kind, OSC root). Channels keep the
/// `/ch/NN` root (T3); FX returns live at `/rtn/N` (NOT `/fxrtn/N` — the
/// desk is silent there); the stereo aux input lives at `/rtn/aux` (NOT
/// `/aux/*` or `/auxin/*` — the desk is silent there, owner-rig verified
/// 2026-10-20); buses are single-digit `/bus/N` (T2); DCA strips
/// are `/dca/N` with fader/on directly underneath (no `/mix` segment).
/// Every root below is live-verified on the owner rig (FW 1.20).
pub(super) fn strip_root(strip: u16) -> anyhow::Result<(openfader_core::StripKind, String)> {
    use openfader_core::StripKind as K;
    let s = strip as usize;
    if s < 16 {
        return Ok((K::In, format!("/ch/{:02}", s + 1)));
    }
    if (16..20).contains(&s) {
        return Ok((K::Ret, format!("/rtn/{}", s - 16 + 1)));
    }
    if (20..26).contains(&s) {
        return Ok((K::Bus, format!("/bus/{}", s - 20 + 1)));
    }
    if (26..30).contains(&s) {
        return Ok((K::FxSnd, format!("/fxsend/{}", s - 26 + 1)));
    }
    if s == 30 {
        return Ok((K::Main, "/lr".to_string()));
    }
    if (31..35).contains(&s) {
        return Ok((K::Dca, format!("/dca/{}", s - 31 + 1)));
    }
    if s == 35 {
        return Ok((K::Ret, "/rtn/aux".to_string()));
    }
    anyhow::bail!("channel strip {strip} out of range 0..=35 (0-based)")
}

// Keep the engine registry and the driver's direct read/write checks in sync.
// FW 1.20 answered level, tap, grpon and odd-slot pan on all five returns.
// Aux and effect returns share a kind. Their FX paths need a family check.
fn scope_override(id: &str) -> Option<&'static [openfader_core::StripKind]> {
    use openfader_core::StripKind::{Bus, FxSnd, In, Ret};
    match id {
        "comp_key_src" => Some(&[In, Bus]),
        "dca1_assign" | "dca2_assign" | "dca3_assign" | "dca4_assign" => {
            Some(&[In, Ret, Bus, FxSnd])
        }
        _ if id.starts_with("send") => {
            let (slot, leaf) = generic_send(id).ok()?;
            (slot <= mix::AUX_SENDS
                && (matches!(leaf, "level" | "tap" | "grpon") || (leaf == "pan" && slot % 2 == 1)))
                .then_some(&[In, Ret])
        }
        _ => None,
    }
}

impl XAirDriver {
    /// Bind legacy per-channel send names to the same guarded wire path as
    /// the canonical level control. Never derive a destination in the UI.
    pub fn canonical_send_param<'a>(&self, field: &'a str) -> std::borrow::Cow<'a, str> {
        let slot = if field.starts_with("aux") {
            aux_send(field).ok()
        } else if field.starts_with("fx") {
            fx_send(field).ok().and_then(|n| mix::fx_slot(n).ok())
        } else {
            None
        };
        match slot {
            Some(n) => std::borrow::Cow::Owned(format!("send{n}_level")),
            None => std::borrow::Cow::Borrowed(field),
        }
    }

    pub fn fx_master_slot(&self, strip: StripId) -> Option<u8> {
        if !self.known_model() {
            return None;
        }
        let family = XAIR_TOPOLOGY
            .iter()
            .find(|f| f.kind == openfader_core::StripKind::FxSnd && f.contains(strip.0.into()))?;
        u8::try_from(usize::from(strip.0) - family.first + 1).ok()
    }

    /// Bind an interactive edit to the rack row that was visible at touch
    /// time. Both a type swap and an intervening mode change invalidate it.
    pub fn interactive_send_context(
        &self,
        strip: StripId,
        field: &str,
    ) -> anyhow::Result<Option<String>> {
        if !self.known_model() {
            return Ok(None);
        }
        if let Some((from, to)) = cross_fx_send(strip.0, field) {
            return self.cross_send_context(from, to).map(Some);
        }
        let slot = if matches!(field, "fader" | "mute") {
            self.fx_master_slot(strip)
        } else if field.starts_with("send") {
            generic_send(field)
                .ok()
                .and_then(|(slot, _)| slot.checked_sub(mix::AUX_SENDS))
                .filter(|&slot| slot != 0)
        } else {
            None
        };
        let Some(slot) = slot else {
            return Ok(None);
        };
        let target = self
            .fx_slot_target(slot)
            .ok_or_else(|| anyhow::anyhow!("FX destination unavailable"))?;
        let generation = self
            .connection_generation
            .load(std::sync::atomic::Ordering::Acquire);
        let revision = self.fx_send_revision(slot)?;
        Ok(Some(serde_json::to_string(&(
            target, generation, revision,
        ))?))
    }

    pub fn fx_send_master_key(&self, slot: u16) -> Option<String> {
        if !self.known_model() {
            return None;
        }
        let n = slot.checked_sub(u16::from(mix::AUX_SENDS))?;
        let key = openfader_core::strip_key("fxsnd", n);
        openfader_core::strip_index_for_key(&XAIR_TOPOLOGY, &key)?;
        Some(key)
    }

    /// X AIR Edit binds level and tap on the stereo input's FX sends.
    /// A /rtn/N response alone cannot make an effect feedback path safe.
    pub fn extra_param_families(&self, id: &str) -> &'static [&'static str] {
        if self.known_model() {
            extra_families(id)
        } else {
            &[]
        }
    }

    /// A live route proof needs an identified session. Grant individual
    /// sources only, never a processor's own return or an offline edit.
    pub fn extra_param_strips(&self, id: &str) -> Vec<StripId> {
        if !self.connected.load(std::sync::atomic::Ordering::Acquire)
            || !self.known_model()
            || extra_families(id).is_empty()
        {
            return Vec::new();
        }
        XAIR_TOPOLOGY
            .iter()
            .filter(|f| f.key == "fxret")
            .flat_map(|f| f.first..f.end())
            .map(|s| StripId(s as u16))
            .filter(|strip| cross_fx_send(strip.0, id).is_some())
            .collect()
    }

    pub fn param_scopes() -> Vec<(&'static str, &'static [openfader_core::StripKind])> {
        XAIR_CAPABILITIES
            .iter()
            .filter_map(|&id| scope_override(id).map(|kinds| (id, kinds)))
            .collect()
    }
}

fn extra_families(id: &str) -> &'static [&'static str] {
    if id.starts_with("send")
        && generic_send(id)
            .is_ok_and(|(slot, leaf)| slot > mix::AUX_SENDS && matches!(leaf, "level" | "tap"))
    {
        &["aux"]
    } else {
        &[]
    }
}

pub(super) fn aux_fx_send(strip: u16, id: &str) -> bool {
    let families = extra_families(id);
    !families.is_empty()
        && XAIR_TOPOLOGY
            .iter()
            .any(|family| families.contains(&family.key) && family.contains(usize::from(strip)))
}

pub(super) fn fx_return_slot(strip: u16) -> Option<u8> {
    let family = XAIR_TOPOLOGY
        .iter()
        .find(|f| f.key == "fxret" && f.contains(strip.into()))?;
    u8::try_from(usize::from(strip) - family.first + 1).ok()
}

pub(super) fn cross_fx_send(strip: u16, id: &str) -> Option<(u8, u8)> {
    if !id.starts_with("send") {
        return None;
    }
    let source = fx_return_slot(strip)?;
    let (slot, leaf) = generic_send(id).ok()?;
    let destination = slot.checked_sub(mix::AUX_SENDS)?;
    (destination != 0 && destination != source && matches!(leaf, "level" | "tap"))
        .then_some((source, destination))
}

/// Scope-check one catalogue id against a strip kind: out-of-scope is a
/// NON-drop-class error (the engine pre-filters its poll set by scopes, so
/// this only fires on direct misuse and must never shrink `caps`).
pub(super) fn check_scope(
    param: &str,
    kind: openfader_core::StripKind,
    strip: u16,
    known_model: bool,
) -> anyhow::Result<()> {
    let def = openfader_core::params::find(param)
        .ok_or_else(|| anyhow::anyhow!("xair: unknown param {param:?}"))?;
    if !scope_override(param).unwrap_or(def.scopes).contains(&kind)
        && !(known_model && (aux_fx_send(strip, param) || cross_fx_send(strip, param).is_some()))
    {
        anyhow::bail!("xair: {param} out of scope for {kind:?} strips");
    }
    Ok(())
}

/// Mix fader address for one strip root (`/lr` keeps its dedicated leaf;
/// DCA strips address `/dca/N/fader` directly — there is no `/mix`
/// segment there and the desk stays silent on it).
pub(super) fn strip_mix_fader(root: &str) -> String {
    if root == "/lr" {
        return addrs::MAIN_FADER.to_string();
    }
    if root.starts_with("/dca/") {
        return format!("{root}/fader");
    }
    format!("{root}/mix/fader")
}

/// Mix on/mute address for one strip root (DCA: `/dca/N/on` directly).
pub(super) fn strip_mix_on(root: &str) -> String {
    if root == "/lr" {
        return addrs::MAIN_ON.to_string();
    }
    if root.starts_with("/dca/") {
        return format!("{root}/on");
    }
    format!("{root}/mix/on")
}

pub(super) fn strip_config_name(root: &str) -> String {
    if root == "/lr" {
        return addrs::MAIN_NAME.to_string();
    }
    format!("{root}/config/name")
}

/// Reverse of [`strip_root`]: an OSC root back to its global strip index.
/// Returns `None` for roots outside the strip map. The stereo aux input
/// (`/rtn/aux`) is strip 35; numeric `/rtn/N` covers the four FX returns.
pub(super) fn strip_of_root(root: &str) -> Option<u16> {
    if root == "/rtn/aux" {
        return Some(35);
    }
    let path = root.strip_prefix('/')?;
    let (fam, n) = path.split_once('/')?;
    let n: usize = n.parse().ok()?;
    match fam {
        "ch" if (1..=16).contains(&n) => Some((n - 1) as u16),
        "rtn" if (1..=4).contains(&n) => Some((15 + n) as u16),
        "bus" if (1..=6).contains(&n) => Some((19 + n) as u16),
        "fxsend" if (1..=4).contains(&n) => Some((25 + n) as u16),
        "dca" if (1..=4).contains(&n) => Some((30 + n) as u16),
        _ => None,
    }
}

pub(super) fn fx_send(param: &str) -> anyhow::Result<u8> {
    let rest = param
        .strip_prefix("fx")
        .ok_or_else(|| anyhow::anyhow!("xair: not an fx param {param:?}"))?;
    let (n, leaf) = rest
        .split_once('_')
        .ok_or_else(|| anyhow::anyhow!("xair: unknown param {param:?}"))?;
    if leaf != "level" {
        anyhow::bail!("xair: unknown param {param:?}");
    }
    let n: u8 = n
        .parse()
        .map_err(|_| anyhow::anyhow!("xair: unknown param {param:?}"))?;
    if !(1..=mix::FX_SENDS).contains(&n) {
        anyhow::bail!("xair: unknown param {param:?}");
    }
    Ok(n)
}
