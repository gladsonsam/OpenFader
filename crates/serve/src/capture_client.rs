//! Isolated capture-helper client. All process I/O runs on one dedicated thread.
use crate::remote_access::{RecorderPermit, ACCESS_WITHDRAWN, MICROPHONE_WITHDRAWN};
use openfader_audio::{
    process_supervisor::{ChildLine, ProcessSupervisor, SupervisorError},
    DeviceInfo,
};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex, PoisonError,
    },
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

// A full set of bounded input labels may exceed a telemetry-sized message.
const MAX_MESSAGE: usize = 512 * 1024;
const OP_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a helper may write what is left of a take once nobody listens.
const FINISH_TIMEOUT: Duration = Duration::from_secs(60);
const IPC_CLOSED: &str = "capture transport closed";
const IPC_TIMEOUT: &str = "capture transport timeout";
pub fn transport_closed(error: &str) -> bool {
    error.starts_with(IPC_CLOSED)
}
pub fn transport_recoverable(error: &str) -> bool {
    error.starts_with(IPC_TIMEOUT)
}

/// Every capture helper that runs, for the one command that waits for nothing.
static HELPERS: Mutex<Vec<ChildLine>> = Mutex::new(Vec::new());
static INSERTS_OFF: AtomicU64 = AtomicU64::new(0);
pub const NO_ANSWER: &str = "The audio helper did not answer, so all live inserts were turned off.";
pub const TURNED_OFF: &str = "All live inserts were turned off in the meantime.";

/// Whether this error of a request to arm turned all of them off, for a reason
/// that every client has to see.
pub fn ended_all(error: &str) -> bool {
    [NO_ANSWER, ACCESS_WITHDRAWN, MICROPHONE_WITHDRAWN].contains(&error)
}

/// How often all live inserts were turned off. A request to arm one that is
/// older than the last time is void.
pub fn inserts_off_count() -> u64 {
    INSERTS_OFF.load(Ordering::Acquire)
}

/// Turn all live inserts off, past every queue and every other command.
/// Returns at once.
pub fn inserts_off_now() {
    let count = INSERTS_OFF.fetch_add(1, Ordering::AcqRel) + 1;
    let mut helpers = HELPERS.lock().unwrap_or_else(PoisonError::into_inner);
    helpers.retain(ChildLine::is_open);
    for helper in helpers.iter() {
        let helper = helper.clone();
        // A helper that reads nothing must not hold up the others.
        std::thread::spawn(move || {
            let _ = helper.send(&json!({"op":"inserts_off_now", "off_count":count}));
        });
    }
}

type Reply = oneshot::Sender<Result<Value, String>>;
struct Request {
    value: Value,
    state: &'static str,
    deadline: Instant,
    /// A monitor or retained-session failure must never kill the helper that
    /// may still be recording. Legacy capture and stop requests stay terminal.
    terminal: bool,
    reply: Reply,
}

