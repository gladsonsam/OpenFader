//! X Air live routing and snapshot conversion.
use super::super::*;

pub(crate) fn outputs(
    driver: &openfader_proto_xair::XAirDriver,
) -> Vec<crate::protocol::RoutingPlaneCaps> {
    use crate::drivers::routing::output_planes;
    use openfader_proto_xair::output_routing;

    let Some(model) = driver.model_facts() else {
        return Vec::new();
    };
    let mut planes = output_planes(vec![openfader_core::routing::OutputPlane {
        key: "physical/stereo",
        label: "Main and phones",
        count: 2,
        clearable: false,
        sources: output_routing::stereo_sources(model),
    }]);
    for (destination, (id, label)) in planes[0].destinations.iter_mut().zip([
        ("physical/main", "Main output"),
        ("physical/phones", "Phones output"),
    ]) {
        destination.id = id.into();
        destination.key = id.into();
        destination.label = label.into();
    }
    planes.extend(output_planes(output_routing::planes(model)));
    for dest in planes.iter_mut().flat_map(|p| &mut p.destinations) {
        for group in &mut dest.source_groups {
            // The guard uses the stable socket index. Only its presentation
            // distinguishes stereo pairs from individual L/R legs.
            group.options = match (group.key.as_str(), group.count) {
                ("USBPair", count) => (1..=count)
                    .map(|n| format!("USB {}/{}", n * 2 - 1, n * 2))
                    .collect(),
                ("Main", 2) => vec!["Main L".into(), "Main R".into()],
                ("Aux", 2) => vec!["Aux L".into(), "Aux R".into()],
                ("FxReturn", count) => (1..=count)
                    .map(|n| {
                        let side = if n % 2 == 1 { 'L' } else { 'R' };
                        format!("FX {} {side}", n.div_ceil(2))
                    })
                    .collect(),
                _ => Vec::new(),
            };
        }
    }
    planes
}

pub(crate) async fn restore_inputs(
    driver: &openfader_proto_xair::XAirDriver,
    routes: &std::collections::BTreeMap<u16, Vec<crate::drivers::SceneRouteChange>>,
    check: &(dyn Fn(&[StripId]) -> anyhow::Result<()> + Send + Sync),
) -> anyhow::Result<Vec<u16>> {
    let inputs = 0..openfader_proto_xair::addrs::INPUT_CHANNELS;
    let mut wanted = Vec::new();
    for strip in inputs.clone() {
        let changes = routes
            .get(&strip)
            .ok_or_else(|| anyhow::anyhow!("Incomplete input routing"))?;
        if let ([analog], false) = (changes.as_slice(), driver.usb_audio()) {
            anyhow::ensure!(analog.target == "analog", "Invalid input selector");
            wanted.push(openfader_proto_xair::input_routing::InputRoute {
                analog: analog.desired,
                ..driver.input_route(StripId(strip)).await?
            });
            continue;
        }
        let [analog, usb, bank] = changes.as_slice() else {
            anyhow::bail!("Incomplete input selectors");
        };
        anyhow::ensure!(
            (analog.target, usb.target, bank.target) == ("analog", "usb", "bank"),
            "Invalid input selector order"
        );
        wanted.push(openfader_proto_xair::input_routing::InputRoute {
            analog: analog.desired,
            usb: usb.desired,
            bank: bank.desired,
        });
    }
    driver.restore_input_reviews(&wanted, check).await?;
    Ok(inputs.collect())
}

/// Capture one coherent selector review for each input pair. The stored
/// analogue and USB picks are independent even on a linked input.
pub(crate) async fn reviewed_inputs(
    driver: &openfader_proto_xair::XAirDriver,
) -> std::collections::HashMap<(u16, String), (String, Value)> {
    let mut rows = std::collections::HashMap::new();
    let pairs = (0..openfader_proto_xair::addrs::INPUT_CHANNELS).step_by(2);
    let reads =
        futures::future::join_all(pairs.clone().map(|s| driver.input_pair_review(StripId(s))))
            .await;
    for (left, result) in pairs.zip(reads) {
        let Ok([a, b]) = result else { continue };
        for (strip, view) in [(left, a), (left + 1, b)] {
            let route = view.route;
            let analog = match route.analog {
                0..=15 => format!("Mic {}", route.analog + 1),
                16..=17 => format!("Aux {}", route.analog - 15),
                18 => "-".to_string(),
                _ => continue,
            };
            for (target, label) in [
                ("analog", analog),
                ("usb", format!("USB {}", route.usb + 1)),
                ("bank", format!("Bank {}", route.bank + 1)),
            ] {
                rows.insert((strip, target.into()), (label, view.guard(target)));
            }
        }
    }
    rows
}

