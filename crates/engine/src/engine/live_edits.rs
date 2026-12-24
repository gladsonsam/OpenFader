//! Bind unreviewed surface edits to the desk the controller actually saw.

use super::*;
use openfader_transport::edit::{EditWindow, EDIT_LIMIT};

#[derive(Default)]
pub(super) struct LiveEdits {
    // Edits never queue for a new desk. Replacing the driver waits only for
    // already-running polls of those futures to exit, with no I/O under write.
    lane: tokio::sync::RwLock<()>,
    stop: Notify,
    pub(super) local_disconnect: AtomicU64,
    clients: std::sync::Mutex<HashMap<String, Binding>>,
    controls: std::sync::Mutex<HashMap<(String, String), Arc<Control>>>,
    running: AtomicUsize,
    /// When the last command ended.
    ended: std::sync::Mutex<Option<Instant>>,
}

/// A command that runs now.
pub(super) struct AtWork<'a>(&'a LiveEdits);

impl Drop for AtWork<'_> {
    fn drop(&mut self) {
        *self.0.ended.lock().unwrap() = Some(Instant::now());
        self.0.running.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Longer than the pause between two moves of a drag.
const CALM: Duration = Duration::from_millis(300);

/// How long a mixer may take to show what was written to it.
pub(super) const APPLIED: Duration = Duration::from_millis(100);

/// How long after a move its lost write is sent again.
const RESEND: Duration = Duration::from_secs(2);

/// An older move can reach the mixer this long after the newest one left.
const OVERTAKES: Duration = Duration::from_millis(300);

/// How long the values of a control stay known after its last move.
const KNOWN: Duration = Duration::from_secs(5);

/// More moves than can be on their way at once.
const EARLIER: usize = 32;

/// The moves of one control by one client.
struct Control {
    newest: AtomicU64,
    // Held until the write of a move leaves.
    lane: tokio::sync::Mutex<()>,
    /// Wakes a move that waits for its last check when a newer one comes.
    moved: Arc<Notify>,
    /// What the mixer held before these moves, and what they wrote.
    earlier: std::sync::Mutex<VecDeque<Value>>,
    /// The level that the newest of these moves sets.
    level: std::sync::Mutex<Option<(u16, String, Value)>>,
    /// The levels that left for the mixer, and the move that sent the last.
    left: std::sync::Mutex<VecDeque<(Instant, Value)>>,
    sent: std::sync::Mutex<Option<Sent>>,
    used: std::sync::Mutex<Instant>,
}

/// A move of a level that left for the mixer.
#[derive(Clone)]
struct Sent {
    turn: u64,
    cmd: Cmd,
    generation: u64,
}

impl Default for Control {
    fn default() -> Self {
        Self {
            newest: AtomicU64::new(0),
            lane: Default::default(),
            moved: Arc::default(),
            earlier: Default::default(),
            level: Default::default(),
            left: Default::default(),
            sent: Default::default(),
            used: std::sync::Mutex::new(Instant::now()),
        }
    }
}

impl Control {
    fn next(&self) -> u64 {
        let turn = self.newest.fetch_add(1, Ordering::AcqRel) + 1;
        self.moved.notify_waiters();
        turn
    }

    fn leaves(&self, value: &Value, sent: Sent) {
        let now = Instant::now();
        let mut left = self.left.lock().unwrap();
        match left.back_mut().filter(|last| last.1 == *value) {
            Some(last) => last.0 = now,
            None => left.push_back((now, value.clone())),
        }
        if left.len() > EARLIER {
            left.pop_front();
        }
        *self.sent.lock().unwrap() = Some(sent);
    }

    fn held(&self, value: Value) {
        let mut earlier = self.earlier.lock().unwrap();
        if earlier.back() != Some(&value) {
            earlier.push_back(value);
        }
        if earlier.len() > EARLIER {
            earlier.pop_front();
        }
    }
}

/// What a move sets that is sent again when it got lost: a level, or a mute
/// that goes on. A lost unmute only shows, so that nothing gets loud late.
struct Wanted {
    ch: u16,
    field: String,
    value: Value,
    /// The command itself reads nothing back.
    unread: bool,
}

struct Binding {
    // Older clients may control the original attachment. Pure simulation
    // sessions keep compatibility with existing local offline editing.
    legacy: bool,
    // An edit was refused that only a new attachment allows.
    outdated: bool,
    stop: Arc<Notify>,
}

impl LiveEdits {
    pub(super) fn at_work(&self) -> AtWork<'_> {
        self.running.fetch_add(1, Ordering::AcqRel);
        AtWork(self)
    }

    /// Whether somebody uses the mixer right now. Reads that are not urgent
    /// wait for the end of it.
    pub(super) fn busy(&self) -> bool {
        self.running.load(Ordering::Acquire) != 0
            || self
                .ended
                .lock()
                .unwrap()
                .is_some_and(|at| at.elapsed() < CALM)
    }

    pub(super) fn attach(&self, id: &str, legacy: bool) {
        self.clients.lock().unwrap().insert(
            id.into(),
            Binding {
                legacy,
                outdated: false,
                stop: Arc::default(),
            },
        );
    }

    pub(super) fn expire_legacy(&self) {
        for client in self.clients.lock().unwrap().values_mut() {
            client.legacy = false;
        }
    }

    pub(super) fn interrupt_client(&self, id: &str, departing: bool) {
        let mut clients = self.clients.lock().unwrap();
        if let Some(client) = clients.get(id) {
            client.stop.notify_waiters();
        }
        if departing {
            clients.remove(id);
        }
    }

    pub(super) fn interrupt(&self) {
        self.stop.notify_waiters();
    }

    pub(super) async fn handoff(&self) -> tokio::sync::RwLockWriteGuard<'_, ()> {
        // Enqueue the writer before waking readers. Tokio queues fairly,
        // so new try_read calls cannot slip in after the interrupt.
        let mut writer = std::pin::pin!(self.lane.write());
        if let std::task::Poll::Ready(guard) = futures::poll!(writer.as_mut()) {
            return guard;
        }
        self.interrupt();
        writer.await
    }
}

