use super::prefs::{confirm, parse, pref_row, Pending, TIMEOUT};
use super::*;
use openfader_core::destinations::DestinationControl;
use std::sync::atomic::Ordering;

pub(super) const ADDRESS: &str = "/-prefs/midiconfig";
/// The mask is seven independent bits.
pub(super) const MAX: i32 = 127;
const IDS: [(&str, &str); 7] = [
    ("din_rx", "DIN Rx"),
    ("din_tx", "DIN Tx"),
    ("din_osc", "DIN X-OSC"),
    ("usb_rx", "USB Rx"),
    ("usb_tx", "USB Tx"),
    ("usb_osc", "USB/OSC"),
    ("pass_thru", "USB-DIN Pass Thru"),
];

/// The first rows belong to the DIN sockets, which every model has.
const DIN_ROWS: usize = 3;

struct Failure<'a> {
    driver: &'a XAirDriver,
    generation: u64,
    success: bool,
}
impl Drop for Failure<'_> {
    fn drop(&mut self) {
        if !self.success {
            super::prefs::invalidate(&self.driver.midi_setup, self.generation);
        }
    }
}
impl XAirDriver {
    /// USB MIDI needs the port that connects to a computer. A model with only a
    /// USB stick port still answers for all seven bits.
    fn midi_rows(&self) -> &'static [(&'static str, &'static str)] {
        if self.usb_audio() {
            &IDS
        } else {
            &IDS[..DIN_ROWS]
        }
    }

    pub(super) fn midi_setup_controls(&self) -> Vec<DestinationControl> {
        let Some((generation, c, members)) = self.pref_rows(&self.midi_setup) else {
            return vec![];
        };
        self.midi_rows()
            .iter()
            .enumerate()
            .map(|(bit, (id, label))| {
                pref_row(
                    &c,
                    generation,
                    members.clone(),
                    "midi_setup",
                    "MIDI setup",
                    "midi_setup",
                    "MIDI configuration.",
                    id,
                    label,
                    &["Off", "On"],
                    |v| ((v >> bit) & 1) as f32,
                )
            })
            .collect()
    }

    pub(super) async fn set_midi_setup_checked(
        &self,
        id: &str,
        value: f32,
        expected: f32,
        snapshot: &[DestinationControl],
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<DestinationControl> {
        let bit = self.midi_rows().iter().position(|(x, _)| *x == id);
        anyhow::ensure!(
            bit.is_some() && (value == 0.0 || value == 1.0),
            "Invalid MIDI setup control or value"
        );
        let bit = bit.unwrap();
        let generation = self.connection_generation.load(Ordering::Acquire);
        let _lane = self.midi_setup_write.lock().await;
        let _dispatch = self.bus_dispatch.write().await;
        let _preamp = self.preamp_write.lock().await;
        let valid = || {
            self.connected.load(Ordering::Acquire)
                && self.connection_generation.load(Ordering::Acquire) == generation
                && check()
        };
        anyhow::ensure!(
            valid()
                && snapshot.len() == self.midi_rows().len()
                && self.midi_setup_controls() == snapshot
                && snapshot.iter().all(|r| r
                    .current
                    .as_ref()
                    .is_some_and(|v| v.verified && (v.value == 0.0 || v.value == 1.0)))
                && snapshot[bit]
                    .current
                    .as_ref()
                    .is_some_and(|v| v.verified && v.value == expected),
            "MIDI setup state or access changed"
        );
        let mut failure = Failure {
            driver: self,
            generation,
            success: false,
        };
        let old = {
            let c = self.midi_setup.lock().unwrap();
            c.value
                .ok_or_else(|| anyhow::anyhow!("MIDI setup mask unknown"))?
        };
        let desired = (old & !(1 << bit)) | ((value as i32) << bit);
        let session = self
            .session()
            .await?
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("MIDI setup session unavailable"))?
            .clone();
        anyhow::ensure!(valid(), "MIDI setup session changed");
        // OSC has no atomic compare-and-swap against other clients.
        let reply = session.query_timeout(ADDRESS, TIMEOUT).await?;
        anyhow::ensure!(
            valid()
                && parse(&reply, ADDRESS, MAX) == Some(old)
                && self.midi_setup_controls() == snapshot,
            "MIDI setup state or access changed"
        );
        {
            let mut c = self.midi_setup.lock().unwrap();
            anyhow::ensure!(
                c.admits(generation, snapshot[0].revision, old),
                "MIDI setup state changed"
            );
            c.pending = true;
            c.invalidate();
        }
        let mut pending = Pending {
            cache: &self.midi_setup,
            generation,
            confirmed: false,
        };
        let guard = self.session().await?;
        anyhow::ensure!(
            valid()
                && guard
                    .as_ref()
                    .is_some_and(|s| std::sync::Arc::ptr_eq(s, &session)),
            "MIDI setup session changed"
        );
        session
            .send_checked(ADDRESS, vec![OscType::Int(desired)], &|| {
                anyhow::ensure!(valid(), "MIDI setup access or session changed");
                Ok(())
            })
            .await?;
        drop(guard);
        let (received_at, reply) = session.query_received_timeout(ADDRESS, TIMEOUT).await?;
        anyhow::ensure!(
            valid() && parse(&reply, ADDRESS, MAX) == Some(desired),
            "MIDI setup result uncertain"
        );
        confirm(
            &self.midi_setup,
            generation,
            desired,
            received_at,
            "MIDI setup",
        )?;
        pending.confirmed = true;
        if !valid() {
            pending.confirmed = false;
            anyhow::bail!("MIDI setup result uncertain");
        }
        drop(pending);
        let result = self
            .midi_setup_controls()
            .into_iter()
            .find(|r| r.id == id)
            .filter(|r| {
                r.current
                    .as_ref()
                    .is_some_and(|v| v.verified && v.value == value)
            })
            .ok_or_else(|| anyhow::anyhow!("MIDI setup result unavailable"))?;
        anyhow::ensure!(valid(), "MIDI setup result uncertain");
        failure.success = true;
        Ok(result)
    }
}
