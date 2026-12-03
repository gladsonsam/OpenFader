//! Input field validation, canonical mapping, verified reads and push decoding.
use crate::addrs::INPUT_COUNT;
use crate::assignments::MEMBERSHIP_ALIASES;
use crate::preamp::selected_preamp_strip;
use crate::{addrs, Dl32sDriver};
use openfader_core::{MixerDriver, ParamValue, StripId};
use openfader_transport::mackie::VALUE_TYPE_PARAM;

/// Canonical id -> native table key for renamed leaves (`None` = same name).
/// Pure renames only — unit conversions (pan) and domain guards (modes)
/// stay as explicit arms in `set_param`/`get_param`/decode.
pub(super) fn alias_target(param: &str) -> Option<&'static str> {
    if let Some((_, native)) = MEMBERSHIP_ALIASES.iter().find(|(id, _)| *id == param) {
        return Some(*native);
    }
    Some(match param {
        "lr_assign" => "main_assign",
        "link" => "stereo_link",
        "color" => "colour",
        "gate_thr" => "gate_threshold",
        "gate_att" => "gate_attack",
        "gate_rel" => "gate_release",
        "comp_thr" => "comp_threshold",
        "comp_makeup" => "comp_gain",
        "comp_att" => "comp_attack",
        "comp_rel" => "comp_release",
        _ => return None,
    })
}

pub(super) fn canonical_for_table_key(key: &str) -> Option<&'static str> {
    if let Some((id, _)) = MEMBERSHIP_ALIASES.iter().find(|(_, native)| *native == key) {
        return Some(*id);
    }
    Some(match key {
        "main_assign" => "lr_assign",
        "stereo_link" => "link",
        "colour" => "color",
        "gate_threshold" => "gate_thr",
        "gate_attack" => "gate_att",
        "gate_release" => "gate_rel",
        "comp_threshold" => "comp_thr",
        "comp_gain" => "comp_makeup",
        "comp_attack" => "comp_att",
        "comp_release" => "comp_rel",
        _ => return None,
    })
}

/// Generic send slot -> native table key. `send1-8` ride the aux sends
/// (level + pan), `send9-12` ride the FX sends (level only — FX sends have
/// no pan third word). Only confirmed leaves map; tap/grpon/on fall through
/// to the honest unknown-param error.
pub(super) fn send_table_key(param: &str) -> Option<String> {
    let (slot, leaf) = param.strip_prefix("send")?.split_once('_')?;
    let n: u32 = slot.parse().ok()?;
    let native = match (n, leaf) {
        (1..=8, "level") => format!("aux{n}_level"),
        (1..=8, "pan") => format!("aux{n}_pan"),
        (9..=12, "level") => format!("fx{}_level", n - 8),
        _ => return None,
    };
    Some(native)
}

pub(super) fn decode_colour(raw: u32) -> f32 {
    if raw == u32::MAX {
        -1.0
    } else {
        raw as f32
    }
}

#[cfg(test)]
pub(super) use crate::push::send_slot_for_table_key;
pub(super) use crate::push::{decode_push, decode_push_value};

impl Dl32sDriver {
    pub(super) fn channel(strip: StripId) -> anyhow::Result<u32> {
        let ch = strip.0 as u32 + 1;
        if !(1..=INPUT_COUNT).contains(&ch) {
            anyhow::bail!("channel {} out of range 1..={INPUT_COUNT}", strip.0);
        }
        Ok(ch)
    }

    /// Write one table field, encoding the value per its wire type.
    /// Value-shape mistakes are reported before the connection is touched,
    /// so mapping bugs surface even offline.
    pub(super) async fn set_field(
        &self,
        strip: StripId,
        key: &str,
        value: ParamValue,
    ) -> anyhow::Result<()> {
        let _write = self.output_write.lock().await;
        self.set_field_checked(strip, key, value, None).await
    }

