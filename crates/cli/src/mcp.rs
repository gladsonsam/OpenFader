//! Newline-delimited stdio MCP, with no credentials or diagnostics on stdout.
//! Implements handshake revisions 2024-11-05 through 2025-11-25.
//! https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle
use crate::{
    host::{self, Host},
    operations,
};
use serde_json::{json, Value};
use std::{path::Path, time::Duration};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
const MAX_MESSAGE: usize = crate::input::MAX_JSON;
const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
fn result(id: Value, value: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":value})
}
#[derive(Default)]
struct Session {
    initialized: bool,
    ready: bool,
}
impl Session {
    async fn handle(&mut self, v: Value, path: &Path, timeout: Duration) -> Option<Value> {
        let id = v.get("id").cloned();
        if v["jsonrpc"] != "2.0"
            || !v.is_object()
            || !v["method"].is_string()
            || id
                .as_ref()
                .is_some_and(|id| !id.is_string() && !id.is_number())
        {
            return Some(error(Value::Null, -32600, "Invalid request"));
        }
        let method = v["method"].as_str().unwrap();
        if id.is_none() {
            if method == "notifications/initialized" && self.initialized {
                self.ready = true;
            }
            return None;
        }
        let id = id.unwrap();
        let params = v.get("params").cloned().unwrap_or_else(|| json!({}));
        if !params.is_object() {
            return Some(error(id, -32602, "Parameters must be an object"));
        }
        let answer = match method {
            "ping" => result(id, json!({})),
            "initialize" => {
                if self.initialized {
                    return Some(error(id, -32600, "Already initialized"));
                }
                let Some(requested) = params["protocolVersion"].as_str() else {
                    return Some(error(id, -32602, "protocolVersion is required"));
                };
                if !params["capabilities"].is_object() || !params["clientInfo"].is_object() {
                    return Some(error(
                        id,
                        -32602,
                        "capabilities and clientInfo are required",
                    ));
                }
                let version = if VERSIONS.contains(&requested) {
                    requested
                } else {
                    VERSIONS[0]
                };
                self.initialized = true;
                result(
                    id,
                    json!({"protocolVersion":version,"capabilities":{"tools":{"listChanged":false}},"serverInfo":{"name":"OpenFader","version":env!("CARGO_PKG_VERSION")},"instructions":"Controls an existing local OpenFader host. Completed means engine completion, not hardware verification. Writes are never retried. If uncertain, inspect state and reuse request_id on the same host. Strip keys or unique names are accepted; ambiguous names list candidates, and answers include the resolved key. Use overview and strip for compact state, describe for setting units, ranges and choices, and dB forms only where the provider advertises a verified law."}),
                )
            }
            _ if !self.ready => error(
                id,
                -32000,
                "Complete initialize and notifications/initialized first",
            ),
            "tools/list" => {
                if params.get("cursor").is_some() {
                    return Some(error(id, -32602, "Pagination cursor is not supported"));
                }
                let tools: Vec<Value> = operations::tools().into_iter().map(|t| {
                    let mut properties = t.properties;
                    { properties["request_id"] = json!({"type":"string","minLength":1,"maxLength":80,"description":"Optional idempotency key for this host lifetime. Reuse after uncertain outcomes with identical arguments."}); }
                    json!({"name":t.name,"description":t.description,"inputSchema":{"type":"object","properties":properties,"required":t.required,"additionalProperties":false},"annotations":{"readOnlyHint":t.read,"destructiveHint":!t.read,"idempotentHint":t.read,"openWorldHint":false}})
                }).collect();
                result(id, json!({"tools":tools}))
            }
            "tools/call" => {
                let Some(name) = params["name"].as_str() else {
                    return Some(error(id, -32602, "Tool name is required"));
                };
                if !operations::tools().iter().any(|t| t.name == name) {
                    return Some(error(id, -32602, "Unknown tool"));
                }
                let mut args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                if !args.is_object() {
                    return Some(error(id, -32602, "Tool arguments must be an object"));
                }
                let supplied_id = args.as_object_mut().unwrap().remove("request_id");
                let request_id = match supplied_id {
                    Some(Value::String(s)) if !s.is_empty() && s.len() <= 80 => Ok(s),
                    Some(_) => Err(host::Failure::usage(
                        "request_id must be a nonempty string up to 80 bytes.",
                    )),
                    None => host::request_id(),
                };
                let execution = async {
                    operations::validate(name, &args)?;
                    let request_id = request_id?;
                    let host = Host::discover(path, timeout).await?;
                    operations::execute(&host, name, args, request_id.as_str()).await
                }
                .await;
                let (value, failed) = match execution {
                    Ok(value) => {
                        let failed = value.get("ok").is_some_and(|v| v != true)
                            || value["status"] == "uncertain";
                        (value, failed)
                    }
                    Err(failure) => (
                        json!({"ok":false,"status":failure.status(),"error":failure.message}),
                        true,
                    ),
                };
                result(
                    id,
                    json!({"content":[{"type":"text","text":value.to_string()}],"isError":failed}),
                )
            }
            _ => error(id, -32601, "Method not found"),
        };
        Some(answer)
    }
}
pub(crate) async fn read_message<R: AsyncBufRead + Unpin>(
    reader: &mut R,
) -> std::io::Result<Option<Vec<u8>>> {
    let mut output = Vec::new();
    loop {
        let buffer = reader.fill_buf().await?;
        if buffer.is_empty() {
            return if output.is_empty() {
                Ok(None)
            } else {
                Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "Incomplete MCP message",
                ))
            };
        }
        let end = buffer.iter().position(|b| *b == b'\n');
        let count = end.map_or(buffer.len(), |n| n + 1);
        if output.len() + count > MAX_MESSAGE {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "MCP message exceeds 160 MiB",
            ));
        }
        output.extend_from_slice(&buffer[..count]);
        reader.consume(count);
        if end.is_some() {
            return Ok(Some(output));
        }
    }
}
pub async fn run(path: &Path, timeout: Duration) -> host::Result<()> {
    let mut reader = BufReader::new(tokio::io::stdin());
    let mut writer = tokio::io::stdout();
    let mut session = Session::default();
    while let Some(line) = read_message(&mut reader)
        .await
        .map_err(|_| host::Failure::usage("Invalid or oversized MCP input."))?
    {
        let response = match serde_json::from_slice(&line) {
            Ok(value) => session.handle(value, path, timeout).await,
            Err(_) => Some(error(Value::Null, -32700, "Parse error")),
        };
        if let Some(response) = response {
            writer
                .write_all(format!("{response}\n").as_bytes())
                .await
                .map_err(|_| host::Failure::unavailable("MCP output closed."))?;
            writer
                .flush()
                .await
                .map_err(|_| host::Failure::unavailable("MCP output closed."))?;
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn negotiates_supported_versions_and_requires_ready_notification() {
        let path = Path::new("missing");
        let timeout = Duration::from_millis(1);
        let mut session = Session::default();
        let response = session
            .handle(
                json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
                path,
                timeout,
            )
            .await
            .unwrap();
        assert!(response.get("error").is_some());
        let response = session.handle(json!({"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"2099-01-01","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),path,timeout).await.unwrap();
        assert_eq!(response["result"]["protocolVersion"], VERSIONS[0]);
        assert!(session
            .handle(
                json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                path,
                timeout
            )
            .await
            .is_none());
        let response = session
            .handle(
                json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}),
                path,
                timeout,
            )
            .await
            .unwrap();
        assert!(response["result"]["tools"].as_array().unwrap().len() > 10);
        let response = session.handle(json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"mute","arguments":{"target":"ch/01","muted":"toggle"}}}),path,timeout).await.unwrap();
        assert_eq!(response["result"]["isError"], true);
    }
    #[tokio::test]
    async fn bounded_input_rejects_oversized_lines() {
        let data = vec![b'x'; MAX_MESSAGE + 1];
        let mut reader = BufReader::new(data.as_slice());
        assert!(read_message(&mut reader).await.is_err());
    }
}
