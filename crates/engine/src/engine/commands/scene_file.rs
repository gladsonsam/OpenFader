//! Unicast scene documents. Offline edits have no desk dependency. A
//! separate explicit capture can supply a read-only current mix document.
use super::*;
use crate::drivers::SceneFileCodec;
use anyhow::{ensure, Context};
use serde_json::json;

mod compare;

// A UTF-8 source may double in size when quoted for JSON. Reserve room for
// the patch and result metadata too. File size is additionally codec-bound.
const MAX_REQUEST_BYTES: usize = 3 << 20;
const MAX_RESULT_BYTES: usize = 4 << 20;

impl Engine {
    pub(super) async fn scene_file_result(
        &self,
        request_id: String,
        action: Value,
        writer: &str,
    ) -> Event {
        let result = if request_id.is_empty() || request_id.len() > 128 {
            return Event::SceneFileResult {
                request_id: String::new(),
                result: json!({"ok":false,"message":"Invalid scene file request ID"}),
            };
        } else if matches!(action["op"].as_str(), Some("capture" | "compare")) {
            self.capture_scene_file(&action, writer).await
        } else if action["op"] == "formats" {
            self.scene_file_formats(&action, writer)
        } else {
            self.offline_scene_file(action).await
        };
        Event::SceneFileResult {
            request_id,
            result: result.unwrap_or_else(|err| json!({"ok":false,"message":err.to_string()})),
        }
    }

    fn scene_file_current(&self, writer: &str, provider: &str, epoch: u64) -> bool {
        self.has_client(writer)
            && self.connection_gen.load(Ordering::Acquire) == epoch
            && !self.reads_suspended.load(Ordering::Acquire)
            && self.hydrating.load(Ordering::Acquire) == 0
            && !self.offline.read().unwrap().active
            && self.link.read().unwrap().state == "connected"
            && self.active_driver() == provider
    }

    fn scene_file_formats(&self, action: &Value, writer: &str) -> anyhow::Result<Value> {
        ensure!(
            action.as_object().is_some_and(|a| a.len() == 1),
            "Format discovery takes no scene data"
        );
        let epoch = self.connection_gen.load(Ordering::Acquire);
        let mut formats = Vec::new();
        for provider in driver_names(&self.drivers) {
            let Some(entry) = self.drivers.get(&provider) else {
                continue;
            };
            let driver = &entry.driver;
            let mut describe = |codec: SceneFileCodec, available: bool| {
                formats.push(
                    json!({"provider":provider,"format":codec.format,"label":codec.label,
                    "extensions":codec.extensions,"max_bytes":codec.max_bytes,
                    "transfer_from":codec.transfers.iter().map(|t|t.source_format).collect::<Vec<_>>(),
                    "capture_epoch":available.then_some(epoch), "can_compare":available}),
                );
            };
            if let Some(codec) = driver.scene_file_codec() {
                let available = driver.scene_file_capture_available()
                    && self.scene_file_current(writer, &provider, epoch);
                describe(codec, available);
            }
            for &codec in driver.offline_scene_codecs() {
                describe(codec, false);
            }
        }
        Ok(json!({"ok":true, "formats":formats}))
    }

    async fn capture_scene_file(&self, action: &Value, writer: &str) -> anyhow::Result<Value> {
        let compare = action["op"] == "compare";
        ensure!(
            action
                .as_object()
                .is_some_and(|a| a.len() == 4 + usize::from(compare)),
            "Unexpected scene capture arguments"
        );
        let epoch = action["epoch"]
            .as_u64()
            .context("Missing scene capture session")?;
        let provider = action["provider"]
            .as_str()
            .context("Missing scene provider")?;
        let driver = &self
            .drivers
            .get(provider)
            .context("Unsupported scene provider")?
            .driver;
        ensure!(
            driver
                .scene_file_codec()
                .is_some_and(|c| action["format"] == c.format),
            "Unsupported scene capture format"
        );
        let current = || {
            driver.scene_file_capture_available()
                && self.scene_file_current(writer, provider, epoch)
        };
        ensure!(
            current(),
            "Current mix unavailable. Reconnect and try again."
        );
        // Validate the document before requesting any reads. Its paths and
        // values never enter the driver's fixed capture plan.
        let inspect = |text: &str| {
            json!({
                "op":"inspect", "format":action["format"], "provider":provider, "text":text
            })
        };
        let file = if compare {
            let text = action["text"].as_str().context("Expected scene text")?;
            let file = self.offline_scene_file(inspect(text)).await?;
            ensure!(current(), "Scene capture session changed");
            Some(file)
        } else {
            None
        };
        let text =
            tokio::time::timeout(Duration::from_secs(24), driver.capture_scene_file(&current))
                .await
                .context("Scene capture timed out")??;
        ensure!(current(), "Scene capture session changed");
        let mut document = self.offline_scene_file(inspect(&text)).await?;
        ensure!(current(), "Scene capture session changed");
        if let Some(file) = file {
            document = tokio::task::spawn_blocking(move || -> anyhow::Result<Value> {
                let result = json!({"ok":true,
                    "comparison":compare::reports(&file["report"], &document["report"])?});
                ensure!(
                    serde_json::to_vec(&result)?.len() <= MAX_RESULT_BYTES,
                    "Scene comparison too large"
                );
                Ok(result)
            })
            .await
            .context("Scene comparison interrupted")??;
            ensure!(current(), "Scene capture session changed");
        }
        document["source"] = json!("current_mix");
        document["epoch"] = json!(epoch);
        Ok(document)
    }

