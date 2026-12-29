//! Which mixer request waits for which. The order of the presses holds, but
//! nobody waits for a fade: a mute acts at once, as it does in the app.
use super::*;
use std::sync::Weak;

/// Presses this close together belong to one key with several actions.
const TOGETHER: Duration = Duration::from_millis(250);
/// The longest that such a press waits for the writes of its recall.
const HELD: Duration = Duration::from_secs(1);
/// Presses that wait longer than this come faster than they can be done. Then
/// only the last ones of each control are done.
const BEHIND: Duration = Duration::from_millis(500);
/// How long a recall may take to stop.
const STOPS: Duration = Duration::from_secs(5);

enum Kind {
    /// A mute, a level or another single control.
    Press,
    Scene,
    Snapshot,
    /// Changes the mixer that everything after it is for.
    Link,
    Other,
}

fn kind(request: &Value) -> Kind {
    use openfader_engine::Cmd;
    match request["action"].as_str().unwrap_or("") {
        "mute" | "mute_group" | "mute_toggle" | "mute_group_toggle" | "fader" | "send" | "param" => {
            Kind::Press
        }
        "scene_recall" => Kind::Scene,
        "snapshot_recall" => Kind::Snapshot,
        "connect" | "disconnect" => Kind::Link,
        "engine" => match openfader_engine::parse_cmd(&request["args"]["command"].to_string()) {
            Ok(
                Cmd::Connect { .. }
                | Cmd::ConnectDevice { .. }
                | Cmd::Probe { .. }
                | Cmd::Disconnect
                | Cmd::Offline { .. },
            ) => Kind::Link,
            Ok(command) if command.control_key().is_some() => Kind::Press,
            _ => Kind::Other,
        },
        _ => Kind::Other,
    }
}

/// The control that a press moves.
#[derive(PartialEq)]
enum Control {
    Strip(String, String),
    Group(u64),
}

/// What a press does to its control.
#[derive(PartialEq)]
enum Move {
    /// Nothing before it matters any more.
    Sets,
    /// Turns this state into the other one, and only this one.
    Turns(bool),
}

/// `None` for a press that has to be done in any case, or is not valid.
fn moves(request: &Value) -> Option<(Control, Move)> {
    if request.get("expected_epoch").is_some() {
        return None;
    }
    let args = &request["args"];
    let strip = |field: &str| {
        let target = args["target"].as_str()?;
        Some(Control::Strip(target.to_owned(), field.to_owned()))
    };
    let group = || Some(Control::Group(args["group"].as_u64()?));
    let sets = |valid: bool| valid.then_some(Move::Sets);
    let turns = || args["expected_muted"].as_bool().map(Move::Turns);
    let level = |value: &Value| value.as_f64().is_some_and(|v| (0.0..=1.0).contains(&v));
    Some(match request["action"].as_str()? {
        "mute" => (strip("mute")?, sets(args["muted"].is_boolean())?),
        "mute_toggle" => (strip("mute")?, turns()?),
        "mute_group" => (group()?, sets(args["muted"].is_boolean())?),
        "mute_group_toggle" => (group()?, turns()?),
        "fader" => (strip("fader")?, sets(level(&args["value"]))?),
        "param" => (
            strip(args["field"].as_str()?)?,
            sets(args["value"].is_number())?,
        ),
        _ => return None,
    })
}

/// When presses come faster than they are done, leave out those at the front
/// that later ones of the same control make up for. The last one stays.
fn leave_out(waiting: &mut VecDeque<Placed>) {
    while let Some(first) = waiting.front() {
        if first.made.elapsed() < BEHIND {
            return;
        }
        let Some((control, does)) = moves(&first.job.request) else {
            return;
        };
        let later: Vec<(usize, Move)> = waiting
            .iter()
            .enumerate()
            .skip(1)
            .filter_map(|(at, placed)| {
                let (other, does) = moves(&placed.job.request)?;
                (other == control).then_some((at, does))
            })
            .collect();
        // One turn and the turn back make up for each other.
        let back = match (&does, &later[..]) {
            _ if later.iter().any(|(_, does)| *does == Move::Sets) => None,
            (Move::Turns(from), [(at, Move::Turns(to)), _, ..]) if from != to => Some(*at),
            _ => return,
        };
        let back = back.and_then(|at| waiting.remove(at));
        for placed in waiting.pop_front().into_iter().chain(back) {
            placed.job.reject(REPLACED);
        }
    }
}

/// A scene recall that waits or runs.
pub(super) struct Running {
    id: String,
    /// The engine client that recalls, and whether somebody stopped it.
    state: Mutex<(Option<String>, bool)>,
    /// Closed with the recall.
    over: watch::Sender<()>,
}
impl Running {
    /// False when it was stopped before it began.
    pub(super) fn begins(&self, client: &str) -> bool {
        let mut state = self.state.lock().unwrap();
        state.0 = Some(client.to_owned());
        !state.1
    }
    fn stop(&self) -> Option<String> {
        let mut state = self.state.lock().unwrap();
        state.1 = true;
        state.0.clone()
    }
}

/// The place of a request in the order. Dropped when it is done.
pub(super) struct Turn {
    given: watch::Sender<bool>,
    pub(super) recall: Option<Arc<Running>>,
}
impl Turn {
    /// The mixer has the writes. What still moves holds nobody up.
    pub(super) fn given(&self) {
        self.given.send_replace(true);
    }
}

/// An earlier request that is not done yet.
#[derive(Clone)]
struct Ahead {
    made: Instant,
    link: bool,
    given: watch::Receiver<bool>,
}
impl Ahead {
    fn ended(&self) -> bool {
        self.given.has_changed().is_err()
    }
    async fn wait(&mut self) {
        let _ = self.given.wait_for(|given| *given).await;
    }
}