/// Validate the complete XR18 input-selector set before capture/recall. Older
/// scenes with no input-route rows retain their legacy behavior.
pub(crate) fn scene_input_routes(
    driver: &openfader_proto_xair::XAirDriver,
    routing: &[StoredRoute],
    strips: &[StoredStrip],
    topo: &[openfader_core::StripFamily],
) -> anyhow::Result<Option<std::collections::BTreeMap<u16, Vec<crate::drivers::SceneRouteChange>>>>
{
    use openfader_proto_xair::{input::parse_source_label, input_routing::InputRoute};
    let usb_audio = driver.usb_audio() || !driver.known_model();
    let mut routes = super::xair_returns::scene_changes(driver, routing, topo)?;
    let mut parts: std::collections::BTreeMap<u16, [Option<i32>; 3]> =
        std::collections::BTreeMap::new();
    for row in routing
        .iter()
        .filter(|r| matches!(r.target.as_str(), "analog" | "usb" | "bank"))
    {
        let strip = row
            .key
            .as_deref()
            .and_then(|k| openfader_core::strip_index_for_key(topo, k))
            .map(|i| i as u16)
            .unwrap_or(row.strip);
        anyhow::ensure!(
            strip < 16,
            "snapshot input route points outside the input channels"
        );
        let (field, value) = match (row.target.as_str(), row.group.as_str(), row.index) {
            ("analog", "", 0) => (0, 18),
            ("analog", "Mic", n @ 1..=16) => (0, i32::from(n) - 1),
            ("analog", "Aux", n @ 1..=2) => (0, i32::from(n) + 15),
            ("usb", "USB", n @ 1..=18) => (1, i32::from(n) - 1),
            ("bank", "Bank", n @ 1..=2) => (2, i32::from(n) - 1),
            _ => anyhow::bail!("snapshot contains an invalid input route"),
        };
        let entry = parts.entry(strip).or_insert([None; 3]);
        anyhow::ensure!(
            entry[field].replace(value).is_none(),
            "snapshot repeats an input route"
        );
    }
    if parts.is_empty() && routes.is_empty() {
        return Ok(None);
    }
    anyhow::ensure!(
        parts.len() == 16,
        "snapshot input routes are incomplete"
    );
    for (strip, p) in parts {
        let analog = p[0].ok_or_else(|| anyhow::anyhow!("snapshot analog route missing"))?;
        let saved = strips
            .iter()
            .find(|s| {
                s.key
                    .as_deref()
                    .and_then(|k| openfader_core::strip_index_for_key(topo, k))
                    .map(|i| i as u16)
                    .unwrap_or(s.strip)
                    == strip
            })
            .and_then(|s| s.params.get("source"))
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("snapshot input source context missing"))?;
        // Compare the socket. Its name has changed since older scenes.
        let saved = parse_source_label(saved);
        let analog_source = match analog {
            0..=15 => Some(("Mic", (analog + 1) as u8)),
            16..=17 => Some(("Aux", (analog - 15) as u8)),
            18 => None,
            _ => unreachable!(),
        };
        let analog_change = crate::drivers::SceneRouteChange {
            target: "analog",
            desired: analog,
            max: 18,
            source: analog_source,
        };
        if !usb_audio {
            // A saved USB source can come from another model.
            anyhow::ensure!(
                p[2].unwrap_or(0) == 0 && saved == Some((0, analog)),
                "Scene uses a USB source on channel {}. This mixer has no USB audio",
                strip + 1
            );
            routes.insert(strip, vec![analog_change]);
            continue;
        }
        let route = InputRoute {
            analog,
            usb: p[1].ok_or_else(|| anyhow::anyhow!("snapshot USB route missing"))?,
            bank: p[2].ok_or_else(|| anyhow::anyhow!("snapshot input bank missing"))?,
        };
        let active = if route.bank == 0 { route.analog } else { route.usb };
        anyhow::ensure!(
            saved == Some((route.bank, active)),
            "snapshot input route and preamp source disagree on channel {}",
            strip + 1
        );
        routes.insert(
            strip,
            vec![
                analog_change,
                crate::drivers::SceneRouteChange {
                    target: "usb",
                    desired: route.usb,
                    max: 17,
                    source: Some(("USB", (route.usb + 1) as u8)),
                },
                crate::drivers::SceneRouteChange {
                    target: "bank",
                    desired: route.bank,
                    max: 1,
                    source: Some(("Bank", (route.bank + 1) as u8)),
                },
            ],
        );
    }
    Ok(Some(routes))
}