impl Engine {
    /// Whether this client has to attach again before it can edit. An older
    /// client cannot say which connection to the mixer its edits are for.
    pub fn must_attach_again(&self, id: &str) -> bool {
        let clients = self.live_edits.clients.lock().unwrap();
        clients.get(id).is_some_and(|client| client.outdated)
    }

    pub(super) async fn dispatch_live_edit(
        &self,
        writer: &str,
        cmd: Cmd,
        epoch: Option<u64>,
        made: Instant,
    ) {
        let deny = |message: &str| {
            self.unicast(
                writer,
                Event::Error {
                    message: message.into(),
                    locked_by: None,
                    ch: None,
                    request_id: None,
                },
            );
        };
        // Register before acquiring the lane, including before a provider
        // waits on its session lock. A switch drops the whole edit future
        // and its guards before it can replace the socket or driver.
        let stop = self.live_edits.stop.notified();
        tokio::pin!(stop);
        stop.as_mut().enable();
        // A local draft comparison and its publication must see a single
        // editor state. Never queue it behind another edit or a handoff.
        let draft = matches!(cmd, Cmd::OfflinePush { .. } | Cmd::OfflineDiscard);
        if matches!(cmd, Cmd::OfflineDiscard) && epoch.is_none() {
            return deny("Offline review needs the current connection epoch.");
        }
        let preview = epoch.is_none() && matches!(cmd, Cmd::OfflinePush { confirm: true });
        let lane = if draft {
            self.live_edits
                .lane
                .try_write()
                .map(futures::future::Either::Left)
        } else {
            self.live_edits
                .lane
                .try_read()
                .map(futures::future::Either::Right)
        };
        let Ok(_active) = lane else {
            return deny(if draft {
                "Another edit is in progress. Review again."
            } else {
                "Mixer connection changing. Reopen the control."
            });
        };
        let recovering = self.link.read().unwrap().state == "reconnecting";
        // Explicit Disconnect leaves the local simulator editable. Keep
        // hardware and every in-progress handoff behind the suspension gate.
        let local = self.live_edits.local_disconnect.load(Ordering::Acquire)
            == self.connection_generation()
            && !self.active_drv().is_hardware();
        if recovering || (self.reads_suspended.load(Ordering::Acquire) && !local) {
            if recovering && cmd.expires() {
                return self.report_unsent(writer, &cmd, false);
            }
            return deny("Mixer not connected. Reopen the control.");
        }
        let (legacy, client_stop) = {
            let clients = self.live_edits.clients.lock().unwrap();
            let Some(client) = clients.get(writer) else {
                return;
            };
            (client.legacy, client.stop.clone().notified_owned())
        };
        if !epoch.map_or(legacy, |expected| self.connection_generation() == expected) {
            if epoch.is_none() {
                if let Some(client) = self.live_edits.clients.lock().unwrap().get_mut(writer) {
                    client.outdated = true;
                }
            }
            return deny("Mixer connection changed. Reopen the control.");
        }
        if !self.master_edit_ready(&cmd) {
            return deny("Waiting for a fresh master reading.");
        }
        let edit = cmd.expires().then(|| cmd.clone());
        let work = async {
            if preview {
                // Legacy sockets can inspect the exact local receipt. Without
                // an epoch they cannot consume a draft or broadcast a write.
                match self.offline_receipts(writer, false).await {
                    Ok(events) => {
                        for event in events {
                            self.unicast(writer, event);
                        }
                    }
                    Err(error) => deny(&error.to_string()),
                }
            } else {
                self.dispatch_expiring(writer, cmd, made).await;
            }
        };
        tokio::select! {
            biased;
            _ = &mut stop => match edit {
                Some(edit) if self.link.read().unwrap().state == "reconnecting" => {
                    self.report_unsent(writer, &edit, true);
                }
                _ => deny("Mixer connection interrupted. Check the last change."),
            },
            _ = client_stop => deny("Access interrupted. Check the last change."),
            () = work => {}
        }
    }