    pub(super) async fn set_field_checked(
        &self,
        strip: StripId,
        key: &str,
        value: ParamValue,
        expected: Option<&std::collections::BTreeMap<String, ParamValue>>,
    ) -> anyhow::Result<()> {
        let (table, channel) = crate::strips::resolve(strip)?;
        let field = if matches!(key, "gain" | "phantom") {
            addrs::dl32s_inputs().field(key)?
        } else {
            table.field(key)?
        };
        anyhow::ensure!(
            crate::strips::supports(table, key),
            "Control unavailable for this strip family"
        );
        enum Out {
            Int(u32),
            Float(f32),
        }
        let out = match (field.encoding, value) {
            (addrs::Encoding::Int, ParamValue::Float(v)) if key == "icon" => {
                anyhow::ensure!(
                    v.is_finite()
                        && v.fract() == 0.0
                        && (v == 0.0 || (1000.0..=1032.0).contains(&v)),
                    "icon must be Clear (0) or a stock symbol 1000..1032, got {v}"
                );
                Out::Int(v as u32)
            }
            (addrs::Encoding::Int, ParamValue::Float(v)) if key == "colour" => {
                anyhow::ensure!(
                    v.is_finite() && v.fract() == 0.0 && (-1.0..=16.0).contains(&v),
                    "colour must be None (-1) or an integer swatch 0..16, got {v}"
                );
                Out::Int(if v == -1.0 { u32::MAX } else { v as u32 })
            }
            (addrs::Encoding::Bool, ParamValue::Bool(b)) => Out::Int(u32::from(b)),
            (addrs::Encoding::Enum | addrs::Encoding::Int, ParamValue::Float(v)) => {
                if !v.is_finite() {
                    anyhow::bail!("{key} must be finite, got {v}");
                }
                Out::Int(v as u32)
            }
            (enc, ParamValue::Float(v))
                if enc == addrs::Encoding::Db || enc == addrs::Encoding::Float =>
            {
                if !v.is_finite() {
                    anyhow::bail!("{key} must be finite, got {v}");
                }
                if let Some((lo, hi)) = field.limits {
                    if !(lo..=hi).contains(&v) {
                        anyhow::bail!("{key} must be within {lo}..{hi}, got {v}");
                    }
                }
                Out::Float(v)
            }
            (enc, got) => anyhow::bail!("{key} has {enc:?} encoding, got {got:?}"),
        };
        let guard = self.session().await?;
        let session = guard.as_ref().expect("checked above");
        let route = if matches!(key, "gain" | "phantom") {
            Some(
                session
                    .cached_range::<3>(table.address(channel, "source_a")?)
                    .ok_or_else(|| anyhow::anyhow!("preamp routing context is unavailable"))?,
            )
        } else {
            None
        };
        if let Some(expected) = expected {
            let route = route.ok_or_else(|| {
                anyhow::anyhow!("guarded preamp control requires gain or phantom")
            })?;
            for (id, wanted) in expected {
                let i = match id.as_str() {
                    "source_a" => 0,
                    "source_b" => 1,
                    "source_select" => 2,
                    _ => anyhow::bail!("invalid preamp context field {id}"),
                };
                anyhow::ensure!(
                    *wanted == ParamValue::Float(route[i] as f32),
                    "Input source changed; reopen the control."
                );
            }
        }
        let physical = if let Some([a, b, selected]) = route {
            let source = match selected {
                1 => a,
                0 => b,
                _ => anyhow::bail!("preamp source selection is unavailable"),
            };
            anyhow::ensure!(
                (1000..=1031).contains(&source),
                "preamp unavailable for selected input source"
            );
            source - 999
        } else {
            channel
        };
        let addr = if matches!(key, "gain" | "phantom") {
            addrs::dl32s_inputs().address(physical, key)?
        } else {
            table.address(physical, key)?
        };

        match out {
            Out::Int(v) => session.write_int(addr, v, VALUE_TYPE_PARAM).await,
            Out::Float(v) => session.write_float(addr, v).await,
        }?;
        self.schedule_input_refresh(strip, key);
        Ok(())
    }

    /// Read one table field back from the desk-proven push cache.
    ///
    /// Uses [`cached_verified`](openfader_transport::mackie::MackieSession::cached_verified):
    /// own-write-pending words are withheld (no desk proof), so a post-write
    /// read reports "no desk-confirmed value yet" instead of echoing our own
    /// optimism back as confirmation. The error text stays out of the
    /// engine's drop-class substrings (`not supported`/`timed out`) so the
    /// poller keeps polling instead of evicting the param.
    pub(super) async fn get_field(&self, strip: StripId, key: &str) -> anyhow::Result<ParamValue> {
        self.get_field_mode(strip, key, true).await
    }

