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
};

struct Reply {
    session: Weak<OscSession>,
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
        *last = Some(Reply {
            session: Arc::downgrade(session),
            sent,
            message: message.clone(),
        });
        Ok(message)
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
