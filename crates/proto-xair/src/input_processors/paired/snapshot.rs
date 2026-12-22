//! The mixer can link the detector while keeping each sidechain independent.
//! Each selection therefore has two complete records and a field-by-field
//! description of what a single write can change.
use super::*;

pub(super) struct Pair {
    pub sides: [Capture; 2],
    pub witnesses: Witnesses,
}

impl Scope<'_> {
    pub async fn capture(
        &self,
        driver: &XAirDriver,
        session: &OscSession,
        generation: u64,
    ) -> Result<Pair> {
        let witnesses = self.sample(driver, session, generation).await?;
        let (selected, peer) = tokio::try_join!(
            driver.capture_processor(session, generation, &self.layouts[0], true),
            driver.capture_processor(session, generation, &self.layouts[1], true),
        )?;
        let pair = Pair {
            sides: [selected, peer],
            witnesses,
        };
        self.recheck(driver, generation, &pair)?;
        Ok(pair)
    }

    pub fn recheck(&self, driver: &XAirDriver, generation: u64, pair: &Pair) -> Result<()> {
        self.current(driver, generation, &pair.witnesses)?;
        for (layout, side) in self.layouts.iter().zip(&pair.sides) {
            ensure!(
                driver.processor_stamp(generation, layout, None)? == side.stamp,
                "Input pair changed during readback."
            );
        }
        Ok(())
    }

    pub fn snapshot(&self, pair: &Pair) -> Result<Value> {
        let [selected, peer] = &pair.sides;
        for (i, (id, _)) in self.layouts[0].fields.iter().enumerate() {
            ensure!(
                !pair.witnesses.shared.contains(id) || selected.values[i] == peer.values[i],
                "Linked processor settings differ. Check both inputs."
            );
        }
        let mut snapshot = selected.snapshot.clone();
        snapshot["pair"] = json!({
            "ch": self.layouts[1].strip.0,
            "rows": peer.snapshot["rows"],
            "shared": pair.witnesses.shared,
            "identity":pair.witnesses.state,
        });
        Ok(snapshot)
    }

    /// Tolerate a first preimage, but never a foreign value, revision,
    /// source change, or a peer which changes during an independent edit.
    pub fn settled(
        &self,
        driver: &XAirDriver,
        before: &Pair,
        after: &Pair,
        index: usize,
        requested: &ParamValue,
    ) -> Result<bool> {
        let (id, _) = self.layouts[0].fields[index];
        ensure!(
            before.witnesses == after.witnesses,
            "Link policy or input source changed."
        );
        let mut settled = true;
        for (i, (old, new)) in before.sides.iter().zip(&after.sides).enumerate() {
            if old.stamp == new.stamp && old.values == new.values {
                if i == 0 || before.witnesses.shared.contains(id) {
                    settled = false;
                }
                continue;
            }
            let mut wanted = old.stamp.clone();
            wanted.1[index] += 1;
            ensure!(
                (i == 0 || before.witnesses.shared.contains(id))
                    && wanted == new.stamp
                    && matches_request(driver, id, &new.values[index], requested)
                    && old
                        .values
                        .iter()
                        .zip(&new.values)
                        .enumerate()
                        .all(|(j, (a, b))| j == index || a == b),
                "Processing changed. Check both inputs."
            );
        }
        Ok(settled)
    }

    pub async fn receipts(&self, session: &OscSession, index: usize) -> Result<Vec<ParamUpdate>> {
        let (left, right) = tokio::try_join!(
            self.layouts[0].receipt(session, index),
            self.layouts[1].receipt(session, index)
        )?;
        Ok(vec![left, right])
    }
}

impl Layout<'_> {
    pub(in super::super) async fn receipt(
        &self,
        session: &OscSession,
        index: usize,
    ) -> Result<ParamUpdate> {
        let (id, addr) = &self.fields[index];
        let (received_at, msg) = session.query_received_timeout(addr, WAIT).await?;
        ensure!(
            msg.addr == *addr && msg.args.len() == 1,
            "Missing processor readback."
        );
        let value = parse_inbound(&msg)
            .into_iter()
            .find(|(ch, name, _)| *ch == self.strip.0 && name == id)
            .map(|(_, _, value)| value)
            .context("Invalid processor readback.")?;
        validate_position(id, &value)?;
        Ok(ParamUpdate {
            strip: self.strip,
            param: (*id).to_owned(),
            received_at,
            value,
        })
    }
}
