//! Read ahead only while a reviewed monitor write or scene recall is in flight. A client
//! stop or lost socket must reach the provider between individual sends.
//! All other commands and all replies stay on the normal ordered path.
use super::{Message, VecDeque, WebSocket};
use axum::extract::ws::Utf8Bytes;
use futures::{stream::SplitStream, StreamExt};
use openfader_engine::{parse_cmd, Cmd, Engine};

const MAX_WAITING: usize = 32;
const MAX_BYTES: usize = 256 * 1024;

pub(super) struct Inbox {
    rx: SplitStream<WebSocket>,
    waiting: VecDeque<Utf8Bytes>,
}

fn monitor_write(text: &str) -> Option<Cmd> {
    // Avoid a second decode on the fader path. An escaped tag must still
    // take the exact same route as a plain JSON command.
    if !text.contains("mix_copy")
        && !text.contains("send_tap_batch")
        && !text.contains("local_group")
        && !text.contains("mix_draft")
        && !text.contains("fx_param_guarded")
        && !text.contains("processor_group")
        && !text.contains("gain_compensation")
        && !text.contains("monitor_group")
        && !text.contains("local_library_recall")
        && !text.contains("\\u")
    {
        return None;
    }
    let cmd = parse_cmd(text).ok()?;
    match &cmd {
        Cmd::MixCopy(req) if req.operation == "apply" => Some(cmd),
        Cmd::SendTapBatch(req) if req.operation == "apply" => Some(cmd),
        Cmd::FxParamGuarded(edit) if edit.preset.as_ref().is_some_and(|s| !s.verify_only) => {
            Some(cmd)
        }
        Cmd::ProcessorGroup(req) if req.operation == "apply" => Some(cmd),
        Cmd::LocalGroup(req) if req.writes() => Some(cmd),
        Cmd::MixDraft(req) if req.operation == "apply" => Some(cmd),
        Cmd::GainCompensation(req) if req.operation == "apply" => Some(cmd),
        Cmd::MonitorGroup(req) if req.operation == "move" => Some(cmd),
        Cmd::LocalLibraryRecall(_) => Some(cmd),
        _ => None,
    }
}

fn stops(active: &Cmd, text: &str) -> bool {
    if text.len() > MAX_BYTES {
        return false;
    }
    match (active, parse_cmd(text)) {
        (Cmd::MixCopy(req), Ok(Cmd::NativeLibraryCancel { request_id })) => {
            req.request_id == request_id
        }
        (Cmd::SendTapBatch(req), Ok(Cmd::NativeLibraryCancel { request_id })) => {
            req.request_id == request_id
        }
        (Cmd::LocalLibraryRecall(req), Ok(Cmd::NativeLibraryCancel { request_id })) => {
            req.request_id == request_id
        }
        (Cmd::FxParamGuarded(req), Ok(Cmd::FxPresetCancel(cancel))) => cancel.cancels(req),
        (Cmd::ProcessorGroup(req), Ok(Cmd::ProcessorGroup(cancel))) => cancel.cancels(req),
        (Cmd::LocalGroup(req), Ok(Cmd::LocalGroup(cancel))) => cancel.cancels(req),
        (Cmd::MixDraft(req), Ok(Cmd::MixDraft(cancel))) => cancel.cancels(req),
        (Cmd::GainCompensation(req), Ok(Cmd::GainCompensation(cancel))) => cancel.cancels(req),
        (Cmd::MonitorGroup(req), Ok(Cmd::MonitorGroup(cancel))) => cancel.cancels(req),
        _ => false,
    }
}

impl Inbox {
    pub(super) fn new(rx: SplitStream<WebSocket>) -> Self {
        Self {
            rx,
            waiting: VecDeque::new(),
        }
    }

    pub(super) async fn next(&mut self) -> Option<Result<Message, axum::Error>> {
        if let Some(text) = self.waiting.pop_front() {
            return Some(Ok(Message::Text(text)));
        }
        self.rx.next().await
    }

    pub(super) async fn dispatch(&mut self, engine: &Engine, writer: &str, text: &str) -> bool {
        let work = engine.handle_json(writer, text);
        let Some(active) = monitor_write(text) else {
            work.await;
            return true;
        };
        tokio::pin!(work);
        let mut bytes = self.waiting.iter().map(|frame| frame.len()).sum::<usize>();
        // This operation and its stop may both have queued behind a write.
        let mut stop = self.waiting.iter().position(|frame| stops(&active, frame));
        let mut connected = true;
        let mut remaining = MAX_WAITING - self.waiting.len();
        while stop.is_none() && remaining > 0 && bytes < MAX_BYTES {
            remaining -= 1;
            tokio::select! {
                biased;
                frame = self.rx.next() => match frame {
                    Some(Ok(Message::Text(frame))) => {
                        if stops(&active, &frame) {
                            stop = Some(self.waiting.len());
                        }
                        bytes += frame.len();
                        self.waiting.push_back(frame);
                    }
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => {
                        connected = false;
                        break;
                    }
                    Some(Ok(_)) => {}
                },
                () = &mut work => return true,
            }
        }
        // At the limit, apply backpressure and stop rather than continuing
        // to write while unable to observe the next cancellation or close.
        engine.interrupt_monitor_write(writer, &active);
        if let Some(index) = stop {
            if matches!(
                active,
                Cmd::MixCopy(_)
                    | Cmd::SendTapBatch(_)
                    | Cmd::LocalLibraryRecall(_)
                    | Cmd::FxParamGuarded(_)
            ) {
                // These cancellations have no reply and were consumed above.
                self.waiting.remove(index);
            }
        }
        work.await;
        connected
    }
}
