//! Injectable provider-neutral soundcheck commands, playback preparation and
//! per-operation playback supervision.
use serde_json::Value;
use std::{
    future::Future,
    pin::Pin,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

/// Cancellation is a request; termination is confirmed only after the helper exits.
#[derive(Clone, Default)]
pub struct CancellationHandle {
    pub(crate) requested: Arc<AtomicBool>,
    pub(crate) terminated: Arc<AtomicBool>,
    remote: Arc<Mutex<Option<crate::remote_access::RecorderPermit>>>,
}
impl CancellationHandle {
    pub fn cancel(&self) {
        self.requested.store(true, Ordering::Release);
    }
    pub fn cancellation_requested(&self) -> bool {
        self.requested.load(Ordering::Acquire)
            || self
                .remote
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|grant| !grant.current())
    }
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    pub(crate) fn bind_remote(&self, permit: crate::remote_access::RecorderPermit) {
        *self.remote.lock().unwrap() = Some(permit);
    }
    // Only the pending start belongs to its initiator. Once committed,
    // transport, Stop and live recovery remain available to other operators.
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    pub(crate) fn finish_remote_start(&self) -> bool {
        let mut permission = self.remote.lock().unwrap();
        let lost = permission.take().is_some_and(|grant| !grant.current());
        if lost {
            self.cancel();
        }
        lost
    }
    pub fn output_terminated(&self) -> bool {
        self.terminated.load(Ordering::Acquire)
    }
}

pub struct SoundcheckState {
    pub input_mode: String,
    pub transport: String,
}

/// Implementations must enforce the verified device/profile gate before entering.
pub trait SoundcheckBackend: Send {
    fn state(&self) -> SoundcheckState;
    /// Whether a take is played for listening only, which leaves the mixer alone.
    fn listening(&self) -> bool {
        false
    }
    /// The live automatic playback handle, never a new reservation. Manual
    /// playback operates independently of the mixer's selector observations.
    fn active_playback_guard(&self) -> Option<CancellationHandle> {
        None
    }
    fn poll_playback_guard(
        &mut self,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + '_>> {
        Box::pin(async { Ok(()) })
    }
    /// Refresh actual playback telemetry; fake backends may omit it.
    fn telemetry(&mut self) -> Pin<Box<dyn Future<Output = Option<Value>> + Send + '_>> {
        Box::pin(async { None })
    }
    /// Reserve a handle before dispatching an enter operation. Repeated calls
    /// while reserved or active return the same handle. Cancellation of a
    /// reservation applies to that operation; after it finishes, a new call
    /// reserves a fresh epoch. Old handles never affect a later epoch. A
    /// termination report means no helper exists or its process has been reaped,
    /// not merely that cancellation was requested.
    fn cancellation_handle(&self) -> CancellationHandle {
        CancellationHandle::default()
    }
    /// Freshly probed capture lanes usable for an explicit imported-track mapping.
    fn mapping_options(&self) -> Option<Value> {
        None
    }
    fn available(&self) -> bool {
        false
    }
    fn unavailable_reason(&self) -> Option<String> {
        None
    }
    fn configure(
        &mut self,
        _helper: Option<std::path::PathBuf>,
        _device: Option<openfader_audio::DeviceInfo>,
    ) {
    }
    fn command<'a>(
        &'a mut self,
        action: &'a str,
        args: &'a Value,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;
}
