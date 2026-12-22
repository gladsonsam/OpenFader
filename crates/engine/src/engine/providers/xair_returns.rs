//! XR18 stereo return routing, including the dormant USB pair and local/USB
//! selector. Both rows share a guard bound to the same physical return.
use crate::drivers::{RoutingPatch, SceneRouteChange};
use crate::engine::StoredRoute;
use crate::protocol::{RoutingDestinationCaps, RoutingGroupCaps, RoutingPlaneCaps};
use anyhow::{ensure, Context, Result};
use openfader_core::{strip_key_for_index, ParamValue, StripFamily, StripId, StripKind};
use openfader_proto_xair::{
    input::RETURN_TRIM_ID,
    return_routing::{ReturnReview, ReturnRoute, BANK_COUNT, USB_PAIR_COUNT},
    XAirDriver, XAIR_TOPOLOGY,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy)]
struct Selector {
    target: &'static str,
    group: &'static str,
    label: &'static str,
    count: u8,
    mode: bool,
}

const USB: Selector = Selector {
    target: openfader_proto_xair::return_routing::USB_TARGET,
    group: "USBPair",
    label: "USB pair",
    count: USB_PAIR_COUNT,
    mode: false,
};
const BANK: Selector = Selector {
    target: "return_bank",
    group: "ReturnBank",
    label: "Return source",
    count: BANK_COUNT,
    mode: true,
};
const SELECTORS: [Selector; 2] = [USB, BANK];

impl Selector {
    fn find(target: &str) -> Option<Self> {
        SELECTORS.into_iter().find(|s| s.target == target)
    }

    fn value(self, route: ReturnRoute) -> u8 {
        if self.mode {
            route.bank
        } else {
            route.usb_pair
        }
    }

    fn source(self, route: ReturnRoute) -> String {
        format!("{} {}", self.group, self.value(route) + 1)
    }

    fn decode(self, group: &str, index: u8) -> Result<u8> {
        ensure!(
            group == self.group && (1..=self.count).contains(&index),
            "invalid stereo return source"
        );
        Ok(index - 1)
    }
}

pub(crate) fn is_target(target: &str) -> bool {
    Selector::find(target).is_some()
}

fn strips() -> impl Iterator<Item = StripId> {
    XAIR_TOPOLOGY
        .iter()
        .filter(|family| family.kind == StripKind::Ret)
        .flat_map(|family| family.first..family.end())
        .map(|i| StripId(i as u16))
}

pub(crate) fn is_strip(strip: StripId) -> bool {
    strips().any(|s| s == strip)
}

pub(crate) fn planes(driver: &XAirDriver) -> Vec<RoutingPlaneCaps> {
    if !driver.usb_audio() {
        return Vec::new();
    }
    let mut planes = Vec::new();
    for selector in SELECTORS {
        let plane = format!("input/{}", selector.target);
        let mut destinations = Vec::new();
        for strip in strips() {
            let Some(key) = strip_key_for_index(&XAIR_TOPOLOGY, usize::from(strip.0)) else {
                continue;
            };
            let (label, local) = if key == "aux" {
                ("Stereo Aux".to_owned(), "Aux 17/18".to_owned())
            } else if let Some(slot) = key
                .strip_prefix("fxret/")
                .and_then(|n| n.parse::<u8>().ok())
            {
                (format!("FX Return {slot}"), format!("FX {slot}"))
            } else {
                continue;
            };
            let options = if selector.mode {
                vec![local, "USB".to_owned()]
            } else {
                (1..=selector.count)
                    .map(|n| format!("USB {}/{}", n * 2 - 1, n * 2))
                    .collect()
            };
            destinations.push(RoutingDestinationCaps {
                output: false,
                id: format!("{plane}/{key}"),
                key,
                strip: strip.0,
                label,
                target: selector.target.into(),
                clearable: false,
                source_groups: vec![RoutingGroupCaps {
                    key: selector.group.into(),
                    label: selector.label.into(),
                    count: options.len(),
                    options,
                    mode: selector.mode,
                }],
            });
        }
        planes.push(RoutingPlaneCaps {
            key: plane,
            label: selector.label.into(),
            destinations,
        });
    }
    planes
}

