//! R2 engine tests: drive the engine in-process (no sockets) through
//! `attach`/`send`/`events`, devices/connection, info, numbered scenes
//! (roundtrip + persistence), FX, routing, offline editing, meter taps,
//! and poller pipelining/ordering.

use std::{sync::Arc, time::Duration};

use openfader_engine::{Cmd, Engine, EngineConfig, Event, SharedEvent};
use serde_json::{json, Value};

fn ev_json(event: &Event) -> Value {
    serde_json::to_value(event).unwrap()
}

async fn new_engine() -> Arc<Engine> {
    let engine = Engine::new(EngineConfig::default());
    engine.connect("sim", None).await.unwrap();
    engine
}

async fn next_event(handle: &mut openfader_engine::engine::ClientHandle) -> SharedEvent {
    tokio::time::timeout(Duration::from_secs(5), handle.events.recv())
        .await
        .expect("event in time")
        .expect("mailbox open")
}

/// Next event matching `want`, skipping interleaved frames.
async fn wait_for(
    handle: &mut openfader_engine::engine::ClientHandle,
    want: impl Fn(&Event) -> bool,
) -> SharedEvent {
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    loop {
        if std::time::Instant::now() > deadline {
            panic!("timed out waiting for matching event");
        }
        let next = tokio::time::timeout(Duration::from_millis(500), handle.events.recv()).await;
        match next {
            Ok(Some(e)) if want(&e) => return e,
            _ => continue,
        }
    }
}

/// Drain the 12-frame attach snapshot, asserting the R1 six-frame prefix
/// and the R2 suffix (devices/link/info/scenes/fx/routing).
async fn drain_snapshot(handle: &mut openfader_engine::engine::ClientHandle) -> Vec<SharedEvent> {
    let mut out = Vec::new();
    // R1 prefix (6) + R2 frames (devices/link/info/scenes/fx/routing) +
    // master-section snapshot (sim: 8 bus + 6 subgroup + 6 mute-group +
    // main; no assigns/solos on a fresh engine).
    for _ in 0..33 {
        out.push(next_event(handle).await);
    }
    let tags: Vec<&str> = out.iter().map(|e| e.tag()).collect();
    assert_eq!(
        &tags[..6],
        ["you", "state", "shows", "clients", "locks", "caps"],
        "R1 snapshot prefix unchanged"
    );
    assert_eq!(
        &tags[6..12],
        ["devices", "link", "info", "scenes", "fx", "routing"],
        "R2 snapshot frames"
    );
    assert_eq!(&tags[32..], ["main"], "attach ends masters with Main LR");
    out
}

fn is_error_containing(e: &Event, needle: &str) -> bool {
    matches!(e, Event::Error { message, .. } if message.contains(needle))
}

// ---------- devices: honest discovery, no sim rows ----------

/// Fake LAN scanner: the phone's broadcast discovery never touches the
/// network in tests. Returns the canned rows with `via: "broadcast"`,
/// exactly like [`openfader_engine::RealScanner`](RealScanner) maps replies.
struct FakeScanner {
    rows: Vec<(String, String, String, String, String)>,
}

impl FakeScanner {
    fn empty() -> Arc<Self> {
        Arc::new(Self { rows: Vec::new() })
    }
    fn one_desk() -> Arc<Self> {
        Arc::new(Self {
            rows: vec![(
                "xair-192.168.1.120".to_string(),
                "X-Air XR18".to_string(),
                "XR18".to_string(),
                "192.168.1.120".to_string(),
                "console".to_string(),
            )],
        })
    }
}

impl openfader_engine::engine::DeviceScanner for FakeScanner {
    fn scan<'a>(
        &'a self,
        _display: &'a (dyn Fn(&str, &str) -> String + Send + Sync),
        _timeout: Duration,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Vec<openfader_engine::protocol::DeviceDesc>>
                + Send
                + 'a,
        >,
    > {
        let rows = self.rows.clone();
        Box::pin(async move {
            rows.into_iter()
                .map(
                    |(id, name, model, ip, kind)| openfader_engine::protocol::DeviceDesc {
                        id,
                        name,
                        model,
                        model_name: String::new(),
                        ip,
                        kind,
                        state: "available".to_string(),
                        fw: None,
                        via: Some("broadcast".to_string()),
                    },
                )
                .collect()
        })
    }
}

async fn new_engine_with(scanner: Arc<FakeScanner>) -> Arc<Engine> {
    let engine = Engine::new(EngineConfig {
        scanner: Some(scanner),
        ..EngineConfig::default()
    });
    engine.connect("sim", None).await.unwrap();
    engine
}

// ---------- devices / link / info ----------

#[tokio::test]
async fn scan_lists_only_real_discovery() {
    // A scan from the sim driver runs real (faked) LAN discovery: the
    // design seed desks never appear, only what broadcast found.
    let engine = new_engine_with(FakeScanner::one_desk()).await;
    let mut client = engine.attach(None).await;
    drain_snapshot(&mut client).await;
    client.send(Cmd::Scan).await.unwrap();
    let event = wait_for(&mut client, |e| matches!(e, Event::Devices { .. })).await;
    let v = ev_json(&event);
    let list = v.get("list").and_then(Value::as_array).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].get("name"), Some(&json!("X-Air XR18")));
    assert_eq!(list[0].get("ip"), Some(&json!("192.168.1.120")));
    assert_eq!(list[0].get("via"), Some(&json!("broadcast")));
    assert!(v.get("scanned_at").and_then(Value::as_u64).unwrap_or(0) > 0);
}

#[tokio::test]
async fn scan_empty_is_honest_empty() {
    // Nothing on the LAN: the list is REPLACED with empty (stale rows are
    // never kept), scanned_at still advances. No sim rows, ever.
    let engine = new_engine_with(FakeScanner::empty()).await;
    let mut client = engine.attach(None).await;
    let snap = drain_snapshot(&mut client).await;
    // Boot is honest too: no devices, link disconnected.
    let boot_devices = snap
        .iter()
        .find(|e| matches!(&*e.event, Event::Devices { .. }))
        .unwrap();
    assert_eq!(
        ev_json(boot_devices)
            .get("list")
            .and_then(Value::as_array)
            .unwrap()
            .len(),
        0
    );
    let boot_link = snap
        .iter()
        .find(|e| matches!(&*e.event, Event::Link { .. }))
        .unwrap();
    assert_eq!(
        ev_json(boot_link).get("state"),
        Some(&json!("disconnected"))
    );
    client.send(Cmd::Scan).await.unwrap();
    let event = wait_for(&mut client, |e| matches!(e, Event::Devices { .. })).await;
    let v = ev_json(&event);
    assert_eq!(v.get("list").and_then(Value::as_array).unwrap().len(), 0);
    assert!(v.get("scanned_at").and_then(Value::as_u64).unwrap_or(0) > 0);
}

