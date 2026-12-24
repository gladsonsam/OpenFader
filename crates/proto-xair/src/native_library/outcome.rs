//! What the mixer says after a snapshot load, save, delete or rename.
//!
//! The mixer answers a load with `/-snap/load`, every setting that changed,
//! `/-snap/index` and `/-snap/name`; a save with `/-snap/save`, the name of the
//! slot and `/-snap/index`; and a delete with `/-snap/delete`, an empty name and
//! a full scope. A load of an empty slot gets the first answer only.
use super::save::Watch;
use super::*;

const PAUSE: Duration = Duration::from_millis(150);
/// The index follows the settings, which can take a while.
const LOAD_LIMIT: Duration = Duration::from_secs(5);
const LIMIT: Duration = Duration::from_millis(2500);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Order {
    Load,
    Save,
    Delete,
    Rename,
}

/// The messages that an order from here causes. Anything else about the
/// snapshots is a change by someone else.
pub(super) struct Report {
    order: Order,
    slot: usize,
    /// Address and new name of the slot. The name itself is not kept.
    name: Option<SlotReview>,
    pub(super) answered: bool,
    indexed: bool,
    pub(super) named: bool,
    scoped: bool,
}

impl Report {
    pub(super) fn new(order: Order, slot: usize, name: Option<&str>) -> Self {
        let address = format!("/-snap/{slot:02}/name");
        Self {
            order,
            slot,
            name: name.map(|name| SlotReview::new(&address, name)),
            answered: false,
            indexed: false,
            named: false,
            scoped: false,
        }
    }

    /// Whether the message belongs to this order. The answer may come twice,
    /// everything else counts once.
    pub(super) fn take(&mut self, msg: &OscMessage) -> bool {
        let answer = match self.order {
            Order::Load => "/-snap/load",
            Order::Save => "/-snap/save",
            Order::Delete => "/-snap/delete",
            Order::Rename => "",
        };
        if msg.addr == answer {
            self.answered = true;
            return true;
        }
        let moves = matches!(self.order, Order::Load | Order::Save);
        let seen = match (msg.addr.as_str(), msg.args.as_slice()) {
            ("/-snap/index", [OscType::Int(index)])
                if moves && usize::try_from(*index) == Ok(self.slot) =>
            {
                &mut self.indexed
            }
            ("/-snap/name", [OscType::String(_)]) if self.order == Order::Load => &mut self.named,
            (address, [OscType::String(value)])
                if self
                    .name
                    .as_ref()
                    .is_some_and(|name| name.matches(address, value)) =>
            {
                &mut self.named
            }
            (address, [OscType::String(scope)])
                if self.order == Order::Delete
                    && address == format!("/-snap/{:02}/scope", self.slot)
                    && *scope == full_scope() =>
            {
                &mut self.scoped
            }
            _ => return false,
        };
        !std::mem::replace(seen, true)
    }
}

pub(super) fn full_scope() -> String {
    "+".repeat(SCOPE_ITEMS)
}

/// One order that was sent, and what was known before it.
pub(super) struct Sent<'a> {
    pub(super) order: Order,
    pub(super) slot: usize,
    /// The slot that was current.
    pub(super) last: usize,
    /// The name the slot must have now, except after a load.
    pub(super) name: Option<&'a str>,
    /// Whether that differs from the name it had.
    pub(super) renamed: bool,
}

impl Sent<'_> {
    /// Wait until the mixer shows that it did this. Only reads.
    pub(super) async fn confirmed(
        &self,
        session: &OscSession,
        watch: &Watch,
        valid: Check<'_>,
    ) -> bool {
        let limit = if self.order == Order::Load {
            LOAD_LIMIT
        } else {
            LIMIT
        };
        let start = Instant::now();
        loop {
            tokio::time::sleep(PAUSE).await;
            if !valid() {
                return false;
            }
            if self.done(session, watch).await {
                return valid();
            }
            if start.elapsed() >= limit {
                return false;
            }
        }
    }

    async fn done(&self, session: &OscSession, watch: &Watch) -> bool {
        if let Some(name) = self.name {
            if !read_name(session, self.slot)
                .await
                .is_ok_and(|now| now == name)
            {
                return false;
            }
        }
        if matches!(self.order, Order::Load | Order::Save)
            && !read_index(session)
                .await
                .is_ok_and(|now| now == self.slot)
        {
            return false;
        }
        let moved = self.last != self.slot;
        let (answered, named) = watch.report(|report| (report.answered, report.named));
        match self.order {
            // The current slot loaded again changes neither its number nor its name.
            Order::Load => moved || answered && named,
            Order::Save => answered || self.renamed || moved,
            Order::Delete => answered || self.renamed,
            Order::Rename => true,
        }
    }
}
