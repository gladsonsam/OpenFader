//! XR18 FW 1.20. A send tap can activate a stored level or a group
//! assignment. Verify the exact displayed participants and both values.
//! Continuous level and pan gestures only compare their link scope.
use super::*;
use anyhow::{anyhow, ensure, Result};
use std::{collections::BTreeMap, time::Instant};

type Check<'a> = dyn Fn(&[StripId]) -> Result<()> + Send + Sync + 'a;
type Expected = BTreeMap<String, ParamValue>;
type ReviewRows = BTreeMap<u16, BTreeMap<String, serde_json::Value>>;
type Feed = std::sync::Mutex<broadcast::Receiver<(Instant, OscMessage)>>;

fn reviewed_rows(expected: &Expected) -> Option<ReviewRows> {
    let ParamValue::Text(text) = expected.get("members")? else {
        return None;
    };
    if text.len() > 2048 {
        return None;
    }
    serde_json::from_str(text).ok()
}

#[derive(Clone, Copy, PartialEq)]
struct Scope {
    linked: bool,
    paired: bool,
    fx_revision: Option<u64>,
}

struct Cell {
    strip: StripId,
    field: String,
    before: ParamValue,
    after: ParamValue,
}

/// The review took too long to act on. Nothing was sent.
#[derive(Debug)]
struct ReviewExpired;

impl std::fmt::Display for ReviewExpired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Mixer too slow to confirm this send")
    }
}

impl std::error::Error for ReviewExpired {}

/// The mixer still has the old values, so the write never arrived.
#[derive(Debug)]
struct WriteLost;

impl std::fmt::Display for WriteLost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Send unconfirmed. Check the mixer. Send did not settle")
    }
}

impl std::error::Error for WriteLost {}

const REVIEW_LIMIT: Duration = Duration::from_millis(1500);
const READ: Duration = Duration::from_secs(2);
/// Reviews of one edit before it is given up.
const REVIEWS: usize = 4;

#[derive(Default)]
struct Preview {
    links: BTreeMap<String, bool>,
    cells: BTreeMap<String, Cell>,
}

fn decode(field: &str, reply: &OscMessage) -> Result<ParamValue> {
    ensure!(
        matches!(
            (generic_send(field)?.1, reply.args.as_slice()),
            ("level", [OscType::Float(_)])
                | ("grpon", [OscType::Int(0..=1)])
                | ("tap", [OscType::Int(_)])
        ),
        "Invalid send readback"
    );
    sync_decode::decode(field, reply)
}

impl Preview {
    /// Read every link and send of this review at the same time.
    async fn read(&self, session: &OscSession) -> Result<Vec<OscMessage>> {
        let paths: Vec<_> = self.links.keys().chain(self.cells.keys()).collect();
        let replies = session.query_all(&paths, READ).await?;
        Ok(replies.into_iter().map(|(_, msg)| msg).collect())
    }

    fn links_match(&self, replies: &[OscMessage]) -> bool {
        self.links
            .values()
            .zip(replies)
            .all(|(linked, msg)| msg.args == [OscType::Int(i32::from(*linked))])
    }

    fn matches_display(&self, expected: &Expected) -> bool {
        // A legacy command has no review snapshot. The live comparison,
        // locks, link checks and subgroup gate still apply.
        if expected.is_empty() {
            return true;
        }
        if !expected.contains_key("members") {
            return expected.iter().all(|(field, value)| {
                self.cells
                    .values()
                    .any(|cell| cell.field == *field && cell.before == *value)
            });
        }
        let Some(rows) = reviewed_rows(expected) else {
            return false;
        };
        rows.values().all(|r| !r.is_empty())
            && rows.values().map(BTreeMap::len).sum::<usize>() == self.cells.len()
            && self.cells.values().all(|cell| {
                rows.get(&cell.strip.0)
                    .and_then(|r| r.get(&cell.field))
                    .is_some_and(|v| match cell.before {
                        ParamValue::Float(n) => v.as_f64().is_some_and(|x| x as f32 == n),
                        ParamValue::Bool(flag) => v.as_bool() == Some(flag),
                        _ => false,
                    })
            })
    }