#[tokio::test]
async fn connect_device_moves_link() {
    // One I/O box (unconnectable) + one sim-model console row: the
    // fake broadcast list drives the whole flow with zero network (a
    // real xair model id would dial hardware).
    let scanner = Arc::new(FakeScanner {
        rows: vec![
            (
                "sim-192.168.1.99".to_string(),
                "Rehearsal Desk".to_string(),
                "SimConsole 48".to_string(),
                "192.168.1.99".to_string(),
                "console".to_string(),
            ),
            (
                "sim-192.168.1.124".to_string(),
                "Stage Box".to_string(),
                "SimIO 32".to_string(),
                "192.168.1.124".to_string(),
                "io".to_string(),
            ),
        ],
    });
    let engine = new_engine_with(scanner).await;
    let mut client = engine.attach(None).await;
    drain_snapshot(&mut client).await;
    client.send(Cmd::Scan).await.unwrap();
    let devices = wait_for(&mut client, |e| matches!(e, Event::Devices { .. })).await;
    let list = ev_json(&devices)
        .get("list")
        .and_then(Value::as_array)
        .unwrap()
        .clone();
    assert_eq!(list.len(), 2);
    // I/O boxes cannot be mixing consoles.
    client
        .send(Cmd::ConnectDevice {
            id: "sim-192.168.1.124".to_string(),
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "I/O"));
    // Unknown ids error without dropping the session.
    client
        .send(Cmd::ConnectDevice {
            id: "nope".to_string(),
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "unknown device"));
    // The discovered console links (sim model re-links locally; the
    // link frame still moves and names the desk).
    client
        .send(Cmd::ConnectDevice {
            id: "sim-192.168.1.99".to_string(),
        })
        .await
        .unwrap();
    let link = wait_for(&mut client, |e| matches!(e, Event::Link { .. })).await;
    let v = ev_json(&link);
    assert_eq!(v.get("state"), Some(&json!("connected")));
    assert_eq!(v.get("name"), Some(&json!("Rehearsal Desk")));
    assert_eq!(v.get("ip"), Some(&json!("192.168.1.99")));
    assert_eq!(v.get("fs"), Some(&json!(48000)));
    // Fresh first paint carries the cached link (latency 0 until the ~2 s
    // link ticker lands its first round-trip measurement, fast-first
    // connect never blocks the UI on the probe).
    assert!(v.get("latency_ms").and_then(Value::as_f64).unwrap_or(-1.0) >= 0.0);
    // Disconnect flips the link; the session survives.
    client.send(Cmd::Disconnect).await.unwrap();
    let link = wait_for(
        &mut client,
        |e| matches!(e, Event::Link { state, .. } if state == "disconnected"),
    )
    .await;
    assert_eq!(ev_json(&link).get("state"), Some(&json!("disconnected")));
    client
        .send(Cmd::Fader {
            ch: 0,
            value: 0.5,
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    wait_for(&mut client, |e| matches!(e, Event::State { .. })).await;
}

#[tokio::test]
async fn connect_first_paint_beats_fill() {
    // Fast-first post_switch: the command path emits caps + cached link
    // (+ state/info) before the fill worker lands fx/routing/masters.
    let engine = new_engine().await;
    let mut client = engine.attach(None).await;
    drain_snapshot(&mut client).await;
    client
        .send(Cmd::Connect {
            driver: "sim".to_string(),
            addr: None,
        })
        .await
        .unwrap();
    // Unicast You lands first (socket order: reply before broadcasts).
    let you = wait_for(&mut client, |e| matches!(e, Event::You { .. })).await;
    assert_eq!(ev_json(&you).get("id"), Some(&json!(client.id)));
    // Collect until caps + link are both seen; no fill frame may precede
    // them (meter/ticker frames interleave freely and are ignored).
    let mut saw_caps = false;
    let mut saw_link = false;
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while !(saw_caps && saw_link) {
        assert!(
            std::time::Instant::now() < deadline,
            "caps+link first paint arrives"
        );
        let next = tokio::time::timeout(Duration::from_millis(500), client.events.recv()).await;
        let Ok(Some(e)) = next else { continue };
        match &*e {
            Event::Caps { .. } => saw_caps = true,
            Event::Link { .. } => saw_link = true,
            Event::Fx { .. }
            | Event::Routing { .. }
            | Event::Bus { .. }
            | Event::Subgroup { .. }
            | Event::MuteGroup { .. }
            | Event::MuteGroupAssign { .. }
            | Event::SubgroupAssign { .. }
            | Event::Solo { .. }
            | Event::Main { .. } => panic!("fill frame {} beat first paint", e.tag()),
            _ => {}
        }
    }
    // The deferred fill still lands the rack, routing and masters after.
    wait_for(&mut client, |e| matches!(e, Event::Fx { .. })).await;
    wait_for(&mut client, |e| matches!(e, Event::Routing { .. })).await;
    wait_for(&mut client, |e| matches!(e, Event::Main { .. })).await;
}

#[tokio::test]
async fn info_reports_desk_identity() {
    let engine = new_engine().await;
    let mut client = engine.attach(None).await;
    let snap = drain_snapshot(&mut client).await;
    // Snapshot carries info (sim answers synchronously).
    let info = snap
        .iter()
        .find(|e| matches!(&*e.event, Event::Info { .. }))
        .expect("snapshot has info");
    let v = ev_json(info);
    assert_eq!(v.get("sample_rate"), Some(&json!(48000)));
    assert_eq!(v.get("driver"), Some(&json!("sim")));
    assert!(v
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .contains("SimDriver"));
    // On-request info matches.
    client.send(Cmd::Info).await.unwrap();
    let again = wait_for(&mut client, |e| matches!(e, Event::Info { .. })).await;
    assert_eq!(ev_json(&again), ev_json(info));
}

// ---------- numbered scenes ----------

#[tokio::test]
async fn scene_save_recall_roundtrip_restores_plane() {
    let engine = new_engine().await;
    let mut client = engine.attach(None).await;
    drain_snapshot(&mut client).await;
    client
        .send(Cmd::Fader {
            ch: 0,
            value: 0.9,
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    for (field, value) in [
        ("eq1_gain", json!(5.0)),
        ("comp_thr", json!(-25.0)),
        ("send1_level", json!(-10.0)),
    ] {
        client
            .send(Cmd::Param {
                ch: 0,
                field: field.to_string(),
                value,
                key: None,
                output_relationship: None,
            })
            .await
            .unwrap();
    }
    while client.events.try_recv().is_ok() {}
    client
        .send(Cmd::SceneSave {
            n: 1,
            name: "Set 1".to_string(),
        })
        .await
        .unwrap();
    let scenes = wait_for(&mut client, |e| matches!(e, Event::Scenes { .. })).await;
    let v = ev_json(&scenes);
    let list = v.get("scenes").and_then(Value::as_array).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].get("number"), Some(&json!(1)));
    assert_eq!(list[0].get("name"), Some(&json!("Set 1")));
    assert_eq!(list[0].get("current"), Some(&json!(false)));
    client
        .send(Cmd::Fader {
            ch: 0,
            value: 0.1,
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    client
        .send(Cmd::Param {
            ch: 0,
            field: "eq1_gain".to_string(),
            value: json!(-5.0),
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    while client.events.try_recv().is_ok() {}
    client
        .send(Cmd::SceneRecall {
            n: 1,
            fade_ms: Some(0),
            scope: None,
        })
        .await
        .unwrap();
    let mut got: std::collections::HashMap<String, Value> = Default::default();
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while !got.contains_key("eq1_gain")
        || !got.contains_key("comp_thr")
        || !got.contains_key("send1_level")
    {
        assert!(
            std::time::Instant::now() < deadline,
            "recall echoes arrive: {got:?}"
        );
        if let Ok(Some(frame)) =
            tokio::time::timeout(Duration::from_millis(500), client.events.recv()).await
        {
            if let Event::Param {
                ch: 0,
                field,
                value,
                ..
            } = &*frame
            {
                got.insert(field.clone(), value.clone());
            }
        }
    }
    assert_eq!(got.get("fader"), Some(&json!(0.9f32)));
    assert_eq!(got.get("eq1_gain"), Some(&json!(5.0f32)));
    assert_eq!(got.get("comp_thr"), Some(&json!(-25.0f32)));
    assert_eq!(got.get("send1_level"), Some(&json!(-10.0f32)));
    let scenes = wait_for(
        &mut client,
        |e| matches!(e, Event::Scenes { scenes } if scenes.iter().any(|s| s.number == 1 && s.current)),
    )
    .await;
    let _ = scenes;
    client
        .send(Cmd::SceneRename {
            n: 1,
            name: "Set 1b".to_string(),
        })
        .await
        .unwrap();
    let scenes = wait_for(&mut client, |e| matches!(e, Event::Scenes { .. })).await;
    assert_eq!(
        ev_json(&scenes)
            .get("scenes")
            .and_then(Value::as_array)
            .unwrap()[0]
            .get("name"),
        Some(&json!("Set 1b"))
    );
    client.send(Cmd::SceneDelete { n: 1 }).await.unwrap();
    let scenes = wait_for(&mut client, |e| matches!(e, Event::Scenes { .. })).await;
    assert_eq!(
        ev_json(&scenes)
            .get("scenes")
            .and_then(Value::as_array)
            .unwrap()
            .len(),
        0
    );
    client
        .send(Cmd::SceneRecall {
            n: 2,
            fade_ms: Some(0),
            scope: None,
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "unknown scene"));
    client
        .send(Cmd::SceneSave {
            n: 0,
            name: "x".to_string(),
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "001..=999"));
    client
        .send(Cmd::SceneSave {
            n: 3,
            name: "   ".to_string(),
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "non-empty"));
}

#[tokio::test]
async fn scene_recall_scope_filters_axes() {
    use openfader_engine::engine::RecallScope;
    let engine = new_engine().await;
    let mut client = engine.attach(None).await;
    let _snap = drain_snapshot(&mut client).await;
    client
        .send(Cmd::Fader {
            ch: 0,
            value: 0.9,
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    client
        .send(Cmd::Mute {
            ch: 0,
            muted: true,
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    client
        .send(Cmd::Param {
            ch: 0,
            field: "eq1_gain".to_string(),
            value: json!(5.0),
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    client
        .send(Cmd::Fader {
            ch: 1,
            value: 0.2,
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    while client.events.try_recv().is_ok() {}
    client
        .send(Cmd::SceneSave {
            n: 5,
            name: "Scoped".to_string(),
        })
        .await
        .unwrap();
    wait_for(&mut client, |e| matches!(e, Event::Scenes { .. })).await;
    client
        .send(Cmd::Fader {
            ch: 0,
            value: 0.1,
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    client
        .send(Cmd::Mute {
            ch: 0,
            muted: false,
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    client
        .send(Cmd::Param {
            ch: 0,
            field: "eq1_gain".to_string(),
            value: json!(-5.0),
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    client
        .send(Cmd::Fader {
            ch: 1,
            value: 0.8,
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    while client.events.try_recv().is_ok() {}
    client
        .send(Cmd::SceneRecall {
            n: 5,
            fade_ms: Some(0),
            scope: Some(RecallScope {
                strips: Some(vec![0]),
                strip_keys: None,
                groups: Some(vec!["mute".to_string()]),
                globals: Some(vec![]),
            }),
        })
        .await
        .unwrap();
    // The mute echo for ch 0 arrives; fader/eq echoes for ch 0 must not
    // (axis outside the scope), and ch 1 stays untouched.
    let mut saw_mute = false;
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !saw_mute {
        assert!(
            std::time::Instant::now() < deadline,
            "scoped mute echo arrives"
        );
        if let Ok(Some(e)) =
            tokio::time::timeout(Duration::from_millis(500), client.events.recv()).await
        {
            if let Event::Param {
                ch: 0,
                field,
                value,
                ..
            } = &*e
            {
                assert_ne!(field, "fader", "fader axis excluded from scope");
                assert_ne!(field, "eq1_gain", "eq axis excluded from scope");
                if field == "mute" {
                    assert_eq!(value, &json!(true));
                    saw_mute = true;
                }
            }
            if let Event::Param { ch: 1, .. } = &*e {
                panic!("strip 1 outside the scope must not recall: {e:?}");
            }
        }
    }
}

#[tokio::test]
async fn scenes_persist_across_restart() {
    let dir = std::env::temp_dir().join(format!(
        "openfader-r2-scenes-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let engine = Engine::new(EngineConfig {
        data_dir: Some(dir.clone()),
        ..EngineConfig::default()
    });
    engine.connect("sim", None).await.unwrap();
    let mut client = engine.attach(None).await;
    drain_snapshot(&mut client).await;
    client
        .send(Cmd::Fader {
            ch: 2,
            value: 0.77,
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    while client.events.try_recv().is_ok() {}
    client
        .send(Cmd::SceneSave {
            n: 7,
            name: "Persist".to_string(),
        })
        .await
        .unwrap();
    wait_for(&mut client, |e| matches!(e, Event::Scenes { .. })).await;
    assert!(dir.join("scenes.json").exists(), "scene file written");
    drop(client);
    drop(engine);
    let engine2 = Engine::new(EngineConfig {
        data_dir: Some(dir.clone()),
        ..EngineConfig::default()
    });
    engine2.connect("sim", None).await.unwrap();
    let mut client2 = engine2.attach(None).await;
    let snap = drain_snapshot(&mut client2).await;
    let scenes = snap
        .iter()
        .find(|e| matches!(&*e.event, Event::Scenes { .. }))
        .unwrap();
    let list = ev_json(scenes)
        .get("scenes")
        .and_then(Value::as_array)
        .unwrap()
        .clone();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].get("number"), Some(&json!(7)));
    assert_eq!(list[0].get("name"), Some(&json!("Persist")));
    client2
        .send(Cmd::SceneRecall {
            n: 7,
            fade_ms: Some(0),
            scope: None,
        })
        .await
        .unwrap();
    let echo = wait_for(
        &mut client2,
        |e| matches!(e, Event::Param { ch: 2, field, .. } if field == "fader"),
    )
    .await;
    assert_eq!(ev_json(&echo).get("value"), Some(&json!(0.77f32)));
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- FX ----------

#[tokio::test]
async fn fx_caps_state_and_commands() {
    let engine = new_engine().await;
    let mut client = engine.attach(None).await;
    let snap = drain_snapshot(&mut client).await;
    let caps = snap
        .iter()
        .find(|e| matches!(&*e.event, Event::Caps { .. }))
        .unwrap();
    let v = ev_json(caps);
    let fx = v.get("fx").expect("caps.fx");
    assert_eq!(fx.get("slots"), Some(&json!(8)));
    let types = fx.get("types").and_then(Value::as_array).unwrap();
    assert_eq!(types.len(), 6);
    let labels: Vec<&str> = types
        .iter()
        .map(|t| t.get("label").and_then(Value::as_str).unwrap())
        .collect();
    assert_eq!(
        labels,
        vec!["Hall", "Plate", "Room", "Delay", "Chorus", "Flanger"]
    );
    let hall = &types[0];
    let params = hall.get("params").and_then(Value::as_array).unwrap();
    let plabels: Vec<&str> = params
        .iter()
        .map(|p| p.get("label").and_then(Value::as_str).unwrap())
        .collect();
    assert_eq!(
        plabels,
        vec!["Decay", "Pre-delay", "Size", "High damping", "Mix"]
    );
    for key in ["id", "label", "unit", "min", "max", "default", "scale"] {
        assert!(params[0].get(key).is_some(), "fx param row carries {key}");
    }
    let fx = snap
        .iter()
        .find(|e| matches!(&*e.event, Event::Fx { .. }))
        .unwrap();
    let slots = ev_json(fx)
        .get("slots")
        .and_then(Value::as_array)
        .unwrap()
        .clone();
    assert_eq!(slots.len(), 8);
    assert_eq!(slots[0].get("type"), Some(&json!("Hall")));
    assert_eq!(slots[0].get("ret_label"), Some(&json!("Ret 1/2")));
    assert_eq!(slots[7].get("on"), Some(&json!(false)));
    client
        .send(Cmd::FxSetType {
            slot: 1,
            fx_type: "Chorus".to_string(),
        })
        .await
        .unwrap();
    let fx = wait_for(
        &mut client,
        |e| matches!(e, Event::Fx { slots } if slots.iter().any(|s| s.slot == 1 && s.fx_type == "Chorus")),
    )
    .await;
    let slot1 = ev_json(&fx).get("slots").and_then(Value::as_array).unwrap()[0].clone();
    assert_eq!(
        slot1
            .get("params")
            .and_then(Value::as_object)
            .unwrap()
            .get("rate"),
        Some(&json!(0.4f32))
    );
    client
        .send(Cmd::FxParam {
            slot: 1,
            id: "rate".to_string(),
            value: 0.75,
        })
        .await
        .unwrap();
    let fx = wait_for(
        &mut client,
        |e| matches!(e, Event::Fx { slots } if slots.iter().any(|s| s.slot == 1 && s.params.get("rate") == Some(&0.75))),
    )
    .await;
    let _ = fx;
    client
        .send(Cmd::FxBypass {
            slot: 1,
            bypass: true,
        })
        .await
        .unwrap();
    wait_for(
        &mut client,
        |e| matches!(e, Event::Fx { slots } if slots.iter().any(|s| s.slot == 1 && s.bypass)),
    )
    .await;
    client.send(Cmd::FxOn { slot: 8, on: true }).await.unwrap();
    wait_for(
        &mut client,
        |e| matches!(e, Event::Fx { slots } if slots.iter().any(|s| s.slot == 8 && s.on)),
    )
    .await;
    client
        .send(Cmd::FxSetType {
            slot: 1,
            fx_type: "Reverb".to_string(),
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "unknown fx type"));
    client
        .send(Cmd::FxParam {
            slot: 1,
            id: "decay".to_string(),
            value: 0.5,
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "unknown fx param"));
    client
        .send(Cmd::FxParam {
            slot: 9,
            id: "mix".to_string(),
            value: 0.5,
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "out of range"));
    client
        .send(Cmd::FxParam {
            slot: 1,
            id: "mix".to_string(),
            value: 2.0,
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "0.0..=1.0"));
}

// ---------- routing ----------

#[tokio::test]
async fn routing_patch_roundtrip() {
    let engine = new_engine().await;
    let mut client = engine.attach(None).await;
    let snap = drain_snapshot(&mut client).await;
    let caps = snap
        .iter()
        .find(|e| matches!(&*e.event, Event::Caps { .. }))
        .unwrap();
    let routing = ev_json(caps).get("routing").cloned().unwrap();
    assert_eq!(routing.get("supported"), Some(&json!(true)));
    assert_eq!(routing.get("per_strip"), Some(&json!(true)));
    let groups = routing.get("groups").and_then(Value::as_array).unwrap();
    assert_eq!(groups.len(), 3);
    assert_eq!(groups[0].get("key"), Some(&json!("Lcl")));
    assert_eq!(groups[0].get("count"), Some(&json!(32)));
    // Defaults mirror the design (Ch n <- Lcl n): snapshot carries them.
    let routing = snap
        .iter()
        .find(|e| matches!(&*e.event, Event::Routing { .. }))
        .unwrap();
    let patches = ev_json(routing)
        .get("patches")
        .and_then(Value::as_array)
        .unwrap()
        .clone();
    assert!(!patches.is_empty());
    assert!(patches
        .iter()
        .any(|p| p.get("strip") == Some(&json!(0)) && p.get("label") == Some(&json!("Lcl 01"))));
    client
        .send(Cmd::PatchSet {
            target: String::new(),
            strip: 0,
            group: "Net".to_string(),
            index: 5,
            key: None,
        })
        .await
        .unwrap();
    let routing = wait_for(
        &mut client,
        |e| matches!(e, Event::Routing { patches, .. } if patches.iter().any(|p| p.strip == 0 && p.label == "Net 05")),
    )
    .await;
    let _ = routing;
    client
        .send(Cmd::PatchClear {
            target: String::new(),
            strip: 0,
            key: None,
        })
        .await
        .unwrap();
    wait_for(
        &mut client,
        |e| matches!(e, Event::Routing { patches, .. } if patches.iter().all(|p| p.strip != 0)),
    )
    .await;
    client
        .send(Cmd::PatchSet {
            target: String::new(),
            strip: 0,
            group: "AES".to_string(),
            index: 1,
            key: None,
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "unknown patch group"));
    client
        .send(Cmd::PatchSet {
            target: String::new(),
            strip: 0,
            group: "Lcl".to_string(),
            index: 33,
            key: None,
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "out of range"));
    client
        .send(Cmd::PatchSet {
            target: String::new(),
            strip: 32,
            group: "Lcl".to_string(),
            index: 1,
            key: None,
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "input strips"));
}

// ---------- offline editing ----------

#[tokio::test]
async fn offline_diff_push_flow() {
    let engine = new_engine().await;
    let mut client = engine.attach(None).await;
    drain_snapshot(&mut client).await;
    client
        .send(Cmd::Offline {
            model: "xair".to_string(),
            driver: None,
            fresh: false,
        })
        .await
        .unwrap();
    let link = wait_for(
        &mut client,
        |e| matches!(e, Event::Link { state, .. } if state == "offline"),
    )
    .await;
    assert_eq!(ev_json(&link).get("name"), Some(&json!("Offline (xair)")));
    client
        .send(Cmd::Fader {
            ch: 1,
            value: 0.55,
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    client
        .send(Cmd::Param {
            ch: 1,
            field: "gain".to_string(),
            value: json!(33.0),
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    while client.events.try_recv().is_ok() {}
    client
        .send(Cmd::Connect {
            driver: "sim".to_string(),
            addr: None,
        })
        .await
        .unwrap();
    let diff = wait_for(&mut client, |e| matches!(e, Event::OfflineDiff { .. })).await;
    let v = ev_json(&diff);
    assert_eq!(v.get("count"), Some(&json!(2)));
    let changes = v.get("changes").and_then(Value::as_array).unwrap();
    let ids: Vec<String> = changes
        .iter()
        .map(|c| {
            format!(
                "{}:{}",
                c.get("strip").unwrap(),
                c.get("id").and_then(Value::as_str).unwrap()
            )
        })
        .collect();
    assert!(ids.contains(&"1:fader".to_string()), "{ids:?}");
    assert!(ids.contains(&"1:gain".to_string()), "{ids:?}");
    client
        .send(Cmd::OfflinePush { confirm: false })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "confirm:true"));
    client
        .send(Cmd::OfflinePush { confirm: true })
        .await
        .unwrap();
    let echo = wait_for(
        &mut client,
        |e| matches!(e, Event::Param { ch: 1, field, .. } if field == "gain"),
    )
    .await;
    assert_eq!(ev_json(&echo).get("value"), Some(&json!(33.0f32)));
    client
        .send(Cmd::OfflinePush { confirm: true })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "no offline diff pending"));
    client
        .send(Cmd::Offline {
            model: "nope".to_string(),
            driver: None,
            fresh: false,
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "unknown driver"));
    client
        .send(Cmd::Offline {
            model: "dl32s".to_string(),
            driver: None,
            fresh: false,
        })
        .await
        .unwrap();
    wait_for(
        &mut client,
        |e| matches!(e, Event::Link { state, .. } if state == "offline"),
    )
    .await;
    client
        .send(Cmd::Fader {
            ch: 2,
            value: 0.11,
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    while client.events.try_recv().is_ok() {}
    client
        .send(Cmd::Connect {
            driver: "sim".to_string(),
            addr: None,
        })
        .await
        .unwrap();
    wait_for(
        &mut client,
        |e| matches!(e, Event::OfflineDiff { count, .. } if *count == 1),
    )
    .await;
    client.send(Cmd::OfflineDiscard).await.unwrap();
    let diff = wait_for(&mut client, |e| matches!(e, Event::OfflineDiff { .. })).await;
    assert_eq!(ev_json(&diff).get("count"), Some(&json!(0)));
}

// ---------- meter taps ----------

#[tokio::test]
async fn taps_negotiation_and_frames() {
    let engine = new_engine().await;
    let mut client = engine.attach(None).await;
    drain_snapshot(&mut client).await;
    client
        .send_json(r#"{"cmd":"hello","taps":true}"#)
        .await
        .unwrap();
    let ack = wait_for(&mut client, |e| matches!(e, Event::Hello { .. })).await;
    assert_eq!(ev_json(&ack).get("taps"), Some(&json!(true)));
    assert!(engine.client_taps(&client.id));
    for want in ["in", "post", "gr_gate", "gr_comp"] {
        let frame = wait_for(
            &mut client,
            |e| matches!(e, Event::Taps { tap, .. } if tap == want),
        )
        .await;
        if let Event::Taps { levels, .. } = &*frame {
            assert_eq!(
                levels.len(),
                openfader_sim::SIM_STRIPS,
                "tap {want} covers every strip"
            );
        } else {
            panic!("expected taps");
        }
    }
    client
        .send_json(r#"{"cmd":"hello","taps":false}"#)
        .await
        .unwrap();
    let ack = wait_for(&mut client, |e| matches!(e, Event::Hello { .. })).await;
    assert_eq!(
        ev_json(&ack).get("taps"),
        None,
        "false taps stays off the wire"
    );
    assert!(!engine.client_taps(&client.id));
}

// ---------- poller pipelining ----------

#[tokio::test]
async fn poller_inflight_defaults_and_focus_order() {
    let engine = new_engine().await;
    assert_eq!(engine.max_inflight("sim"), 4, "sim pipelines by default");
    // Rig-measured 2026-10-19 (XR18 @ 192.168.1.120, routed LAN): 48
    // sequential queries in 29 ms (~1600 q/s burst), so 4 sequential reads
    // per 50 ms tick (80 q/s) runs with wide headroom; the adaptive EMA
    // still backs off on saturated links.
    assert_eq!(
        engine.max_inflight("xair"),
        4,
        "xair pipelines after rig measurement"
    );
    assert_eq!(engine.max_inflight("dl32s"), 1);
    assert_eq!(engine.effective_inflight("sim"), 4, "no saturation yet");
    let capped = Engine::new(EngineConfig {
        poll_inflight: Some(99),
        ..EngineConfig::default()
    });
    assert_eq!(capped.max_inflight("sim"), 16, "inflight clamps at 16");

    // Ordering: focus drains ahead of the background sweep, pipelined.
    let mut client = engine.attach(None).await;
    drain_snapshot(&mut client).await;
    client
        .send(Cmd::Focus {
            ch: Some(5),
            chs: None,
            fx: None,
        })
        .await
        .unwrap();
    // ~140 scoped pairs on an input strip; 40 pipelined ticks of 4 drain
    // the whole focus block (plus a little background).
    for _ in 0..40 {
        engine.poll_tick().await;
    }
    let mut chs: Vec<u16> = Vec::new();
    while let Ok(e) = client.events.try_recv() {
        if let Event::Params { ch, .. } = &*e {
            chs.push(*ch);
        }
    }
    assert!(!chs.is_empty());
    // The focus block (ch5) arrives before any background strip.
    let first_other = chs.iter().position(|&c| c != 5);
    let nparams = chs.iter().filter(|&&c| c == 5).count();
    assert!(
        nparams > 100,
        "focus block lands first ({nparams} ch5 frames)"
    );
    assert!(
        first_other.is_none_or(|i| i >= nparams),
        "no background strip interleaves the focus block"
    );
}

#[tokio::test]
async fn visible_lane_serves_focused_strips_first() {
    // Parked background poller (1 h tick): only manual poll_ticks drive
    // the poller, so the test is fully deterministic.
    let engine = Engine::new(EngineConfig {
        poll_interval: Duration::from_secs(3600),
        ..EngineConfig::default()
    });
    engine.connect("sim", None).await.unwrap();
    let mut client = engine.attach(None).await;
    drain_snapshot(&mut client).await;
    // Focus 12 far input strips (40..52: background cursor sits near
    // strip 0..2, so the lanes are observably distinct), then drain the
    // whole focus backlog manually.
    let chs: Vec<Value> = (40..52u16).map(|c| json!(c)).collect();
    client
        .send(Cmd::Focus {
            ch: None,
            chs: Some(chs),
            fx: None,
        })
        .await
        .unwrap();
    for _ in 0..600 {
        engine.poll_tick().await;
    }
    while client.events.try_recv().is_ok() {}
    // Reconnect: cache cleared, focus backlog long gone, visible set kept.
    // The next batches come from the visible-group lane first (the
    // background keeps a reserved share, so it is a majority assertion,
    // with the very first frame always visible, batch order).
    client
        .send(Cmd::Connect {
            driver: "sim".to_string(),
            addr: None,
        })
        .await
        .unwrap();
    wait_for(&mut client, |e| matches!(e, Event::Routing { .. })).await;
    while client.events.try_recv().is_ok() {}
    for _ in 0..30 {
        engine.poll_tick().await;
    }
    let mut chs: Vec<u16> = Vec::new();
    while let Ok(e) = client.events.try_recv() {
        if let Event::Params { ch, .. } = &*e {
            chs.push(*ch);
        }
    }
    assert!(!chs.is_empty());
    assert!(
        (40u16..52).contains(&chs[0]),
        "first frame after reset is a visible strip: {chs:?}"
    );
    let vis = chs.iter().filter(|c| (40u16..52).contains(*c)).count();
    assert!(
        vis * 4 >= chs.len() * 3,
        "visible lane dominates the background share ({vis}/{}): {chs:?}",
        chs.len()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn pipelined_writes_still_preempt() {
    // 1 ms tick + sim inflight 4 (saturated poller): every write lane
    // must still dispatch in <= 25 ms p99, writes never queue behind
    // pipelined poll reads. The bound is deliberately loose: the failure
    // mode (writes queued behind poll ticks) shows up in the hundreds of
    // ms, while shared CI runners stall single dispatches by a few ms
    // (tokio scheduling noise, not a regression).
    let engine = Engine::new(EngineConfig {
        poll_interval: Duration::from_millis(1),
        ..EngineConfig::default()
    });
    engine.connect("sim", None).await.unwrap();
    let mut me = engine.attach(Some("writer".to_string())).await;
    drain_snapshot(&mut me).await;
    for i in 0..20u16 {
        me.send(Cmd::Fader {
            ch: i % 32,
            value: 0.5,
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    }
    while me.events.try_recv().is_ok() {}
    let n = 500usize;
    let mut dts = Vec::with_capacity(n);
    for i in 0..n {
        let ch = (i % 32) as u16;
        let v = 0.1 + 0.8 * ((i % 100) as f32 / 100.0);
        let t = std::time::Instant::now();
        if i % 2 == 0 {
            me.send(Cmd::Fader {
                ch,
                value: v,
                key: None,
                output_relationship: None,
            })
            .await
            .unwrap();
        } else {
            me.send(Cmd::Param {
                ch,
                field: "gain".to_string(),
                value: json!(20.0),
                key: None,
                output_relationship: None,
            })
            .await
            .unwrap();
        }
        dts.push(t.elapsed());
    }
    dts.sort_unstable();
    let p99 = dts[((0.99 * n as f64) as usize).min(n - 1)];
    println!(
        "pipelined_write p99={p99:?} poll_skips={}",
        engine.poll_skips()
    );
    assert!(
        p99 <= Duration::from_millis(25),
        "pipelined write p99 {p99:?} exceeds 25 ms"
    );
    // Every write landed (last write wins on ch 19... check final state).
    me.send(Cmd::Fader {
        ch: 7,
        value: 0.77,
        key: None,
        output_relationship: None,
    })
    .await
    .unwrap();
    let state = wait_for(&mut me, |e| {
        matches!(e, Event::State { strips, .. } if strips.iter().any(|s| s.ch == 7 && (s.fader - 0.77).abs() < 1e-6))
    })
    .await;
    let _ = state;
}

// ---------- masters / groups / files ----------

#[tokio::test]
async fn masters_groups_files_roundtrip() {
    let engine = new_engine().await;
    let mut client = engine.attach(None).await;
    let snap = drain_snapshot(&mut client).await;
    let caps = snap
        .iter()
        .find(|e| matches!(&*e.event, Event::Caps { .. }))
        .unwrap();
    let v = ev_json(caps);
    assert_eq!(
        v.get("groups"),
        Some(
            &json!({"buses": 8, "subgroups": 6, "mute_groups": 6, "mg_assign": true, "sub_assign": true, "clear_solo_scope": "advertised"})
        )
    );
    assert_eq!(v.get("files"), Some(&json!({"supported": true})));

    // Bus master round-trip (sim mix bus 0 == strip 32).
    client
        .send(Cmd::BusFader {
            bus: 0,
            value: 0.75,
            output_relationship: None,
        })
        .await
        .unwrap();
    let bus = wait_for(&mut client, |e| matches!(e, Event::Bus { bus: 0, .. })).await;
    let fader = ev_json(&bus).get("fader").and_then(Value::as_f64).unwrap();
    assert!((fader - 0.75).abs() < 1e-6, "bus fader echo {fader}");
    client
        .send(Cmd::BusMute {
            bus: 0,
            muted: true,
            output_relationship: None,
        })
        .await
        .unwrap();
    let bus = wait_for(&mut client, |e| {
        matches!(
            e,
            Event::Bus {
                bus: 0,
                muted: true,
                ..
            }
        )
    })
    .await;
    assert_eq!(ev_json(&bus).get("muted"), Some(&json!(true)));
    client
        .send(Cmd::BusMute {
            bus: 0,
            muted: false,
            output_relationship: None,
        })
        .await
        .unwrap();
    wait_for(&mut client, |e| {
        matches!(
            e,
            Event::Bus {
                bus: 0,
                muted: false,
                ..
            }
        )
    })
    .await;

    client
        .send(Cmd::SubgroupFader {
            group: 1,
            value: 0.7,
            output_relationship: None,
        })
        .await
        .unwrap();
    let sub = wait_for(&mut client, |e| {
        matches!(e, Event::Subgroup { group: 1, .. })
    })
    .await;
    let fader = ev_json(&sub).get("fader").and_then(Value::as_f64).unwrap();
    assert!((fader - 0.7).abs() < 1e-6, "subgroup fader echo {fader}");
    client
        .send(Cmd::SubgroupMute {
            group: 1,
            muted: true,
            output_relationship: None,
        })
        .await
        .unwrap();
    wait_for(&mut client, |e| {
        matches!(
            e,
            Event::Subgroup {
                group: 1,
                muted: true,
                ..
            }
        )
    })
    .await;

    client
        .send(Cmd::SubgroupAssign {
            ch: 0,
            group: 1,
            member: true,
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    wait_for(&mut client, |e| {
        matches!(
            e,
            Event::SubgroupAssign {
                ch: 0,
                group: 1,
                member: true,
                ..
            }
        )
    })
    .await;
    client
        .send(Cmd::MuteGroup {
            group: 0,
            muted: true,
        })
        .await
        .unwrap();
    wait_for(&mut client, |e| {
        matches!(
            e,
            Event::MuteGroup {
                group: 0,
                muted: true,
                ..
            }
        )
    })
    .await;
    client
        .send(Cmd::MuteGroupAssign {
            ch: 5,
            group: 2,
            member: false,
            key: None,
        })
        .await
        .unwrap();
    wait_for(&mut client, |e| {
        matches!(
            e,
            Event::MuteGroupAssign {
                ch: 5,
                group: 2,
                member: false,
                ..
            }
        )
    })
    .await;

    client.send(Cmd::MainMute { muted: true }).await.unwrap();
    let main = wait_for(&mut client, |e| {
        matches!(
            e,
            Event::Main {
                muted: Some(true),
                ..
            }
        )
    })
    .await;
    assert_eq!(ev_json(&main).get("muted"), Some(&json!(true)));
    client.send(Cmd::MainMute { muted: false }).await.unwrap();
    wait_for(&mut client, |e| {
        matches!(
            e,
            Event::Main {
                muted: Some(false),
                ..
            }
        )
    })
    .await;

    client
        .send(Cmd::Solo {
            ch: 3,
            soloed: true,
            key: None,
        })
        .await
        .unwrap();
    wait_for(&mut client, |e| {
        matches!(
            e,
            Event::Solo {
                ch: 3,
                soloed: true,
                ..
            }
        )
    })
    .await;
    client
        .send(Cmd::Solo {
            ch: 3,
            soloed: false,
            key: None,
        })
        .await
        .unwrap();
    wait_for(&mut client, |e| {
        matches!(
            e,
            Event::Solo {
                ch: 3,
                soloed: false,
                ..
            }
        )
    })
    .await;

    // File upload then download round-trip (base64 `AAECAw==` == [0,1,2,3]).
    client
        .send(Cmd::FileUpload {
            filename: "Show.zip".to_string(),
            data: "AAECAw==".to_string(),
            file_type: 0,
        })
        .await
        .unwrap();
    let ack = wait_for(
        &mut client,
        |e| matches!(e, Event::File { filename, .. } if filename == "Show.zip"),
    )
    .await;
    assert_eq!(ev_json(&ack).get("size"), Some(&json!(4)));
    assert!(ev_json(&ack).get("data").is_none());
    client
        .send(Cmd::FileDownload {
            filename: "Show.zip".to_string(),
        })
        .await
        .unwrap();
    let file = wait_for(
        &mut client,
        |e| matches!(e, Event::File { filename, data: Some(_), .. } if filename == "Show.zip"),
    )
    .await;
    let fv = ev_json(&file);
    assert_eq!(fv.get("data"), Some(&json!("AAECAw==")));
    assert_eq!(fv.get("size"), Some(&json!(4)));
}

#[tokio::test]
async fn masters_reject_out_of_range_and_bad_input() {
    let engine = new_engine().await;
    let mut client = engine.attach(None).await;
    drain_snapshot(&mut client).await;
    // Bus 8 is out of range on sim (0..8); subgroup 6 out of range (0..6).
    client
        .send(Cmd::BusFader {
            bus: 8,
            value: 0.5,
            output_relationship: None,
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "out of range"));
    client
        .send(Cmd::SubgroupMute {
            group: 6,
            muted: true,
            output_relationship: None,
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "out of range"));
    client
        .send(Cmd::FileUpload {
            filename: "Show.zip".to_string(),
            data: "!!!not-base64!!!".to_string(),
            file_type: 0,
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "base64"));
    client
        .send(Cmd::FileDownload {
            filename: "../evil.zip".to_string(),
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "path separators"));
    client
        .send(Cmd::FileDownload {
            filename: "missing.zip".to_string(),
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "not found"));
    engine.set_client_policy(&client.id, openfader_core::access::Policy::musician([0]));
    client
        .send(Cmd::BusFader {
            bus: 0,
            value: 0.5,
            output_relationship: None,
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "blocked"));
    client
        .send(Cmd::FileUpload {
            filename: "Show.zip".to_string(),
            data: "AAECAw==".to_string(),
            file_type: 0,
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "blocked"));
}

// ---------- manual add-by-IP (cross-subnet desks) ----------

#[tokio::test]
async fn probe_from_sim_attempts_unicast() {
    // The embedded app boots on sim with no driver switch: probe must
    // ATTEMPT the unicast verify (xair table) instead of refusing.
    // 127.0.0.1 is the silent local UDP fixture: the datagram goes out, no
    // reply ever comes back, an honest "no reply" naming the address,
    // the list untouched, the session alive.
    let engine = new_engine_with(FakeScanner::empty()).await;
    let mut client = engine.attach(None).await;
    drain_snapshot(&mut client).await;
    client
        .send(Cmd::Probe {
            addr: "127.0.0.1".to_string(),
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "no reply from 127.0.0.1"));
    // The session survives: a scan still honestly reports nothing.
    client.send(Cmd::Scan).await.unwrap();
    let event = wait_for(&mut client, |e| matches!(e, Event::Devices { .. })).await;
    let list = ev_json(&event)
        .get("list")
        .and_then(Value::as_array)
        .unwrap()
        .clone();
    assert_eq!(list.len(), 0);
}

#[tokio::test]
async fn probe_garbage_addr_errors_without_listing() {
    let engine = new_engine_with(FakeScanner::empty()).await;
    let mut client = engine.attach(None).await;
    drain_snapshot(&mut client).await;
    client
        .send(Cmd::Probe {
            addr: "not-a-desk!!!".to_string(),
        })
        .await
        .unwrap();
    let err = wait_for(&mut client, |e| matches!(e, Event::Error { .. })).await;
    assert!(is_error_containing(&err, "no reply"));
    // Nothing was listed: a scan still honestly reports nothing.
    client.send(Cmd::Scan).await.unwrap();
    let event = wait_for(&mut client, |e| matches!(e, Event::Devices { .. })).await;
    let list = ev_json(&event)
        .get("list")
        .and_then(Value::as_array)
        .unwrap()
        .clone();
    assert_eq!(list.len(), 0);
}

// ---------- v2b param ids (map milestone): generic strip path, sim-backed ----------

/// The newly-verified X-Air strip ids (`lr_assign`, `automix_weight`,
/// `send1_grpon`) flow through the generic engine strip-param path with
/// zero per-id work: they ride `caps`, write via `Cmd::Param`, and echo
/// the confirmed value. Desk behaviour itself stays UNVERIFIED-ON-RIG;
/// this locks the relay side on sim.
#[tokio::test]
async fn new_xair_strip_ids_roundtrip_on_sim() {
    let engine = new_engine().await;
    let mut client = engine.attach(None).await;
    let snap = drain_snapshot(&mut client).await;
    // Attach ships the slim caps (essentials lane); the full catalogue
    // where the new strip ids live, follows on the first hello.
    client
        .send(Cmd::Hello {
            binary_meters: None,
            taps: None,
            meter_batches: None,
            strip_params: None,
            output_levels: None,
            destination_changes: None,
            binary_outputs: None,
            joined_params: None,
            quiet: None,
            spectrum: None,
            meters: None,
        })
        .await
        .unwrap();
    let caps = wait_for(&mut client, |e| matches!(e, Event::Caps { .. })).await;
    let _ = snap;
    let params = ev_json(&caps)
        .get("params")
        .and_then(Value::as_array)
        .unwrap()
        .clone();
    let ids: Vec<&str> = params
        .iter()
        .filter_map(|p| p.get("id").and_then(Value::as_str))
        .collect();
    for id in ["lr_assign", "automix_weight", "send1_grpon", "send10_grpon"] {
        assert!(ids.contains(&id), "sim caps carries {id}");
    }
    // lr_assign is a bool (default true on sim): false round-trips.
    client
        .send(Cmd::Param {
            ch: 0,
            field: "lr_assign".to_string(),
            value: json!(false),
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    let e = wait_for(
        &mut client,
        |e| matches!(e, Event::Param { field, .. } if field == "lr_assign"),
    )
    .await;
    assert_eq!(ev_json(&e).get("value"), Some(&json!(false)));
    // automix_weight is a float: a test value round-trips bit-exact on sim
    // (0.25 is binary-exact, so no f32 Hoare noise in the assert).
    client
        .send(Cmd::Param {
            ch: 0,
            field: "automix_weight".to_string(),
            value: json!(0.25),
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    let e = wait_for(
        &mut client,
        |e| matches!(e, Event::Param { field, .. } if field == "automix_weight"),
    )
    .await;
    assert_eq!(ev_json(&e).get("value"), Some(&json!(0.25)));
    // send1_grpon is a bool send leaf (default false): true round-trips.
    client
        .send(Cmd::Param {
            ch: 0,
            field: "send1_grpon".to_string(),
            value: json!(true),
            key: None,
            output_relationship: None,
        })
        .await
        .unwrap();
    let e = wait_for(
        &mut client,
        |e| matches!(e, Event::Param { field, .. } if field == "send1_grpon"),
    )
    .await;
    assert_eq!(ev_json(&e).get("value"), Some(&json!(true)));
}

#[tokio::test]
async fn connect_silent_desk_fails_without_planting_addr() {
    // Tap-to-connect on a silent desk must FAIL with the address in the
    // message (never a phantom link that times out every query), and must
    // not plant the unreachable address: a later scan stays honest-empty
    // instead of unicast-probing a dead host on every scan.
    // 127.0.0.1 is the silent local UDP fixture: the datagrams go out, nothing
    // ever answers, the connect timeout bounds the wait.
    let engine = new_engine_with(FakeScanner::empty()).await;
    let mut client = engine.attach(None).await;
    drain_snapshot(&mut client).await;
    let err = engine.connect("xair", Some("127.0.0.1")).await.unwrap_err();
    assert!(
        err.to_string().contains("no reply from 127.0.0.1:10024"),
        "connect names the silent desk (got {err:#})"
    );
    // The failed connect leaves the old driver active (retry-safe).
    assert_eq!(engine.active_driver(), "sim");
    // No phantom row: a scan still honestly reports nothing (and stays
    // fast, no dead address to re-verify).
    client.send(Cmd::Scan).await.unwrap();
    let event = wait_for(&mut client, |e| matches!(e, Event::Devices { .. })).await;
    let v = ev_json(&event);
    assert_eq!(v.get("list").and_then(Value::as_array).unwrap().len(), 0);
    assert!(v.get("scanned_at").and_then(Value::as_u64).unwrap_or(0) > 0);
}

/// Destination writes must leave LR and channel identity untouched. This is
/// entirely in-process against sim; no network discovery or hardware runs.
#[tokio::test]
async fn selected_send_and_bus_master_do_not_change_lr_or_names() {
    let engine = new_engine().await;
    let mut client = engine.attach(None).await;
    let before = drain_snapshot(&mut client).await;
    let before = ev_json(
        before
            .iter()
            .find(|e| matches!(&*e.event, Event::State { .. }))
            .unwrap(),
    );
    for (field, value) in [("send1_level", -18.0), ("send2_level", -6.0)] {
        client
            .send(Cmd::Param {
                ch: 0,
                field: field.into(),
                value: json!(value),
                key: None,
                output_relationship: None,
            })
            .await
            .unwrap();
        wait_for(&mut client, |e| matches!(e, Event::Param { ch: 0, field: f, value: v, .. } if f == field && v == &json!(value))).await;
    }
    for (bus, value) in [(0, 0.25), (1, 0.65)] {
        client
            .send(Cmd::BusFader {
                bus,
                value,
                output_relationship: None,
            })
            .await
            .unwrap();
        wait_for(&mut client, |e| matches!(e, Event::Bus {bus: b, fader, ..} if *b == bus && (*fader-value).abs()<1e-6)).await;
    }
    let mut observer = engine.attach(None).await;
    let after = drain_snapshot(&mut observer).await;
    let after = ev_json(
        after
            .iter()
            .find(|e| matches!(&*e.event, Event::State { .. }))
            .unwrap(),
    );
    assert_eq!(after["main_fader"], before["main_fader"]);
    let identity_and_lr = |state: &Value| {
        state["strips"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["key"] != json!("bus/01") && s["key"] != json!("bus/02"))
            .map(|s| (s["ch"].clone(), s["name"].clone(), s["fader"].clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(identity_and_lr(&after), identity_and_lr(&before));
}
