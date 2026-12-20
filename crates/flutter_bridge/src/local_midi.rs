//! In-process only. The desktop app may use this adapter without booting a
//! second engine. Nothing here accepts mixer commands or sends mixer writes.
use crate::rt;
use anyhow::{anyhow, ensure, Result};
use openfader_engine::midi::{
    self, Change, Control, Input, Learner, Level, Mapping, Port, Scope, Session, Surface,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Mutex,
};
use std::time::{Duration, Instant};

static SESSION: Mutex<Option<Lease>> = Mutex::new(None);
static NEXT: AtomicU64 = AtomicU64::new(1);
static ACTIVE: AtomicU64 = AtomicU64::new(0);
const MAX_FRAME_AGE: Duration = Duration::from_millis(150);
const MAX_LEASE_GAP: Duration = Duration::from_millis(900);

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Ports {},
    Learn {
        input: Port,
        reserved: Vec<Control>,
        snapshot: Snapshot,
    },
    Listen {
        token: u64,
        input: Port,
        snapshot: Snapshot,
    },
    Arm {
        input: Port,
        output: Option<Port>,
        mappings: Vec<Mapping>,
        snapshot: Snapshot,
    },
    Tick {
        token: u64,
        snapshot: Snapshot,
    },
    Close {
        token: u64,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    scope: Scope,
    // A null entry suspends this control during an unconfirmed write.
    levels: BTreeMap<String, Option<Level>>,
}

impl Snapshot {
    fn target(&self) -> Result<(&str, Level)> {
        ensure!(self.levels.len() == 1, "Select one MIDI fader");
        self.levels
            .first_key_value()
            .and_then(|(strip, level)| level.map(|level| (strip.as_str(), level)))
            .ok_or_else(|| anyhow!("Waiting for a confirmed fader"))
    }
}

struct Frame {
    token: u64,
    started: Instant,
    snapshot: Snapshot,
    proposal: Option<Change>,
}

impl Frame {
    fn valid(&self) -> bool {
        ACTIVE.load(Ordering::Acquire) == self.token && self.started.elapsed() < MAX_FRAME_AGE
    }
}

impl Surface for Frame {
    fn scope(&self) -> Option<Scope> {
        self.valid().then(|| self.snapshot.scope.clone())
    }

    fn verified_level(&self, strip: &str) -> Option<Level> {
        self.valid()
            .then(|| self.snapshot.levels.get(strip).copied().flatten())
            .flatten()
    }

    fn submit(&mut self, _: &Scope, change: &Change) -> Result<()> {
        ensure!(
            self.valid() && self.proposal.is_none(),
            "MIDI offer expired"
        );
        // A proposal is not an acknowledgement. Dart must recheck the saved
        // handle, confirmed value and user permissions before dispatch.
        self.proposal = Some(change.clone());
        Ok(())
    }
}

enum Mode {
    Armed(Armed),
    Learning(Learner),
}

struct Lease {
    token: u64,
    heartbeat: Instant,
    mode: Mode,
}

impl Lease {
    fn install(slot: &mut Option<Self>, mode: Mode) -> Value {
        let token = NEXT.fetch_add(1, Ordering::Relaxed);
        *slot = Some(Self {
            token,
            heartbeat: Instant::now(),
            mode,
        });
        ACTIVE.store(token, Ordering::Release);
        json!({"token":token})
    }
}

struct Armed {
    session: Session,
    revisions: BTreeMap<String, u64>,
    feedback: Vec<String>,
}

fn valid_position(level: Level) -> bool {
    (0.0..=1.0).contains(&level.position)
}

impl Armed {
    fn tick(&mut self, token: u64, snapshot: Snapshot, started: Instant) -> Result<Value> {
        ensure!(
            snapshot.levels.len() == self.revisions.len()
                && self.revisions.iter().all(|(key, revision)| {
                    snapshot.levels.get(key).is_some_and(|level| {
                        level.is_none_or(|v| v.revision == *revision && valid_position(v))
                    })
                }),
            "MIDI binding changed"
        );
        let mut frame = Frame {
            token,
            started,
            snapshot,
            proposal: None,
        };
        self.session.refresh(&frame)?;
        let mut pickup = None;
        let mut remaining_ms = 0;
        for _ in 0..128 {
            match self.session.poll(&frame)? {
                Input::Idle => break,
                Input::Ignored => {}
                Input::Pickup {
                    control,
                    target,
                    captured,
                } => {
                    pickup = Some(json!({"control":control,"target":target,"captured":captured}));
                }
                Input::Ready { id } => {
                    remaining_ms = self.session.remaining().as_millis();
                    self.session.dispatch(&mut frame, id)?;
                    break;
                }
            }
        }
        for strip in &self.feedback {
            if frame
                .proposal
                .as_ref()
                .is_none_or(|change| change.strip != *strip)
                && frame.verified_level(strip).is_some()
            {
                self.session.feedback(&frame, strip)?;
            }
        }
        ensure!(frame.valid(), "MIDI offer expired");
        Ok(json!({
            "proposal":frame.proposal,"remaining_ms":remaining_ms,"pickup":pickup
        }))
    }
}

