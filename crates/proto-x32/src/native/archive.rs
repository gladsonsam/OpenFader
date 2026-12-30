//! Current mix/routing node archives and guarded import.

use super::*;
use std::collections::HashMap;

/// Socket connected only to this mixer, for raw node traffic.
pub(super) async fn node_socket(
    session: &Arc<OscSession>,
) -> anyhow::Result<tokio::net::UdpSocket> {
    let peer = session
        .socket()
        .peer_addr()
        .map_err(|e| anyhow::anyhow!("x32 native: no desk peer ({e:#})"))?;
    let socket = tokio::net::UdpSocket::bind("0.0.0.0:0")
        .await
        .map_err(|e| anyhow::anyhow!("x32 native: node socket ({e:#})"))?;
    // Only this mixer can answer.
    socket
        .connect(peer)
        .await
        .map_err(|e| anyhow::anyhow!("x32 native: node socket ({e:#})"))?;
    Ok(socket)
}

/// `/node` read: request path without leading slash. The desk answers
/// addressed `node` (no slash), which the shared session decoder drops
/// (only slashless `meters/N` has a repair fallback), so node traffic
/// uses a short-lived raw socket and correlates by the echoed path
/// prefix. Callers must serialize node traffic (the shared write lane)
/// so a foreign `/node` reply cannot be mistaken for ours; replies are
/// attributed by `"<path> "` / `"<path>\n"` prefix, never by timing.
async fn read_node_text(session: &Arc<OscSession>, path: &str) -> anyhow::Result<String> {
    let bare = path.strip_prefix('/').unwrap_or(path);
    let socket = node_socket(session).await?;
    let out =
        openfader_transport::osc::encode_message("/node", vec![OscType::String(bare.into())])?;
    socket
        .send(&out)
        .await
        .map_err(|e| anyhow::anyhow!("x32 native: /node send ({e:#})"))?;
    let deadline = tokio::time::Instant::now() + LEAF_TIMEOUT;
    let mut buf = vec![0u8; 4096];
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            anyhow::bail!("x32 native: /node {path} timed out");
        }
        let n = tokio::time::timeout(deadline - now, socket.recv(&mut buf))
            .await
            .map_err(|_| anyhow::anyhow!("x32 native: /node {path} timed out"))?
            .map_err(|e| anyhow::anyhow!("x32 native: /node recv ({e:#})"))?;
        let Some(text) = decode_node_text(&buf[..n]) else {
            continue;
        };
        if text == path
            || text.starts_with(&format!("{path} "))
            || text.starts_with(&format!("{path}\n"))
        {
            return Ok(text);
        }
    }
}

/// Decode a raw desk datagram into node text, accepting the slashless
/// `node` address the shared decoder rejects (rosc requires a leading
/// slash; only `meters/N` has a repair fallback there). Hand-parsed OSC:
/// `node\0\0\0\0 ,s\0\0 <text>\0...`.
pub(super) fn decode_node_text(buf: &[u8]) -> Option<String> {
    let end = buf.iter().position(|&b| b == 0)?;
    if &buf[..end] != b"node" {
        return None;
    }
    let mut off = (end + 4) & !3;
    let tag_end = buf.get(off..)?.iter().position(|&b| b == 0)?;
    if &buf[off..off + tag_end] != b",s" {
        return None;
    }
    off = (off + tag_end + 4) & !3;
    let text_end = buf.get(off..)?.iter().position(|&b| b == 0)?;
    // A name can end in the middle of a letter. It must not hide the line.
    Some(String::from_utf8_lossy(&buf[off..off + text_end]).into_owned())
}

/// `/` node write: single string `"<path-without-slash> <values>"`.
async fn write_node_text(
    session: &Arc<OscSession>,
    path: &str,
    values: &str,
) -> anyhow::Result<()> {
    let bare = path.strip_prefix('/').unwrap_or(path);
    session
        .send("/", vec![OscType::String(format!("{bare} {values}"))])
        .await?;
    Ok(())
}

