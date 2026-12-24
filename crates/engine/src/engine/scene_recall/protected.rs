//! Channels and mixes that a show leaves as they are on a recall, and the
//! look at the mixer after it.
use super::*;
use std::collections::BTreeSet;

const GLOBALS: [&str; 8] = [
    "main",
    "fx",
    "routing",
    "mute_groups",
    "automix",
    "monitor",
    "rta",
    "link_settings",
];
/// The coarsest step a mixer may round a level to.
const ROUNDED: f32 = 0.01;
/// A mixer may need a moment before it reports what was written last.
const LOOKS: usize = 4;
const LOOK_AGAIN: Duration = Duration::from_millis(150);

/// A strip with the level and mute it has to have. None is not looked at.
pub(in crate::engine) type Wanted = (u16, Option<f32>, Option<bool>);

/// The strips a recall leaves alone, and the scope that holds the others.
#[derive(Default)]
pub(in crate::engine) struct Protected {
    strips: BTreeSet<u16>,
    scope: Option<RecallScope>,
}

impl Protected {
    /// No strip in particular, only the limits of a scoped recall.
    pub(in crate::engine) fn within(scope: Option<&RecallScope>) -> Self {
        Self {
            strips: BTreeSet::new(),
            scope: scope.cloned(),
        }
    }

    pub(super) fn scope(&self) -> Option<&RecallScope> {
        self.scope.as_ref()
    }

    pub(super) fn has(&self, strip: u16) -> bool {
        self.strips.contains(&strip)
    }

    pub(super) fn any(&self) -> bool {
        !self.strips.is_empty()
    }

    pub(super) fn strips(&self) -> impl Iterator<Item = u16> + '_ {
        self.strips.iter().copied()
    }

    /// Bus pairs whose link belongs to a protected bus.
    pub(super) fn bus_pairs(&self, topo: &[openfader_core::StripFamily]) -> BTreeSet<usize> {
        self.strips
            .iter()
            .filter_map(|strip| {
                let strip = usize::from(*strip);
                let family = topo
                    .iter()
                    .find(|family| family.kind == StripKind::Bus && family.contains(strip))?;
                Some((strip - family.first) / 2)
            })
            .collect()
    }
}

impl Engine {
    /// What the show `name` protects on this mixer. The other half of a linked
    /// pair comes with it, because the two cannot be set apart.
    pub(in crate::engine) async fn protected_by_show(
        &self,
        name: &str,
        driver: &str,
    ) -> anyhow::Result<Protected> {
        let keys = self
            .shows
            .read()
            .unwrap()
            .iter()
            .find(|show| show.name == name)
            .map(|show| show.protected.clone())
            .unwrap_or_default();
        let topo = self.driver_topology(driver);
        let count = self.driver_strips(driver);
        // Another mixer may not have all of them.
        let chosen: Vec<u16> = keys
            .iter()
            .filter_map(|key| openfader_core::strip_index_for_key(&topo, key))
            .filter(|index| *index < count)
            .map(|index| index as u16)
            .collect();
        if chosen.is_empty() {
            return Ok(Protected::default());
        }
        let drv = self.drv(driver);
        let linked = futures::future::try_join_all(chosen.iter().flat_map(|strip| {
            ["fader", "mute"].map(|field| drv.control_members(StripId(*strip), field))
        }))
        .await?;
        let mut strips: BTreeSet<u16> = chosen.into_iter().collect();
        strips.extend(linked.into_iter().flatten().map(|member| member.0));
        let main = strips
            .iter()
            .any(|strip| strip_is_kind(&topo, StripKind::Main, usize::from(*strip)));
        let scope = RecallScope {
            strips: Some(
                (0..count as u16)
                    .filter(|strip| !strips.contains(strip))
                    .collect(),
            ),
            globals: Some(
                GLOBALS
                    .into_iter()
                    .filter(|global| !main || *global != "main")
                    .map(String::from)
                    .collect(),
            ),
            ..Default::default()
        };
        Ok(Protected {
            strips,
            scope: Some(scope),
        })
    }

    /// The scene without the routing of the protected strips. A shared input
    /// bank that would change stays too, because it can feed one of them. Says
    /// whether one does.
    pub(super) async fn without_protected_routes(
        &self,
        scene: &StoredScene,
        protected: &Protected,
        drv: &dyn DynDriver,
        topo: &[openfader_core::StripFamily],
    ) -> (StoredScene, bool) {
        let mut scene = scene.clone();
        let inputs = protected.strips().any(|strip| {
            [StripKind::In, StripKind::Ret]
                .into_iter()
                .any(|kind| strip_is_kind(topo, kind, usize::from(strip)))
        });
        let mut banks = false;
        let mut routing = Vec::with_capacity(scene.routing.len());
        for row in std::mem::take(&mut scene.routing) {
            // The driver needs these complete. They get their present value.
            if drv.scene_input_route_target(&row.target) {
                routing.push(row);
                continue;
            }
            let strip = match &row.key {
                Some(key) => openfader_core::strip_index_for_key(topo, key).map(|i| i as u16),
                None if row.target.is_empty() => Some(row.strip),
                None => None,
            };
            if strip.is_some_and(|strip| protected.has(strip)) {
                continue;
            }
            if inputs && !row.target.is_empty() && drv.scene_route_feeds_preamp(&row.target) {
                let live = drv.read_output_route(&row.target).await;
                if !live.is_ok_and(|live| live.source == format!("{} {}", row.group, row.index)) {
                    banks = true;
                    continue;
                }
            }
            routing.push(row);
        }
        scene.routing = routing;
        (scene, banks)
    }

