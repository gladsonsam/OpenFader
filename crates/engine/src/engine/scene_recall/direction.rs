//! What a recall makes quieter leaves first, and what it makes louder leaves
//! last. A recall that stops half way then leaves a channel too quiet rather
//! than too loud.
use super::*;
use crate::drivers::recall_group;
use std::collections::BTreeSet;

/// Smaller steps are only a matter of rounding.
const DB: f32 = 0.1;
/// How long a mixer may take to tell the levels, if only their order needs them.
const TOLD: Duration = Duration::from_secs(2);

/// How long a mixer may stay silent before the comparison ends. Every read
/// left over would wait for its own answer, and there are thousands.
const GONE: Duration = Duration::from_secs(3);

/// Ends when the mixer has not answered for that long.
async fn gone(drv: &dyn DynDriver) {
    while drv.silent_for() < GONE {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Settings of a scene that make a channel quieter or louder.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Level,
    /// A switch that lets something through when it has this value.
    Opens(bool),
}

/// Not for the fader and the mute, which the recall sets apart.
fn way(drv: &dyn DynDriver, id: &str, wanted: &ParamValue) -> Option<Way> {
    match wanted {
        ParamValue::Float(_) => (id != "fader" && is_level(id)).then_some(Way::Level),
        ParamValue::Bool(_) => {
            let sends = recall_group(drv, id).starts_with("sends_");
            (sends && !id.ends_with("_pre")).then(|| Way::Opens(!id.ends_with("_mute")))
        }
        ParamValue::Text(_) => None,
    }
}

/// Settings that a part of the recall sends.
#[derive(PartialEq, Eq)]
pub(super) enum Part {
    Quieter,
    /// The others, and at the end what gets louder.
    Rest,
}

/// How the settings of a scene differ from what the mixer has.
#[derive(Default)]
pub(super) struct Directions {
    /// Already right.
    pub(super) settled: HashSet<(u16, String)>,
    quieter: HashSet<(u16, String)>,
    /// Louder, or nobody knows.
    louder: HashSet<(u16, String)>,
    /// Channels that get louder, apart from their faders.
    pub(super) louder_strips: BTreeSet<u16>,
}

impl Directions {
    pub(super) fn part(&self, strip: u16, id: &str) -> Part {
        match self.quieter.contains(&(strip, id.to_string())) {
            true => Part::Quieter,
            false => Part::Rest,
        }
    }

    pub(super) fn louder(&self, strip: u16, id: &str) -> bool {
        self.louder.contains(&(strip, id.to_string()))
    }
}

impl Engine {
    /// Compare the settings of the scene with the mixer. `reviews` asks for all
    /// that would take many reads to review, one after the other, so that those
    /// that are right are left alone.
    pub(super) async fn scene_directions(
        &self,
        drv: &dyn DynDriver,
        strips: &[(&StoredStrip, u16)],
        (driver, scope, reviews): (&str, Option<&RecallScope>, bool),
        skip: &(dyn Fn(u16, &str) -> bool + Send + Sync),
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Directions> {
        use futures::stream::StreamExt;
        check()?;
        let sets = |saved: &StoredStrip, strip: u16, id: &str| {
            !drv.param_read_only(id)
                && !drv.scene_param_inert(&saved.params, id)
                && !skip(strip, id)
                && scope.is_none_or(|scope| scope.allows_param_for(drv, id))
        };
        let mut wanted = HashMap::new();
        let mut ways = Vec::new();
        let mut reviewed = HashSet::new();
        for (saved, strip) in strips {
            for (id, value) in &saved.params {
                let Ok(value) = json_to_param_value(value) else {
                    continue;
                };
                if !sets(saved, *strip, id) {
                    continue;
                }
                let way = way(drv, id, &value);
                let review = reviews
                    && (drv.scene_reads_first()
                        || matches!(id.as_str(), "gain" | "phantom")
                        || drv.send_edit_fields(id).is_some());
                if let Some(way) = way {
                    ways.push((*strip, id.clone(), way));
                    // They tell whether the present gain is that of the input
                    // that the recall selects.
                    for field in drv.param_write_context(id) {
                        let input = saved.params.get(*field).map(json_to_param_value);
                        if let Some(Ok(input)) = input.filter(|_| sets(saved, *strip, field)) {
                            wanted.insert((*strip, field.to_string()), input);
                        }
                    }
                }
                if review {
                    reviewed.insert((*strip, id.clone()));
                }
                if review || way.is_some() {
                    wanted.insert((*strip, id.clone()), value);
                }
            }
        }
        let mut reads = Vec::<futures::future::BoxFuture<'_, _>>::with_capacity(wanted.len());
        for (strip, id) in wanted.keys() {
            // An unreadable one takes the full review instead.
            reads.push(Box::pin(async move {
                let now = drv.get_param(StripId(*strip), id).await.ok()?;
                Some(((*strip, id.clone()), now))
            }));
        }
        let read: Vec<Option<((u16, String), ParamValue)>> = if reviews {
            tokio::select! {
                read = futures::future::join_all(reads) => read,
                () = gone(drv) => anyhow::bail!("The mixer does not answer: timed out"),
            }
        } else {
            let most = self.load_inflight(driver).max(1);
            let until = tokio::time::Instant::now() + TOLD;
            let mut answers = futures::stream::iter(reads).buffer_unordered(most);
            let mut read = Vec::new();
            while let Ok(Some(answer)) = tokio::time::timeout_at(until, answers.next()).await {
                read.push(answer);
            }
            read
        };
        let now: HashMap<(u16, String), ParamValue> = read.into_iter().flatten().collect();
        check()?;
        let right = |key: &(u16, String)| now.get(key).map(|now| Some(now) == wanted.get(key));
        // A gain that is right on the preamp in use says nothing about the
        // one that this recall selects.
        let moves = |strip: u16, id: &str, known: bool| {
            drv.param_write_context(id).iter().any(|field| {
                let key = (strip, field.to_string());
                match right(&key) {
                    Some(right) => !right,
                    None => !known && wanted.contains_key(&key),
                }
            })
        };
        let settled = reviewed
            .into_iter()
            .filter(|key| right(key) == Some(true) && !moves(key.0, &key.1, true));
        let mut found = Directions {
            settled: settled.collect(),
            ..Default::default()
        };
        for (strip, id, way) in ways {
            if moves(strip, &id, false) {
                // It follows its input, right after that is set.
                found.louder_strips.insert(strip);
                continue;
            }
            let key = (strip, id);
            let values = (now.get(&key), &wanted[&key], way);
            let (quieter, louder, much) = match values {
                (Some(ParamValue::Float(now)), ParamValue::Float(wanted), Way::Level) => {
                    let near = if key.1.ends_with("_level") { hands::SAME } else { DB };
                    (wanted < now, wanted > now, *wanted > now + near)
                }
                (Some(ParamValue::Bool(now)), ParamValue::Bool(wanted), Way::Opens(open)) => {
                    let opens = now != wanted && *wanted == open;
                    // The group switch of a send goes by its position, which
                    // is set before it.
                    let closes = now != wanted && !opens && !key.1.ends_with("_grpon");
                    (closes, opens, opens)
                }
                _ => (false, true, true),
            };
            if much {
                found.louder_strips.insert(strip);
            }
            if quieter {
                found.quieter.insert(key);
            } else if louder {
                found.louder.insert(key);
            }
        }
        Ok(found)
    }
}
