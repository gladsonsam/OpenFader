//! A scene can include a linked input only as a complete, reviewed pair.
//! On XR18 firmware 1.20 fdrmute controls LR fader and mute together.
//! LR pan remains independent on both sides in either policy.
use super::*;
use anyhow::{ensure, Result};
use openfader_core::layer_action::{SceneLinks, ScenePair};
use openfader_core::link_settings::StereoLinkSettings;

pub(super) const POLICY: &str = "/config/linkcfg/fdrmute";
const FADER_MUTE: usize = 3;

fn pair(strip: StripId, shared: bool, revision: u64) -> ScenePair {
    ScenePair {
        partner: StripId(strip.0 ^ 1),
        shared: if shared {
            vec![Control::Mute, Control::Fader]
        } else {
            vec![]
        },
        revision,
    }
}

impl XAirDriver {
    fn scene_link_current(&self, index: usize, linked: bool) -> bool {
        let last_write = self.link_writes.lock().unwrap()[index];
        self.link_cache.lock().unwrap()[index].is_some_and(|(at, value)| {
            value == linked
                && at.elapsed() <= MAX_SPAN
                && last_write
                    .is_none_or(|write| write < at && write.elapsed() > Duration::from_millis(500))
        })
    }

    fn scene_policy(&self) -> Result<(bool, u64)> {
        let (revision, current) = self.link_policy_cache.lock().unwrap()[FADER_MUTE];
        let (_, shared) = current
            .filter(|(at, _)| {
                at.elapsed() <= MAX_SPAN
                    && self.link_policy_pending.load(Ordering::Acquire) & (1 << FADER_MUTE) == 0
            })
            .ok_or_else(|| anyhow::anyhow!("Fader/mute policy unverified"))?;
        Ok((shared, revision))
    }

    async fn read_scene_policy(
        &self,
        session: &OscSession,
        generation: u64,
    ) -> Result<(bool, u64)> {
        let (at, msg) = session.query_received_timeout(POLICY, READ).await?;
        let [OscType::Int(value @ 0..=1)] = msg.args.as_slice() else {
            anyhow::bail!("Invalid fader/mute policy");
        };
        ensure!(msg.addr == POLICY, "Wrong fader/mute policy reply");
        let shared = *value == 1;
        {
            // The reply can precede its async cache observer. Admit only a
            // solicited sample, never covering up a newer conflicting event.
            let mut cache = self.link_policy_cache.lock().unwrap();
            ensure!(
                self.connection_generation.load(Ordering::Acquire) == generation
                    && self.link_policy_pending.load(Ordering::Acquire) & (1 << FADER_MUTE) == 0,
                "Link settings busy"
            );
            let (revision, current) = &mut cache[FADER_MUTE];
            if current.is_none_or(|(received, _)| received <= at) {
                if current.is_none_or(|(_, prior)| prior != shared) {
                    *revision = revision.wrapping_add(1);
                }
                *current = Some((at, shared));
            }
        }
        let policy = self.scene_policy()?;
        ensure!(policy.0 == shared, "Fader/mute policy changed");
        Ok(policy)
    }

    /// The selected input may have been repatched since capture. The
    /// subsequent layer review independently checks all three selectors
    /// and requires an unlinked input again at the actual send boundary.
    pub async fn layer_remap_scope(&self, strip: StripId) -> Result<SceneInput> {
        ensure!(self.layer_actions_available(), "Input controls unavailable");
        let route = self.input_route(strip).await?;
        Ok(SceneInput {
            pair: None,
            selectors: [
                ("analog", route.analog),
                ("usb", route.usb),
                ("bank", route.bank),
            ]
            .into_iter()
            .collect(),
        })
    }

    pub async fn layer_scene_links(
        &self,
        strips: &[StripId],
        saved: &StereoLinkSettings,
    ) -> Result<SceneLinks> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        let current = || {
            self.layer_actions_available()
                && self.connection_generation.load(Ordering::Acquire) == generation
        };
        ensure!(current(), "Input controls unavailable");
        let session = self.session().await?.as_ref().unwrap().clone();
        let links = self.layer_links(&session, current).await?;
        let policy = if links.contains(&true) {
            self.read_scene_policy(&session, generation)
                .await
                .ok()
                .filter(|(shared, _)| *shared == saved.policies[FADER_MUTE])
        } else {
            None
        };
        ensure!(current(), "Input connection changed");
        let mut inputs = SceneLinks::new();
        for &strip in strips {
            let (index, _) = channel_link_address(strip)?;
            if !self.scene_link_current(index, links[index]) {
                continue;
            }
            let paired = if links[index] {
                let Some((shared, revision)) = policy else {
                    continue;
                };
                let peer = pair(strip, shared, revision);
                if !strips.contains(&peer.partner) {
                    continue;
                }
                Some(peer)
            } else {
                None
            };
            inputs.insert(strip, paired);
        }
        Ok(inputs)
    }

    pub(super) async fn refresh_scene_policy(
        &self,
        session: &OscSession,
        generation: u64,
    ) -> Result<()> {
        self.read_scene_policy(session, generation).await?;
        Ok(())
    }

    /// Recheck both pairing and policy revisions at the physical send.
    /// Without a pinned scene, arranger actions still require independent inputs.
    pub(super) fn check_scene_links(&self, strips: &[StripId], scene: &[SceneInput]) -> Result<()> {
        for (&strip, input) in strips.iter().zip(scene) {
            let (index, _) = channel_link_address(strip)?;
            ensure!(
                self.scene_link_current(index, input.pair.is_some()),
                "Input link changed"
            );
            if let Some(saved) = &input.pair {
                let (shared, revision) = self.scene_policy()?;
                let partner = strips
                    .iter()
                    .position(|s| *s == saved.partner)
                    .ok_or_else(|| anyhow::anyhow!("Select both linked inputs"))?;
                ensure!(
                    *saved == pair(strip, shared, revision)
                        && scene[partner].pair.as_ref()
                            == Some(&pair(saved.partner, shared, revision)),
                    "Input link policy changed"
                );
            }
        }
        Ok(())
    }
}

pub(super) fn check_source(input: &SceneInput, route: &input_routing::InputRoute) -> Result<()> {
    ensure!(
        input.selectors.len() == 3
            && input.selectors.get("analog") == Some(&route.analog)
            && input.selectors.get("usb") == Some(&route.usb)
            && input.selectors.get("bank") == Some(&route.bank),
        "Scene input patch changed"
    );
    Ok(())
}
