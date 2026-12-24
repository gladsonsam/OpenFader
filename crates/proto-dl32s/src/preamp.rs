//! Routed physical-preamp context and guarded gain/phantom access.
use crate::addrs::{dl32s_inputs, INPUT_COUNT};
use crate::{addrs, Dl32sDriver};
use openfader_core::{ParamUpdate, ParamValue, StripId};
use openfader_transport::mackie::{MackieSession, PushEvent, VALUE_TYPE_PARAM};

// Routing is a display/accepted-intent context. The physical preamp words
// themselves still require desk evidence; own preamp writes remain pending.
pub(super) fn selected_preamp_strip(
    session: &MackieSession,
    strip: StripId,
) -> anyhow::Result<u32> {
    let (table, channel) = crate::strips::resolve(strip)?;
    routed_preamp(preamp_route(session, table, channel)?)
}

/// Inclusive `[source_a, source_b, source_select]` words of one strip.
pub(super) fn preamp_route(
    session: &MackieSession,
    table: &addrs::ChannelBlock,
    channel: u32,
) -> anyhow::Result<[u32; 3]> {
    session
        .cached_range::<3>(table.address(channel, "source_a")?)
        .ok_or_else(|| anyhow::anyhow!("preamp routing context is unavailable"))
}

/// The physical preamp (1-based) behind a strip's selected A/B source.
pub(super) fn routed_preamp([a, b, selected]: [u32; 3]) -> anyhow::Result<u32> {
    let source = match selected {
        1 => a,
        0 => b,
        _ => anyhow::bail!("preamp source selection is unavailable"),
    };
    anyhow::ensure!(
        (1000..=1031).contains(&source),
        "preamp unavailable for selected input source"
    );
    Ok(source - 999)
}

pub(super) fn routed_preamp_updates(session: &MackieSession, push: &PushEvent) -> Vec<ParamUpdate> {
    let PushEvent::Values {
        value_type: VALUE_TYPE_PARAM,
        start,
        raws,
    } = push
    else {
        return Vec::new();
    };
    let touched = |addr: u32| addr >= *start && (addr - *start) < raws.len() as u32;
    let mut out = Vec::new();
    let received_at = std::time::Instant::now();
    for strip in 0..34_u16 {
        let Ok((table, channel)) = crate::strips::resolve(StripId(strip)) else {
            continue;
        };
        let Ok(source_base) = table.address(channel, "source_a") else {
            continue;
        };
        let Ok(preamp) = preamp_route(session, table, channel).and_then(routed_preamp) else {
            continue;
        };
        let route_changed = (0..3).any(|i| touched(source_base + i));
        for key in ["gain", "phantom"] {
            let Ok(addr) = dl32s_inputs().address(preamp, key) else {
                continue;
            };
            if !route_changed && !touched(addr) {
                continue;
            }
            let Some(raw) = session.cached_verified(addr) else {
                continue;
            };
            if key == "gain" && !f32::from_bits(raw).is_finite() {
                continue;
            }
            out.push(ParamUpdate {
                strip: StripId(strip),
                param: key.to_string(),
                value: if key == "gain" {
                    ParamValue::Float(f32::from_bits(raw))
                } else {
                    ParamValue::Bool(raw != 0)
                },
                received_at,
            });
        }
    }
    out
}

pub(super) fn affects_preamp_binding(push: &PushEvent) -> bool {
    let PushEvent::Values {
        value_type: VALUE_TYPE_PARAM,
        start,
        raws,
    } = push
    else {
        return false;
    };
    raws.iter().enumerate().any(|(i, _)| {
        let addr = *start + i as u32;
        ((addrs::INPUT_BASE..addrs::INPUT_BASE + INPUT_COUNT * addrs::INPUT_STRIDE).contains(&addr)
            && matches!(
                (addr - addrs::INPUT_BASE) % addrs::INPUT_STRIDE,
                0..=2 | 12 | 13
            ))
            || ((3393..3581).contains(&addr) && (addr - 3393) % 94 <= 2)
    })
}

impl Dl32sDriver {
    /// Whether a setting has a value of its own on this strip now. An unknown
    /// input source is an error, never a missing preamp.
    pub async fn capture_applicable(&self, strip: StripId, param: &str) -> anyhow::Result<bool> {
        if matches!(param, "gain" | "phantom") {
            let (table, channel) = crate::strips::resolve(strip)?;
            let route = preamp_route(&*self.session().await?, table, channel)?;
            anyhow::ensure!(route[2] <= 1, "preamp source selection is unavailable");
            return Ok(routed_preamp(route).is_ok());
        }
        let id = crate::input::send_id_for_table_key(param).unwrap_or_else(|| param.to_string());
        Ok(!self
            .native_output_relationships()
            .iter()
            .any(|pair| pair.unavailable_sends.contains_key(&id)))
    }

    /// Display continuity for the routed physical preamp, including pending writes.
    pub async fn preamp_display(&self, strip: StripId, key: &str) -> anyhow::Result<ParamValue> {
        anyhow::ensure!(
            matches!(key, "gain" | "phantom"),
            "display projection requires a preamp control"
        );
        self.get_field_mode(strip, key, false).await
    }

    pub async fn set_preamp_guarded(
        &self,
        strip: StripId,
        key: &str,
        value: ParamValue,
        expected: &std::collections::BTreeMap<String, ParamValue>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            matches!(key, "gain" | "phantom"),
            "guarded write requires a preamp control"
        );
        self.set_field_checked(strip, key, value, Some(expected))
            .await
    }
}