/// Compatibility selector mapping used by the XR18 adapter and its simulator fixture.
pub(crate) fn selector_change(
    expected: crate::engine::selector_session::InputRouteSelectors,
    desired: crate::engine::selector_session::InputRouteSelectors,
) -> anyhow::Result<(&'static str, Option<(&'static str, u8)>)> {
    if expected.analog != desired.analog {
        Ok(match desired.analog {
            0..=15 => ("analog", Some(("Mic", (desired.analog + 1) as u8))),
            16..=17 => ("analog", Some(("Aux", (desired.analog - 15) as u8))),
            18 => ("analog", None),
            _ => anyhow::bail!("invalid analog selector"),
        })
    } else if expected.usb != desired.usb {
        anyhow::ensure!((0..=17).contains(&desired.usb), "invalid usb selector");
        Ok(("usb", Some(("USB", (desired.usb + 1) as u8))))
    } else {
        anyhow::ensure!((0..=1).contains(&desired.bank), "invalid bank selector");
        Ok(("bank", Some(("Bank", (desired.bank + 1) as u8))))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InputRouteSelectors {
    pub analog: i32,
    pub usb: i32,
    pub bank: i32,
}

impl crate::engine::selector_session::SelectorSession {
    pub async fn read_input_route(&self, channel: u16) -> anyhow::Result<InputRouteSelectors> {
        self.check()?;
        let result = self.driver.input_route_guard(StripId(channel)).await;
        self.check()?;
        let value = result?.ok_or_else(|| anyhow::anyhow!("input route unsupported"))?;
        Ok(serde_json::from_value(value)?)
    }

    pub async fn guarded_single_selector_write(
        &self,
        channel: u16,
        expected: InputRouteSelectors,
        desired: InputRouteSelectors,
    ) -> anyhow::Result<()> {
        self.check()?;
        anyhow::ensure!(
            self.read_input_route(channel).await? == expected,
            "input route changed"
        );
        let differences = [
            expected.analog != desired.analog,
            expected.usb != desired.usb,
            expected.bank != desired.bank,
        ];
        anyhow::ensure!(
            differences.iter().filter(|v| **v).count() == 1,
            "exactly one selector must change"
        );
        let (target, source) = self.driver.selector_change(expected, desired)?;
        let guard = self
            .driver
            .input_route_guard(StripId(channel))
            .await?
            .ok_or_else(|| anyhow::anyhow!("Input route unavailable"))?;
        anyhow::ensure!(
            serde_json::from_value::<InputRouteSelectors>(guard.clone())? == expected
                && (target != "bank" || guard.get("peer").is_none()),
            "Input route or coupling changed"
        );
        let check = |_: &[StripId]| self.check();
        let result = self
            .driver
            .patch_target_guarded(StripId(channel), target, source, Some(&guard), &check)
            .await;
        self.check()?;
        result?;
        anyhow::ensure!(
            self.read_input_route(channel).await? == desired,
            "selector readback mismatch"
        );
        Ok(())
    }
}
