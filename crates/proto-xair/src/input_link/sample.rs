//! Channel containers are the source of the reviewed values. Flatten
//! them in wire order to also catch individual leaf edits during review.
use super::*;
use crate::models::ModelFacts;
use std::collections::BTreeMap;

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Sample {
    pub values: BTreeMap<String, OscType>,
    roots: BTreeMap<String, Vec<String>>,
}

impl Sample {
    pub fn int(&self, path: &str) -> Result<i32> {
        match self.values.get(path) {
            Some(OscType::Int(value)) => Ok(*value),
            _ => bail!("Missing pair selector {path}"),
        }
    }

    pub fn insert(&mut self, path: &str, value: OscType) -> Result<()> {
        if let Some(old) = self.values.insert(path.to_owned(), value.clone()) {
            ensure!(old == value, "Pair changed during review");
        }
        Ok(())
    }

    pub(crate) fn row(&mut self, msg: OscMessage, shape: &str) -> Result<()> {
        let addr = &msg.addr;
        ensure!(
            msg.args.len() == shape.len()
                && shape
                    .bytes()
                    .zip(&msg.args)
                    .all(|(tag, value)| match (tag, value) {
                        (b'b', OscType::Int(0..=1)) | (b'i', OscType::Int(_)) => true,
                        (b'f', OscType::Float(v)) => (0.0..=1.0).contains(v),
                        (b's', OscType::String(name)) => look::validate_name(name).is_ok(),
                        _ => false,
                    }),
            "Invalid stereo pair readback {addr}"
        );
        if msg.args.len() == 1 && !addr.ends_with("/eq") {
            return self.insert(addr, msg.args[0].clone());
        }
        let suffixes = |names: &[&str]| {
            names
                .iter()
                .map(|name| format!("{addr}/{name}"))
                .collect::<Vec<_>>()
        };
        let paths: Vec<String> = match addr.as_str() {
            "/config/chlink" | "/config/buslink" => (0..msg.args.len())
                .map(|i| format!("{addr}/{}-{}", i * 2 + 1, i * 2 + 2))
                .collect(),
            "/config/linkcfg" => suffixes(&link_policy::IDS),
            addrs::SOLO_SW => (1..=target_solo::SIZE)
                .map(|i| format!("{addr}/{i:02}"))
                .collect(),
            _ if addr.starts_with("/routing/") => suffixes(&["src", "pos"]),
            _ if addr.starts_with("/bus/") && addr.ends_with("/config") => {
                suffixes(&["name", "color"])
            }
            _ if addr.ends_with("/config") => suffixes(&["name", "color", "insrc", "rtnsrc"]),
            _ if addr.starts_with("/bus/") && addr.ends_with("/eq") => suffixes(&["on", "mode"]),
            _ if addr.ends_with("/geq") => suffixes(&fx::GEQ_BANDS),
            _ if addr.ends_with("/automix") => suffixes(&["group", "weight"]),
            _ => sync_decode::expand(&msg)
                .into_iter()
                .map(|m| m.addr)
                .collect(),
        };
        ensure!(
            paths.len() == msg.args.len(),
            "Unrecognized stereo pair row {addr}"
        );
        for (path, value) in paths.iter().zip(msg.args) {
            self.insert(path, value)?;
        }
        self.roots.insert(msg.addr, paths);
        Ok(())
    }

    pub fn agrees(&self, msg: &OscMessage) -> Result<()> {
        let same = if let Some(paths) = self.roots.get(&msg.addr) {
            paths.len() == msg.args.len()
                && paths
                    .iter()
                    .zip(&msg.args)
                    .all(|(k, v)| self.values.get(k) == Some(v))
        } else if let Some(value) = self.values.get(&msg.addr) {
            msg.args.as_slice() == std::slice::from_ref(value)
        } else if msg.addr.starts_with("/headamp/") {
            // A line headamp has a verified gain leaf, but no verified
            // aggregate layout. Never ignore a parent refresh of that leaf.
            !self.values.contains_key(&format!("{}/gain", msg.addr))
        } else if msg.addr.ends_with("/gate") || msg.addr.ends_with("/dyn") {
            // A trim review reads only sidechain selectors on other strips.
            // An aggregate update can still change one of those leaves.
            let key = format!("{}/keysrc", msg.addr);
            self.values.get(&key).is_none_or(|value| {
                let expected = if msg.addr.ends_with("/gate") { 8 } else { 14 };
                msg.args.len() == expected
                    && sync_decode::expand(msg).into_iter().any(|leaf| {
                        leaf.addr == key && leaf.args.as_slice() == std::slice::from_ref(value)
                    })
            })
        } else {
            true
        };
        ensure!(same, "Pair changed. Review again.");
        Ok(())
    }

