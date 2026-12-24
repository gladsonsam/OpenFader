//! Read ahead while a command is in flight. A client stop must reach a reviewed
//! monitor write or scene recall between individual sends, and so must a lost
//! socket, except that a scene recall goes on to its end without the device.
//! A move must keep the time it came in. Commands run in order, except that
//! moves of different levels do not wait for each other.
use super::{Arc, Message, VecDeque, WebSocket};
use axum::extract::ws::Utf8Bytes;
use futures::{
    future::BoxFuture,
    stream::{FuturesUnordered, SplitStream, TakeUntil},
    StreamExt,
};
use openfader_engine::{parse_cmd, Cmd, Engine};
use std::{collections::HashMap, time::Instant};

/// What the client sends, for as long as somebody can answer.
pub(super) type Incoming = TakeUntil<SplitStream<WebSocket>, tokio::sync::oneshot::Receiver<()>>;

const MAX_WAITING: usize = 32;
// Moves of one control take one place, so this many never wait in practice.
const MAX_QUEUED: usize = 256;
// More levels than fingers. A client that sets a whole bank takes turns.
const MAX_MOVING: usize = 16;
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
    rx: Incoming,
    engine: Arc<Engine>,
    writer: String,
    waiting: VecDeque<Waiting>,
    /// The moves on their way to the mixer, one of each control. Each ends
    /// with its control.
    moving: FuturesUnordered<BoxFuture<'static, String>>,
    /// True for a level, false for a switch.
    controls: HashMap<String, bool>,
    /// The frame that was handed out last.
    current: Option<Waiting>,
    gone: tokio::sync::watch::Sender<Gone>,
}

struct Waiting {
    text: Utf8Bytes,
    received: Instant,
    /// Set for a move that a newer move of the same control replaces.
    control: Option<String>,
    /// Set for a move that need not wait for other such moves.
    level: bool,
}

impl Waiting {
    fn new(text: Utf8Bytes) -> Self {
        let cmd = parse_cmd(&text).ok();
        Self {
            control: cmd.as_ref().and_then(Cmd::control_key),
            level: cmd.is_some_and(|cmd| cmd.moves_level()),
            text,
            received: Instant::now(),
        }
    }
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
        && !text.contains("prepare")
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
        Cmd::Prepare { action, .. } if action.uses_mixer() => Some(cmd),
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
        (Cmd::Prepare { request_id: active, .. }, Ok(Cmd::NativeLibraryCancel { request_id })) => {
            *active == request_id
        }
        // Leaving the mixer does not wait for a show that is being sent.
        (Cmd::Prepare { .. }, Ok(cmd)) => cmd.leaves_mixer(),
        (Cmd::FxParamGuarded(req), Ok(Cmd::FxPresetCancel(cancel))) => cancel.cancels(req),
        (Cmd::ProcessorGroup(req), Ok(Cmd::ProcessorGroup(cancel))) => cancel.cancels(req),
        (Cmd::LocalGroup(req), Ok(Cmd::LocalGroup(cancel))) => cancel.cancels(req),
        (Cmd::MixDraft(req), Ok(Cmd::MixDraft(cancel))) => cancel.cancels(req),
        (Cmd::GainCompensation(req), Ok(Cmd::GainCompensation(cancel))) => cancel.cancels(req),
        (Cmd::MonitorGroup(req), Ok(Cmd::MonitorGroup(cancel))) => cancel.cancels(req),
        _ => false,
    }
}

/// A mute must not wait for a recall that fades, or for a prepared show.
fn silences(active: &Cmd, text: &str) -> bool {
    matches!(active, Cmd::LocalLibraryRecall(_) | Cmd::Prepare { .. })
        && text.contains("mute")
        && matches!(
            parse_cmd(text),
            Ok(Cmd::Mute { muted: true, .. }
                | Cmd::MainMute { muted: true }
                | Cmd::BusMute { muted: true, .. }
                | Cmd::SubgroupMute { muted: true, .. }
                | Cmd::MuteGroup { muted: true, .. })
        )
}

impl Inbox {
    pub(super) fn new(rx: Incoming, engine: Arc<Engine>, writer: String) -> Self {
        Self {
            rx,
            engine,
            writer,
            waiting: VecDeque::new(),
            moving: FuturesUnordered::new(),
            controls: HashMap::new(),
            current: None,
            gone: tokio::sync::watch::Sender::new(Gone::Not),
        }
    }

