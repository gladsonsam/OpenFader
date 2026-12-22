//! XR18 1.20 keeps both stored selectors local to each strip. Only the
//! active-bank switch follows the input link and its preamp preference.
use super::*;
mod recall;
use anyhow::{ensure, Result};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;

type Check<'a> = dyn Fn(&[StripId]) -> Result<()> + Send + Sync + 'a;

// A query immediately after dispatch can still return the previous selector.
// Let only that leaf transition from old to wanted. Never repeat the write.
async fn settle_selector(
    session: &OscSession,
    addr: &str,
    old: i32,
    wanted: i32,
    max: i32,
) -> Result<()> {
    for wait in [0, 15, 35] {
        if wait > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
        }
        let value = input::source_selector(&session.query(addr).await?, max)?;
        if value == wanted {
            return Ok(());
        }
        ensure!(value == old, "Input selector changed at {addr}");
    }
    anyhow::bail!("Input selector did not settle at {addr}")
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct InputReview {
    pub route: InputRoute,
    strip: StripId,
    generation: u64,
    revision: u64,
    linked: bool,
    preamp: bool,
    peer: InputRoute,
    peer_revision: u64,
}

impl InputReview {
    fn coupled(self, target: &str) -> bool {
        target == "bank" && self.linked && self.preamp
    }

    fn members(self, target: &str) -> Vec<StripId> {
        let mut members = vec![self.strip];
        if self.coupled(target) {
            members.push(StripId(self.strip.0 ^ 1));
        }
        members
    }

    pub fn guard(self, target: &str) -> Value {
        let mut guard = json!({
            "strip": self.strip.0, "generation": self.generation,
            "revision": self.revision, "linked": self.linked, "preamp": self.preamp,
            "analog": self.route.analog, "usb": self.route.usb, "bank": self.route.bank,
            "members": self.members(target).iter().map(|s| s.0).collect::<Vec<_>>(),
        });
        if self.coupled(target) {
            guard["peer"] = json!({
                "strip": self.strip.0 ^ 1, "revision": self.peer_revision,
                "analog": self.peer.analog, "usb": self.peer.usb, "bank": self.peer.bank,
            });
        }
        if matches!(target, "usb" | "analog") {
            guard["active"] = json!(self.route.bank == i32::from(target == "usb"));
        }
        guard
    }
}

impl XAirDriver {
    pub async fn input_bank_link_enabled(&self) -> Result<bool> {
        let session = self.session().await?.as_ref().unwrap().clone();
        let mode = session.query("/config/linkcfg/preamp").await?;
        Ok(input::source_selector(&mode, 1)? == 1)
    }

    /// Take both sides together. A selector's own review does not depend on
    /// an unrelated edit on the other channel. A coupled switch needs both.
    pub async fn input_pair_review(&self, first: StripId) -> Result<[InputReview; 2]> {
        ensure!(
            self.known_model() && first.0 < addrs::INPUT_CHANNELS && first.0.is_multiple_of(2),
            "Invalid input pair"
        );
        let strips = [first, StripId(first.0 + 1)];
        let generation = self.connection_generation.load(Ordering::Acquire);
        let revisions =
            || strips.map(|s| self.preamp_scope.routes[usize::from(s.0)].load(Ordering::Acquire));
        let before = revisions();
        let (a, b, linked) = tokio::try_join!(
            self.input_route(strips[0]),
            self.input_route(strips[1]),
            self.read_stereo_link(first),
        )?;
        let preamp = linked && self.input_bank_link_enabled().await?;
        ensure!(
            self.known_model()
                && self.connected.load(Ordering::Acquire)
                && generation == self.connection_generation.load(Ordering::Acquire)
                && revisions() == before,
            "Input routing changed while reading"
        );
        let routes = [a, b];
        Ok([0, 1].map(|i| InputReview {
            strip: strips[i],
            generation,
            revision: before[i],
            linked,
            preamp,
            route: routes[i],
            peer: routes[1 - i],
            peer_revision: before[1 - i],
        }))
    }

    pub async fn input_review(&self, strip: StripId) -> Result<InputReview> {
        let pair = self.input_pair_review(StripId(strip.0 & !1)).await?;
        Ok(pair[usize::from(strip.0 % 2)])
    }

