//! Provider-native changes observed at ingress. These are observations, not mixer event times.
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

/// OS-wide monotonic time, comparable between processes on the same host/boot.
/// Returns None on unsupported platforms or a failed OS clock read.
pub fn host_monotonic_ns() -> Option<u64> {
    #[cfg(unix)]
    {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: ts is a writable timespec and CLOCK_MONOTONIC is an OS clock.
        if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) } != 0 {
            return None;
        }
        u64::try_from(ts.tv_sec)
            .ok()?
            .checked_mul(1_000_000_000)?
            .checked_add(u64::try_from(ts.tv_nsec).ok()?)
    }
    #[cfg(windows)]
    {
        #[link(name = "Kernel32")]
        unsafe extern "system" {
            fn QueryPerformanceCounter(value: *mut i64) -> i32;
            fn QueryPerformanceFrequency(value: *mut i64) -> i32;
        }
        let (mut count, mut frequency) = (0i64, 0i64);
        // SAFETY: both functions write into valid i64 pointers.
        if unsafe { QueryPerformanceCounter(&mut count) } == 0
            || unsafe { QueryPerformanceFrequency(&mut frequency) } == 0
            || frequency <= 0
        {
            return None;
        }
        u64::try_from((u128::try_from(count).ok()? * 1_000_000_000) / frequency as u128).ok()
    }
    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ObservedAt {
    pub unix_ns: Option<u64>,
    pub monotonic_ns: Option<u64>,
    pub clock_authority: String,
}
impl ObservedAt {
    pub fn now() -> Self {
        Self {
            unix_ns: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().and_then(|d| u64::try_from(d.as_nanos()).ok()),
            monotonic_ns: host_monotonic_ns(),
            clock_authority: "host_transport_ingress_first_frame_byte; OS monotonic and host wall clock; not mixer event time".into(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SnapshotCursor {
    pub source_id: String,
    pub sequence: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SnapshotChange {
    pub cursor: SnapshotCursor,
    pub observed_at: ObservedAt,
    pub previous_slot: u32,
    pub slot: u32,
    pub name: Option<String>,
    pub name_unavailable_reason: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SnapshotHistoryGap {
    pub reason: String,
    pub after_sequence: Option<u64>,
    pub before_sequence: Option<u64>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SnapshotHistoryBatch {
    pub status: String,
    pub unavailable_reason: Option<String>,
    pub cursor: Option<SnapshotCursor>,
    pub baseline_slot: Option<u32>,
    pub baseline_observed_at: Option<ObservedAt>,
    pub source_started_at: Option<ObservedAt>,
    pub events: Vec<SnapshotChange>,
    pub gaps: Vec<SnapshotHistoryGap>,
}
impl SnapshotHistoryBatch {
    pub fn unavailable(reason: &str) -> Self {
        Self {
            status: "unavailable".into(),
            unavailable_reason: Some(reason.into()),
            cursor: None,
            baseline_slot: None,
            baseline_observed_at: None,
            source_started_at: None,
            events: vec![],
            gaps: vec![],
        }
    }
}

/// Bounded receive-order log. A first report establishes a baseline, never a change.
/// Retention loss and cursors from another connection are explicitly disclosed.
pub struct SnapshotHistory {
    source_id: String,
    source_started_at: ObservedAt,
    sequence: u64,
    current: Option<u32>,
    baseline_observed_at: Option<ObservedAt>,
    events: VecDeque<SnapshotChange>,
    capacity: usize,
}
impl SnapshotHistory {
    pub fn new(source: &str, capacity: usize) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let now = ObservedAt::now();
        Self {
            source_id: format!(
                "{source}:{}:{}:{}",
                std::process::id(),
                now.unix_ns.unwrap_or(0),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ),
            source_started_at: now,
            sequence: 0,
            current: None,
            baseline_observed_at: None,
            events: VecDeque::new(),
            capacity: capacity.max(1),
        }
    }
    pub fn observe(&mut self, slot: u32, name: Option<String>, observed_at: ObservedAt) -> bool {
        let previous = self.current.replace(slot);
        if previous.is_none() {
            self.baseline_observed_at = Some(observed_at.clone());
        }
        let Some(previous_slot) = previous.filter(|old| *old != slot) else {
            return false;
        };
        self.sequence += 1;
        let name_unavailable_reason = name
            .is_none()
            .then(|| "No verified name observed for this slot before recall".into());
        self.events.push_back(SnapshotChange {
            cursor: self.cursor(),
            observed_at,
            previous_slot,
            slot,
            name,
            name_unavailable_reason,
        });
        if self.events.len() > self.capacity {
            self.events.pop_front();
        }
        true
    }
    pub fn cursor(&self) -> SnapshotCursor {
        SnapshotCursor {
            source_id: self.source_id.clone(),
            sequence: self.sequence,
        }
    }
    pub fn read(&self, cursor: Option<&SnapshotCursor>) -> SnapshotHistoryBatch {
        let mut gaps = vec![];
        let after = match cursor {
            Some(c) if c.source_id != self.source_id => {
                gaps.push(SnapshotHistoryGap {
                    reason:
                        "Source stream changed; continuity across attach/reconnect is unavailable"
                            .into(),
                    after_sequence: Some(c.sequence),
                    before_sequence: self.events.front().map(|e| e.cursor.sequence),
                });
                0
            }
            Some(c) if c.sequence > self.sequence => {
                gaps.push(SnapshotHistoryGap {
                    reason: "Cursor is ahead of this source".into(),
                    after_sequence: Some(c.sequence),
                    before_sequence: Some(self.sequence),
                });
                self.sequence
            }
            Some(c) => c.sequence,
            None => 0,
        };
        if let Some(first) = self.events.front() {
            if after < first.cursor.sequence - 1 {
                gaps.push(SnapshotHistoryGap {
                    reason: "Provider in-memory retention exceeded".into(),
                    after_sequence: Some(after),
                    before_sequence: Some(first.cursor.sequence),
                });
            }
        }
        SnapshotHistoryBatch {
            status: "available".into(),
            unavailable_reason: None,
            cursor: Some(self.cursor()),
            baseline_slot: self.current,
            baseline_observed_at: self.baseline_observed_at.clone(),
            source_started_at: Some(self.source_started_at.clone()),
            events: self
                .events
                .iter()
                .filter(|e| e.cursor.sequence > after)
                .cloned()
                .collect(),
            gaps,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn baseline_dedup_order_retention_and_reconnect_are_honest() {
        let mut h = SnapshotHistory::new("fixture", 2);
        assert!(!h.observe(7, None, ObservedAt::now()));
        let baseline = h.cursor();
        assert!(!h.observe(7, None, ObservedAt::now()));
        for n in [8, 9, 7] {
            assert!(h.observe(n, None, ObservedAt::now()));
        }
        let batch = h.read(Some(&baseline));
        assert_eq!(
            batch.events.iter().map(|e| e.slot).collect::<Vec<_>>(),
            vec![9, 7]
        );
        assert_eq!(batch.gaps.len(), 1);
        assert!(batch.events[0].name.is_none());
        assert!(batch.events[0].name_unavailable_reason.is_some());
        assert!(h.read(batch.cursor.as_ref()).events.is_empty());
        let fresh = SnapshotHistory::new("fixture", 2).read(batch.cursor.as_ref());
        assert_eq!(fresh.gaps.len(), 1);
        assert!(fresh.events.is_empty());
    }
    #[test]
    fn burst_replay_preserves_each_change_and_ingress_evidence() {
        let mut h = SnapshotHistory::new("different-neutral-fixture", 256);
        h.observe(900, None, ObservedAt::now());
        let cursor = h.cursor();
        for index in 1..=100 {
            let at = ObservedAt {
                unix_ns: Some(index),
                monotonic_ns: Some(index + 1000),
                clock_authority: "fixture ingress".into(),
            };
            h.observe(900 + index as u32, Some(format!("Original {index}")), at);
        }
        let batch = h.read(Some(&cursor));
        assert_eq!(batch.events.len(), 100);
        assert!(batch.gaps.is_empty());
        for (index, event) in batch.events.iter().enumerate() {
            assert_eq!(event.cursor.sequence, index as u64 + 1);
            assert_eq!(event.observed_at.monotonic_ns, Some(index as u64 + 1001));
            assert_eq!(event.name, Some(format!("Original {}", index + 1)));
            assert!(event.name_unavailable_reason.is_none());
        }
    }
}

/// A provider-verified native catalogue is usable only in the exact ingress
/// stream, opaque show identity and mutation revision that witnessed its read.
/// Publishing it supplies names for future observations, never edits past events.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotNameWitness {
    source_id: String,
    identity: Vec<u8>,
    revision: u64,
}
#[derive(Debug)]
pub struct SnapshotNames {
    source_id: String,
    identity: Option<Vec<u8>>,
    revision: u64,
    names: std::collections::BTreeMap<u32, String>,
}
impl SnapshotNames {
    pub fn new(source_id: String) -> Self {
        Self {
            source_id,
            identity: None,
            revision: 0,
            names: Default::default(),
        }
    }
    /// Called with correlated live identity evidence, never a local file's ID.
    pub fn observe_identity(&mut self, identity: Vec<u8>) -> bool {
        if self.identity.as_ref() == Some(&identity) {
            return false;
        }
        self.invalidate();
        self.identity = Some(identity);
        true
    }
    pub fn invalidate(&mut self) {
        self.revision += 1;
        self.names.clear();
    }
    pub fn witness(&self) -> Option<SnapshotNameWitness> {
        Some(SnapshotNameWitness {
            source_id: self.source_id.clone(),
            identity: self.identity.clone()?,
            revision: self.revision,
        })
    }
    pub fn publish(
        &mut self,
        witness: &SnapshotNameWitness,
        names: std::collections::BTreeMap<u32, String>,
    ) -> bool {
        if self.witness().as_ref() != Some(witness) {
            return false;
        }
        self.names = names;
        true
    }
    pub fn name(&self, slot: u32) -> Option<String> {
        self.names.get(&slot).cloned()
    }
}

#[cfg(test)]
mod name_witness_tests {
    use super::*;
    #[test]
    fn verified_names_bind_stream_identity_and_revision_without_rewriting_history() {
        let mut names = SnapshotNames::new("first source".into());
        assert!(names.witness().is_none());
        names.observe_identity(vec![1, 2, 3]);
        let witness = names.witness().unwrap();
        let mut old_history = SnapshotHistory::new("prior recording", 10);
        old_history.observe(1, None, ObservedAt::now());
        old_history.observe(2, None, ObservedAt::now());
        assert!(names.publish(&witness, [(1, "Off".into()), (2, "Worship".into())].into()));
        assert!(old_history.read(None).events[0].name.is_none());
        assert!(!old_history.observe(2, names.name(2), ObservedAt::now()));
        assert!(old_history.read(None).events[0].name.is_none());
        let mut history = SnapshotHistory::new("fixture", 10);
        history.observe(1, names.name(1), ObservedAt::now());
        history.observe(2, names.name(2), ObservedAt::now());
        assert_eq!(
            history.read(None).events[0].name.as_deref(),
            Some("Worship")
        );
        names.invalidate();
        assert!(!names.publish(&witness, [(2, "Old name".into())].into()));
        assert!(names.name(2).is_none());
        let current = names.witness().unwrap();
        names.publish(&current, [(2, "Renamed later".into())].into());
        assert_eq!(
            history.read(None).events[0].name.as_deref(),
            Some("Worship")
        );
        names.observe_identity(vec![4, 5, 6]);
        assert!(names.name(2).is_none());
        assert!(!names.publish(&current, [(2, "Wrong show".into())].into()));
        let mut other = SnapshotNames::new("other source".into());
        other.observe_identity(vec![1, 2, 3]);
        assert!(!other.publish(&witness, [(2, "Wrong source".into())].into()));
    }
}
