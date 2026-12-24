//! Strip pair links in a scene: preparation and verified recall.
use super::super::*;
use std::collections::BTreeSet;

pub(in crate::engine) struct InputLink {
    pub(in crate::engine) pair: [u16; 2],
    pub(in crate::engine) wanted: bool,
}

/// The family both members belong to.
fn pair_family(
    topo: &[openfader_core::StripFamily],
    pair: [u16; 2],
) -> Option<&openfader_core::StripFamily> {
    topo.iter()
        .find(|f| pair.iter().all(|i| f.contains(usize::from(*i))))
}

/// "Ch 1–2" or "Bus 3–4".
fn pair_label(topo: &[openfader_core::StripFamily], pair: [u16; 2]) -> String {
    let family = pair_family(topo, pair);
    let first = family.map_or(0, |f| f.first);
    let [a, b] = pair.map(|i| usize::from(i) + 1 - first);
    format!("{} {a}–{b}", family.map_or("Strips", |f| f.name_prefix))
}

impl Engine {
    pub(in crate::engine) async fn prepare_scene_input_links(
        &self,
        driver: &str,
        scene: &StoredScene,
        scope: Option<&RecallScope>,
        topo: &[openfader_core::StripFamily],
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Vec<InputLink>> {
        let drv = self.drv(driver);
        if drv.param_read_only("link")
            || scope.is_some_and(|s| !s.allows_param_for(drv.as_ref(), "link"))
        {
            return Ok(Vec::new());
        }
        let resolve = |s: &StoredStrip| {
            s.key
                .as_deref()
                .and_then(|k| openfader_core::strip_index_for_key(topo, k))
                .map(|i| i as u16)
                .unwrap_or(s.strip)
        };
        let pairs = drv.stereo_pairs();
        let mut selected = BTreeSet::new();
        for s in &scene.strips {
            let index = resolve(s);
            if s.params.contains_key("link") && scope.is_none_or(|sc| sc.matches_strip(index, topo))
            {
                let pair = pairs
                    .iter()
                    .find(|p| p.contains(&index))
                    .ok_or_else(|| anyhow::anyhow!("snapshot link target has no pair"))?;
                selected.insert(*pair);
            }
        }
        let mut result = Vec::new();
        for pair in selected {
            anyhow::ensure!(
                pair[0] != pair[1] && pair_family(topo, pair).is_some(),
                "invalid snapshot link pair"
            );
            let mut wanted = None;
            for row in &scene.strips {
                if pair.contains(&resolve(row)) {
                    if let Some(value) = row.params.get("link") {
                        let value = value.as_bool().ok_or_else(|| {
                            anyhow::anyhow!("snapshot link must be boolean")
                        })?;
                        anyhow::ensure!(
                            wanted.is_none_or(|v| v == value),
                            "conflicting snapshot link values"
                        );
                        wanted = Some(value);
                    }
                }
            }
            if let Some(wanted) = wanted {
                result.push(InputLink { pair, wanted });
            }
        }
        // Local scenes cannot currently present the native pairing
        // side effects. Stop before the first global/strip write.
        let states = futures::future::try_join_all(
            result
                .iter()
                .map(|link| self.read_scene_input_link(driver, link.pair, check)),
        )
        .await?;
        // One reason at a time. The other shows after this one is solved.
        for wanted in [true, false] {
            let pairs: Vec<_> = result
                .iter()
                .zip(&states)
                .filter(|(link, state)| link.wanted == wanted && **state != wanted)
                .map(|(link, _)| pair_label(topo, link.pair))
                .collect();
            if pairs.is_empty() {
                continue;
            }
            let are = if pairs.len() == 1 { "is" } else { "are" };
            let pairs = pairs.join(", ");
            return Err(anyhow::Error::new(super::Unfit(if wanted {
                format!("{pairs} {are} linked in the scene but not on the mixer. Link them there first")
            } else {
                format!("{pairs} {are} linked on the mixer but not in the scene. Unlink them there first")
            })));
        }
        Ok(result)
    }

    pub(in crate::engine) async fn read_scene_input_link(
        &self,
        driver: &str,
        pair: [u16; 2],
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<bool> {
        let mut state = None;
        let drv = self.drv(driver);
        check()?;
        let values = futures::future::try_join_all(
            pair.map(|member| drv.get_param(StripId(member), "link")),
        )
        .await?;
        check()?;
        for value in values {
            let ParamValue::Bool(value) = value else {
                anyhow::bail!("snapshot link unavailable");
            };
            anyhow::ensure!(
                state.is_none_or(|v| v == value),
                "snapshot link members disagree"
            );
            state = Some(value);
        }
        Ok(state.unwrap())
    }

    pub(in crate::engine) async fn restore_scene_input_links(
        &self,
        driver_writer: (&str, &str),
        links: &[InputLink],
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
        topo: &[openfader_core::StripFamily],
        out: &mut Vec<Event>,
    ) -> anyhow::Result<()> {
        let (driver, writer) = driver_writer;
        // Never apply a stale link on an operator's behalf.
        let states = futures::future::try_join_all(
            links
                .iter()
                .map(|link| self.read_scene_input_link(driver, link.pair, check)),
        )
        .await
        .map_err(|e| anyhow::anyhow!("{e}; mixer may be partly changed"))?;
        let reads = links.iter().zip(states).map(|(link, state)| async move {
            anyhow::ensure!(
                state == link.wanted,
                "{} changed. Review the pair again.",
                pair_label(topo, link.pair)
            );
            let mut verified = None;
            for attempt in 0..5 {
                check()?;
                let query_started = Instant::now();
                if self
                    .read_scene_input_link(driver, link.pair, check)
                    .await
                    .ok()
                    == Some(link.wanted)
                {
                    verified = Some(query_started);
                    break;
                }
                check()?;
                if attempt < 4 {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    check()?;
                }
            }
            verified.ok_or_else(|| anyhow::anyhow!("snapshot link readback failed"))
        });
        let verified = futures::future::try_join_all(reads)
            .await
            .map_err(|e| anyhow::anyhow!("{e}; mixer may be partly changed"))?;
        for (link, verified) in links.iter().zip(verified) {
            for member in link.pair {
                // A conservative query-start stamp prevents old-session
                // proof being inserted after a concurrent SyncEpoch.
                self.apply_received(
                    member,
                    "link",
                    &ParamValue::Bool(link.wanted),
                    verified,
                    Some(verified),
                );
                out.push(Event::Param {
                    ch: member,
                    field: "link".into(),
                    value: json!(link.wanted),
                    by: Some(writer.to_string()),
                    key: openfader_core::strip_key_for_index(topo, member as usize),
                    authority: Some("verified".into()),
                });
            }
        }
        Ok(())
    }

    pub(in crate::engine) async fn verify_scene_input_links(
        &self,
        driver: &str,
        links: &[InputLink],
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let states = futures::future::try_join_all(
            links
                .iter()
                .map(|link| self.read_scene_input_link(driver, link.pair, check)),
        )
        .await
        .map_err(|e| anyhow::anyhow!("{e}; mixer may be partly changed"))?;
        for (link, state) in links.iter().zip(states) {
            anyhow::ensure!(
                state == link.wanted,
                "snapshot link final readback changed; mixer may be partly changed"
            );
        }
        Ok(())
    }
}
