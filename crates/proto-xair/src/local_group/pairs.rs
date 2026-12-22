//! Use the scene driver's verified link revision and fader/mute policy.
//! A monitor send's wider propagation never authorizes a Main edit.
use super::*;
use openfader_core::layer_action::{SceneLinks, ScenePair};

const POLICY: &str = "/config/linkcfg/fdrmute";

pub(super) fn rows(strips: &[StripId], rows: &mut Vec<(String, &'static str)>) -> Result<()> {
    rows.push(("/config/linkcfg".into(), "bbbb"));
    rows.push((POLICY.into(), "b"));
    let mut seen = BTreeSet::new();
    for &s in strips {
        let (_, path) = channel_link_address(s)?;
        if seen.insert(path.clone()) {
            rows.push((path, "b"));
        }
    }
    Ok(())
}

fn shared(links: &SceneLinks, [a, b]: [StripId; 2]) -> Result<[ScenePair; 2]> {
    let get = |s, p| -> Result<ScenePair> {
        let pair = links
            .get(&s)
            .and_then(Option::as_ref)
            .context("Input pair unavailable")?;
        ensure!(
            pair.partner == p
                && pair.shared.contains(&Control::Mute)
                && pair.shared.contains(&Control::Fader),
            "Fader and mute are independent"
        );
        Ok(pair.clone())
    };
    let sides = [get(a, b)?, get(b, a)?];
    ensure!(
        sides[0].revision == sides[1].revision && a.0 < b.0,
        "Input pair changed"
    );
    Ok(sides)
}

impl XAirDriver {
    async fn group_links(&self, strips: &[StripId]) -> Result<SceneLinks> {
        let settings = self.read_link_settings_snapshot().await?;
        self.layer_scene_links(strips, &settings).await
    }

    /// Inspect only. Both sides must be available and agree. A missing or
    /// independent coupling policy never removes the ordinary single inputs.
    pub async fn local_group_pairs(&self, strips: &[StripId]) -> Result<Vec<[StripId; 2]>> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        let links = self.group_links(strips).await?;
        let mut candidates = Vec::new();
        for &s in strips {
            if let Some(Some(pair)) = links.get(&s) {
                let ids = [s, pair.partner];
                if let Ok(sides) = shared(&links, ids) {
                    candidates.push((ids, sides));
                }
            }
        }
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        let selected = candidates
            .iter()
            .flat_map(|(ids, _)| *ids)
            .collect::<Vec<_>>();
        let session = self.session().await?.as_ref().unwrap().clone();
        let sample = read_scope(self.model_facts(), &session, &selected, false, true).await?;
        ensure!(
            self.connection_generation.load(Ordering::Acquire) == generation
                && self.layer_actions_available(),
            "Connection changed"
        );
        let values = |s: StripId, pair: ScenePair| -> Result<_> {
            scope(&sample, s, Some(pair))?;
            let (_, root) = strip_root(s.0)?;
            let Some(OscType::Float(v)) = sample.values.get(&strip_mix_fader(&root)) else {
                anyhow::bail!("Missing input level")
            };
            let fader = self
                .layer_scene_number(Control::Fader, *v)
                .context("Unknown input level")?;
            Ok((fader, sample.int(&strip_mix_on(&root))?))
        };
        Ok(candidates
            .into_iter()
            .filter_map(|(ids, [a, b])| {
                (values(ids[0], a).ok()? == values(ids[1], b).ok()?).then_some(ids)
            })
            .collect())
    }

    pub(super) async fn group_inputs(
        &self,
        sample: &Sample,
        strips: &[StripId],
        selected: &[[StripId; 2]],
    ) -> Result<Vec<SceneInput>> {
        let mut pairs = vec![None; strips.len()];
        if !selected.is_empty() {
            let links = self.group_links(strips).await?;
            for &ids in selected {
                let i = strips
                    .windows(2)
                    .position(|w| w == ids)
                    .context("Select both linked inputs")?;
                ensure!(
                    pairs[i].is_none() && pairs[i + 1].is_none(),
                    "Repeated input pair"
                );
                let [left, right] = shared(&links, ids)?;
                pairs[i] = Some(left);
                pairs[i + 1] = Some(right);
            }
        }
        strips
            .iter()
            .zip(pairs)
            .map(|(&s, p)| scope(sample, s, p))
            .collect()
    }
}

pub(super) fn verify(sample: &Sample, s: StripId, pair: Option<&ScenePair>) -> Result<()> {
    ensure!(
        sample.int(&channel_link_address(s)?.1)? == i32::from(pair.is_some()),
        "Input link changed"
    );
    if pair.is_some() {
        ensure!(sample.int(POLICY)? == 1, "Fader and mute are independent");
    }
    Ok(())
}