    fn check_updates(&self, feed: &Feed, sent: bool) -> Result<()> {
        let mut feed = feed.lock().unwrap();
        loop {
            let msg = match feed.try_recv() {
                Ok((_, msg)) => msg,
                Err(broadcast::error::TryRecvError::Empty) => return Ok(()),
                Err(_) => anyhow::bail!("Send updates interrupted"),
            };
            if let Some(cell) = self.cells.get(&msg.addr) {
                let value = decode(&cell.field, &msg)?;
                ensure!(
                    value == cell.before || sent && value == cell.after,
                    "Send changed during edit"
                );
            } else if let Some(linked) = self.links.get(&msg.addr) {
                ensure!(
                    msg.args == [OscType::Int(i32::from(*linked))],
                    "Send links changed"
                );
            } else if matches!(msg.addr.as_str(), "/config/chlink" | "/config/buslink") {
                for (path, linked) in &self.links {
                    let Some(pair) = path.strip_prefix(&msg.addr) else {
                        continue;
                    };
                    let (first, _) = pair
                        .trim_start_matches('/')
                        .split_once('-')
                        .ok_or_else(|| anyhow!("Missing send pair"))?;
                    let index = (first.parse::<usize>()? - 1) / 2;
                    ensure!(
                        msg.args.get(index) == Some(&OscType::Int(i32::from(*linked))),
                        "Send links changed"
                    );
                }
            } else if msg.addr == "/node" {
                if let [OscType::String(node)] = msg.args.as_slice() {
                    ensure!(
                        !node
                            .lines()
                            .filter_map(|line| line.split_whitespace().next())
                            .any(|addr| self.touches(addr)),
                        "Send changed during edit"
                    );
                }
            } else if msg.addr.contains("/mix") && self.touches(&msg.addr) {
                anyhow::bail!("Send changed during edit");
            }
        }
    }