pub(crate) fn guard(strip: StripId, review: ReturnReview) -> Value {
    json!({
        "strip": strip.0, "members": [strip.0],
        "generation": review.generation, "revision": review.revision,
        (USB.target): review.route.usb_pair, (BANK.target): review.route.bank,
        "trim_db": review.trim_db,
    })
}

fn parse_guard(value: &Value) -> Result<(StripId, ReturnReview)> {
    let fields = value
        .as_object()
        .context("expected a stereo return guard")?;
    let number = |field: &str| {
        fields
            .get(field)
            .and_then(Value::as_u64)
            .context("invalid stereo return guard field")
    };
    let strip = StripId(u16::try_from(number("strip")?)?);
    let route = ReturnRoute {
        usb_pair: u8::try_from(number(USB.target)?)?,
        bank: u8::try_from(number(BANK.target)?)?,
    };
    ensure!(
        is_strip(strip) && route.valid(),
        "invalid stereo return guard"
    );
    let review = ReturnReview {
        route,
        generation: number("generation")?,
        revision: number("revision")?,
        trim_db: fields
            .get("trim_db")
            .and_then(Value::as_f64)
            .context("Missing return trim")? as f32,
    };
    let mut expected = guard(strip, review);
    if fields.contains_key("active") {
        expected["active"] = json!(route.bank != 0);
    }
    ensure!(*value == expected, "Invalid stereo return guard");
    Ok((strip, review))
}

pub(crate) const TRIM_SCOPE: &str = "xair:return_scope";

/// The revision advances only for selector writes that actually change a
/// value. An intervening peer edit, including a reversal, invalidates trim.
pub(crate) async fn trim_context(
    driver: &XAirDriver,
    strip: StripId,
    changes: &[SceneRouteChange],
) -> Result<BTreeMap<String, ParamValue>> {
    let mut review = driver.return_review(strip).await?;
    for change in changes {
        let selector = Selector::find(change.target).context("invalid return selector")?;
        let desired = u8::try_from(change.desired)?;
        ensure!(desired < selector.count, "invalid return selection");
        if selector.value(review.route) != desired {
            if selector.mode {
                review.route.bank = desired;
            } else {
                review.route.usb_pair = desired;
            }
            review.revision = review.revision.wrapping_add(1);
        }
    }
    Ok(BTreeMap::from([
        (
            TRIM_SCOPE.into(),
            ParamValue::Text(guard(strip, review).to_string()),
        ),
        (RETURN_TRIM_ID.into(), ParamValue::Float(review.trim_db)),
    ]))
}

pub(crate) async fn write_trim(
    driver: &XAirDriver,
    strip: StripId,
    value: ParamValue,
    expected: &BTreeMap<String, ParamValue>,
    check: &(dyn Fn(&[StripId]) -> Result<()> + Send + Sync),
) -> Result<()> {
    let (ParamValue::Float(db), Some(ParamValue::Text(scope))) = (value, expected.get(TRIM_SCOPE))
    else {
        anyhow::bail!("Expected USB return trim and current source")
    };
    let (captured, review) = parse_guard(&serde_json::from_str(scope)?)?;
    ensure!(
        captured == strip
            && expected.len() == 2
            && expected.get(RETURN_TRIM_ID) == Some(&ParamValue::Float(review.trim_db)),
        "USB return trim or source changed"
    );
    driver
        .write_return_trim_checked(strip, review, db, check)
        .await
}

pub(crate) fn guard_matches(target: &str, group: &str, index: u8, guard: &Value) -> bool {
    let (Some(selector), Ok((_, review))) = (Selector::find(target), parse_guard(guard)) else {
        return false;
    };
    selector.decode(group, index).ok() == Some(selector.value(review.route))
}

pub(crate) async fn read_bulk(
    driver: &XAirDriver,
    rows: &mut HashMap<(u16, String), (String, Value)>,
) {
    if !driver.supports_return_routing() {
        return;
    }
    let reads = strips().map(|strip| async move { (strip, driver.return_review(strip).await) });
    for (strip, result) in futures::future::join_all(reads).await {
        // No cached substitution. A missing route omits both display rows
        // and makes the engine's complete scene capture fail.
        let Ok(review) = result else { continue };
        for selector in SELECTORS {
            let mut guard = guard(strip, review);
            if !selector.mode {
                guard["active"] = json!(review.route.bank != 0);
            }
            rows.insert(
                (strip.0, selector.target.into()),
                (selector.source(review.route), guard),
            );
        }
    }
}