/// A preparation handle remains cancellable while the helper is starting.
pub struct CapturePreparation {
    client: Option<CaptureClient>,
    ready: oneshot::Receiver<Result<Value, String>>,
    ended: Option<oneshot::Receiver<()>>,
}
pub struct CaptureClient {
    generation: u64,
    tx: mpsc::SyncSender<Request>,
    cancelled: Arc<AtomicBool>,
}
impl CaptureClient {
    /// `root` is the data folder, and takes are made in `folder`.
    pub fn prepare(
        helper: PathBuf,
        device: DeviceInfo,
        (root, folder): (PathBuf, PathBuf),
        generation: u64,
        deadline: Instant,
    ) -> CapturePreparation {
        let (tx, rx) = mpsc::sync_channel::<Request>(1);
        let (ready_tx, ready) = oneshot::channel();
        let (ended_tx, ended) = oneshot::channel::<()>();
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = cancelled.clone();
        std::thread::spawn(move || {
            let run = || -> Result<(), String> {
                let mut child = ProcessSupervisor::spawn(helper, std::iter::empty::<&str>())
                    .map_err(|e| e.to_string())?;
                HELPERS
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(child.line());
                let prepare = json!({"op":"prepare", "device":device, "root":root, "take_folder":folder, "generation":generation, "request_seq":0u64});
                let result = exchange(
                    &mut child, &prepare, "READY", generation, deadline, &flag, true,
                );
                let ok = result.is_ok();
                if ready_tx.send(result).is_err() || !ok {
                    return Ok(());
                }
                let mut sequence = 0u64;
                // Whether a take can be open in the helper.
                let mut recording = false;
                loop {
                    let request = match rx.recv_timeout(Duration::from_millis(20)) {
                        Ok(request) => request,
                        Err(mpsc::RecvTimeoutError::Timeout) if !flag.load(Ordering::Acquire) => {
                            continue
                        }
                        Err(_) => break,
                    };
                    if flag.load(Ordering::Acquire) {
                        break;
                    }
                    sequence = sequence.wrapping_add(1);
                    let mut value = request.value;
                    if let Some(object) = value.as_object_mut() {
                        object.insert("request_seq".into(), json!(sequence));
                    }
                    let mut result = exchange(
                        &mut child,
                        &value,
                        request.state,
                        generation,
                        request.deadline,
                        &flag,
                        false,
                    );
                    // A soft failure replies with its error and keeps the helper
                    // owned; only terminal operations end the session.
                    let terminal = (result.is_err() && request.terminal)
                        || request.state == "STOPPED" && result.is_ok();
                    if request.state == "RECORDING" {
                        recording = result
                            .as_ref()
                            .map_or_else(|error| transport_recoverable(error), |_| true);
                    }
                    if matches!(request.state, "RECORDING_STOPPED" | "STOPPED") && result.is_ok() {
                        recording = false;
                    }
                    if request.state == "STOPPED" && result.is_ok() {
                        if let Err(error) = child.stop(request.deadline) {
                            result = Err(format!("capture helper exit unconfirmed: {error}"));
                        }
                    }
                    let _ = request.reply.send(result);
                    if terminal {
                        break;
                    }
                }
                if recording {
                    // A kill would cost the last seconds of the take.
                    let _ = child.finish(Instant::now() + FINISH_TIMEOUT);
                }
                Ok(())
            };
            // Dropping the ready sender also reports spawn failures to the caller.
            let _ = run();
            flag.store(true, Ordering::Release);
            // The helper has exited here, and its take is closed.
            drop(ended_tx);
        });
        CapturePreparation {
            client: Some(Self {
                generation,
                tx,
                cancelled,
            }),
            ready,
            ended: Some(ended),
        }
    }
    /// Soft requests keep the helper alive: a helper-side failure comes back as
    /// a value with an `error` field instead of terminating the session.
    async fn request_kind(
        &self,
        value: Value,
        state: &'static str,
        deadline: Instant,
        terminal: bool,
    ) -> Result<Value, String> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err("capture cancelled or terminated".into());
        }
        let (reply, rx) = oneshot::channel();
        self.tx
            .try_send(Request {
                value,
                state,
                deadline,
                terminal,
                reply,
            })
            .map_err(|e| e.to_string())?;
        rx.await
            .map_err(|_| "capture helper terminated".to_string())?
    }
    pub async fn commit(&self, generation: u64, take_id: &str) -> Result<Value, String> {
        self.commit_value(generation, take_id, None, None, None, true)
            .await
    }
    pub async fn commit_with_mapping(
        &self,
        generation: u64,
        take_id: &str,
        name: Option<&str>,
        channel_names: Option<&[String]>,
        capture_sources: Option<&[String]>,
    ) -> Result<Value, String> {
        self.commit_value(
            generation,
            take_id,
            name,
            channel_names,
            capture_sources,
            true,
        )
        .await
    }
    /// Start a take on a helper that is already streaming for monitoring. A
    /// failed start must not tear down the live monitor session.
    pub async fn commit_retained(
        &self,
        generation: u64,
        take_id: &str,
        name: Option<&str>,
        channel_names: Option<&[String]>,
        capture_sources: Option<&[String]>,
    ) -> Result<Value, String> {
        self.commit_value(
            generation,
            take_id,
            name,
            channel_names,
            capture_sources,
            false,
        )
        .await
    }
    async fn commit_value(
        &self,
        generation: u64,
        take_id: &str,
        name: Option<&str>,
        channel_names: Option<&[String]>,
        capture_sources: Option<&[String]>,
        terminal: bool,
    ) -> Result<Value, String> {
        if generation != self.generation {
            return Err("stale generation".into());
        }
        self.request_kind(
            json!({"op":"commit", "generation":generation, "take_id":take_id, "name":name, "channel_names":channel_names, "capture_sources":capture_sources}),
            "RECORDING",
            Instant::now() + Duration::from_secs(10),
            terminal,
        )
        .await
        .and_then(|value| match value["error"].as_str() {
            Some(error) => Err(format!("capture commit: {error}")),
            None => Ok(value),
        })
    }
    /// The helper exists for monitoring, so every monitor operation is soft.
    pub async fn configure_monitor(
        &self,
        config: &Value,
        deadline: Instant,
    ) -> Result<Value, String> {
        self.monitor_request(
            json!({"op":"configure_monitor", "generation":self.generation, "config":config}),
            deadline,
        )
        .await
    }
    pub async fn start_monitor(&self, config: &Value, deadline: Instant) -> Result<Value, String> {
        self.monitor_request(
            json!({"op":"start_monitor", "generation":self.generation, "config":config}),
            deadline,
        )
        .await
    }
    pub async fn stop_monitor(&self, deadline: Instant) -> Result<Value, String> {
        self.monitor_request(
            json!({"op":"stop_monitor", "generation":self.generation}),
            deadline,
        )
        .await
    }
    /// Send an input to an output. `asked` is [`inserts_off_count`] when the
    /// user asked for it; the helper refuses it when it has seen a later one.
    /// `permit` is that of a remote client. When it is not certain that nothing
    /// is on which should be off, everything is turned off.
    #[cfg_attr(
        not(any(target_os = "macos", target_os = "windows", target_os = "linux")),
        allow(dead_code)
    )]
    pub(crate) async fn arm_insert(
        &self,
        insert: &Value,
        asked: u64,
        permit: Option<&RecorderPermit>,
        deadline: Instant,
    ) -> Result<Value, String> {
        let withdrawn = || permit.and_then(RecorderPermit::withdrawn);
        if inserts_off_count() != asked {
            return Err(TURNED_OFF.into());
        }
        if let Some(error) = withdrawn() {
            inserts_off_now();
            return Err(error.into());
        }
        let command = json!({"op":"arm_insert", "insert":insert, "off_count":asked});
        let result = self.inserts(command, deadline).await;
        if inserts_off_count() != asked {
            inserts_off_now();
            return Err(TURNED_OFF.into());
        }
        if let Some(error) = withdrawn() {
            inserts_off_now();
            return Err(error.into());
        }
        result.map_err(|_| {
            inserts_off_now();
            NO_ANSWER.into()
        })
    }
    /// Arm, disarm, set a level or turn all off. `command` has `op` and what
    /// goes with it. A refusal comes back in `error`; the helper stays.
    pub async fn inserts(&self, mut command: Value, deadline: Instant) -> Result<Value, String> {
        command["generation"] = json!(self.generation);
        self.request_kind(command, "INSERTS", deadline, false).await
    }
    /// Run the prepared input for setup level meters only.
    pub async fn start_meter(&self, deadline: Instant) -> Result<Value, String> {
        self.request_kind(
            json!({"op":"start_meter", "generation":self.generation}),
            "METER",
            deadline,
            false,
        )
        .await
        .and_then(|value| match value["error"].as_str() {
            Some(error) => Err(format!("input meter: {error}")),
            None => Ok(value),
        })
    }
    async fn monitor_request(&self, value: Value, deadline: Instant) -> Result<Value, String> {
        self.request_kind(value, "MONITOR", deadline, false).await
    }
    /// Stop the take but keep the live input stream and monitor output.
    pub async fn stop_recording(&self, deadline: Instant) -> Result<Value, String> {
        self.request_kind(
            json!({"op":"stop_recording", "generation":self.generation}),
            "RECORDING_STOPPED",
            deadline,
            false,
        )
        .await
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub async fn status(&self) -> Result<Value, String> {
        self.status_soft(Instant::now() + OP_TIMEOUT).await
    }
    /// Status for the background health timer. A timeout must not terminate a
    /// session that may still be recording; the caller keeps last known state.
    pub async fn status_soft(&self, deadline: Instant) -> Result<Value, String> {
        self.request_kind(
            json!({"op":"status", "generation":self.generation}),
            "STATUS",
            deadline,
            false,
        )
        .await
    }
    pub async fn stop(&self, deadline: Instant) -> Result<Value, String> {
        self.request_kind(
            json!({"op":"stop", "generation":self.generation}),
            "STOPPED",
            deadline,
            true,
        )
        .await
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
}
impl Drop for CaptureClient {
    fn drop(&mut self) {
        self.cancel();
    }
}
impl CapturePreparation {
    pub fn cancel(&self) {
        if let Some(client) = &self.client {
            client.cancel();
        }
    }
    /// Resolves once the helper process is gone, also after a cancel. It can be
    /// taken once.
    pub fn take_ended(&mut self) -> Option<oneshot::Receiver<()>> {
        self.ended.take()
    }
    pub async fn ready(mut self) -> Result<CaptureClient, String> {
        self.ready
            .await
            .map_err(|_| "capture helper terminated during preparation".to_string())??;
        let client = self.client.take().expect("preparation owns client");
        if client.cancelled.load(Ordering::Acquire) {
            return Err("capture cancelled".into());
        }
        Ok(client)
    }
}
fn exchange(
    child: &mut ProcessSupervisor,
    value: &Value,
    state: &str,
    generation: u64,
    deadline: Instant,
    cancelled: &AtomicBool,
    kill_on_error: bool,
) -> Result<Value, String> {
    let sequence = value["request_seq"].as_u64().unwrap_or(0);
    if cancelled.load(Ordering::Acquire) || Instant::now() >= deadline {
        return Err(format!(
            "{IPC_TIMEOUT}: capture cancelled or deadline expired"
        ));
    }
    if serde_json::to_vec(value).map_err(|e| e.to_string())?.len() > MAX_MESSAGE {
        return Err("capture command exceeds limit".into());
    }
    child
        .send(value)
        .map_err(|e| format!("{IPC_CLOSED}: capture send: {e}"))?;
    let mut stage = "waiting_for_helper_response".to_owned();
    let ready = |value: &Value| {
        // Responses to an abandoned request are drained here so a late
        // monitor reply can never be mistaken for the next operation.
        if let Some(seq) = value["request_seq"].as_u64() {
            if seq != sequence {
                return false;
            }
        }
        if value["state"] == "PROGRESS" {
            stage = value["stage"]
                .as_str()
                .unwrap_or("unknown_stage")
                .to_owned();
            false
        } else {
            true
        }
    };
    let response = if kill_on_error {
        child.wait_for_ready_cancelled(deadline, MAX_MESSAGE, ready, || {
            cancelled.load(Ordering::Acquire)
        })
    } else {
        child.read_response_cancelled(deadline, MAX_MESSAGE, ready, || {
            cancelled.load(Ordering::Acquire)
        })
    }
    .map_err(|e| {
        let op = value["op"].as_str().unwrap_or("operation");
        match e {
            SupervisorError::Timeout => format!("{IPC_TIMEOUT}: capture {op} at {stage}"),
            // EOF, broken pipe, cancellation and malformed transport are not
            // recoverable for this stream; the caller may confirm teardown.
            _ => format!("{IPC_CLOSED}: capture {op} at {stage}: {e}"),
        }
    })?;
    if response["state"] == "ERROR" {
        return Err(format!(
            "capture {} at {stage}: {}",
            value["op"].as_str().unwrap_or("operation"),
            response["error"].as_str().unwrap_or("helper failed")
        ));
    }
    if cancelled.load(Ordering::Acquire) {
        return Err("capture cancelled".into());
    }
    if response["state"] != state || response["generation"].as_u64() != Some(generation) {
        return Err(format!("unexpected helper response: {response}"));
    }
    Ok(response)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    fn fixture(script: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "openfader-helper-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        path
    }
    fn device() -> DeviceInfo {
        DeviceInfo {
            id: "test".into(),
            name: "test".into(),
            input_channels: 18,
            output_channels: 0,
            sample_rate: 48000,
        }
    }
    fn prepare(path: PathBuf, deadline: Instant) -> CapturePreparation {
        let root = PathBuf::from("/tmp");
        CaptureClient::prepare(path, device(), (root.clone(), root), 7, deadline)
    }
    #[tokio::test]
    async fn protocol_and_stale_generation() {
        let path = fixture(
            r#"read line
printf '{"state":"READY","generation":7}\n'
while read line; do
 case "$line" in
 *commit*) printf '{"state":"RECORDING","generation":7,"status":{}}\n';;
 *status*) printf '{"state":"STATUS","generation":7,"status":{}}\n';;
 *stop*) printf '{"state":"STOPPED","generation":7,"status":{}}\n'; exit 0;;
 esac
done"#,
        );
        let client = prepare(path.clone(), Instant::now() + Duration::from_secs(2))
            .ready()
            .await
            .unwrap();
        assert!(client.commit(8, "take").await.is_err());
        assert_eq!(
            client.commit(7, "take").await.unwrap()["state"],
            "RECORDING"
        );
        assert_eq!(client.status().await.unwrap()["state"], "STATUS");
        assert_eq!(
            client
                .stop(Instant::now() + Duration::from_secs(2))
                .await
                .unwrap()["state"],
            "STOPPED"
        );
        fs::remove_file(path).unwrap();
    }
    #[tokio::test]
    async fn monitor_and_retained_failures_keep_the_helper_alive() {
        let path = fixture(
            r#"read line
printf '{"state":"READY","generation":7}\n'
while read line; do
 case "$line" in
 *start_monitor*) printf '{"state":"MONITOR","generation":7,"error":"output device unavailable","monitor":{"active":false}}\n';;
 *stop_monitor*) printf '{"state":"MONITOR","generation":7,"error":null,"monitor":{"active":false}}\n';;
 *stop_recording*) printf '{"state":"RECORDING_STOPPED","generation":7,"status":{"transport":"stopped"},"monitor":{"active":true}}\n';;
 *commit*) printf '{"state":"RECORDING","generation":7,"error":"take already open","status":{}}\n';;
 *status*) printf '{"state":"STATUS","generation":7,"status":{"transport":"recording"},"monitor":{"active":true}}\n';;
 *stop*) printf '{"state":"STOPPED","generation":7,"status":{}}\n'; exit 0;;
 esac