    fn touches(&self, path: &str) -> bool {
        self.links.keys().chain(self.cells.keys()).any(|id| {
            id.strip_prefix(path)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    }

    async fn confirm(&self, session: &OscSession) -> Result<bool> {
        let replies = self.read(session).await?;
        let (links, sends) = replies.split_at(self.links.len());
        let mut ready = true;
        for (cell, reply) in self.cells.values().zip(sends) {
            let actual = decode(&cell.field, reply)?;
            ensure!(
                actual == cell.before || actual == cell.after,
                "Concurrent send edit"
            );
            ready &= actual == cell.after;
        }
        ensure!(self.links_match(links), "Send links changed");
        Ok(ready)
    }
}

impl XAirDriver {
    pub fn send_detents(&self, field: &str) -> Vec<(f32, u16)> {
        if (field == "pan" && self.known_model())
            || (field.ends_with("_pan") && self.send_edit_fields(field).is_some())
        {
            return vec![(mix::PAN_MAX, mix::PAN_INTERVALS)];
        }
        self.send_level_detents(field)
    }

    pub fn send_assignment(
        &self,
        field: &str,
        value: &ParamValue,
        expected: Option<&Expected>,
    ) -> bool {
        if !self
            .send_edit_fields(field)
            .is_some_and(|fields| fields.contains(&"grpon"))
        {
            return false;
        }
        let Some(prefix) = field.strip_suffix("_tap") else {
            return true;
        };
        // Entering OR leaving subgroup mode changes the assignment's
        // meaning. Only a reviewed normal-to-normal tap can use strip access.
        // matches_display verifies every supplied member against fresh OSC
        // before dispatch, so an invented starting tap cannot grant access.
        let group = format!("{prefix}_grpon");
        let subgroup = f64::from(mix::TAP_MAX);
        *value == ParamValue::Float(mix::TAP_MAX as f32)
            || !expected.and_then(reviewed_rows).is_some_and(|rows| {
                !rows.is_empty()
                    && rows.values().all(|row| {
                        row.get(&group).is_some_and(serde_json::Value::is_boolean)
                            && row
                                .get(field)
                                .and_then(serde_json::Value::as_f64)
                                .is_some_and(|tap| {
                                    tap.fract() == 0.0 && (0.0..subgroup).contains(&tap)
                                })
                    })
            })
    }

    /// An empty list advertises topology guards only. Non-empty entries
    /// identify related send leaves whose values must be captured together.
    pub fn send_edit_fields(&self, field: &str) -> Option<&'static [&'static str]> {
        if !self.known_model() || !field.starts_with("send") {
            return None;
        }
        match generic_send(field).ok()? {
            (slot, "tap" | "grpon") if slot <= mix::AUX_SENDS => Some(&["level", "tap", "grpon"]),
            (_, "tap") => Some(&["level", "tap"]),
            (_, "level") | (1 | 3 | 5, "pan") => Some(&[]),
            _ => None,
        }
    }

    /// A send pan has no effect while its two buses are confirmed unlinked.
    pub fn send_pan_inert(&self, field: &str) -> bool {
        let Ok((slot, "pan")) = generic_send(field) else {
            return false;
        };
        slot <= mix::AUX_SENDS
            && self.bus_link_cache.lock().unwrap()[usize::from((slot - 1) / 2)]
                .1
                .is_some_and(|(at, linked)| at.elapsed() <= Duration::from_secs(5) && !linked)
    }

    fn send_scope(&self, strip: StripId, field: &str) -> Result<Scope> {
        let (slot, leaf) = generic_send(field)?;
        let linked = if strip.0 < addrs::INPUT_CHANNELS && leaf != "pan" {
            self.shared_input(strip, field)
                .ok_or_else(|| anyhow!("Input link unconfirmed"))?
        } else {
            false
        };
        let paired = if slot <= mix::AUX_SENDS {
            let pair = usize::from((slot - 1) / 2);
            ensure!(
                self.bus_link_pending.load(Ordering::Acquire) & (1 << pair) == 0,
                "Bus link pending"
            );
            self.bus_link_cache.lock().unwrap()[pair]
                .1
                .filter(|(at, _)| at.elapsed() <= Duration::from_secs(5))
                .map(|(_, linked)| linked)
                .ok_or_else(|| anyhow!("Bus link unconfirmed"))?
        } else {
            false
        };
        ensure!(leaf != "pan" || paired, "Send pan needs a linked bus");
        let fx_revision = (slot > mix::AUX_SENDS)
            .then(|| self.fx_send_revision(slot - mix::AUX_SENDS))
            .transpose()?;
        Ok(Scope {
            linked,
            paired,
            fx_revision,
        })
    }

    pub async fn write_send_edit_checked(
        &self,
        strip: StripId,
        field: &str,
        value: ParamValue,
        expected: &Expected,
        check: &Check<'_>,
    ) -> Result<()> {
        self.write_reviewed_send(strip, field, value, expected, check, None)
            .await
    }

    pub(crate) async fn write_reviewed_send(
        &self,
        strip: StripId,
        field: &str,
        value: ParamValue,
        expected: &Expected,
        check: &Check<'_>,
        batch: Option<&mut crate::mix_copy::TapAdmission<'_>>,
    ) -> Result<()> {
        if batch.is_some() {
            return self
                .review_and_send(strip, field, value, expected, check, batch)
                .await;
        }
        // A slow network can outlast one review, and a bad one can lose the
        // write. Read it all again before anything more is sent.
        let mut review = 1;
        loop {
            let result = self
                .review_and_send(strip, field, value.clone(), expected, check, None)
                .await;
            match result {
                Err(e) if review < REVIEWS && (e.is::<ReviewExpired>() || e.is::<WriteLost>()) => {
                    review += 1;
                }
                result => return result,
            }
        }
    }

    async fn review_and_send(
        &self,
        strip: StripId,
        field: &str,
        value: ParamValue,
        expected: &Expected,
        check: &Check<'_>,
        batch: Option<&mut crate::mix_copy::TapAdmission<'_>>,
    ) -> Result<()> {
        let fields = self
            .send_edit_fields(field)
            .ok_or_else(|| anyhow!("Send control unavailable"))?;
        let (slot, leaf) = generic_send(field)?;
        let (kind, _) = strip_root(strip.0)?;
        check_scope(field, kind, strip.0, true)?;
        ensure!(
            cross_fx_send(strip.0, field).is_none(),
            "FX route proof required"
        );
        let generation = self.connection_generation.load(Ordering::Acquire);
        let current = || {
            ensure!(
                self.known_model()
                    && self.connected.load(Ordering::Acquire)
                    && self.connection_generation.load(Ordering::Acquire) == generation,
                "Mixer changed"
            );
            Ok(())
        };
        if fields.is_empty() {
            let _dispatch = self.bus_dispatch.read().await;
            let scope = self.send_scope(strip, field)?;
            if expected.contains_key("epoch") {
                ensure!(
                    expected.len() == 3
                        && expected.get("linked") == Some(&ParamValue::Bool(scope.linked))
                        && expected.get("paired") == Some(&ParamValue::Bool(scope.paired)),
                    "Send links changed"
                );
                if leaf == "pan" {
                    ensure!(
                        matches!(value, ParamValue::Float(v) if v % 2.0 == 0.0),
                        "Use a native send pan step"
                    );
                }
            } else {
                // Legacy compare-and-set still needs a confirmed stereo bus.
                for (id, wanted) in expected {
                    ensure!(
                        self.driver_get_param(strip, id).await? == *wanted,
                        "Send changed. Reopen the control."
                    );
                }
            }
            return self
                .dispatch_param(
                    strip,
                    field,
                    value,
                    Some(&|members| {
                        current()?;
                        ensure!(
                            self.send_scope(strip, field)? == scope,
                            "Send links changed"
                        );
                        check(members)
                    }),
                    None,
                )
                .await;
        }
        // A tap or subgroup switch is infrequent. Serialize against queued
        // contributions while comparing the review to the ordered OSC feed.
        let _dispatch = self.bus_dispatch.write().await;
        let _routing = if batch.is_some() {
            ensure!(
                slot <= mix::AUX_SENDS && leaf == "tap",
                "Unsupported batch field"
            );
            Some(self.preamp_write.lock().await)
        } else {
            None
        };
        current()?;
        let scope = self.send_scope(strip, field)?;
        self.authorize_send(strip, slot.into(), Some(check))?;
        let session = self.session().await?.as_ref().unwrap().clone();
        let feed = std::sync::Mutex::new(session.subscribe_received_updates());
        let mut preview = Preview::default();
        if strip.0 < addrs::INPUT_CHANNELS {
            preview
                .links
                .insert(assignments::channel_link_address(strip)?.1, scope.linked);
        }
        if slot <= mix::AUX_SENDS {
            let first = (slot - 1) / 2 * 2 + 1;
            preview.links.insert(
                format!("/config/buslink/{first}-{}", first + 1),
                scope.paired,
            );
        } else {
            preview
                .links
                .insert(fx::fx_insert(slot - mix::AUX_SENDS)?, false);
        }
        let mut baseline = BTreeMap::new();
        for member in std::iter::once(strip).chain(scope.linked.then_some(StripId(strip.0 ^ 1))) {
            for send in std::iter::once(slot).chain(scope.paired.then_some(((slot - 1) ^ 1) + 1)) {
                for &name in fields {
                    let id = format!("send{send}_{name}");
                    let path = sync_decode::address(member.0, &id)
                        .ok_or_else(|| anyhow!("Send unavailable"))?;
                    let unread = Cell {
                        strip: member,
                        field: id,
                        before: value.clone(),
                        after: value.clone(),
                    };
                    preview.cells.insert(path, unread);
                }
            }
        }
        let started = Instant::now();
        let replies = preview.read(&session).await?;
        let (links, sends) = replies.split_at(preview.links.len());
        ensure!(
            preview.links_match(links),
            "Send destination or links changed"
        );
        for (cell, reply) in preview.cells.values_mut().zip(sends) {
            let before = decode(&cell.field, reply)?;
            let name = generic_send(&cell.field)?.1;
            ensure!(
                baseline
                    .insert(name.to_string(), before.clone())
                    .is_none_or(|prev| before == prev),
                "Linked sends differ"
            );
            if name != leaf {
                cell.after = before.clone();
            }
            cell.before = before;
        }
        ensure!(
            preview.matches_display(expected),
            "Send changed. Reopen the control."
        );
        ensure!(
            leaf != "grpon" || baseline["tap"] == ParamValue::Float(mix::TAP_MAX as f32),
            "Choose Sub Group before assigning"
        );
        let authorize = |members: &[StripId]| {
            current()?;
            ensure!(
                self.send_scope(strip, field)? == scope,
                "Send links changed"
            );
            check(members)?;
            preview.check_updates(&feed, false)?;
            if started.elapsed() >= REVIEW_LIMIT {
                return Err(ReviewExpired.into());
            }
            Ok(())
        };
        self.authorize_send(strip, slot.into(), Some(&authorize))?;
        if baseline[leaf] == value {
            ensure!(batch.is_none(), "Send changed before batch step");
            return Ok(());
        }
        if let Some(batch) = batch {
            batch.verify().await?;
            self.authorize_send(strip, slot.into(), Some(&authorize))?;
            batch.start(field);
        }
        self.dispatch_param(strip, field, value, Some(&authorize), None)
            .await?;
        let confirmed = async {
            if !preview.confirm(&session).await? {
                tokio::time::sleep(Duration::from_millis(35)).await;
                if !preview.confirm(&session).await? {
                    return Err(WriteLost.into());
                }
            }
            current()?;
            ensure!(
                self.send_scope(strip, field)? == scope,
                "Send links changed"
            );
            self.authorize_send(strip, slot.into(), Some(check))?;
            preview.check_updates(&feed, true)
        }
        .await;
        confirmed.map_err(|e: anyhow::Error| match e.is::<WriteLost>() {
            true => e,
            false => anyhow!("Send unconfirmed. Check the mixer. {e}"),
        })
    }
}