    /// The inputs that protected channels play now, where the scene knows
    /// inputs at all.
    pub(super) async fn protected_sources(
        &self,
        protected: &Protected,
        saved: &[(u16, bool)],
        drv: &dyn DynDriver,
    ) -> anyhow::Result<BTreeSet<String>> {
        let reads = saved
            .iter()
            .filter(|(strip, source)| *source && protected.has(*strip))
            .map(|(strip, _)| live_source(drv, *strip));
        let sources = futures::future::try_join_all(reads).await?;
        Ok(sources.into_iter().flatten().collect())
    }

    /// Whether this setting belongs to an input that a protected channel plays.
    pub(super) async fn reaches_protected(
        &self,
        protected: &Protected,
        sources: &BTreeSet<String>,
        saved: &StoredStrip,
        strip: u16,
        id: &str,
        drv: &dyn DynDriver,
    ) -> anyhow::Result<bool> {
        if !protected.any() || !drv.input_params().contains(&id) {
            return Ok(false);
        }
        let members = drv.control_members(StripId(strip), id).await?;
        if members.iter().any(|member| protected.has(member.0)) {
            return Ok(true);
        }
        if sources.is_empty() || !saved.params.contains_key("source") {
            return Ok(false);
        }
        let source = live_source(drv, strip).await?;
        Ok(source.is_some_and(|source| sources.contains(&source)))
    }

    /// The strips that a recall was to open and that are muted now that it has
    /// ended early. One that somebody muted meanwhile is not among them.
    pub(in crate::engine) async fn left_muted(
        &self,
        scene: &StoredScene,
        protected: &Protected,
        access: &SceneRecallAccess<'_>,
    ) -> Vec<u16> {
        // Another mixer, or one that is gone, says nothing about this.
        if !self.session_live(&access.driver, access.generation) {
            return Vec::new();
        }
        let topo = self.driver_topology(&access.driver);
        let wanted: Vec<Wanted> = scene
            .strips
            .iter()
            .filter(|saved| !saved.mute)
            .map(|saved| {
                let key = saved.key.as_deref();
                key.and_then(|key| openfader_core::strip_index_for_key(&topo, key))
                    .map_or(saved.strip, |index| index as u16)
            })
            .filter(|strip| !protected.has(*strip))
            .map(|strip| (strip, None, Some(false)))
            .collect();
        self.missed_levels(&access.driver, &wanted).await.0
    }

    /// Read the levels and mutes of these strips back. Returns the strips that
    /// are known not to be where the recall wanted them, and whether the mixer
    /// did not answer for some.
    pub(in crate::engine) async fn missed_levels(
        &self,
        driver: &str,
        wanted: &[Wanted],
    ) -> (Vec<u16>, bool) {
        let drv = self.drv(driver);
        let drv = drv.as_ref();
        let presses = self.recall_presses();
        let mut left: Vec<_> = wanted.to_vec();
        let mut silent = false;
        let mut wrong = Vec::new();
        for look in 0..LOOKS {
            if left.is_empty() {
                break;
            }
            if look > 0 {
                tokio::time::sleep(LOOK_AGAIN).await;
            }
            let reads = left.iter().map(|&(strip, fader, mute)| async move {
                let level = async {
                    match fader {
                        Some(_) => drv.get_fader(StripId(strip)).await.map(Some),
                        None => Ok(None),
                    }
                };
                let muted = async {
                    match mute {
                        Some(_) => drv.get_mute(StripId(strip)).await.map(Some),
                        None => Ok(None),
                    }
                };
                futures::try_join!(level, muted)
            });
            let reads = futures::future::join_all(reads).await;
            silent = reads
                .iter()
                .any(|read| read.as_ref().is_err_and(is_timeout_error));
            let answered = reads.iter().any(Result::is_ok);
            wrong.clear();
            // A strip without a level of its own has nothing to compare.
            left = left
                .into_iter()
                .zip(reads)
                .filter(|((strip, fader, muted), read)| match read {
                    Ok((level, mute)) => {
                        if let Some(mute) = mute {
                            presses.look(*strip, *mute);
                        }
                        // Who muted it during the recall wanted that.
                        let theirs = *mute == Some(true) && presses.by_hand(*strip);
                        let off = fader
                            .filter(|_| !presses.levels.taken(*strip))
                            .zip(*level)
                            .is_some_and(|(a, b)| (a - b).abs() > ROUNDED)
                            || (mute != muted && !theirs);
                        if off {
                            wrong.push(*strip);
                        }
                        off
                    }
                    Err(error) => is_timeout_error(error),
                })
                .map(|(row, _)| row)
                .collect();
            if !answered && !silent {
                return (Vec::new(), true);
            }
        }
        // What was not read is not known to be wrong.
        (wrong, silent)
    }
}

async fn live_source(drv: &dyn DynDriver, strip: u16) -> anyhow::Result<Option<String>> {
    Ok(match drv.get_param(StripId(strip), "source").await? {
        ParamValue::Text(source) => {
            let source = source.trim();
            (!matches!(source, "" | "-")).then(|| source.to_string())
        }
        _ => None,
    })
}
