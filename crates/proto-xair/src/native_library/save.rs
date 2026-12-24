//! A save uses a working name shared by all controllers. Never read it
//! outside a guarded save or retain it in the inventory, messages or logs.
use super::outcome::{Order, Report};
use super::{read_index, read_name, read_scope, Check as Authorized, SlotReview, RESERVED_SLOT};
use crate::{OscMessage, OscSession, OscType};
use anyhow::{ensure, Result};
use serde_json::Value;
use std::{
    sync::{Arc, Mutex, OnceLock, Weak},
    time::Duration,
};

pub(super) const BLOCKED: &str = "Save unavailable while the current slot is protected.";
const ADDRESS: &str = "/-snap/name";

/// An observer installed on the session before any inventory read. Only
/// snapshot notifications touch this lock. Never retain an incoming name,
/// scope, raw packet or an unbounded history of unrelated mixer traffic.
#[derive(Default)]
pub(super) struct Changes {
    selected: usize,
    pub(super) revision: u64,
    echo: Weak<SlotReview>,
    report: Option<Report>,
}

impl Changes {
    pub(super) fn observe(state: &Mutex<Self>, msg: &OscMessage) {
        let snapshot = |path: &str| path == "/-snap" || path.starts_with("/-snap/");
        let node = matches!(msg.addr.as_str(), "/node" | "node")
            && msg.args.iter().any(|arg| {
                matches!(arg, OscType::String(text) if text.lines()
                    .filter_map(|line| line.split_whitespace().next()).any(snapshot))
            });
        if !snapshot(&msg.addr) && !node {
            return;
        }
        let mut state = state.lock().unwrap();
        if msg.addr == "/-snap/index"
            && matches!(msg.args.as_slice(), [OscType::Int(i)] if *i > 0 && *i == state.selected as i32)
        {
            return;
        }
        if let [OscType::String(value)] = msg.args.as_slice() {
            if state
                .echo
                .upgrade()
                .is_some_and(|echo| echo.matches(&msg.addr, value))
            {
                return;
            }
        }
        if state.report.as_mut().is_some_and(|report| report.take(msg)) {
            return;
        }
        state.revision = state.revision.wrapping_add(1);
    }
}

pub(super) struct Watch {
    selected: usize,
    revision: u64,
    changes: Arc<Mutex<Changes>>,
    echo: OnceLock<Arc<SlotReview>>,
}

pub(super) struct Stage<'a> {
    selected: usize,
    name: &'a str,
    review: Option<&'a SlotReview>,
}

type Check<'a> = &'a (dyn Fn() -> Result<()> + Send + Sync);

fn matches_value(msg: &OscMessage, (address, expected): (&str, &str)) -> bool {
    msg.addr == address
        && matches!(msg.args.as_slice(), [OscType::String(value)] if value == expected)
}

impl Watch {
    pub(super) fn new(changes: Arc<Mutex<Changes>>, revision: u64, selected: usize) -> Self {
        Self {
            selected,
            revision,
            changes,
            echo: OnceLock::new(),
        }
    }

    pub(super) fn select(&self) {
        let mut changes = self.changes.lock().unwrap();
        changes.selected = self.selected;
        changes.report = None;
    }

    /// Expect what the mixer reports about an order that is about to be sent.
    pub(super) fn expect(&self, order: Order, slot: usize, name: Option<&str>) {
        self.changes.lock().unwrap().report = Some(Report::new(order, slot, name));
    }

    pub(super) fn report<T: Default>(&self, read: impl Fn(&Report) -> T) -> T {
        let changes = self.changes.lock().unwrap();
        changes.report.as_ref().map(read).unwrap_or_default()
    }

    /// Whether the list is still right after a confirmed order. `current` is
    /// the slot that the mixer uses now.
    pub(super) fn settle(&self, current: usize) -> bool {
        let mut changes = self.changes.lock().unwrap();
        changes.selected = current;
        changes.revision == self.revision
    }

    /// Only a matching echo of the write about to dispatch is allowed.
    /// Dropping the writer removes the exception, including on cancellation.
    pub(super) fn allow_echo(&self, address: &str, value: &str) -> Result<()> {
        let expected = self
            .echo
            .get_or_init(|| Arc::new(SlotReview::new(address, value)));
        let mut changes = self.changes.lock().unwrap();
        ensure!(
            changes.revision == self.revision && expected.matches(address, value),
            "Snapshot context changed"
        );
        changes.echo = Arc::downgrade(expected);
        Ok(())
    }

    pub(super) fn check(&self) -> Result<()> {
        ensure!(
            self.changes.lock().unwrap().revision == self.revision,
            "Snapshot context changed"
        );
        Ok(())
    }

    // A single query can consume a delayed update. Require the same
    // name and scope on both sides of an independent selection read.
    pub(super) async fn read_slot(
        &self,
        session: &OscSession,
        slot: usize,
        authorized: Authorized<'_>,
    ) -> Result<(String, String)> {
        let check = || {
            ensure!(authorized(), "Native session changed");
            self.check()
        };
        let read = || async {
            check()?;
            let name = read_name(session, slot).await?;
            check()?;
            let scope = read_scope(session, slot).await?;
            check()?;
            ensure!(
                read_index(session).await? == self.selected,
                "Snapshot selection changed. Refresh first."
            );
            Ok::<_, anyhow::Error>((name, scope))
        };
        let first = read().await?;
        ensure!(read().await? == first, "Snapshot changed. Refresh first.");
        check()?;
        Ok(first)
    }
}

impl<'a> Stage<'a> {
    pub(super) fn new(
        selected: usize,
        name: &'a str,
        review: Option<&'a SlotReview>,
    ) -> Result<Self> {
        ensure!((1..RESERVED_SLOT).contains(&selected), BLOCKED);
        Ok(Self {
            selected,
            name,
            review,
        })
    }

    pub(super) fn echo(&self) -> (&str, &str) {
        (ADDRESS, self.name)
    }

    pub(super) async fn selected(&self, session: &OscSession, check: Check<'_>) -> Result<()> {
        check()?;
        ensure!(
            read_index(session).await? == self.selected,
            "Snapshot selection changed"
        );
        check()
    }

    pub(super) async fn prepare(
        &self,
        session: &OscSession,
        slot: usize,
        expected: &Value,
        watch: &Watch,
        check: Check<'_>,
    ) -> Result<()> {
        ensure!(slot < RESERVED_SLOT || self.review.is_some(), BLOCKED);
        session
            .send_checked(
                ADDRESS,
                vec![OscType::String(self.name.to_owned())],
                &|| {
                    check()?;
                    watch.allow_echo(ADDRESS, self.name)
                },
            )
            .await?;
        // A delayed reply can match the staged name or the destination
        // once. Check both twice, separated by a selection read. Never
        // resend setup or the save itself.
        self.selected(session, check).await?;
        for _ in 0..2 {
            let msg = session
                .query_timeout(ADDRESS, Duration::from_millis(500))
                .await?;
            ensure!(
                matches_value(&msg, self.echo()),
                "Snapshot name setup unconfirmed"
            );
            check()?;
            let name = read_name(session, slot).await?;
            check()?;
            let scope = read_scope(session, slot).await?;
            if let Some(review) = self.review {
                ensure!(review.matches(&name, &scope), "Reviewed slot changed");
            } else {
                let row = &expected["slots"][slot - 1];
                ensure!(
                    row["name"] == name && row["scope"] == scope,
                    "Snapshot changed"
                );
            }
            self.selected(session, check).await?;
        }
        Ok(())
    }
}