/// A lost answer must not make a setting look missing.
const READ_ROUNDS: usize = 3;
/// How often settings that the mixer did not take are sent again.
const SEND_AGAIN: usize = 2;

async fn read_node(session: &Arc<OscSession>, path: &str) -> anyhow::Result<String> {
    let mut read = read_node_text(session, path).await;
    for _ in 1..READ_ROUNDS {
        if read.is_ok() {
            break;
        }
        read = read_node_text(session, path).await;
    }
    read
}

/// The values of a node line, without its path.
fn node_values<'a>(path: &str, text: &'a str) -> &'a str {
    text.strip_prefix(path).unwrap_or(text).trim()
}

/// The nodes that every mixer has, and those that only later firmware has.
fn kind_nodes(kind: &str) -> anyhow::Result<(&'static [String], &'static [&'static str])> {
    match kind {
        "scene" => Ok((
            tables::SCENE_NODES.as_slice(),
            tables::SCENE_NODES_LATER,
        )),
        "routing" => Ok((
            tables::ROUTE_NODES.as_slice(),
            tables::ROUTE_NODES_LATER,
        )),
        _ => anyhow::bail!("x32 native: unknown archive kind {kind:?} (scene|routing)"),
    }
}

/// The first few of a list, for a message.
fn some_of(paths: &[String]) -> String {
    let more = if paths.len() > 8 { ", …" } else { "" };
    format!("{}{more}", paths[..paths.len().min(8)].join(", "))
}

/// Node paths accepted for archive export/import. Anything outside this
/// allowlist (scene set, routing set, channel/fx preset templates, plus the
/// `/-show` inventory leaves themselves) is rejected before any write.
fn node_allowlisted(path: &str) -> bool {
    if !(path.starts_with('/') && !path.contains("..") && !path.contains('\0')) {
        return false;
    }
    if path.starts_with("/-show/showfile/") || path.starts_with("/config/") {
        return true;
    }
    if tables::SCENE_NODES.iter().any(|p| p.as_str() == path)
        || tables::SCENE_NODES_LATER.contains(&path)
        || tables::ROUTE_NODES.iter().any(|p| p.as_str() == path)
    {
        return true;
    }
    for fam in ["/ch/", "/auxin/", "/fxrtn/", "/bus/", "/mtx/", "/fx/"] {
        if let Some(rest) = path.strip_prefix(fam) {
            let suffix = rest.split_once('/').map(|(_, s)| s).unwrap_or(rest);
            if tables::CH_PRESET_SUFFIXES.contains(&suffix)
                || tables::FX_PRESET_SUFFIXES.contains(&suffix)
            {
                return true;
            }
        }
    }
    path.starts_with("/headamp/") || path.starts_with("/outputs/") || path.starts_with("/-libs/")
}

/// Validate a local archive document without touching the mixer.
pub fn validate_archive(archive: &Value) -> anyhow::Result<Value> {
    anyhow::ensure!(
        archive["schema"] == ARCHIVE_SCHEMA,
        "x32 native: unknown archive schema"
    );
    let kind = archive["kind"].as_str().unwrap_or("");
    let nodes = archive["nodes"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("x32 native: archive has no nodes array"))?;
    anyhow::ensure!(
        !nodes.is_empty() && nodes.len() <= 4096,
        "x32 native: archive node count out of bounds"
    );
    let (always, later) = kind_nodes(kind)?;
    for node in nodes {
        let path = node["path"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("x32 native: archive node without path"))?;
        let text = node["text"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("x32 native: archive node without text"))?;
        anyhow::ensure!(
            (always.iter().any(|p| p.as_str() == path) || later.contains(&path)) && node_allowlisted(path),
            "x32 native: archive path {path:?} outside the {kind} allowlist"
        );
        anyhow::ensure!(
            text.len() <= 2048 && !text.contains('\0'),
            "x32 native: archive node text out of bounds"
        );
        // Without its own path in front, all of it would be sent as values.
        let line = text.trim_end();
        anyhow::ensure!(
            !line.contains(['\n', '\r'])
                && line
                    .strip_prefix(path)
                    .is_some_and(|values| values.is_empty() || values.starts_with(' ')),
            "x32 native: archive node text does not belong to {path:?}"
        );
    }
    Ok(json!({
        "schema": ARCHIVE_SCHEMA, "kind": kind,
        "slot": archive.get("slot").cloned().unwrap_or(Value::Null),
        "name": archive.get("name").cloned().unwrap_or(Value::Null),
        "nodes": nodes.len(),
    }))
}

impl X32Driver {
    /// Read the current mix as an X32 scene document. Node traffic shares the
    /// write lane; every base node must answer, while later-firmware nodes are
    /// written only when this mixer has them.
    pub async fn capture_scene_text(
        &self,
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<String> {
        let session = self.session()?;
        let _guard = self.writes.write().await;
        self.ensure_current(&session)?;
        anyhow::ensure!(check(), "x32 native: session changed before scene capture");
        let paths: Vec<&'static str> = tables::SCENE_NODES
            .iter()
            .map(String::as_str)
            .chain(tables::SCENE_NODES_LATER.iter().copied())
            .collect();
        let read = fan_out_simple(paths.clone(), |path: &'static str| {
            let session = session.clone();
            async move { (path, read_node(&session, path).await) }
        })
        .await;
        let mut lines: HashMap<&'static str, String> = HashMap::new();
        for (path, result) in read {
            match result {
                Ok(text) => {
                    let line = text.trim_end();
                    anyhow::ensure!(
                        !line.contains(['\n', '\r'])
                            && line.strip_prefix(path).is_some_and(|values| {
                                values.is_empty() || values.starts_with(' ')
                            }),
                        "x32 native: scene node {path} has an unexpected reply"
                    );
                    lines.insert(path, line.to_string());
                }
                Err(error) if tables::SCENE_NODES.iter().any(|p| p.as_str() == path) => {
                    anyhow::bail!("x32 native: scene node {path} unreadable: {error:#}");
                }
                Err(_) => {}
            }
        }
        let mut text = String::from("#4.0# \"OpenFader\" \"\" %000000000 1\n");
        for path in paths {
            if let Some(line) = lines.get(path) {
                text.push_str(line);
                text.push('\n');
            }
        }
        anyhow::ensure!(
            text.len() <= crate::scene_file::MAX_FILE_BYTES,
            "Scene exceeds size limit"
        );
        self.ensure_current(&session)?;
        anyhow::ensure!(check(), "x32 native: session changed during scene capture");
        Ok(text)
    }

    pub(super) async fn export_archive_into(
        &self,
        session: &Arc<OscSession>,
        state: &Mutex<NativeState>,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
    ) -> anyhow::Result<Value> {
        let kind = action_str(action, "kind")?;
        let (always, later) = kind_nodes(kind)?;
        anyhow::ensure!(
            kind != "scene" || action.get("slot").is_none(),
            "x32 native: stored-scene export is unavailable; reopen Export current mix"
        );
        let mut paths: Vec<&'static str> = later.to_vec();
        paths.extend(always.iter().map(String::as_str));
        anyhow::ensure!(
            valid_export_expectation(expected),
            "x32 native: refresh first"
        );
        let _guard = self.writes.write().await;
        self.ensure_current(session)?;
        anyhow::ensure!(check(), "x32 native: session changed before export");
        // Bounded concurrent node reads; failures are collected, never hidden.
        let mut nodes = Vec::new();
        let mut failed: Vec<String> = Vec::new();
        let mut absent: Vec<String> = Vec::new();
        let mut read = fan_out_simple(paths.clone(), |path: &'static str| {
            let session = session.clone();
            async move { (path, read_node(&session, path).await) }
        })
        .await;
        // Answers come in any order. An import sends them in the order of the file.
        read.sort_by_key(|(path, _)| paths.iter().position(|p| p == path));
        for (path, got) in read {
            match got {
                Ok(text) => nodes.push(json!({"path": path, "text": text})),
                Err(_) if later.contains(&path) => absent.push(path.into()),
                Err(_) => failed.push(path.into()),
            }
        }
        anyhow::ensure!(check(), "x32 native: session changed during export");
        self.ensure_current(session)?;
        let archive = json!({
            "schema": ARCHIVE_SCHEMA, "kind": kind, "slot": Value::Null,
            "source": if kind == "scene" { "current_mix" } else { "current_routing" },
            "name": action.get("name").cloned().unwrap_or(Value::Null),
            "nodes": nodes,
        });
        let status = if failed.is_empty() {
            "confirmed"
        } else {
            "uncertain"
        };
        let source_label = if kind == "scene" { "mix" } else { "routing" };
        let mut message = if failed.is_empty() {
            format!(
                "Read {} node lines of the current {source_label}. This is an OpenFader file, not a file for the USB drive of the mixer.",
                nodes.len()
            )
        } else {
            format!(
                "Partial current {source_label} export: {} node lines captured, {} unreadable ({}). Not a desk USB file; re-export on a reliable link before relying on it.",
                nodes.len(),
                failed.len(),
                some_of(&failed)
            )
        };
        if !absent.is_empty() {
            message.push_str(&format!(
                " This mixer does not report {}, so the file is without them.",
                some_of(&absent)
            ));
        }
        let mut result =
            openfader_core::native_library::receipt(status, message, self.inventory_or_null(state));
        result["archive"] = archive;
        if !failed.is_empty() {
            result["unreadable"] = json!(failed);
        }
        Ok(result)
    }

    pub(super) async fn import_archive_into(
        &self,
        session: &Arc<OscSession>,
        state: &Mutex<NativeState>,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
    ) -> anyhow::Result<Value> {
        let archive = action
            .get("archive")
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("x32 native: missing archive"))?;
        let summary = validate_archive(&archive)?;
        anyhow::ensure!(
            valid_export_expectation(expected),
            "x32 native: refresh first"
        );
        let nodes = archive["nodes"].as_array().cloned().unwrap_or_default();
        let _guard = self.writes.write().await;
        self.ensure_current(session)?;
        anyhow::ensure!(check(), "x32 native: session changed before import");
        // Phase 1: back up current values of every affected path. Fail
        // closed: without a complete backup there is no safe rollback, so
        // nothing is written.
        let mut backup = Vec::new();
        for (path, got) in fan_out_simple(nodes.clone(), |node: Value| {
            let session = session.clone();
            async move {
                let path = node["path"].as_str().unwrap_or("").to_string();
                let got = read_node(&session, &path).await;
                (path, got)
            }
        })
        .await
        {
            match got {
                Ok(text) => backup.push(json!({"path": path, "text": text})),
                Err(error) => {
                    anyhow::bail!(
                        "Import refused: current value of {path:?} unreadable ({error:#}); no safe rollback exists so nothing was written."
                    );
                }
            }
        }
        // Going back needs the same order as the import.
        backup.sort_by_key(|saved| nodes.iter().position(|node| node["path"] == saved["path"]));
        anyhow::ensure!(check(), "x32 native: session changed during backup");
        self.ensure_current(session)?;
        // Phase 2: write each node line sequentially. A mid-sequence
        // failure stops the sequence; progress (applied vs pending) plus
        // the backup captured above are reported so the caller can roll
        // back by re-importing it.
        let mut applied: Vec<String> = Vec::new();
        let mut failed: Vec<String> = Vec::new();
        for node in &nodes {
            let path = node["path"].as_str().unwrap_or("");
            let text = node["text"].as_str().unwrap_or("");
            let values = node_values(path, text);
            if !check() || self.ensure_current(session).is_err() {
                failed.push(format!("{path} (session changed; stopped)"));
                break;
            }
            match write_node_text(session, path, values).await {
                Ok(()) => applied.push(path.to_string()),
                Err(error) => {
                    failed.push(format!("{path} ({error:#})"));
                    break;
                }
            }
        }
        // Phase 3: the mixer does not answer a node write, and a packet can get
        // lost. That leaves the line from before the import, and it is sent
        // again. Any other line is what somebody set since, and it stays.
        let before = |path: &str| {
            let saved = backup.iter().find(|saved| saved["path"] == path)?;
            Some(node_values(path, saved["text"].as_str()?))
        };
        let mut differing = self.differing(session, &nodes, &applied).await;
        for _ in 0..SEND_AGAIN {
            let lost: Vec<&str> = differing
                .iter()
                .filter(|(path, now)| {
                    now.as_deref()
                        .is_some_and(|now| before(path) == Some(node_values(path, now)))
                })
                .map(|(path, _)| path.as_str())
                .collect();
            if lost.is_empty() || !failed.is_empty() {
                break;
            }
            for node in &nodes {
                let path = node["path"].as_str().unwrap_or("");
                if !lost.contains(&path) {
                    continue;
                }
                let values = node_values(path, node["text"].as_str().unwrap_or(""));
                if !check() || self.ensure_current(session).is_err() {
                    failed.push(format!("{path} (session changed; stopped)"));
                    break;
                }
                if let Err(error) = write_node_text(session, path, values).await {
                    failed.push(format!("{path} ({error:#})"));
                    break;
                }
            }
            differing = self.differing(session, &nodes, &applied).await;
        }
        let unverified: Vec<String> = differing.into_iter().map(|(path, _)| path).collect();
        self.scene_names.lock().unwrap().read_again(0..SCENE_SLOTS as u8);
        if let Ok(mut cache) = state.lock() {
            cache.revision += 1;
            cache.generation = cache.revision;
            cache.complete = false;
        }
        let (status, message) = if !failed.is_empty() {
            let message = format!(
                "Import stopped after {} of {} node lines at {}.",
                applied.len(),
                nodes.len(),
                some_of(&failed)
            );
            ("uncertain", message)
        } else if !unverified.is_empty() {
            let message = format!(
                "Imported {} node lines, but the mixer reports other values for {}: {}.",
                nodes.len(),
                unverified.len(),
                some_of(&unverified)
            );
            ("uncertain", message)
        } else {
            let message = format!(
                "Imported {} node lines. The mixer reports all of them.",
                nodes.len()
            );
            ("confirmed", message)
        };
        let mut result =
            openfader_core::native_library::receipt(status, message, self.inventory_or_null(state));
        result["progress"] = json!({
            "attempted": nodes.len(), "applied": applied.len(),
            "failed": failed, "unverified": unverified,
        });
        result["backup"] = json!({"schema": ARCHIVE_SCHEMA, "kind": summary["kind"],
            "nodes": backup, "note": "Pre-import values. Re-import to roll back."});
        Ok(result)
    }

    /// The sent nodes that the mixer does not report as they are in the file,
    /// with the line it reports. `None` when it could not be read.
    async fn differing(
        &self,
        session: &Arc<OscSession>,
        nodes: &[Value],
        sent: &[String],
    ) -> Vec<(String, Option<String>)> {
        let read: std::collections::HashMap<String, String> =
            fan_out_simple(sent.to_vec(), |path: String| {
                let session = session.clone();
                async move {
                    let read = read_node(&session, &path).await.ok();
                    read.map(|text| (path, text))
                }
            })
            .await
            .into_iter()
            .flatten()
            .collect();
        let mut differing = Vec::new();
        for node in nodes {
            let path = node["path"].as_str().unwrap_or("");
            let text = node["text"].as_str().unwrap_or("");
            if !sent.iter().any(|p| p.as_str() == path) {
                continue;
            }
            let now = read.get(path).cloned();
            let there = now.as_deref().map(|now| node_values(path, now));
            if there != Some(node_values(path, text)) {
                differing.push((path.to_string(), now));
            }
        }
        differing
    }
}

fn valid_export_expectation(expected: &Value) -> bool {
    expected.get("provider") == Some(&json!("x32"))
        && expected.get("complete") == Some(&json!(true))
}