    fn file_codec(&self, action: &Value) -> anyhow::Result<SceneFileCodec> {
        action["provider"]
            .as_str()
            .and_then(|provider| self.drivers.get(provider))
            .and_then(|provider| {
                provider
                    .driver
                    .scene_file_codec()
                    .into_iter()
                    .chain(provider.driver.offline_scene_codecs().iter().copied())
                    .find(|codec| action["format"].as_str() == Some(codec.format))
            })
            .context("Unsupported scene file provider or format")
    }

    async fn offline_scene_file(&self, action: Value) -> anyhow::Result<Value> {
        let body = action.as_object().context("Missing scene file operation")?;
        let count = match action["op"].as_str() {
            Some("inspect") => 4,
            Some("preview") => 5,
            Some("transfer") => 6,
            _ => anyhow::bail!("Unsupported scene file operation"),
        };
        ensure!(body.len() == count, "Unexpected scene file arguments");
        let codec = self.file_codec(&action)?;
        let transfer = if action["op"] == "transfer" {
            let source = &action["source"];
            ensure!(
                source.as_object().is_some_and(|o| o.len() == 3)
                    && source["provider"] == action["provider"],
                "Invalid transfer source"
            );
            let from = self.file_codec(source)?;
            let transfer = codec
                .transfers
                .iter()
                .find(|t| t.source_format == from.format)
                .context("Unsupported file transfer")?;
            ensure!(
                source["text"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s.len() <= from.max_bytes)
                    && action["key"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty() && s.len() <= 128),
                "Invalid transfer source or target"
            );
            Some(*transfer)
        } else {
            None
        };

        // No engine, live driver, filesystem handle or write authority enters
        // the worker. Do not block the runtime's control or meter tasks.
        tokio::task::spawn_blocking(move || {
            let text = action["text"].as_str().context("Expected scene text")?;
            ensure!(
                !text.is_empty() && text.len() <= codec.max_bytes,
                "Invalid scene file size"
            );
            ensure!(
                serde_json::to_vec(&action)?.len() <= MAX_REQUEST_BYTES,
                "Scene file request too large"
            );
            let report = if let Some(transfer) = transfer {
                let source = action["source"]["text"]
                    .as_str()
                    .context("Expected source text")?;
                let key = action["key"].as_str().context("Missing transfer target")?;
                let report = (transfer.preview)(text.as_bytes(), source.as_bytes(), key)?;
                ensure!(
                    report["transfer"]["key"] == key
                        && report["transfer"]["source_format"] == transfer.source_format,
                    "Transfer target changed"
                );
                report
            } else if action["op"] == "preview" {
                ensure!(action["edits"].is_array(), "Expected a scene edit list");
                (codec.preview)(text.as_bytes(), &action["edits"])?
            } else {
                (codec.inspect)(text.as_bytes())?
            };
            ensure!(
                report["format"] == action["format"] && report["provider"] == action["provider"],
                "Scene file codec returned a different format"
            );
            ensure!(
                serde_json::to_vec(&report)?.len() <= MAX_RESULT_BYTES,
                "Scene file report too large"
            );
            let mut result = json!({"ok":true});
            result["report"] = report;
            Ok(result)
        })
        .await
        .context("Scene file worker interrupted")?
    }
}