struct Placed {
    job: Job,
    made: Instant,
    ahead: Vec<Ahead>,
    turn: Turn,
}
impl Placed {
    async fn run(self, engine: Arc<Engine>, sim_only: bool) {
        let Self { job, turn, .. } = self;
        if late(&job.request) {
            drop(turn);
            return job.reject(LATE);
        }
        let result = execute(
            engine,
            sim_only,
            &job.id,
            &job.request,
            &turn,
            &job.history,
        )
        .await;
        // Before the answer: the next press must find nothing that runs.
        drop(turn);
        job.end(result);
    }
}

pub(super) struct Lanes {
    engine: Arc<Engine>,
    presses: mpsc::Sender<Placed>,
    others: mpsc::Sender<Placed>,
    /// Requests other than presses that are not done.
    open: Vec<Ahead>,
    last_press: Option<Ahead>,
    recall: Weak<Running>,
    /// When the last press was made that does not wait for a recall.
    urgent: watch::Sender<Instant>,
}

impl Lanes {
    pub(super) fn start(engine: Arc<Engine>, sim_only: bool) -> Self {
        let (presses, mut press_rx) = mpsc::channel::<Placed>(RUNNING);
        let (others, mut other_rx) = mpsc::channel::<Placed>(RUNNING);
        let (urgent, mut urgent_rx) = watch::channel(clock());
        let host = engine.clone();
        tokio::spawn(async move {
            let mut waiting = VecDeque::new();
            loop {
                if waiting.is_empty() {
                    let Some(placed) = press_rx.recv().await else {
                        break;
                    };
                    waiting.push_back(placed);
                }
                while let Ok(placed) = press_rx.try_recv() {
                    waiting.push_back(placed);
                }
                leave_out(&mut waiting);
                let Some(mut placed) = waiting.pop_front() else {
                    continue;
                };
                let made = placed.made;
                for ahead in &mut placed.ahead {
                    if ahead.link {
                        ahead.wait().await;
                        continue;
                    }
                    let urgent = async {
                        let _ = urgent_rx.wait_for(|at| *at > made).await;
                    };
                    tokio::select! {
                        () = ahead.wait() => {}
                        () = urgent => {}
                        () = tokio::time::sleep_until((made + HELD).into()) => {}
                    }
                }
                // A job that fails tells so itself.
                let _ = tokio::spawn(placed.run(host.clone(), sim_only)).await;
            }
        });
        let host = engine.clone();
        tokio::spawn(async move {
            while let Some(mut placed) = other_rx.recv().await {
                for ahead in &mut placed.ahead {
                    ahead.wait().await;
                }
                let mut given = placed.turn.given.subscribe();
                tokio::spawn(placed.run(host.clone(), sim_only));
                let _ = given.wait_for(|given| *given).await;
            }
        });
        Self {
            engine,
            presses,
            others,
            open: Vec::new(),
            last_press: None,
            recall: Weak::new(),
            urgent,
        }
    }

    pub(super) fn place(&mut self, job: Job) {
        if job.request["action"] == "scene_recall_stop" {
            tokio::spawn(stop(self.engine.clone(), self.recall.upgrade(), job));
            return;
        }
        let kind = kind(&job.request);
        let mut recall = None;
        if matches!(kind, Kind::Scene | Kind::Snapshot) && self.recall.strong_count() > 0 {
            return job.reject(
                "Another scene recall is running. Stop it first, or wait until it is complete",
            );
        }
        if matches!(kind, Kind::Scene) {
            let running = Arc::new(Running {
                id: job.id.clone(),
                state: Default::default(),
                over: watch::channel(()).0,
            });
            self.recall = Arc::downgrade(&running);
            recall = Some(running);
        }
        let made = made(&job.request).unwrap_or_else(Instant::now);
        let (given, rx) = watch::channel(false);
        let here = Ahead {
            made,
            link: matches!(kind, Kind::Link),
            given: rx,
        };
        self.open.retain(|ahead| !ahead.ended());
        let press = matches!(kind, Kind::Press);
        let ahead: Vec<Ahead> = if press {
            self.last_press = Some(here);
            self.open
                .iter()
                .filter(|ahead| ahead.link || made < ahead.made + TOGETHER)
                .cloned()
                .collect()
        } else {
            self.open.push(here);
            self.last_press.iter().cloned().collect()
        };
        if press && ahead.is_empty() {
            // It must not queue behind a press that waits for a recall.
            self.urgent.send_replace(made);
        }
        let lane = if press { &self.presses } else { &self.others };
        let placed = Placed {
            job,
            made,
            ahead,
            turn: Turn { given, recall },
        };
        if let Err(error) = lane.try_send(placed) {
            error
                .into_inner()
                .job
                .reject("Mixer queue full or unavailable; nothing dispatched");
        }
    }
}

async fn stop(engine: Arc<Engine>, recall: Option<Arc<Running>>, job: Job) {
    let Some(recall) = recall else {
        return job.reject("No scene recall from here is running");
    };
    let id = recall.id.clone();
    let mut over = recall.over.subscribe();
    let client = recall.stop();
    drop(recall);
    if let Some(client) = client {
        let cancel = json!({"cmd":"native_library_cancel","request_id":id});
        engine.handle_json(&client, &cancel.to_string()).await;
    }
    let ended = tokio::time::timeout(STOPS, over.changed()).await.is_ok();
    let result = receipt(
        &job.id,
        if ended { "completed" } else { "uncertain" },
        json!({"recall_id":id}),
        (!ended).then(|| "The recall has not ended yet; inspect state".into()),
    );
    job.end(result);
}