done"#,
        );
        let client = prepare(path.clone(), Instant::now() + Duration::from_secs(2))
            .ready()
            .await
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let failed = client.start_monitor(&json!({}), deadline).await.unwrap();
        assert_eq!(failed["error"], "output device unavailable");
        let failed_take = client.commit_retained(7, "take", None, None, None).await;
        assert!(failed_take.unwrap_err().contains("take already open"));
        let status = client.status().await.unwrap();
        assert_eq!(status["status"]["transport"], "recording");
        let stopped = client.stop_recording(deadline).await.unwrap();
        assert_eq!(stopped["state"], "RECORDING_STOPPED");
        assert_eq!(stopped["monitor"]["active"], true);
        assert_eq!(
            client.stop_monitor(deadline).await.unwrap()["error"],
            Value::Null
        );
        assert_eq!(client.status().await.unwrap()["state"], "STATUS");
        assert_eq!(
            client
                .stop(Instant::now() + Duration::from_secs(2))
                .await
                .unwrap()["state"],
            "STOPPED"
        );
        fs::remove_file(path).unwrap();
    }
    #[tokio::test]
    async fn stale_sequenced_replies_are_drained_not_misattributed() {
        let path = fixture(
            r#"read line
printf '{"state":"READY","generation":7,"request_seq":0}\n'
while read line; do
 seq=$(printf '%s' "$line" | sed -n 's/.*"request_seq":\([0-9]*\).*/\1/p')
 case "$line" in
 *status*)
   printf '{"state":"STATUS","generation":7,"request_seq":999,"status":{"transport":"stale"}}\n'
   printf '{"state":"MONITOR","generation":7,"request_seq":998,"error":"stale monitor"}\n'
   printf '{"state":"STATUS","generation":7,"request_seq":%s,"status":{"transport":"recording"}}\n' "$seq";;
 *stop*) printf '{"state":"STOPPED","generation":7,"request_seq":%s,"status":{}}\n' "$seq"; exit 0;;
 esac
