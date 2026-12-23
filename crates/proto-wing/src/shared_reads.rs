//! Many settings depend on the same few values, such as the loaded processor
//! model. Readers that wait for one of those share the next reply.
use crate::QUERY_TIMEOUT;
use openfader_transport::OscSession;
use rosc::{OscMessage, OscType};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
    time::{Duration, Instant},
};

/// How long the moves of a gesture go by one reading. The mixer does not report
/// changes by itself, so this is short.
const RECENT: Duration = Duration::from_millis(400);

/// A move that goes by an older reading than this one asks again beside it.
/// So a gesture asks a few times per second, however many moves it has.
pub(crate) const RENEW: Duration = Duration::from_millis(200);

#[derive(Clone)]
struct Reply {
    session: Weak<OscSession>,
    received: Instant,
    /// When this read left, on the clock below.
    sent: u64,
    message: OscMessage,
}

#[derive(Default)]
pub(crate) struct SharedReads {
    clock: AtomicU64,
    last: Mutex<Slots>,
    /// Edits share among themselves. A read of the load may hold its slot
    /// while it waits for a place, and an edit must not wait for that.
    edits: Mutex<Slots>,
    /// The last reply to an edit, by address.
    recent: Mutex<HashMap<String, Reply>>,
    /// Replies to reads that left before this count no more.
    since: AtomicU64,
}

type Slots = HashMap<String, Arc<tokio::sync::Mutex<Option<Reply>>>>;

fn shared(path: &str) -> bool {
    ["/mdl", "/tags", "/altsrc"].iter().any(|end| path.ends_with(end)) || path.contains("/in/conn/")
}

impl SharedReads {
    pub(crate) async fn read(
        &self,
        session: &Arc<OscSession>,
        path: &str,
    ) -> anyhow::Result<OscMessage> {
        if !shared(path) {
            return query(session, path).await;
        }
        let asked = self.clock.fetch_add(1, Ordering::AcqRel);
        let slots = match openfader_transport::edit::made() {
            Some(_) => &self.edits,
            None => &self.last,
        };
        let slot = slots
            .lock()
            .unwrap()
            .entry(path.to_string())
            .or_default()
            .clone();
        let mut last = slot.lock().await;
        // Only a read that left after this one was asked for is new enough.
        if let Some(reply) = last.as_ref() {
            if reply.sent > asked && reply.session.ptr_eq(&Arc::downgrade(session)) {
                return Ok(reply.message.clone());
            }
        }
        let sent = self.clock.fetch_add(1, Ordering::AcqRel);
        let message = query(session, path).await?;
        let reply = Reply {
            session: Arc::downgrade(session),
            received: Instant::now(),
            sent,
            message: message.clone(),
        };
        if openfader_transport::edit::made().is_some() {
            let mut recent = self.recent.lock().unwrap();
            recent.retain(|_, reply| reply.received.elapsed() <= RECENT);
            recent.insert(path.to_string(), reply.clone());
        }
        *last = Some(reply);
        Ok(message)
    }

    /// What an earlier move of the same gesture read, if that was just now, and
    /// how long ago.
    pub(crate) fn recent(
        &self,
        session: &Arc<OscSession>,
        path: &str,
    ) -> Option<(Duration, OscMessage)> {
        let recent = self.recent.lock().unwrap();
        let reply = recent.get(path)?;
        let age = reply.received.elapsed();
        let counts = reply.sent >= self.since.load(Ordering::Acquire)
            && age <= RECENT
            && reply.session.ptr_eq(&Arc::downgrade(session));
        counts.then(|| (age, reply.message.clone()))
    }

    /// Call after a write that may have changed what others depend on.
    pub(crate) fn forget_recent(&self) {
        let now = self.clock.fetch_add(1, Ordering::AcqRel);
        self.since.store(now, Ordering::Release);
    }
}

async fn query(session: &OscSession, path: &str) -> anyhow::Result<OscMessage> {
    session
        .query_with_args_timeout(path, vec![], QUERY_TIMEOUT, is_value)
        .await
}

/// Definitions share the address of their value.
pub(crate) fn is_value(msg: &OscMessage) -> bool {
    !matches!(msg.args.as_slice(), [OscType::Blob(_)])
}
