//! In-process only. The desktop app may use this adapter without booting a
//! second engine. Nothing here accepts mixer commands or sends mixer writes.
use crate::rt;
use anyhow::{anyhow, ensure, Result};
use openfader_engine::midi::{self, Connection, Message, Port};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Mutex,
};
use std::time::{Duration, Instant};

static OPEN: Mutex<Option<Lease>> = Mutex::new(None);
static NEXT: AtomicU64 = AtomicU64::new(1);

/// What was moved while the app was not looking must not reach the mixer later.
const MAX_GAP: Duration = Duration::from_millis(900);

/// How often to look whether the device is still plugged in.
const CHECK: Duration = Duration::from_secs(1);
const MOST_SENT: usize = 256;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Ports {},
    Open { input: Port, output: Option<Port> },
    Poll { token: u64, send: Vec<Message> },
    Close { token: u64 },
}

struct Lease {
    token: u64,
    polled: Instant,
    checked: Instant,
    device: Connection,
}

impl Lease {
    fn poll(&mut self, send: &[Message]) -> Result<Vec<Message>> {
        ensure!(self.polled.elapsed() <= MAX_GAP, "MIDI paused");
        if self.checked.elapsed() >= CHECK {
            ensure!(self.device.current(), "MIDI device disconnected");
            self.checked = Instant::now();
        }
        for message in send.iter().take(MOST_SENT) {
            let message = midi::message(message).ok_or_else(|| anyhow!("Invalid MIDI message"))?;
            self.device.send(&message)?;
        }
        let events = self.device.take();
        self.polled = Instant::now();
        Ok(events)
    }
}

fn execute(request: Request) -> Result<Value> {
    let mut slot = OPEN.lock().map_err(|_| anyhow!("MIDI unavailable"))?;
    match request {
        Request::Ports {} => Ok(json!(midi::ports()?)),
        Request::Open { input, output } => {
            // A restarted app cannot close what it lost, so the last one wins.
            *slot = None;
            let device = Connection::open(input, output)?;
            let token = NEXT.fetch_add(1, Ordering::Relaxed);
            *slot = Some(Lease {
                token,
                polled: Instant::now(),
                checked: Instant::now(),
                device,
            });
            Ok(json!({ "token": token }))
        }
        Request::Poll { token, send } => {
            let lease = slot
                .as_mut()
                .filter(|lease| lease.token == token)
                .ok_or_else(|| anyhow!("MIDI is closed"))?;
            let result = lease.poll(&send);
            if result.is_err() {
                *slot = None;
            }
            Ok(json!({ "events": result? }))
        }
        Request::Close { token } => {
            if slot.as_ref().is_some_and(|lease| lease.token == token) {
                *slot = None;
            }
            Ok(json!({}))
        }
    }
}

pub(crate) async fn request(raw: String) -> String {
    let invalid = || json!({"error":"Invalid MIDI request"}).to_string();
    if raw.len() > 64 * 1024 {
        return invalid();
    }
    let Ok(request) = serde_json::from_str::<Request>(&raw) else {
        return invalid();
    };
    match rt().spawn_blocking(move || execute(request)).await {
        Ok(Ok(reply)) => reply.to_string(),
        Ok(Err(error)) => json!({"error":error.to_string()}).to_string(),
        Err(_) => json!({"error":"MIDI unavailable"}).to_string(),
    }
}