    // Preserve the access and lock boundary for other listeners of any
    // physical source entering or leaving the active path. Editing a dormant
    // selector changes no preamp or other channel.
    async fn route_listeners(&self, physical: &[i32], members: &mut Vec<StripId>) -> Result<()> {
        if physical.is_empty() {
            return Ok(());
        }
        let mut first = Vec::new();
        for pass in 0..2 {
            for s in (0..addrs::INPUT_CHANNELS).step_by(2) {
                let (a, b) = tokio::try_join!(
                    self.active_source(StripId(s)),
                    self.active_source(StripId(s + 1))
                )?;
                for (ch, source) in [(s, a), (s + 1, b)] {
                    if pass == 0 {
                        if source.mode == 0
                            && physical.contains(&source.index)
                            && !members.contains(&StripId(ch))
                        {
                            members.push(StripId(ch));
                        }
                        first.push(source);
                    } else {
                        ensure!(
                            first[usize::from(ch)] == source,
                            "Shared input route changed"
                        );
                    }
                }
            }
        }
        if physical.iter().any(|n| (16..=17).contains(n)) {
            members.push(StripId(35));
        }
        Ok(())
    }

    pub async fn write_input_review(
        &self,
        strip: StripId,
        target: &str,
        desired: InputRoute,
        guard: &Value,
        check: &Check<'_>,
    ) -> Result<()> {
        ensure!(
            target == "analog" || self.usb_audio(),
            "This mixer has no USB audio"
        );
        let _dispatch = self.bus_dispatch.read().await;
        let _preamp = self.preamp_write.lock().await;
        let before = self.input_review(strip).await?;
        ensure!(
            *guard == before.guard(target) || *guard == before.guard("bank"),
            "Input routing changed. Choose the source again."
        );
        let ch = self.check_channel(strip.0)?;
        let mut next = before.route;
        let (addr, old, value, max) = match target {
            "analog" if (0..=18).contains(&desired.analog) => {
                next.analog = desired.analog;
                (
                    format!("/ch/{ch:02}/config/insrc"),
                    before.route.analog,
                    desired.analog,
                    18,
                )
            }
            "usb" if (0..=17).contains(&desired.usb) => {
                next.usb = desired.usb;
                (input::config_rtnsrc(ch), before.route.usb, desired.usb, 17)
            }
            "bank" if (0..=1).contains(&desired.bank) => {
                next.bank = desired.bank;
                (
                    format!("/ch/{ch:02}/preamp/rtnsw"),
                    before.route.bank,
                    desired.bank,
                    1,
                )
            }
            _ => anyhow::bail!("Invalid input selector"),
        };
        ensure!(next == desired, "Only one selector can change");
        let mut members = before.members(target);
        check(&members)?;
        let mut peer = before.peer;
        if before.coupled(target) {
            ensure!(
                peer.bank == before.route.bank,
                "Linked input banks disagree"
            );
            peer.bank = desired.bank;
        }
        if next == before.route {
            return Ok(());
        }

        let revision = self.preamp_scope.changes.load(Ordering::Acquire);
        let mut physical = Vec::new();
        for (old, new) in [(before.route, next), (before.peer, peer)] {
            if old != new && (old.bank != new.bank || old.analog != new.analog) {
                for route in [old, new] {
                    if route.bank == 0 && route.analog < 18 {
                        physical.push(route.analog);
                    }
                }
            }
        }
        self.route_listeners(&physical, &mut members).await?;
        check(&members)?;
        let session = self.session().await?.as_ref().unwrap().clone();
        ensure!(
            self.input_review(strip).await? == before,
            "Input route or link changed"
        );
        let current = || {
            ensure!(
                self.known_model()
                    && self.connected.load(Ordering::Acquire)
                    && self.connection_generation.load(Ordering::Acquire) == before.generation,
                "Input routing session changed"
            );
            check(&members)
        };
        session
            .send_checked(&addr, vec![OscType::Int(value)], &|| {
                current()?;
                ensure!(
                    self.preamp_scope.changes.load(Ordering::Acquire) == revision,
                    "Input routes changed"
                );
                Ok(())
            })
            .await?;
        self.preamp_routes_changed();
        let confirmed = async {
            settle_selector(&session, &addr, old, value, max).await?;
            let other = strip.0 ^ 1;
            if before.coupled(target) {
                let path = format!("/ch/{:02}/preamp/rtnsw", other + 1);
                settle_selector(&session, &path, old, value, max).await?;
            }
            // The ordered receive loop advances once per changed selector,
            // including solicited replies. Allow it to consume our reads
            // before checking both routes. A reversal adds another revision.
            let expected = InputReview {
                route: next,
                peer,
                revision: before.revision.wrapping_add(1),
                peer_revision: before
                    .peer_revision
                    .wrapping_add(u64::from(before.coupled(target))),
                ..before
            };
            for _ in 0..8 {
                let seen = |ch| self.preamp_scope.routes[usize::from(ch)].load(Ordering::Acquire);
                if seen(strip.0) != before.revision
                    && (!before.coupled(target) || seen(other) != before.peer_revision)
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(2)).await;
            }
            current()?;
            ensure!(
                self.input_review(strip).await? == expected,
                "Input selector or link disagrees"
            );
            current()
        }
        .await;
        confirmed.map_err(|e| anyhow::anyhow!("Source unconfirmed. Check the mixer. {e}"))
    }
}
