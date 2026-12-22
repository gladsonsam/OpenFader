//! Read ahead while a command is in flight. A client stop or lost socket must
//! reach a reviewed monitor write or scene recall between individual sends,
//! and a move must keep the time it came in. Commands still run in order.
use super::{Message, VecDeque, WebSocket};
use axum::extract::ws::Utf8Bytes;
use futures::{stream::SplitStream, StreamExt};
use openfader_engine::{parse_cmd, Cmd, Engine};
use std::time::Instant;

const MAX_WAITING: usize = 32;
// Moves of one control take one place, so this many never wait in practice.
const MAX_QUEUED: usize = 256;
const MAX_BYTES: usize = 256 * 1024;

/// Why nothing more comes in. The sender of this ends with the inbox.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Gone {
    Not,
    /// The client said goodbye. What it sent before still runs.
    Closed,
    Lost,
}

pub(super) struct Inbox {
    rx: SplitStream<WebSocket>,
    waiting: VecDeque<Waiting>,
    /// When the frame that was handed out last came in.
    received: Instant,
    gone: tokio::sync::watch::Sender<Gone>,
}

struct Waiting {
    text: Utf8Bytes,
    received: Instant,
    /// Set for a move that a newer move of the same control replaces.
    control: Option<String>,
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
            received: Instant::now(),
            gone: tokio::sync::watch::Sender::new(Gone::Not),
        }
    }

    pub(super) fn gone(&self) -> tokio::sync::watch::Receiver<Gone> {
        self.gone.subscribe()
    }

    fn open(&self) -> bool {
        *self.gone.borrow() == Gone::Not
    }

    pub(super) async fn next(&mut self) -> Option<Result<Message, axum::Error>> {
        if let Some(frame) = self.waiting.pop_front() {
            self.received = frame.received;
            return Some(Ok(Message::Text(frame.text)));
        }
        if !self.open() {
            return None;
        }
        let frame = self.rx.next().await;
        self.received = Instant::now();
        frame
    }

    /// Keep a frame that came in while another command runs. Of the moves of
    /// one control only the newest stays, unless another command is between.
    fn keep(&mut self, text: Utf8Bytes) -> Option<String> {
        let control = parse_cmd(&text).ok().and_then(|cmd| cmd.control_key());
        if control.is_some() {
            let older = self
                .waiting
                .iter()
                .enumerate()
                .rev()
                .take_while(|(_, frame)| frame.control.is_some())
                .find(|(_, frame)| frame.control == control)
                .map(|(index, _)| index);
            if let Some(index) = older {
                self.waiting.remove(index);
            }
        }
        self.waiting.push_back(Waiting {
            text,
            received: Instant::now(),
            control: control.clone(),
        });
        control
    }

    /// Run a command and note when the next ones come in, so that a move
    /// does not count as new after it had to wait.
    async fn run(
        &mut self,
        engine: &Engine,
        writer: &str,
        text: &str,
        work: impl std::future::Future<Output = ()>,
    ) {
        tokio::pin!(work);
        // Read only once a move waits, not for every fader command.
        let mut active = None;
        loop {
            let open = self.open();
            let full = self.waiting.len() >= MAX_QUEUED
                || self.waiting.iter().map(|frame| frame.text.len()).sum::<usize>() >= MAX_BYTES;
            tokio::select! {
                biased;
                () = &mut work => return,
                frame = self.rx.next(), if open && !full => match frame {
                    Some(Ok(Message::Text(newer))) => {
                        let Some(control) = self.keep(newer) else {
                            continue;
                        };
                        let active = active.get_or_insert_with(|| {
                            parse_cmd(text).ok().and_then(|cmd| cmd.control_key())
                        });
                        if active.as_ref() == Some(&control) {
                            engine.note_newer_move(writer, control);
                        }
                    }
                    Some(Ok(Message::Close(_))) => {
                        self.gone.send_replace(Gone::Closed);
                    }
                    Some(Err(_)) | None => {
                        self.gone.send_replace(Gone::Lost);
                    }
                    Some(Ok(_)) => {}
                },
            }
        }
    }

    pub(super) async fn dispatch(&mut self, engine: &Engine, writer: &str, text: &str) -> bool {
        let work = engine.handle_json_made(writer, text, self.received);
        let Some(active) = monitor_write(text) else {
            self.run(engine, writer, text, work).await;
            return true;
        };
        tokio::pin!(work);
        let mut bytes = self.waiting.iter().map(|frame| frame.text.len()).sum::<usize>();
        // This operation and its stop may both have queued behind a write.
        let mut stop = self.waiting.iter().position(|frame| stops(&active, &frame.text));
        let mut connected = self.open();
        let mut remaining = MAX_WAITING.saturating_sub(self.waiting.len());
        while connected && stop.is_none() && remaining > 0 && bytes < MAX_BYTES {
            remaining -= 1;
            tokio::select! {
                biased;
                frame = self.rx.next() => match frame {
                    Some(Ok(Message::Text(frame))) => {
                        if stops(&active, &frame) {
                            stop = Some(self.waiting.len());
                        }
                        bytes += frame.len();
                        self.waiting.push_back(Waiting {
                            control: parse_cmd(&frame).ok().and_then(|cmd| cmd.control_key()),
                            text: frame,
                            received: Instant::now(),
                        });
                    }
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => {
                        self.gone.send_replace(Gone::Lost);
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