    pub(crate) async fn query(
        &mut self,
        session: &Arc<OscSession>,
        rows: Vec<(String, &'static str)>,
    ) -> Result<()> {
        // Bound the number of outstanding requests on the console.
        for chunk in rows.chunks(6) {
            let mut tasks = tokio::task::JoinSet::new();
            for (path, shape) in chunk {
                let (session, path, shape) = (session.clone(), path.clone(), *shape);
                tasks.spawn(async move {
                    let msg = session
                        .query_timeout(&path, Duration::from_millis(350))
                        .await
                        .with_context(|| format!("Missing pair readback {path}"))?;
                    Ok::<_, anyhow::Error>((msg, shape))
                });
            }
            while let Some(result) = tasks.join_next().await {
                let (msg, shape) = result??;
                self.row(msg, shape)?;
            }
        }
        Ok(())
    }
}

pub(super) fn root(strip: StripId) -> String {
    format!("/ch/{:02}", strip.0 + 1)
}

pub(crate) fn head(source: i32) -> String {
    format!("/headamp/{:02}", source + 1)
}

/// The full input scope includes processors and every send. Reviewed
/// group restores must not reopen a member whose signal path changed.
pub(crate) fn input_rows(member: StripId, rows: &mut Vec<(String, &'static str)>) {
    let channel = root(member);
    for (suffix, shape) in [
        ("config", "siii"),
        ("config/insrc", "i"),
        ("config/rtnsrc", "i"),
        ("preamp", "fbbbf"),
        ("preamp/rtnsw", "b"),
        ("preamp/rtntrim", "f"),
        ("gate", "bifffffi"),
        ("gate/filter", "bif"),
        ("dyn", "biiififfffffib"),
        ("dyn/filter", "bif"),
        ("eq", "b"),
        ("insert", "bi"),
        ("automix", "if"),
        ("mix", "bfbf"),
        ("grp", "ii"),
    ] {
        rows.push((format!("{channel}/{suffix}"), shape));
    }
    for band in 1..=4 {
        rows.push((format!("{channel}/eq/{band}"), "ifff"));
    }
    for slot in 1..=10 {
        rows.push((
            format!("{channel}/mix/{slot:02}"),
            if matches!(slot, 1 | 3 | 5) {
                "fbif"
            } else {
                "fbi"
            },
        ));
    }
}

/// Everything a stereo link can copy between two buses.
pub(crate) fn bus_rows(bus: usize, rows: &mut Vec<(String, &'static str)>) {
    for (suffix, shape) in [
        ("config", "si"),
        ("dyn", "biiififfffffib"),
        ("dyn/filter", "bif"),
        ("eq", "bi"),
        ("geq", "fffffffffffffffffffffffffffffff"),
        ("insert", "bi"),
        ("mix", "bfbf"),
        ("grp", "ii"),
    ] {
        rows.push((format!("/bus/{bus}/{suffix}"), shape));
    }
    for band in 1..=6 {
        rows.push((format!("/bus/{bus}/eq/{band}"), "ifff"));
    }
}

pub(super) async fn capture(
    session: &Arc<OscSession>,
    members: [StripId; 2],
    address: &str,
    linking: bool,
    model: &ModelFacts,
) -> Result<Sample> {
    let mut sample = Sample::default();
    let mut rows = vec![
        ("/config/chlink".into(), "bbbbbbbb"),
        (address.into(), "b"),
        ("/config/linkcfg".into(), "bbbb"),
        ("/config/buslink".into(), "bbb"),
    ];
    for id in link_policy::IDS {
        rows.push((format!("/config/linkcfg/{id}"), "b"));
    }
    for member in members {
        input_rows(member, &mut rows);
    }
    sample.query(session, rows).await?;
    let mut heads = Vec::new();
    for member in members {
        let channel = root(member);
        let source = sample.int(&format!("{channel}/config/insrc"))?;
        ensure!(
            (0..=18).contains(&source)
                && (0..=17).contains(&sample.int(&format!("{channel}/config/rtnsrc"))?),
            "Unknown input patch"
        );
        if source >= 16 {
            ensure!(!linking, "Select two mic or line inputs before linking");
            continue;
        }
        // The mixer also stores a gain and 48 V for sources without a preamp.
        // They change nothing there and are not part of the review.
        if model.has_mic_preamp(source) && !heads.contains(&source) {
            heads.push(source);
        }
    }
    let mut rows = Vec::new();
    for &source in &heads {
        let h = head(source);
        rows.push((h.clone(), "fb"));
        rows.push((format!("{h}/gain"), "f"));
        rows.push((format!("{h}/phantom"), "b"));
    }
    if linking && sample.int("/config/linkcfg/preamp")? == 1 && heads.len() == 2 {
        for ch in 0..addrs::INPUT_CHANNELS {
            if !members.contains(&StripId(ch)) {
                // Include dormant inputs. Link can change physical gain
                // even with both channels currently on USB.
                rows.push((format!("{}/config", root(StripId(ch))), "siii"));
                rows.push((format!("{}/config/insrc", root(StripId(ch))), "i"));
            }
        }
    }
    sample.query(session, rows).await?;
    for source in heads {
        let h = head(source);
        let Some(OscType::Float(wire)) = sample.values.get(&format!("{h}/gain")) else {
            bail!("Missing preamp level")
        };
        preamp::mic_gain_db(*wire)?;
    }
    Ok(sample)
}