    pub(super) async fn get_field_mode(
        &self,
        strip: StripId,
        key: &str,
        verified: bool,
    ) -> anyhow::Result<ParamValue> {
        let output_key = self.resolve_output_send_key(key)?;
        let key = output_key.as_str();
        let (table, channel) = crate::strips::resolve(strip)?;
        let field = if matches!(key, "gain" | "phantom") {
            addrs::dl32s_inputs().field(key)?
        } else {
            table.field(key)?
        };
        anyhow::ensure!(
            crate::strips::supports(table, key),
            "Control unavailable for this strip family"
        );
        let guard = self.session().await?;
        let session = guard.as_ref().expect("checked above");
        if let Some((number, leaf @ ("pan" | "mute"))) =
            key.strip_prefix("aux").and_then(|s| s.split_once('_'))
        {
            let target = format!("bus/{:02}", number.parse::<u32>()?);
            let pair = crate::output_links::pairs()
                .iter()
                .find(|p| p.members.contains(&target))
                .ok_or_else(|| anyhow::anyhow!("Send pan destination unavailable"))?;
            let member = pair
                .members
                .iter()
                .position(|m| m == &target)
                .expect("pair member");
            let offset = if leaf == "pan" { 2 } else { 1 };
            anyhow::ensure!(
                session.cached_verified(pair.bases[member] + offset) == Some(0),
                "Send {leaf} follows the input LR {leaf}; independent {leaf} is unavailable"
            );
        }
        let physical = if key == "stereo_link" {
            if !channel.is_multiple_of(2) {
                channel
            } else {
                channel - 1
            }
        } else if matches!(key, "gain" | "phantom") {
            selected_preamp_strip(session, strip)?
        } else {
            channel
        };
        let addr = if matches!(key, "gain" | "phantom") {
            addrs::dl32s_inputs().address(physical, key)?
        } else {
            table.address(physical, key)?
        };
        let raw = if verified {
            session.cached_verified(addr)
        } else {
            session.cached(addr)
        }
        .ok_or_else(|| anyhow::anyhow!("{key}: no desk-confirmed value yet"))?;
        if key == "stereo_link" {
            let peer = table.address(physical + 1, key)?;
            let other = if verified {
                session.cached_verified(peer)
            } else {
                session.cached(peer)
            }
            .ok_or_else(|| anyhow::anyhow!("link: no confirmed partner state"))?;
            anyhow::ensure!(raw <= 1 && other <= 1, "Unknown stereo link state");
            Ok(ParamValue::Bool(raw != 0 || other != 0))
        } else if key == "colour" {
            Ok(ParamValue::Float(decode_colour(raw)))
        } else if field.encoding.is_float() {
            Ok(ParamValue::Float(f32::from_bits(raw)))
        } else if field.encoding == addrs::Encoding::Bool {
            Ok(ParamValue::Bool(raw != 0))
        } else {
            Ok(ParamValue::Float(raw as f32))
        }
    }

    /// Desk-proven fader read (verification path): withholds own-write-pending
    /// words. Display/health paths use the inclusive
    /// [`MixerDriver::get_fader`] instead (continuity, no proof claimed).
    pub(super) async fn verified_fader(&self, addr: u32) -> anyhow::Result<f32> {
        let guard = self.session().await?;
        let raw = guard
            .as_ref()
            .expect("checked above")
            .cached_verified(addr)
            .ok_or_else(|| anyhow::anyhow!("fader: no desk-confirmed value yet"))?;
        Ok(addrs::DL32S_FADER_SCALE.inverse(f32::from_bits(raw)))
    }

    /// Desk-proven mute read (verification path — see [`verified_fader`](Self::verified_fader)).
    pub(super) async fn verified_mute(&self, addr: u32) -> anyhow::Result<bool> {
        let guard = self.session().await?;
        guard
            .as_ref()
            .expect("checked above")
            .cached_verified(addr)
            .map(|v| v != 0)
            .ok_or_else(|| anyhow::anyhow!("mute: no desk-confirmed value yet"))
    }