done"#,
        );
        let client = prepare(path.clone(), Instant::now() + Duration::from_secs(2))
            .ready()
            .await
            .unwrap();
        let status = client.status().await.unwrap();
        assert_eq!(status["status"]["transport"], "recording");
        assert_eq!(
            client
                .stop(Instant::now() + Duration::from_secs(2))
                .await
                .unwrap()["state"],
            "STOPPED"
        );
        fs::remove_file(path).unwrap();
    }
    #[tokio::test]
    async fn stalled_status_does_not_kill_a_recording_helper() {
        let path = fixture(
            r#"read line
printf '{"state":"READY","generation":7,"request_seq":0}\n'
read line
seq=$(printf '%s' "$line" | sed -n 's/.*"request_seq":\([0-9]*\).*/\1/p')
sleep 0.3
printf '{"state":"STATUS","generation":7,"request_seq":%s,"status":{"transport":"stale"}}\n' "$seq"
read line
seq=$(printf '%s' "$line" | sed -n 's/.*"request_seq":\([0-9]*\).*/\1/p')
printf '{"state":"STATUS","generation":7,"request_seq":%s,"status":{"transport":"recording"}}\n' "$seq"
read line
seq=$(printf '%s' "$line" | sed -n 's/.*"request_seq":\([0-9]*\).*/\1/p')
printf '{"state":"STOPPED","generation":7,"request_seq":%s,"status":{}}\n' "$seq"
exit 0"#,
        );
        let client = prepare(path.clone(), Instant::now() + Duration::from_secs(2))
            .ready()
            .await
            .unwrap();
        let stalled = client
            .status_soft(Instant::now() + Duration::from_millis(100))
            .await
            .unwrap_err();
        assert!(transport_recoverable(&stalled), "{stalled}");
        let status = client
            .status_soft(Instant::now() + Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(status["status"]["transport"], "recording");
        assert_eq!(
            client
                .stop(Instant::now() + Duration::from_secs(2))
                .await
                .unwrap()["state"],
            "STOPPED"
        );
        fs::remove_file(path).unwrap();
    }
    #[tokio::test]
    async fn timeout_and_crash() {
        let path = fixture("read line; exec sleep 30");
        assert!(
            prepare(path.clone(), Instant::now() + Duration::from_millis(100))
                .ready()
                .await
                .is_err()
        );
        fs::remove_file(path).unwrap();
        let path = fixture("exit 1");
        assert!(
            prepare(path.clone(), Instant::now() + Duration::from_secs(2))
                .ready()
                .await
                .is_err()
        );
        fs::remove_file(path).unwrap();
    }
}
