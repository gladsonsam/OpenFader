//! Live inserts on the channels of the mixer itself: a channel hears the USB
//! return with its plugins instead of its own input, until it is put back.
//!
//! What was changed is written down before the first write. A channel goes back
//! as soon as its insert is no longer on, for whatever reason, also when that
//! is only found out at the next start. A selector that somebody else has
//! changed since is left as it is.
use crate::recorder::{read_preference, recorder_capture_matches, write_preference, Recorder};
use openfader_engine::{engine::selector_session::SelectorSession, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const FILE: &str = "insert-routes";
/// How often is looked whether the inserts are still on.
const LOOK: Duration = Duration::from_millis(250);
/// The mixer may be busy with something else for a moment.
const SESSION: Duration = Duration::from_secs(5);
/// The plugins open meanwhile. After this the return plays without them.
const PLUGINS: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Change {
    key: String,
    before: i32,
    after: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Route {
    input: usize,
    output: usize,
    model: String,
    address: String,
    name: String,
    changes: Vec<Change>,
}

impl Route {
    /// The address may have changed since, or the name.
    fn is_of(&self, session: &SelectorSession) -> bool {
        let mixer = session.identity();
        self.model == mixer.model
            && (self.address == mixer.address
                || !self.name.is_empty() && self.name == mixer.name)
    }
}

struct Shared {
    engine: Arc<Engine>,
    root: PathBuf,
    /// One change of the mixer at a time.
    lane: tokio::sync::Mutex<()>,
    routes: Mutex<Vec<Route>>,
    error: Mutex<Option<String>>,
}

#[derive(Clone)]
pub(crate) struct InsertRoutes(Arc<Shared>);

fn armed(inserts: &Value) -> Vec<usize> {
    let returns = inserts["returns"].as_array().into_iter().flatten();
    returns
        .filter(|r| r["armed"] == true)
        .filter_map(|r| r["input"].as_u64())
        .map(|input| input as usize)
        .collect()
}

fn command(action: &str, args: Value) -> Value {
    let id = getrandom::u64().unwrap_or_default();
    json!({"op":"command", "command":{
        "request_id": format!("insert-route-{id:016x}"), "action": action, "args": args}})
}

impl InsertRoutes {
    pub(crate) fn new(root: PathBuf, engine: Arc<Engine>) -> Self {
        let read = read_preference(&root.join(format!("{FILE}.json")), 1 << 20, "not read", "too large");
        let read = read.and_then(|saved| match saved {
            Some(saved) => serde_json::from_slice(&saved).map_err(|e| e.to_string()),
            None => Ok(Vec::new()),
        });
        let (routes, error) = match read {
            Ok(routes) => (routes, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        let error = error.map(|e| {
            eprintln!("openfader-serve: {FILE}.json is not readable: {e}");
            "Check on the mixer that every channel uses its own input.".to_owned()
        });
        Self(Arc::new(Shared {
            engine,
            root,
            lane: Default::default(),
            routes: Mutex::new(routes),
            error: Mutex::new(error),
        }))
    }

    fn holds(&self, input: usize) -> bool {
        let routes = self.0.routes.lock().unwrap();
        routes.iter().any(|route| route.input == input)
    }

    /// Whether a channel of the mixer still depends on this computer.
    pub(crate) fn pending(&self) -> bool {
        !self.0.routes.lock().unwrap().is_empty()
    }

    fn save(&self, routes: Vec<Route>) -> anyhow::Result<()> {
        let value = serde_json::to_value(&routes)?;
        write_preference(&self.0.root, FILE, &value, "The live insert was not saved")
            .map_err(|e| anyhow::anyhow!(e))?;
        *self.0.routes.lock().unwrap() = routes;
        Ok(())
    }

    async fn session(&self) -> anyhow::Result<SelectorSession> {
        tokio::time::timeout(SESSION, self.0.engine.selector_session())
            .await
            .map_err(|_| anyhow::anyhow!("The mixer is busy. Try again in a moment."))?
    }

    /// Adds what the app shows to the state of the recorder.
    pub(crate) fn describe(&self, state: &mut Value) {
        let Some(inserts) = state["inserts"].as_object_mut() else {
            return;
        };
        let routes = self.0.routes.lock().unwrap();
        let inputs: Vec<usize> = routes.iter().map(|route| route.input).collect();
        inserts.insert(
            "mixer".into(),
            json!({
                "available": self.0.engine.routes_inserts(),
                "inputs": inputs,
                "error": *self.0.error.lock().unwrap(),
            }),
        );
    }

    /// The output whose return the channels of this input can hear.
    async fn plan(&self, input: usize, state: &Value, known: &Value) -> anyhow::Result<usize> {
        let taken: Vec<usize> = state["inserts"]["returns"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["armed"] == true)
            .filter_map(|r| r["output"].as_u64())
            .map(|output| output as usize)
            .collect();
        let device = known["devices"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|device| device["id"] == state["selected_device_id"])
            .and_then(|device| serde_json::from_value(device.clone()).ok())
            .ok_or_else(|| anyhow::anyhow!("Select an audio interface first."))?;
        let _lane = self.0.lane.lock().await;
        let session = self.session().await?;
        let descriptor = session.recorder_descriptor().await?;
        // A shared driver name with the exact layout of this mixer is enough:
        // a person has just agreed, and hears at once whether it is right.
        anyhow::ensure!(
            descriptor.is_some_and(|descriptor| recorder_capture_matches(&descriptor, &device)),
            "Select the audio interface of the connected mixer first."
        );
        Ok(session.insert_route(input, &taken).await?.output)
    }

    /// Switch the channels of `input` to the return of `output`, which plays.
    async fn engage(&self, input: usize, output: usize) -> anyhow::Result<()> {
        let _lane = self.0.lane.lock().await;
        anyhow::ensure!(!self.holds(input), "This input is already on.");
        let session = self.session().await?;
        let others: Vec<usize> = {
            let routes = self.0.routes.lock().unwrap();
            routes.iter().map(|route| route.output).collect()
        };
        let plan = session.insert_route(input, &others).await?;
        anyhow::ensure!(
            plan.output == output,
            "The routing of the mixer has changed. Try again."
        );
        let mixer = session.identity();
        let mut route = Route {
            input,
            output,
            model: mixer.model.clone(),
            address: mixer.address.clone(),
            name: mixer.name.clone(),
            changes: Vec::new(),
        };
        for (key, after) in &plan.changes {
            let before = session.soundcheck_route_read(key, &plan.driver_state).await?;
            route.changes.push(Change {
                key: key.clone(),
                before,
                after: *after,
            });
        }
        let mut routes = self.0.routes.lock().unwrap().clone();
        routes.push(route.clone());
        self.save(routes)?;
        let mut state = plan.driver_state;
        for change in &route.changes {
            match session
                .soundcheck_route_write(&change.key, &state, change.before, change.after)
                .await
            {
                Ok(next) => state = next,
                Err(error) => {
                    // What cannot be put back now is tried again later.
                    let _ = self.put_back(&session, &route).await;
                    return Err(error);
                }
            }
        }
        *self.0.error.lock().unwrap() = None;
        Ok(())
    }

    /// The other way round, the switch first.
    async fn put_back(&self, session: &SelectorSession, route: &Route) -> anyhow::Result<()> {
        anyhow::ensure!(route.is_of(session), "Another mixer is connected.");
        let mut state = Value::Null;
        for change in route.changes.iter().rev() {
            let written = session
                .soundcheck_route_write(&change.key, &state, change.after, change.before)
                .await;
            match written {
                Ok(next) => state = next,
                Err(error) => {
                    state = Value::Null;
                    let current = session.soundcheck_route_read(&change.key, &state).await?;
                    // Back already, or somebody else has chosen something.
                    if current == change.after {
                        return Err(error);
                    }
                }
            }
        }
        let routes = self.0.routes.lock().unwrap().clone();
        self.save(routes.into_iter().filter(|r| r.input != route.input).collect())
    }

    /// Give the channels of this input their own input again.
    async fn release(&self, input: usize) -> anyhow::Result<()> {
        let _lane = self.0.lane.lock().await;
        let route = {
            let routes = self.0.routes.lock().unwrap();
            routes.iter().find(|route| route.input == input).cloned()
        };
        let Some(route) = route else {
            return Ok(());
        };
        let result = match self.session().await {
            Ok(session) => self.put_back(&session, &route).await,
            Err(error) => Err(error),
        };
        *self.0.error.lock().unwrap() = result.as_ref().err().map(|e| {
            eprintln!("openfader-serve: input {} was not put back: {e:#}", input + 1);
            format!(
                "The mixer did not switch input {} back. Choose its own input on the mixer.",
                input + 1
            )
        });
        result
    }

    /// Before the program ends.
    pub(crate) async fn release_all(&self) {
        let inputs: Vec<usize> = {
            let routes = self.0.routes.lock().unwrap();
            routes.iter().map(|route| route.input).collect()
        };
        for input in inputs {
            let _ = tokio::time::timeout(SESSION, self.release(input)).await;
        }
    }

    /// Turn an insert on for the channels of the mixer: first the return, then
    /// the plugins, then the switch, so that no channel becomes silent.
    pub(crate) async fn turn_on(&self, recorder: &Recorder, mut request: Value) -> Value {
        let id = request["command"]["request_id"].clone();
        let refuse = |error: String| json!({"ok":false, "request_id":id, "error":error});
        let args = request["command"]["args"].clone();
        let Some(input) = args["input"].as_u64().map(|input| input as usize) else {
            return refuse("Choose an input.".into());
        };
        if args["confirmed"] != true {
            return refuse("Confirm the routing before you turn this on.".into());
        }
        if self.holds(input) {
            return refuse("This input is already on. Turn it off first.".into());
        }
        let state = recorder.request(json!({"op":"state"})).await;
        let known = recorder.request(json!({"op":"devices"})).await;
        let output = match self.plan(input, &state, &known).await {
            Ok(output) => output,
            Err(error) => return refuse(error.to_string()),
        };
        request["command"]["args"] = json!({
            "input": input, "output": output, "level_db": 0.0, "confirmed": true});
        let answer = recorder.request(request).await;
        if answer["ok"] != true {
            return answer;
        }
        let (since, mut result) = (Instant::now(), Ok(()));
        loop {
            let seen = recorder.request(json!({"op":"monitor_status"})).await;
            let inserts = &seen["inserts"];
            if !armed(inserts).contains(&input) {
                result = Err(anyhow::anyhow!("The live insert did not stay on."));
                break;
            }
            let returns = inserts["returns"].as_array().into_iter().flatten();
            let waits = returns
                .filter(|r| r["input"] == input)
                .any(|r| r["plugins"] == "waiting");
            // The plugins are only told of it once the outputs run.
            if since.elapsed() > PLUGINS || !waits && since.elapsed() > 2 * LOOK {
                break;
            }
            tokio::time::sleep(LOOK / 2).await;
        }
        if result.is_ok() {
            result = self.engage(input, output).await;
        }
        match result {
            Ok(()) => answer,
            Err(error) => {
                if !self.holds(input) {
                    let off = command("disarm_insert", json!({"input":input}));
                    let _ = recorder.request(off).await;
                }
                refuse(error.to_string())
            }
        }
    }

    /// Before the return of an input becomes silent. The error is for the user.
    pub(crate) async fn before_off(&self, input: Option<u64>) -> Result<(), String> {
        let Some(input) = input.map(|input| input as usize).filter(|i| self.holds(*i)) else {
            return Ok(());
        };
        self.release(input).await.map_err(|_| {
            "The mixer did not switch back, so the insert stays on. Choose the own input of the channel on the mixer, or press Stop inserts.".to_owned()
        })
    }

    /// Puts back whatever is no longer on, for as long as the host runs.
    pub(crate) fn watch(&self, recorder: &Recorder) {
        let (routes, recorder) = (Arc::downgrade(&self.0), recorder.downgrade());
        tokio::spawn(async move {
            let mut wait = LOOK;
            loop {
                tokio::time::sleep(wait).await;
                wait = LOOK;
                let (Some(shared), Some(recorder)) = (routes.upgrade(), recorder.upgrade()) else {
                    break;
                };
                let routes = InsertRoutes(shared);
                if !routes.pending() {
                    continue;
                }
                let seen = recorder.request(json!({"op":"monitor_status"})).await;
                drop(recorder);
                if seen.get("inserts").is_none() {
                    // No word about them, which says nothing about the sound.
                    continue;
                }
                let on = armed(&seen["inserts"]);
                let gone: Vec<usize> = {
                    let known = routes.0.routes.lock().unwrap();
                    let inputs = known.iter().map(|route| route.input);
                    inputs.filter(|input| !on.contains(input)).collect()
                };
                for input in gone {
                    if routes.release(input).await.is_err() {
                        wait = Duration::from_secs(1);
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "openfader-insert-routes-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    async fn route(engine: &Arc<Engine>, channel: u16) -> (i32, i32) {
        let session = engine.selector_session().await.unwrap();
        let route = session.read_input_route(channel).await.unwrap();
        (route.usb, route.bank)
    }

    #[tokio::test]
    async fn a_channel_goes_to_its_return_and_back() {
        let engine = Engine::new(Default::default());
        let root = folder("back");
        let routes = InsertRoutes::new(root.clone(), engine.clone());
        let before = route(&engine, 3).await;
        routes.engage(3, 3).await.unwrap();
        assert_eq!(route(&engine, 3).await, (3, 1));
        assert!(routes.pending());
        assert!(routes.engage(3, 3).await.is_err());
        // The next start finds it as well.
        let again = InsertRoutes::new(root.clone(), engine.clone());
        assert!(again.holds(3));
        again.release(3).await.unwrap();
        assert_eq!(route(&engine, 3).await, before);
        assert!(!InsertRoutes::new(root.clone(), engine).pending());
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_choice_made_on_the_mixer_stays() {
        let engine = Engine::new(Default::default());
        let root = folder("choice");
        let routes = InsertRoutes::new(root.clone(), engine.clone());
        routes.engage(4, 4).await.unwrap();
        {
            let session = engine.selector_session().await.unwrap();
            let now = session.read_input_route(4).await.unwrap();
            let mut chosen = now;
            chosen.usb = 9;
            session
                .guarded_single_selector_write(4, now, chosen)
                .await
                .unwrap();
        }
        routes.release(4).await.unwrap();
        assert_eq!(route(&engine, 4).await, (9, 0));
        assert!(!routes.pending());
        let _ = std::fs::remove_dir_all(root);
    }
}