    /// Desk-proven name read (verification path — see [`verified_fader`](Self::verified_fader)).
    pub(super) async fn verified_name(&self, ch: u32) -> anyhow::Result<String> {
        let guard = self.session().await?;
        guard
            .as_ref()
            .expect("checked above")
            .name_slot_verified(ch)
            .ok_or_else(|| anyhow::anyhow!("name: no desk-confirmed value yet"))
    }

    /// Desk-proven raw u32 read (verification path for assign membership).
    /// Display paths use [`request_value_u32`](Self::request_value_u32).
    pub(super) async fn verified_value_u32(&self, address: u32) -> anyhow::Result<Option<u32>> {
        self.request_value_verified_u32(address).await
    }

    /// Display/snapshot continuity for routing. Includes an acknowledged
    /// own write; get_param remains desk-evidenced and withholds pending words.
    pub async fn input_source_display(&self, strip: StripId, target: &str) -> anyhow::Result<u32> {
        let leaf = match target {
            "a" => "source_a",
            "b" => "source_b",
            _ => anyhow::bail!("dl32s: choose routing target A or B"),
        };
        let (table, n) = crate::strips::resolve(strip)?;
        let address = table.address(n, leaf)?;
        self.request_value_u32(address)
            .await?
            .ok_or_else(|| anyhow::anyhow!("dl32s: source unavailable"))
    }

    pub async fn request_value_u32(&self, address: u32) -> anyhow::Result<Option<u32>> {
        let guard = self.session().await?;
        let session = guard.as_ref().expect("checked above");
        Ok(session.cached(address))
    }

    /// Desk-proven variant of [`request_value_u32`](Self::request_value_u32):
    /// withholds own-write-pending words (no desk proof).
    pub async fn request_value_verified_u32(&self, address: u32) -> anyhow::Result<Option<u32>> {
        let guard = self.session().await?;
        let session = guard.as_ref().expect("checked above");
        Ok(session.cached_verified(address))
    }
}
impl Dl32sDriver {
    pub(super) async fn input_set_param(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
    ) -> anyhow::Result<()> {
        if send_table_key(param).is_some() || param.starts_with("aux") || param.starts_with("sub") {
            return self
                .input_set_param_guarded(strip, param, value, &|_| Ok(()))
                .await;
        }
        match (param, value) {
            ("link", ParamValue::Bool(linked)) => {
                self.set_stereo_link(strip, linked).await.map(|_| ())
            }
            (leaf @ ("source_a" | "source_b"), ParamValue::Float(v)) => {
                anyhow::ensure!(
                    v.is_finite()
                        && v.fract() == 0.0
                        && (v == 0.0
                            || v == 17000.0
                            || (1000.0..=1031.0).contains(&v)
                            || (2000.0..=2031.0).contains(&v)),
                    "dl32s: source must be None, Oscillator, or a verified mic preamp/USB socket"
                );
                self.set_field(strip, leaf, ParamValue::Float(v)).await
            }
            ("source_select", ParamValue::Float(v)) => {
                if v != 0.0 && v != 1.0 {
                    anyhow::bail!("dl32s: source_select must be 1 (A) or 0 (B), got {v}");
                }
                self.set_field(strip, "source_select", ParamValue::Float(v))
                    .await
            }
            ("fader", ParamValue::Float(v)) => self.set_fader(strip, v).await,
            ("mute", ParamValue::Bool(m)) => self.set_mute(strip, m).await,
            ("name", ParamValue::Text(n)) => self.set_name(strip, &n).await,
            ("name", _) => anyhow::bail!("dl32s: set_name requires text"),
            // Canonical pan is -100..+100; the wire leaf is -1.0..+1.0.
            ("pan", ParamValue::Float(v)) => {
                self.set_field(strip, "pan", ParamValue::Float(v / 100.0))
                    .await
            }
            // Binary-confirmed modes (live survey 2026-10-20 saw only 0/1
            // across 32 channels): modern=0/vintage=1 per Mackie convention
            // (polarity assumed — the desk accepts both, labels may swap).
            // Anything else is rejected before it reaches the wire.
            ("comp_mode", ParamValue::Float(v)) => {
                if v != 0.0 && v != 1.0 {
                    anyhow::bail!("dl32s: comp_mode must be 0 or 1, got {v}");
                }
                self.set_field(strip, "comp_mode", ParamValue::Float(v))
                    .await
            }
            ("comp_knee", ParamValue::Float(v)) => {
                if v != 0.0 && v != 1.0 {
                    anyhow::bail!("dl32s: comp_knee must be 0 (soft) or 1 (hard), got {v}");
                }
                self.set_field(strip, "comp_knee", ParamValue::Float(v))
                    .await
            }
            // Gate attack uses the canonical alias path below (gate_attack
            // in the native table); modes retain their explicit domain guards.
            ("gate_mode", ParamValue::Float(v)) => {
                if v != 0.0 && v != 1.0 {
                    anyhow::bail!("dl32s: gate_mode must be 0 or 1, got {v}");
                }
                self.set_field(strip, "gate_mode", ParamValue::Float(v))
                    .await
            }
            ("eq_mode", ParamValue::Float(v)) => {
                if v != 0.0 && v != 1.0 {
                    anyhow::bail!("dl32s: eq_mode must be 0 or 1, got {v}");
                }
                self.set_field(strip, "eq_mode", ParamValue::Float(v)).await
            }
            ("eq1_type" | "eq2_type" | "eq3_type" | "eq4_type", ParamValue::Float(v)) => {
                if !(0.0..=5.0).contains(&v) {
                    anyhow::bail!("dl32s: {param} must be 0..=5, got {v}");
                }
                self.set_field(strip, param, ParamValue::Float(v)).await
            }
            (key, ParamValue::Float(v)) => {
                if let Some(alias) = alias_target(key) {
                    return self.set_field(strip, alias, ParamValue::Float(v)).await;
                }
                // Generic send slots ride the aux/FX leaves; send pans are
                // canonical -100..+100 vs wire -1.0..+1.0.
                if let Some(mapped) = send_table_key(key) {
                    let w = if mapped.ends_with("_pan") {
                        v / 100.0
                    } else {
                        v
                    };
                    return self.set_field(strip, &mapped, ParamValue::Float(w)).await;
                }
                self.set_field(strip, key, ParamValue::Float(v)).await
            }
            (key, v) => {
                if let Some(alias) = alias_target(key) {
                    return self.set_field(strip, alias, v).await;
                }
                // Generic send slots ride the aux/FX leaves; anything else
                // falls through to the raw table key (experts only).
                let owned;
                let table_key = match send_table_key(key) {
                    Some(mapped) => {
                        owned = mapped;
                        &owned
                    }
                    None => key,
                };
                self.set_field(strip, table_key, v).await
            }
        }
    }

