//! Workspace integration: sim fader roundtrip + CLI --help smoke.
use openfader_core::{MixerDriver, ParamValue, StripId};
use std::process::Command;

#[tokio::test]
async fn sim_fader_roundtrip() {
    let drv = openfader_sim::SimDriver::new();
    drv.connect("sim://local").await.unwrap();
    assert_eq!(drv.name(), "sim");
    assert_eq!(drv.channel_count(), 32);

    drv.set_fader(StripId(0), 0.5).await.unwrap();
    assert!((drv.get_fader(StripId(0)).await.unwrap() - 0.5).abs() < 1e-6);
    drv.set_param(StripId(1), "fader", ParamValue::Float(0.25))
        .await
        .unwrap();
    assert!(matches!(
        drv.get_param(StripId(1), "fader").await.unwrap(),
        ParamValue::Float(v) if (v - 0.25).abs() < 1e-6
    ));

    drv.set_mute(StripId(2), true).await.unwrap();
    assert!(drv.get_mute(StripId(2)).await.unwrap());
    drv.set_name(StripId(0), "KICK").await.unwrap();
    assert_eq!(drv.get_name(StripId(0)).await.unwrap(), "KICK");

    drv.set_bus_fader(0, 0.6).await.unwrap();
    assert!((drv.get_bus_fader(0).await.unwrap() - 0.6).abs() < 1e-6);
    drv.set_main_fader(0.8).await.unwrap();
    assert!((drv.get_main_fader().await.unwrap() - 0.8).abs() < 1e-6);

    let snap = drv.snapshot().await.unwrap();
    assert_eq!(snap.strips.len(), openfader_sim::SIM_STRIPS); // full v2 topology (77 strips)
    drv.set_fader(StripId(0), 0.9).await.unwrap();
    drv.recall(&snap).await.unwrap();
    assert!((drv.get_fader(StripId(0)).await.unwrap() - 0.5).abs() < 1e-6);

    assert!(drv.set_fader(StripId(0), 2.0).await.is_err());
    assert!(drv.set_fader(StripId(999), 0.5).await.is_err());

    // Fake meters are pre-mute signal previews (like the desk's own
    // level stream): a muted strip stays hot here; the post tap below
    // keeps honest mute semantics.
    let frame = drv.poll_meters();
    assert_eq!(frame.levels.len(), openfader_sim::SIM_STRIPS);
    assert!(frame.levels[2] > 0.0);
    assert!(frame.levels[0] > 0.0);
    let taps = drv.poll_taps();
    assert_eq!(taps[2].post, 0.0);
    assert!(taps[2].input > 0.0);
}

#[test]
fn cli_help_smoke() {
    let bin = env!("CARGO_BIN_EXE_openfader-cli");
    let out = Command::new(bin)
        .arg("--help")
        .output()
        .expect("run openfader-cli --help");
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Usage"), "help text missing Usage: {text}");
    assert!(text.contains("fader"));
    assert!(text.contains("mute"));
}

#[cfg(windows)]
#[test]
fn windows_discovery_does_not_require_inherited_profile_environment() {
    let out = Command::new(env!("CARGO_BIN_EXE_openfader-cli"))
        .arg("commands")
        .env_remove("LOCALAPPDATA")
        .env_remove("APPDATA")
        .env_remove("USERPROFILE")
        .env_remove("HOME")
        .output()
        .expect("run CLI with Companion's restricted environment");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        value["commands"]
            .as_array()
            .is_some_and(|tags| !tags.is_empty())
    );
}

#[test]
fn cli_list_smoke() {
    let bin = env!("CARGO_BIN_EXE_openfader-cli");
    let out = Command::new(bin)
        .args(["--direct", "--driver", "sim", "list"])
        .output()
        .expect("run openfader-cli list");
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("CH01"), "list missing strips: {text}");
}