pub(crate) async fn source(driver: &XAirDriver, strip: StripId, target: &str) -> Result<String> {
    let selector = Selector::find(target).context("unknown stereo return target")?;
    Ok(selector.source(driver.return_review(strip).await?.route))
}

pub(crate) async fn patch(
    driver: &XAirDriver,
    strip: StripId,
    target: &str,
    source: Option<(&str, u8)>,
    guard: &Value,
    check: &(dyn Fn(&[StripId]) -> Result<()> + Send + Sync),
) -> Result<RoutingPatch> {
    let selector = Selector::find(target).context("unknown stereo return target")?;
    let (group, index) = source.context("stereo returns cannot be cleared")?;
    let value = selector.decode(group, index)?;
    let (captured, expected) = parse_guard(guard)?;
    ensure!(
        captured == strip,
        "stereo return guard belongs to another strip"
    );
    let mut desired = expected.route;
    if selector.mode {
        desired.bank = value;
    } else {
        desired.usb_pair = value;
    }
    driver
        .set_return_route_guarded(strip, expected, desired, check)
        .await?;
    Ok(RoutingPatch {
        label: selector.source(desired),
        param: None,
    })
}

/// New captures always contain both selectors on every return. Older scenes
/// have none, so leave the live returns untouched when those rows are absent.
pub(super) fn scene_changes(
    driver: &XAirDriver,
    routing: &[StoredRoute],
    topo: &[StripFamily],
) -> Result<BTreeMap<u16, Vec<SceneRouteChange>>> {
    let mut rows = BTreeMap::new();
    for row in routing {
        let Some(selector) = Selector::find(&row.target) else {
            // Main and phones also accept USB pairs. Keep their own route
            // validation, without accepting stray return selectors.
            if row.group == USB.group && row.key.is_none() {
                ensure!(
                    super::xair_routes::outputs(driver)
                        .into_iter()
                        .flat_map(|plane| plane.destinations)
                        .any(|d| d.id == row.target && d.strip == row.strip
                            && d.source_groups.iter().any(|g| {
                                g.key == row.group && row.index > 0
                                    && usize::from(row.index) <= g.count
                            })),
                    "invalid stereo USB output in snapshot"
                );
                continue;
            }
            ensure!(
                !row.target.starts_with("return_")
                    && SELECTORS.iter().all(|s| row.group != s.group),
                "unknown stereo return target"
            );
            continue;
        };
        ensure!(
            driver.supports_return_routing(),
            "stereo return routing unavailable"
        );
        if !driver.usb_audio() {
            // Saved before USB returns were hidden here. Keep the live ones.
            ensure!(
                !selector.mode || selector.decode(&row.group, row.index)? == 0,
                "Scene uses USB returns. This mixer has no USB audio"
            );
            continue;
        }
        let strip = usize::from(row.strip);
        let key = strip_key_for_index(&XAIR_TOPOLOGY, strip);
        ensure!(
            is_strip(StripId(row.strip))
                && key.is_some()
                && row.key == key
                && strip_key_for_index(topo, strip) == key,
            "invalid stereo return identity in snapshot"
        );
        let value = selector.decode(&row.group, row.index)?;
        ensure!(
            rows.insert((row.strip, selector.target), value).is_none(),
            "duplicate stereo return selector"
        );
    }
    let mut changes = BTreeMap::new();
    if !rows.is_empty() {
        for strip in strips() {
            let mut selectors = Vec::new();
            for selector in SELECTORS {
                let value = *rows
                    .get(&(strip.0, selector.target))
                    .context("incomplete stereo return routing in snapshot")?;
                selectors.push(SceneRouteChange {
                    target: selector.target,
                    desired: i32::from(value),
                    max: i64::from(selector.count - 1),
                    source: Some((selector.group, value + 1)),
                });
            }
            // Store the USB pair while dormant whenever possible. Switch
            // to local first if the recalled source is local.
            if rows[&(strip.0, BANK.target)] == 0 {
                selectors.reverse();
            }
            changes.insert(strip.0, selectors);
        }
    }
    Ok(changes)
}