    /// Authoritative param read (verification/poll/refresh path): desk-proven
    /// only — own-write-pending words withheld. Deliberately NOT routed via
    /// the inclusive display getters above (continuity without proof); each
    /// arm reads the verified cache directly, including unit conversion.
    pub(super) async fn input_get_param(
        &self,
        strip: StripId,
        param: &str,
    ) -> anyhow::Result<ParamValue> {
        match param {
            "fader" => {
                let (table, ch) = crate::strips::resolve(strip)?;
                let addr = table.address(ch, "fader")?;
                self.verified_fader(addr).await.map(ParamValue::Float)
            }
            "mute" => {
                let (table, ch) = crate::strips::resolve(strip)?;
                let addr = table.address(ch, "mute")?;
                self.verified_mute(addr).await.map(ParamValue::Bool)
            }
            "name" => {
                let ch = crate::strips::name_slot(strip)?;
                self.verified_name(ch).await.map(ParamValue::Text)
            }
            // Wire pan -1.0..+1.0 back out to canonical -100..+100.
            "pan" => match self.get_field(strip, "pan").await? {
                ParamValue::Float(v) => Ok(ParamValue::Float(v * 100.0)),
                other => Ok(other),
            },
            key => {
                // Renames, then send slots, then the raw table key.
                if let Some(alias) = alias_target(key) {
                    return self.get_field(strip, alias).await;
                }
                if let Some(mapped) = send_table_key(key) {
                    let pv = self.get_field(strip, &mapped).await?;
                    if mapped.ends_with("_pan") {
                        return match pv {
                            ParamValue::Float(v) => Ok(ParamValue::Float(v * 100.0)),
                            other => Ok(other),
                        };
                    }
                    return Ok(pv);
                }
                self.get_field(strip, key).await
            }
        }
    }
}

