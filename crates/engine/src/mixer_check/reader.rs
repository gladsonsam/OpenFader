//! The only way the check reaches a mixer.
//!
//! The driver is private to this file and can only be opened through its
//! read-only connection. The check itself has no function that writes.
use super::Busy;
use crate::drivers::{DynDriver, RegisteredDriver};
use openfader_core::{
    params::ParamDef, MeterFrame, MixerIdentity, ParamValue, StripFamily, StripId,
};
use openfader_transport::read_only::{with_answers, Answer, Traffic};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::broadcast::Receiver;

pub(super) struct ReadOnlyMixer {
    driver: Arc<dyn DynDriver>,
    traffic: Arc<Traffic>,
}

/// The model of a mixer that the driver does not accept.
pub(super) async fn model_at(row: &RegisteredDriver, addr: &str) -> Option<String> {
    let ip = match addr.parse::<SocketAddr>() {
        Ok(peer) => peer.ip(),
        Err(_) => addr.parse::<IpAddr>().ok()?,
    };
    let found = row.driver.identify(ip, Duration::from_secs(1)).await?;
    Some(found.model)
}

/// One setting the driver says this mixer has.
pub(super) struct Setting {
    pub(super) strip: u16,
    pub(super) family: usize,
    pub(super) def: ParamDef,
}

/// End a connection that was not opened completely.
pub(super) async fn give_up(row: &RegisteredDriver) {
    let _ = row.driver.disconnect().await;
}

impl ReadOnlyMixer {
    /// Its reads wait while `busy` is true.
    pub(super) async fn open(
        row: &RegisteredDriver,
        addr: &str,
        busy: Busy,
    ) -> anyhow::Result<Self> {
        let driver = row.driver.clone();
        anyhow::ensure!(driver.can_be_checked(), "This mixer cannot be checked yet");
        let traffic = driver.connect_read_only(addr).await?;
        traffic.give_way_to(busy);
        Ok(Self { driver, traffic })
    }

    pub(super) async fn close(self) {
        let _ = self.driver.disconnect().await;
    }

    pub(super) fn traffic(&self) -> &Traffic {
        &self.traffic
    }

    pub(super) fn identity(&self) -> Option<MixerIdentity> {
        self.driver.session_identity()
    }

    pub(super) fn families(&self) -> Vec<StripFamily> {
        self.driver.topology()
    }

    /// Reads to prepare at once. The connection lets only a few out.
    pub(super) fn window(&self) -> usize {
        self.driver.load_inflight().clamp(1, 16)
    }

    pub(super) fn silent_for(&self) -> Duration {
        self.driver.silent_for()
    }

    /// Every setting of every strip, with the range for that strip.
    pub(super) fn settings(&self, row: &RegisteredDriver) -> Vec<Setting> {
        let mut registry = row.param_registry();
        for (id, kinds) in self.driver.scope_restrictions() {
            registry.restrict_scopes(id, kinds);
        }
        let limited: HashMap<_, _> = self
            .driver
            .capabilities()
            .iter()
            .filter_map(|id| Some((*id, self.driver.param_applicable_strips(id)?)))
            .collect();
        let mut settings = Vec::new();
        for (index, family) in self.families().iter().enumerate() {
            for strip in family.first..family.first + family.count {
                let strip = strip as u16;
                for id in self.driver.capabilities() {
                    // It comes with the meters, and nothing can ask for it.
                    if self.driver.automix_gain_param() == Some(*id) {
                        continue;
                    }
                    let Some(def) = registry.find(id) else {
                        continue;
                    };
                    let has = self.driver.param_applies_at(def, family, StripId(strip))
                        && limited.get(id).is_none_or(|strips| strips.contains(&strip));
                    if !has {
                        continue;
                    }
                    let mut def = *def;
                    let ranges = self.driver.param_kind_ranges();
                    if let Some(range) =
                        ranges.iter().find(|r| r.id == *id && r.kind == family.kind)
                    {
                        (def.min, def.max) = (range.min, range.max);
                    }
                    settings.push(Setting {
                        strip,
                        family: index,
                        def,
                    });
                }
            }
        }
        settings
    }

    pub(super) async fn read(
        &self,
        setting: &Setting,
    ) -> (anyhow::Result<ParamValue>, Vec<Answer>) {
        with_answers(
            self.driver
                .get_param(StripId(setting.strip), setting.def.id),
        )
        .await
    }

    /// False when the setting has no meaning beside the present ones, such as
    /// the knob of an effect that is not loaded.
    pub(super) async fn in_use(&self, setting: &Setting) -> bool {
        self.driver
            .capture_param_applicable(StripId(setting.strip), setting.def.id)
            .await
            .unwrap_or(true)
    }

    /// Mute groups that answered, and how many there should be.
    pub(super) async fn mute_groups(&self) -> (usize, usize) {
        let count = self.driver.mute_group_count();
        let mut found = 0;
        for group in 0..count {
            found += usize::from(self.driver.get_mute_group(group).await.is_ok());
        }
        (found, count.into())
    }

    /// Effect slots that answered, and how many there should be.
    pub(super) async fn effects(&self) -> (usize, usize) {
        let count = self.driver.fx_slot_count();
        let mut found = 0;
        for slot in 1..=count as u8 {
            found += usize::from(self.driver.fx_type_index(slot).await.is_some());
        }
        (found, count)
    }

    /// Meters arrive while the receiver is held. Without a stream there are
    /// none, and the check reports that.
    pub(super) async fn start_meters(&self) -> Option<Receiver<MeterFrame>> {
        if !self.driver.wants_meter_subscribe() {
            return None;
        }
        self.driver.subscribe_meters().await.ok()
    }

    pub(super) fn last_meters(&self) -> Option<Instant> {
        self.driver.telemetry_timestamps()?.0
    }
}