    pub(super) fn gone(&self) -> tokio::sync::watch::Receiver<Gone> {
        self.gone.subscribe()
    }

    fn open(&self) -> bool {
        *self.gone.borrow() == Gone::Not
    }

    /// The next command that may run now. Moves of different levels run side
    /// by side. Any other command waits for all of them, and what came after
    /// it waits for it.
    pub(super) async fn next(&mut self) -> Option<Utf8Bytes> {
        loop {
            if let Some(frame) = self.ready().and_then(|index| self.waiting.remove(index)) {
                let text = frame.text.clone();
                self.current = Some(frame);
                return Some(text);
            }
            let open = self.open();
            if !open && self.moving.is_empty() {
                // Nothing waits either: without moves the first one is ready.
                return None;
            }
            let full = self.full();
            tokio::select! {
                biased;
                Some(control) = self.moving.next(), if !self.moving.is_empty() => {
                    self.controls.remove(&control);
                }
                frame = self.rx.next(), if open && !full => {
                    let moved = self.take(frame);
                    if let Some(control) = moved.filter(|moved| self.controls.contains_key(moved)) {
                        self.engine.note_newer_move(&self.writer, control);
                    }
                }
            }
        }
    }

    /// The first command that may run now.
    fn ready(&self) -> Option<usize> {
        for (index, frame) in self.waiting.iter().enumerate() {
            let Some(control) = frame.control.as_ref().filter(|_| frame.level) else {
                return (index == 0 && self.moving.is_empty()).then_some(index);
            };
            if self.free(control) {
                return Some(index);
            }
        }
        None
    }

    /// Whether a move of this level can start. A mute goes before it.
    fn free(&self, control: &str) -> bool {
        self.moving.len() < MAX_MOVING
            && !self.controls.contains_key(control)
            && self.controls.values().all(|level| *level)
    }

    fn start(&mut self, control: String, text: Utf8Bytes, received: Instant, level: bool) {
        let (engine, writer) = (self.engine.clone(), self.writer.clone());
        self.controls.insert(control.clone(), level);
        self.moving.push(Box::pin(async move {
            engine.handle_json_made(&writer, &text, received).await;
            control
        }));
    }

    /// Start the levels that need not wait for the show that is being sent.
    /// The show leaves alone what somebody moves.
    fn go_past(&mut self) {
        let mut index = 0;
        while let Some(frame) = self.waiting.get(index) {
            if monitor_write(&frame.text).is_some() {
                // It may set the same levels, and it was asked for before.
                return;
            }
            let control = frame.control.clone().filter(|_| frame.level);
            let Some(control) = control.filter(|control| self.free(control)) else {
                index += 1;
                continue;
            };
            if let Some(frame) = self.waiting.remove(index) {
                self.start(control, frame.text, frame.received, true);
            }
        }
    }

    fn full(&self) -> bool {
        self.waiting.len() >= MAX_QUEUED
            || self.waiting.iter().map(|frame| frame.text.len()).sum::<usize>() >= MAX_BYTES
    }

    /// Note a frame. Returns the control that it moves.
    fn take(&mut self, frame: Option<Result<Message, axum::Error>>) -> Option<String> {
        if matches!(frame, Some(Ok(_))) {
            self.engine.note_heard(&self.writer);
        }
        match frame {
            Some(Ok(Message::Text(text))) => return self.keep(text),
            Some(Ok(Message::Close(_))) => {
                self.gone.send_replace(Gone::Closed);
            }
            Some(Err(_)) | None => {
                self.gone.send_replace(Gone::Lost);
            }
            Some(Ok(_)) => {}
        }
        None
    }

    /// Keep a frame that came in while another command runs. Of the moves of
    /// one control only the newest stays, unless another command is between.
    fn keep(&mut self, text: Utf8Bytes) -> Option<String> {
        let newer = Waiting::new(text);
        let control = newer.control.clone();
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
        self.waiting.push_back(newer);
        control
    }

    /// Run a switch beside the command that is in flight. What waits for the
    /// same control is older.
    fn go_ahead(&mut self, text: Utf8Bytes) {
        let Waiting {
            text,
            received,
            control,
            ..
        } = Waiting::new(text);
        let Some(control) = control else { return };
        self.waiting
            .retain(|frame| frame.control.as_ref() != Some(&control));
        self.start(control, text, received, false);
    }