impl Dl32sDriver {
    /// Engine-owned send admission is repeated with actual source members in
    /// the socket lane; pair flags are native evidence, never UI assumptions.
    pub async fn input_set_param_guarded(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        use std::sync::atomic::Ordering;
        let mapped = send_table_key(param).unwrap_or_else(|| param.to_string());
        let destination =
            if let Some((number, _)) = mapped.strip_prefix("aux").and_then(|s| s.split_once('_')) {
                let n = number.parse::<u32>()?;
                anyhow::ensure!((1..=8).contains(&n), "Unknown send destination");
                let role = if mapped.ends_with("_tap") {
                    "tap"
                } else {
                    "send"
                };
                Some((format!("bus/{n:02}"), role))
            } else if mapped.starts_with("fx") && mapped.ends_with("_level") {
                None
            } else if let Some(number) = mapped.strip_prefix("sub") {
                let n = number.parse::<u32>()?;
                anyhow::ensure!((1..=6).contains(&n), "Unknown assignment destination");
                Some((format!("subgroup/{n:02}"), "assignment"))
            } else {
                anyhow::bail!("Checked parameter is outside the native send/assignment domain");
            };
        let generation = self.generation.load(Ordering::Acquire);
        let _write = self.output_write.lock().await;
        let guard = self.session().await?;
        let session = guard.as_ref().expect("checked session");
        let (table, channel) = crate::strips::resolve(strip)?;
        let mut addresses = Vec::new();
        let mut members = vec![strip];
        if table.field("stereo_link").is_ok() {
            let left = channel - (channel - 1) % 2;
            addresses.extend([
                table.address(left, "stereo_link")?,
                table.address(left + 1, "stereo_link")?,
            ]);
            let flags = session
                .verified_value_snapshot(&addresses)
                .ok_or_else(|| anyhow::anyhow!("Source stereo-link state unavailable"))?;
            anyhow::ensure!(
                flags.iter().all(|v| v.0 <= 1),
                "Unknown source stereo-link state"
            );
            if flags.iter().any(|v| v.0 == 1) {
                let first = strip.0 - (channel - 1) as u16;
                members = vec![
                    StripId(first + left as u16 - 1),
                    StripId(first + left as u16),
                ];
            }
        }
        let (relationship, native_key) = if let Some((target, role)) = &destination {
            let native = self
                .native
                .lock()
                .map_err(|_| anyhow::anyhow!("Output cache unavailable"))?;
            anyhow::ensure!(
                native.generation == generation && native.view.connected,
                "Send connection changed"
            );
            let relationship = native
                .output_links
                .for_target(target, generation)
                .ok_or_else(|| anyhow::anyhow!("Output send relationship unavailable"))?;
            let canonical = relationship.canonical_target(target, role).ok_or_else(|| {
                anyhow::anyhow!("Linked send/assignment ownership needs native verification")
            })?;
            let number = canonical
                .rsplit('/')
                .next()
                .ok_or_else(|| anyhow::anyhow!("Send destination unavailable"))?
                .parse::<u32>()?;
            let native_key = if *role == "assignment" {
                format!("sub{number}")
            } else {
                format!(
                    "aux{number}_{}",
                    mapped.split_once('_').expect("native send").1
                )
            };
            let pair = crate::output_links::pairs()
                .iter()
                .find(|p| p.members.iter().any(|m| m == target))
                .ok_or_else(|| anyhow::anyhow!("Send pair unavailable"))?;
            addresses.extend(pair.relationship_addresses());
            if *role == "send" && (native_key.ends_with("_pan") || native_key.ends_with("_mute")) {
                let active = pair
                    .members
                    .iter()
                    .position(|member| member == canonical)
                    .ok_or_else(|| anyhow::anyhow!("Send authority unavailable"))?;
                let leaf = if native_key.ends_with("_pan") {
                    "pan"
                } else {
                    "mute"
                };
                let use_lr = pair.bases[active] + if leaf == "pan" { 2 } else { 1 };
                anyhow::ensure!(
                    session.cached_verified(use_lr) == Some(0),
                    "Send {leaf} follows the input LR {leaf}; independent {leaf} is unavailable"
                );
                addresses.push(use_lr);
            }
            (Some(relationship), native_key)
        } else {
            (None, mapped.clone())
        };
        let field = table.field(&native_key)?;
        let raw = match (&value, field.encoding) {
            (ParamValue::Bool(value), addrs::Encoding::Bool) => u32::from(*value),
            (ParamValue::Float(value), encoding) if encoding.is_float() && value.is_finite() => {
                let value = if param.starts_with("send") && native_key.ends_with("_pan") {
                    *value / 100.
                } else {
                    *value
                };
                if let Some((lo, hi)) = field.limits {
                    anyhow::ensure!(
                        (lo..=hi).contains(&value),
                        "Send value outside native range"
                    );
                }
                value.to_bits()
            }
            _ => anyhow::bail!("Invalid native send/assignment value"),
        };
        let observed = session
            .verified_value_snapshot(&addresses)
            .ok_or_else(|| anyhow::anyhow!("Send link state unavailable"))?;
        let valid = || {
            session.is_alive()
                && self.generation.load(Ordering::Acquire) == generation
                && check(&members).is_ok()
                && session.verified_value_snapshot(&addresses).as_ref() == Some(&observed)
                && self.native.lock().is_ok_and(|n| {
                    n.generation == generation
                        && n.view.connected
                        && destination.as_ref().is_none_or(|(target, _)| {
                            n.output_links.for_target(target, generation).as_ref()
                                == relationship.as_ref()
                        })
                })
        };
        anyhow::ensure!(valid(), "Send scope, relationship or policy changed");
        session
            .write_int_guarded(
                table.address(channel, &native_key)?,
                raw,
                VALUE_TYPE_PARAM,
                &valid,
            )
            .await?;
        anyhow::ensure!(
            check(&members).is_ok()
                && session.is_alive()
                && self.generation.load(Ordering::Acquire) == generation
                && session
                    .verified_value_snapshot(&addresses)
                    .is_some_and(|now| now
                        .iter()
                        .zip(&observed)
                        .all(|(now, old)| now.0 == old.0 && now.1 == old.1))
                && self.native.lock().is_ok_and(|n| n.generation == generation
                    && n.view.connected
                    && destination.as_ref().is_none_or(|(target, _)| n
                        .output_links
                        .for_target(target, generation)
                        .as_ref()
                        == relationship.as_ref())),
            "Send accepted; context changed, result uncertain"
        );
        Ok(())
    }