#[test]
fn local_mode_never_falls_back_to_sim() {
    let bin = env!("CARGO_BIN_EXE_openfader-cli");
    let path = std::env::temp_dir().join(format!(
        "openfader-missing-descriptor-{}",
        std::process::id()
    ));
    let out = Command::new(bin)
        .args(["--descriptor", path.to_str().unwrap(), "status"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("CH01"));
}

/// Exercises the actual child process, descriptor/identity handshake, persistent
/// WebSocket identity and stdin/stdout framing. No mixer protocol is involved.
#[cfg(unix)]
#[tokio::test]
async fn console_keeps_one_client_after_local_and_engine_errors() {
    use futures::{SinkExt, StreamExt};
    use serde_json::{Value, json};
    use std::{os::unix::fs::PermissionsExt, process::Stdio, time::Duration};
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::TcpListener,
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let token = "private-test-token-at-least-32-characters";
    let dir = std::env::temp_dir().join(format!(
        "openfader-console-client-{}-{}",
        std::process::id(),
        listener.local_addr().unwrap().port()
    ));
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let descriptor = dir.join("host.json");
    std::fs::write(
        &descriptor,
        json!({"version":1,"instance_id":"test-instance","endpoint":endpoint,"token":token})
            .to_string(),
    )
    .unwrap();
    std::fs::set_permissions(&descriptor, std::fs::Permissions::from_mode(0o600)).unwrap();
    let server = tokio::spawn(async move {
        let (mut identity, _) = listener.accept().await.unwrap();
        let mut request = vec![];
        loop {
            let mut b = [0u8; 1024];
            let n = identity.read(&mut b).await.unwrap();
            assert!(n > 0);
            request.extend_from_slice(&b[..n]);
            if request.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        assert!(String::from_utf8_lossy(&request).starts_with("GET /api/recorder/v1/host "));
        let body = json!({"version":1,"instance_id":"test-instance"}).to_string();
        identity
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let (stream, _) = listener.accept().await.unwrap();
        // Tungstenite fixes this callback's concrete error response type.
        #[allow(clippy::result_large_err)]
        fn verify_handshake(
            req: &tokio_tungstenite::tungstenite::handshake::server::Request,
            response: tokio_tungstenite::tungstenite::handshake::server::Response,
        ) -> std::result::Result<
            tokio_tungstenite::tungstenite::handshake::server::Response,
            tokio_tungstenite::tungstenite::handshake::server::ErrorResponse,
        > {
            assert_eq!(req.uri().path(), "/ws");
            assert_eq!(
                req.headers()["Authorization"],
                "Bearer private-test-token-at-least-32-characters"
            );
            Ok(response)
        }
        let mut ws = tokio_tungstenite::accept_hdr_async(stream, verify_handshake)
            .await
            .unwrap();
        let first: Value =
            serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
        assert_eq!(first, json!({"cmd":"focus","chs":[0]}));
        ws.send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type":"error","error":"provider rejected focus","epoch":7})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
        let second: Value =
            serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
        assert_eq!(second, json!({"cmd":"info"}));
        ws.send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type":"state","epoch":7,"strips":[]})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
        while let Some(frame) = ws.next().await {
            if matches!(
                frame.unwrap(),
                tokio_tungstenite::tungstenite::Message::Close(_)
            ) {
                let _ = ws.flush().await;
                break;
            }
        }
    });
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_openfader-cli"))
        .arg("--descriptor")
        .arg(&descriptor)
        .arg("console")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    stdin
        .write_all(b"{\"cmd\":\"unknown_command\"}\n{\"cmd\":\"focus\",\"chs\":[0]}\n")
        .await
        .unwrap();
    let local: Value = serde_json::from_str(
        &tokio::time::timeout(Duration::from_secs(3), output.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(local["source"], "cli");
    let engine: Value = serde_json::from_str(
        &tokio::time::timeout(Duration::from_secs(3), output.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(engine["epoch"], 7);
    assert_eq!(engine["type"], "error");
    stdin.write_all(b"{\"cmd\":\"info\"}\n").await.unwrap();
    let state: Value = serde_json::from_str(
        &tokio::time::timeout(Duration::from_secs(3), output.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(state["type"], "state");
    assert_eq!(state["epoch"], 7);
    drop(stdin);
    let status = tokio::time::timeout(Duration::from_secs(3), child.wait())
        .await
        .unwrap()
        .unwrap();
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .await
        .unwrap();
    assert!(status.success(), "console exited {status}: {stderr}");
    server.await.unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}