    /// Run an edit so that it cannot reach the mixer long after `made`. Of
    /// the moves of one control that wait, only the newest is sent.
    pub(super) async fn dispatch_expiring(&self, writer: &str, cmd: Cmd, made: Instant) {
        if !cmd.expires() {
            return self.dispatch_cmd(writer, cmd, false).await;
        }
        let Some(key) = cmd.control_key() else {
            let window = EditWindow::new(made);
            let (applied, out) = window.run(self.apply_edit(writer, cmd.clone())).await;
            let failed = !matches!(applied.result, Ok(None));
            if window.not_sent() && applied.result.is_err() {
                return self.report_unsent(writer, &cmd, false);
            }
            if window.maybe_lost() && (applied.result.is_err() || !failed) {
                return self.report_unsent(writer, &cmd, true);
            }
            if failed && (window.not_sent() || window.maybe_lost()) {
                // The reply that names this request goes out as well.
                self.report_unsent(writer, &cmd, window.wrote());
            }
            return self.finish_cmd(writer, applied, out, false);
        };
        let control = {
            let mut controls = self.live_edits.controls.lock().unwrap();
            controls.retain(|_, control| {
                Arc::strong_count(control) > 1 || control.used.lock().unwrap().elapsed() < KNOWN
            });
            controls
                .entry((writer.to_string(), key))
                .or_default()
                .clone()
        };
        let turn = control.next();
        let newest = || control.newest.load(Ordering::Acquire) == turn;
        let wanted = self.wanted(&cmd);
        if let Some(value) = wanted.as_ref().and_then(|wanted| self.known_value(wanted)) {
            control.held(value);
        }
        if let Some(wanted) = wanted.as_ref().filter(|_| cmd.moves_level()) {
            let level = (wanted.ch, wanted.field.clone(), wanted.value.clone());
            let before = control.level.lock().unwrap().replace(level);
            if let Some((.., value)) = before {
                control.held(value);
            }
        }
        let mut lane = Some(control.lane.lock().await);
        while newest() {
            let moves = control.clone();
            let window = EditWindow::new(made).replaced_when(control.moved.clone(), move || {
                moves.newest.load(Ordering::Acquire) != turn
            });
            let generation = self.connection_generation();
            let leaves = || {
                if let Some(wanted) = wanted.as_ref().filter(|_| cmd.moves_level()) {
                    let cmd = cmd.clone();
                    control.leaves(&wanted.value, Sent { turn, cmd, generation });
                }
            };
            let work = window.run(self.apply_edit(writer, cmd.clone()));
            tokio::pin!(work);
            let (applied, out) = tokio::select! {
                biased;
                done = &mut work => {
                    if window.wrote() {
                        leaves();
                    }
                    done
                }
                () = window.left() => {
                    leaves();
                    // Later moves need not wait for this one to be read back.
                    lane = None;
                    work.await
                }
            };
            let lost = window.maybe_lost();
            if !lost && !(window.not_sent() && applied.result.is_err()) {
                let failed = applied.result.is_err();
                if failed && window.wrote() && !newest() {
                    // The newer move tells how it went.
                    break;
                }
                let doubt = wanted.as_ref().and_then(|wanted| {
                    let unread = wanted.unread && !failed;
                    let wrote = unread.then(|| window.wrote_at()).flatten();
                    Some((wanted, window.contradicted_since().or(wrote)?))
                });
                let Some((wanted, wrote)) = doubt else {
                    self.finish_cmd(writer, applied, out, false);
                    break;
                };
                let mut failure = Some((applied, out));
                if !failed {
                    let (applied, out) = failure.take().unwrap();
                    self.finish_cmd(writer, applied, out, false);
                }
                let resend = made.elapsed() < RESEND
                    && self
                        .holds_earlier(wanted, &control, turn, wrote, window.take_shown())
                        .await;
                if !resend {
                    if let Some((applied, out)) = failure.filter(|_| newest()) {
                        self.finish_cmd(writer, applied, out, false);
                    }
                    break;
                }
                if lane.is_none() {
                    lane = Some(control.lane.lock().await);
                }
                continue;
            }
            if !newest() {
                break;
            }
            if made.elapsed() >= EDIT_LIMIT || window.too_late() {
                self.report_unsent(writer, &cmd, lost);
                break;
            }
            // The gap was short: the newest value still goes out.
            if lane.is_none() {
                lane = Some(control.lane.lock().await);
            }
        }
        drop(lane);
        *control.used.lock().unwrap() = Instant::now();
    }

