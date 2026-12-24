//! Stereo return routing, including the dormant USB pair and local/USB
//! selector. Both rows share a guard bound to the same physical return.
use crate::drivers::{RoutingPatch, SceneRouteChange};
use crate::engine::StoredRoute;
use crate::protocol::{RoutingDestinationCaps, RoutingGroupCaps, RoutingPlaneCaps};
use anyhow::{ensure, Context, Result};
use openfader_core::{strip_key_for_index, ParamValue, StripFamily, StripId};
use openfader_proto_xair::{
    return_routing::{
        self, guard, is_strip, parse_guard, strips, ReturnRoute, BANK_COUNT, BANK_TARGET,
        USB_PAIR_COUNT, USB_TARGET,
    },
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
    target: USB_TARGET,
    group: "USBPair",
    label: "USB pair",
    count: USB_PAIR_COUNT,
    mode: false,
};
const BANK: Selector = Selector {
    target: BANK_TARGET,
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
                    unavailable: Vec::new(),
                }],
            });
        }
        planes.push(RoutingPlaneCaps { shared_sources: false, source_groups: Vec::new(),
            key: plane,
            label: selector.label.into(),
            destinations,
            unavailable: None,
        });
    }
    planes
}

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
    Ok(return_routing::trim_context(strip, review))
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
    // Without USB audio the selectors cannot be edited. One row still tells
    // which source a return plays, for controls that depend on it.
    let editable = driver.usb_audio();
    let selectors = if editable { &SELECTORS[..] } else { &[USB] };
    let reads = strips().map(|strip| async move { (strip, driver.return_review(strip).await) });
    for (strip, result) in futures::future::join_all(reads).await {
        // No cached substitution. A missing route omits both display rows
        // and makes the engine's complete scene capture fail.
        let Ok(review) = result else { continue };
        for selector in selectors {
            let mut guard = guard(strip, review);
            if !selector.mode {
                guard["active"] = json!(review.route.bank != 0);
            }
            if !editable {
                guard["read_only"] = json!(true);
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
            driver.known_model(),
            "stereo return routing unavailable"
        );
        if !driver.usb_audio() {
            // Saved before USB returns were hidden here. Keep the live ones.
            ensure!(
                !selector.mode || selector.decode(&row.group, row.index)? == 0,
                super::Unfit("The scene uses USB returns. This mixer has no USB audio".into())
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
