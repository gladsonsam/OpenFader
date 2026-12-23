//! The strips that hold an effect of the rack, by their insert settings.
use crate::{
    addrs,
    mapping::{mapping, strict_bool, strict_int},
    X32Driver, QUERY_TIMEOUT,
};
use anyhow::{ensure, Context};
use openfader_core::{
    destinations::DestinationControl,
    effect_inserts::{Insert, Point, Rack},
    StripId,
};
use openfader_transport::OscSession;
use rosc::{OscMessage, OscType};
use std::{collections::HashMap, sync::Arc, time::Instant};

const ON: &str = "/on";
const EFFECT: &str = "/sel";

/// `insert/sel` counts OFF, then the left and right side of each effect. The
/// aux connections behind them are no effects.
fn slot_of(choice: i32) -> Option<u8> {
    let sides = 2 * i32::from(crate::fx::FX_SLOTS);
    (1..=sides)
        .contains(&choice)
        .then(|| (choice as u8).div_ceil(2))
}

/// Every strip with an insert point.
pub(crate) fn points() -> Vec<Point> {
    (0..addrs::X32_STRIPS)
        .filter_map(|index| {
            let switch = mapping(StripId(index as u16), "insert_on").ok()?.path;
            let family = addrs::X32_TOPOLOGY.iter().find(|f| f.contains(index))?;
            let name = match family.count {
                1 => family.label.to_string(),
                _ => format!("{} {}", family.name_prefix, index - family.first + 1),
            };
            Some(Point {
                strip: openfader_core::strip_key_for_index(&addrs::X32_TOPOLOGY, index)?,
                name,
                switch,
            })
        })
        .collect()
}

fn effect_path(switch: &str) -> anyhow::Result<String> {
    let root = switch.strip_suffix(ON).context("x32: no insert switch")?;
    Ok(format!("{root}{EFFECT}"))
}

pub(crate) struct InsertRack(pub(crate) Arc<OscSession>);

impl Rack for InsertRack {
    async fn read(&self, point: &Point) -> anyhow::Result<Insert> {
        let effect = effect_path(&point.switch)?;
        let (on, choice) = futures::try_join!(
            self.0.query_timeout(&point.switch, QUERY_TIMEOUT),
            self.0.query_timeout(&effect, QUERY_TIMEOUT)
        )?;
        Ok(Insert {
            on: strict_bool(&on)?,
            slot: slot_of(strict_int(&choice)?),
        })
    }

    async fn switch(
        &self,
        point: &Point,
        on: bool,
        admit: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let value = vec![OscType::Int(on.into())];
        self.0.send_checked(&point.switch, value, admit).await
    }
}

impl X32Driver {
    /// Follow what the mixer reports by itself.
    pub(crate) fn note_inserts(&self) -> impl Fn(Instant, &OscMessage) + Send + 'static {
        let inserts = self.inserts.clone();
        let mut known = HashMap::new();
        for (index, point) in points().into_iter().enumerate() {
            if let Ok(effect) = effect_path(&point.switch) {
                known.insert(effect, (index, false));
            }
            known.insert(point.switch, (index, true));
        }
        move |at, msg| match known.get(&msg.addr) {
            Some((index, true)) => {
                if let Ok(on) = strict_bool(msg) {
                    inserts.note(*index, None, Some(on), at);
                }
            }
            Some((index, false)) => {
                if let Ok(choice) = strict_int(msg) {
                    inserts.note(*index, Some(slot_of(choice)), None, at);
                }
            }
            None => {}
        }
    }

    pub(crate) async fn write_effect_insert(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[DestinationControl],
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<DestinationControl> {
        ensure!(
            control == openfader_core::effect_inserts::CONTROL,
            "x32: unknown effect control {control:?}"
        );
        let session = self.session()?;
        let _guard = self.writes.read().await;
        self.ensure_current(&session)?;
        let rack = InsertRack(session);
        self.inserts
            .write(&rack, target, value, expected, snapshot, check)
            .await
    }
}