    fn resolve_output_send_key(&self, key: &str) -> anyhow::Result<String> {
        let Some((number, leaf)) = key.strip_prefix("aux").and_then(|s| s.split_once('_')) else {
            return Ok(key.into());
        };
        let number = number.parse::<u32>()?;
        let target = format!("bus/{number:02}");
        let relationship = self
            .native_output_relationships()
            .into_iter()
            .find(|r| r.members.contains(&target))
            .ok_or_else(|| anyhow::anyhow!("Send relationship unavailable"))?;
        let canonical = relationship
            .canonical_target(&target, if leaf == "tap" { "tap" } else { "send" })
            .ok_or_else(|| anyhow::anyhow!("Send relationship needs native verification"))?;
        let number = canonical
            .rsplit('/')
            .next()
            .ok_or_else(|| anyhow::anyhow!("Send destination unavailable"))?
            .parse::<u32>()?;
        Ok(format!("aux{number}_{leaf}"))
    }

    /// Provider mapping for scene capture/recall and generic destination scope.
    /// Missing or unknown authority is rejected by the checked write path.
    pub fn canonical_output_send_field(&self, field: &str) -> String {
        let Some((slot, leaf)) = field.strip_prefix("send").and_then(|s| s.split_once('_')) else {
            return field.into();
        };
        let Ok(n) = slot.parse::<u32>() else {
            return field.into();
        };
        if !(1..=8).contains(&n) {
            return field.into();
        }
        let target = format!("bus/{n:02}");
        self.native_output_relationships()
            .into_iter()
            .find(|r| r.members.contains(&target))
            .and_then(|r| {
                r.canonical_target(&target, if leaf == "tap" { "tap" } else { "send" })
                    .map(str::to_string)
            })
            .and_then(|target| {
                target
                    .rsplit('/')
                    .next()
                    .and_then(|v| v.parse::<u32>().ok())
            })
            .map(|n| format!("send{n}_{leaf}"))
            .unwrap_or_else(|| field.into())
    }
}