    /// Whether the mixer shows a value, in the steps in which it keeps it.
    fn reads_as(&self, field: &str, read: &ParamValue, value: &Value) -> bool {
        json_to_param_value(value)
            .ok()
            .and_then(|value| {
                self.active_drv()
                    .param_readback_equivalent(field, read, &value)
            })
            .unwrap_or_else(|| refresh_agrees(&param_value_json(read), value))
    }

    /// Whether this report only shows an earlier step of a level that moves
    /// right now. The mixer may report each write as well as answer the read
    /// after it, and the later of the two comes when the next step is out.
    /// If someone else did set that value, the settle read shows it.
    pub(super) fn earlier_step(&self, ch: u16, field: &str, value: &ParamValue) -> bool {
        let controls = self.live_edits.controls.lock().unwrap();
        controls.values().any(|control| {
            let used = *control.used.lock().unwrap();
            let moving = Arc::strong_count(control) > 1 || used.elapsed() < APPLIED;
            let level = control.level.lock().unwrap();
            let same = level
                .as_ref()
                .filter(|level| moving && level.0 == ch && level.1 == field);
            same.is_some_and(|(.., newest)| !self.reads_as(field, value, newest))
                && control
                    .earlier
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|step| self.reads_as(field, value, step))
        })
    }

    /// Something newer moves these faders. Their last moves do not go out again.
    pub(super) fn forget_moves(&self, strips: &[StripId]) {
        for control in self.live_edits.controls.lock().unwrap().values() {
            let level = control.level.lock().unwrap();
            if level.as_ref().is_some_and(|(ch, field, _)| {
                field == "fader" && strips.contains(&StripId(*ch))
            }) {
                *control.sent.lock().unwrap() = None;
            }
        }
    }

    /// The mixer was asked at `asked` and holds this level. On its way it may
    /// have got an older move after the newest one, also after that one was
    /// read back. Then the newest goes out again. Any other level that differs
    /// was set by someone else and stays.
    pub(super) fn repair_overtaken(
        self: &Arc<Self>,
        ch: u16,
        field: &str,
        read: &ParamValue,
        asked: Instant,
    ) {
        let found = {
            let controls = self.live_edits.controls.lock().unwrap();
            // Whoever moved this level last.
            let last = controls
                .iter()
                .filter(|(_, control)| {
                    let level = control.level.lock().unwrap();
                    level
                        .as_ref()
                        .is_some_and(|level| level.0 == ch && level.1 == field)
                })
                .filter_map(|((writer, _), control)| {
                    let left = control.left.lock().unwrap().back().map(|last| last.0)?;
                    Some((left, writer, control))
                })
                .max_by_key(|(left, ..)| *left);
            last.and_then(|(at, writer, control)| {
                if asked < at + OVERTAKES || asked >= at + RESEND {
                    return None;
                }
                // A recall that began since then has its own steps.
                if self.recalled_since(at) {
                    return None;
                }
                let sent = control.sent.lock().unwrap().clone()?;
                if control.newest.load(Ordering::Acquire) != sent.turn {
                    return None;
                }
                let left = control.left.lock().unwrap();
                let (_, newest) = left.back()?;
                let older = !self.reads_as(field, read, newest)
                    && left
                        .iter()
                        .any(|(step, value)| at < *step + RESEND && self.reads_as(field, read, value));
                older.then(|| (writer.clone(), control.clone(), sent))
            })
        };
        if let Some((writer, control, sent)) = found {
            let engine = Arc::clone(self);
            tokio::spawn(async move { engine.send_again(&writer, &control, sent).await });
        }
    }

    /// Send the newest move of a control again, unless a newer one came.
    async fn send_again(&self, writer: &str, control: &Arc<Control>, sent: Sent) {
        let stop = self.live_edits.stop.notified();
        tokio::pin!(stop);
        stop.as_mut().enable();
        let Ok(_active) = self.live_edits.lane.try_read() else {
            return;
        };
        if sent.generation != self.connection_generation()
            || self.reads_suspended.load(Ordering::Acquire)
            || self.link.read().unwrap().state == "reconnecting"
            || !self.has_client(writer)
        {
            return;
        }
        let turn = sent.turn;
        let mut lane = Some(control.lane.lock().await);
        if control.newest.load(Ordering::Acquire) != turn {
            return;
        }
        let moves = control.clone();
        let window = EditWindow::new(Instant::now())
            .replaced_when(control.moved.clone(), move || {
                moves.newest.load(Ordering::Acquire) != turn
            });
        let work = async {
            let work = window.run(self.apply_edit(writer, sent.cmd));
            tokio::pin!(work);
            tokio::select! {
                biased;
                done = &mut work => done,
                () = window.left() => {
                    drop(lane.take());
                    work.await
                }
            }
        };
        let (applied, out) = tokio::select! {
            biased;
            () = &mut stop => return,
            done = work => done,
        };
        if let Err(error) = &applied.result {
            openfader_core::diagnostic!("level not sent again: {error}");
        }
        // Otherwise the client goes on showing what the mixer has.
        if matches!(applied.result, Ok(None)) {
            self.finish_cmd(writer, applied, out, false);
        }
    }

    fn wanted(&self, cmd: &Cmd) -> Option<Wanted> {
        if !self.active_drv().readback_confirms_writes() {
            return None;
        }
        let strip = |ch: u16, key: &Option<String>| self.resolve_strip(ch, key.as_deref()).ok();
        let (ch, field, value) = match cmd {
            Cmd::Fader { ch, value, key, .. } => {
                (strip(*ch, key)?, "fader".to_string(), json!(value))
            }
            Cmd::Param {
                ch,
                field,
                value,
                key,
                ..
            } if cmd.moves_level() => {
                let field = self.active_drv().canonical_send_field(field).into_owned();
                (strip(*ch, key)?, field, value.clone())
            }
            Cmd::MainFader { value }
            | Cmd::BusFader { value, .. }
            | Cmd::SubgroupFader { value, .. } => {
                let (ch, field) = self.group_write_field(cmd)?;
                (ch, field, json!(value))
            }
            Cmd::Mute {
                ch,
                muted: true,
                key,
                ..
            } => (strip(*ch, key)?, "mute".to_string(), json!(true)),
            Cmd::MainMute { muted: true }
            | Cmd::BusMute { muted: true, .. }
            | Cmd::SubgroupMute { muted: true, .. } => {
                let (ch, field) = self.group_write_field(cmd)?;
                (ch, field, json!(true))
            }
            _ => return None,
        };
        Some(Wanted {
            ch,
            unread: field.starts_with('_'),
            field,
            value,
        })
    }

    fn known_value(&self, wanted: &Wanted) -> Option<Value> {
        let cache = self.param_cache.read().unwrap();
        cache.get(&wanted.ch)?.get(&wanted.field).cloned()
    }

    /// Whether the mixer goes on holding a value from before this move, so
    /// that the write got lost. Any other value came from someone else, or
    /// is what the mixer made of this one. It stays.
    async fn holds_earlier(
        &self,
        wanted: &Wanted,
        control: &Control,
        turn: u64,
        wrote: Instant,
        shown: Option<f32>,
    ) -> bool {
        let driver = self.active_driver();
        let read = match shown {
            Some(shown) => ParamValue::Float(shown),
            None => {
                // A newer move ends the wait, but never a read that has left:
                // the next read would take its reply.
                tokio::select! {
                    biased;
                    () = replaced(control, turn) => return false,
                    () = tokio::time::sleep_until((wrote + APPLIED).into()) => {}
                }
                let read = self.read_param(&driver, StripId(wanted.ch), &wanted.field);
                let Ok(read) = read.await else {
                    return false;
                };
                read
            }
        };
        let agrees = |value: &Value| self.reads_as(&wanted.field, &read, value);
        !agrees(&wanted.value) && control.earlier.lock().unwrap().iter().any(agrees)
    }

    /// A newer move of a control waits outside the engine. See
    /// [`Cmd::control_key`].
    pub fn note_newer_move(&self, writer: &str, control: String) {
        let controls = self.live_edits.controls.lock().unwrap();
        if let Some(control) = controls.get(&(writer.to_string(), control)) {
            control.next();
        }
    }

    /// Tell the client that its edit was dropped, and what the mixer had.
    fn report_unsent(&self, writer: &str, cmd: &Cmd, uncertain: bool) {
        let (name, ch, field) = cmd.edited();
        self.unicast(
            writer,
            Event::EditNotSent {
                cmd: name,
                ch,
                field: field.clone(),
                uncertain,
                request_id: cmd.request_id(),
            },
        );
        if let Some(control) = self.group_write_field(cmd).or(ch.zip(field)) {
            let (ch, field) = control.clone();
            self.unsent.lock().unwrap().insert(control);
            if field.starts_with('_') {
                return self.tell_known(writer, ch, &field);
            }
            let known = self
                .param_cache
                .read()
                .unwrap()
                .get(&ch)
                .and_then(|values| values.get(&field))
                .cloned();
            if let Some(value) = known {
                self.unicast(
                    writer,
                    Event::Param {
                        ch,
                        key: self.active_strip_key(ch),
                        field,
                        value,
                        by: None,
                        authority: None,
                    },
                );
            }
        }
    }

    /// Tell the client what the mixer had for a master or a group, which it
    /// already shows as it was asked for.
    pub(super) fn tell_known(&self, writer: &str, index: u16, field: &str) {
        // Some mixers have their masters as strips.
        let strip = self.master_strip(index, field);
        let known = {
            let cache = self.param_cache.read().unwrap();
            let read = |ch: u16, field: &str| cache.get(&ch)?.get(field).cloned();
            read(index, field).or_else(|| {
                read(strip?, if field.ends_with("_mute") { "mute" } else { "fader" })
            })
        };
        let value = match known {
            Some(Value::Bool(on)) => ParamValue::Bool(on),
            Some(Value::Number(number)) => match number.as_f64() {
                Some(number) => ParamValue::Float(number as f32),
                None => return,
            },
            _ => return,
        };
        if let Some(event) = self.group_update_event(index, field, &value) {
            self.unicast(writer, event);
        }
    }

    /// The mixer answers again: read the controls whose edit was dropped.
    pub(super) fn read_unsent(&self) {
        let unsent = std::mem::take(&mut *self.unsent.lock().unwrap());
        for (ch, field) in unsent {
            self.settle_read(ch, &field);
        }
    }
}

/// Ends when a newer move of the control comes.
async fn replaced(control: &Control, turn: u64) {
    loop {
        let moved = control.moved.notified();
        tokio::pin!(moved);
        moved.as_mut().enable();
        if control.newest.load(Ordering::Acquire) != turn {
            return;
        }
        moved.await;
    }
}