fn execute(request: Request, started: Instant) -> Result<Value> {
    let mut slot = SESSION.lock().map_err(|_| anyhow!("MIDI unavailable"))?;
    // A restarted Dart isolate cannot close the native lease it lost.
    // Release abandoned ports on the next local request. Never reactivate
    // a lapsed lease or deliver input accumulated during a suspended app.
    if slot
        .as_ref()
        .is_some_and(|s| s.heartbeat.elapsed() > MAX_LEASE_GAP)
    {
        ACTIVE.store(0, Ordering::Release);
        *slot = None;
    }
    match request {
        Request::Ports {} => Ok(json!(midi::ports()?)),
        Request::Learn {
            input,
            reserved,
            snapshot,
        } => {
            ensure!(slot.is_none(), "Stop MIDI before learning");
            let (strip, level) = snapshot.target()?;
            let strip = strip.to_owned();
            let learner = Learner::open(snapshot.scope, strip, level, input, reserved)?;
            Ok(Lease::install(&mut slot, Mode::Learning(learner)))
        }
        Request::Listen {
            token,
            input,
            snapshot,
        } => {
            // Only a still-valid, idle listener may retain this lease.
            // Reject wrong modes before touching a mapped session.
            let lease = slot
                .as_mut()
                .filter(|lease| lease.token == token)
                .ok_or_else(|| anyhow!("MIDI Learn stopped"))?;
            let Mode::Learning(learner) = &mut lease.mode else {
                anyhow::bail!("MIDI Learn stopped");
            };
            let result = (|| {
                let (strip, level) = snapshot.target()?;
                let learned = learner.poll(&snapshot.scope, strip, level, &input)?;
                ensure!(
                    ACTIVE.load(Ordering::Acquire) == token && started.elapsed() < MAX_FRAME_AGE,
                    "MIDI Learn expired"
                );
                Ok(learned)
            })();
            lease.heartbeat = Instant::now();
            if !matches!(result, Ok(None)) {
                ACTIVE.store(0, Ordering::Release);
                *slot = None;
            }
            Ok(json!({"learned":result?}))
        }
        Request::Arm {
            input,
            output,
            mappings,
            snapshot,
        } => {
            ensure!(slot.is_none(), "Disarm MIDI before changing ports");
            let mut revisions = BTreeMap::new();
            let mut feedback = Vec::new();
            for mapping in &mappings {
                let level = snapshot
                    .levels
                    .get(&mapping.strip)
                    .copied()
                    .flatten()
                    .filter(|level| valid_position(*level))
                    .ok_or_else(|| anyhow!("Waiting for confirmed faders"))?;
                revisions.insert(mapping.strip.clone(), level.revision);
                if mapping.feedback.is_some() {
                    feedback.push(mapping.strip.clone());
                }
            }
            ensure!(
                revisions.len() == snapshot.levels.len(),
                "MIDI binding changed"
            );
            let session = Session::open(snapshot.scope, mappings, input, output)?;
            Ok(Lease::install(
                &mut slot,
                Mode::Armed(Armed {
                    session,
                    revisions,
                    feedback,
                }),
            ))
        }
        Request::Tick { token, snapshot } => {
            let lease = slot
                .as_mut()
                .filter(|s| s.token == token)
                .ok_or_else(|| anyhow!("MIDI is disarmed"))?;
            let Mode::Armed(armed) = &mut lease.mode else {
                anyhow::bail!("MIDI is disarmed");
            };
            let result = armed.tick(token, snapshot, started);
            lease.heartbeat = Instant::now();
            if result.is_err() {
                ACTIVE.store(0, Ordering::Release);
                *slot = None;
            }
            result
        }
        Request::Close { token } => {
            if slot.as_ref().is_some_and(|s| s.token == token) {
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
    let started = Instant::now();
    let Ok(request) = serde_json::from_str::<Request>(&raw) else {
        return invalid();
    };
    if let Request::Close { token } = request {
        // Invalidate the lease before waiting for a busy port or worker.
        let _ = ACTIVE.compare_exchange(token, 0, Ordering::AcqRel, Ordering::Acquire);
    }
    match rt().spawn_blocking(move || execute(request, started)).await {
        Ok(Ok(reply)) => reply.to_string(),
        Ok(Err(error)) => json!({"error":error.to_string()}).to_string(),
        Err(_) => json!({"error":"MIDI unavailable"}).to_string(),
    }
}