    /// Run a command and note when the next ones come in, so that a move
    /// does not count as new after it had to wait.
    async fn run(
        &mut self,
        control: Option<String>,
        work: impl std::future::Future<Output = ()>,
    ) {
        tokio::pin!(work);
        loop {
            let open = self.open();
            let full = self.full();
            tokio::select! {
                biased;
                () = &mut work => return,
                frame = self.rx.next(), if open && !full => {
                    let moved = self.take(frame);
                    if let Some(newer) = moved.filter(|moved| Some(moved) == control.as_ref()) {
                        self.engine.note_newer_move(&self.writer, newer);
                    }
                }
            }
        }
    }

    /// Run the command that `next` gave. A level move is only started.
    pub(super) async fn dispatch(&mut self) -> bool {
        let Some(frame) = self.current.take() else {
            return true;
        };
        let (engine, writer) = (self.engine.clone(), self.writer.clone());
        let (text, received) = (frame.text, frame.received);
        if let Some(control) = frame.control.clone().filter(|_| frame.level) {
            self.start(control, text, received, true);
            return true;
        }
        let work = engine.handle_json_made(&writer, &text, received);
        let Some(active) = monitor_write(&text) else {
            self.run(frame.control, work).await;
            return true;
        };
        tokio::pin!(work);
        let mut bytes = self.waiting.iter().map(|frame| frame.text.len()).sum::<usize>();
        // This operation and its stop may both have queued behind a write.
        let mut stop = self.waiting.iter().position(|frame| stops(&active, &frame.text));
        let mut connected = self.open();
        let began = connected;
        let recall = matches!(active, Cmd::LocalLibraryRecall(_));
        let most = if recall { MAX_QUEUED } else { MAX_WAITING };
        // Whoever sends a show still has the faders.
        let past = matches!(active, Cmd::Prepare { .. });
        if past && connected && stop.is_none() {
            self.go_past();
        }
        // Moves of one control take one place, so a long recall goes on while
        // somebody moves a fader.
        while connected && stop.is_none() && self.waiting.len() < most && bytes < MAX_BYTES {
            tokio::select! {
                biased;
                frame = self.rx.next() => match frame {
                    Some(Ok(Message::Text(frame))) => {
                        if silences(&active, &frame) {
                            self.go_ahead(frame);
                            continue;
                        }
                        if stops(&active, &frame) {
                            stop = Some(self.waiting.len());
                        }
                        let moved = self.keep(frame);
                        if past && stop.is_none() {
                            let moving = moved.filter(|moved| self.controls.contains_key(moved));
                            if let Some(control) = moving {
                                self.engine.note_newer_move(&self.writer, control);
                            }
                            self.go_past();
                        }
                        bytes = self.waiting.iter().map(|frame| frame.text.len()).sum();
                    }
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => {
                        self.gone.send_replace(Gone::Lost);
                        connected = false;
                        break;
                    }
                    Some(Ok(_)) => {}
                },
                Some(control) = self.moving.next(), if !self.moving.is_empty() => {
                    self.controls.remove(&control);
                    if past {
                        self.go_past();
                    }
                }
                () = &mut work => return true,
            }
        }
        // At the limit, apply backpressure and stop rather than continuing
        // to write while unable to observe the next cancellation or close.
        if !(recall && began && !connected) {
            engine.interrupt_monitor_write(&writer, &active);
        }
        if let Some(index) = stop {
            let consumed = match active {
                Cmd::MixCopy(_)
                | Cmd::SendTapBatch(_)
                | Cmd::LocalLibraryRecall(_)
                | Cmd::FxParamGuarded(_) => true,
                // A new connection stops it too, and still has to run.
                Cmd::Prepare { .. } => matches!(
                    parse_cmd(&self.waiting[index].text),
                    Ok(Cmd::NativeLibraryCancel { .. })
                ),
                _ => false,
            };
            if consumed {
                // These cancellations have no reply and were consumed above.
                self.waiting.remove(index);
            }
        }
        // A move on its way can hold what this still waits for.
        loop {
            tokio::select! {
                biased;
                () = &mut work => return connected,
                Some(control) = self.moving.next(), if !self.moving.is_empty() => {
                    self.controls.remove(&control);
                }
            }
        }
    }
}
