//! XR18 bus and main PEQ/GEQ/TEQ selector and 31 graphic-EQ bands.
use super::cell_blocks::{block_rows, choices, BlockSpec, Row, TIMEOUT};
use super::*;
use openfader_core::destinations::{DestinationControl, DestinationRange};
use std::{
    sync::atomic::Ordering,
    sync::Arc,
    time::{Duration, Instant},
};

const FIELDS: usize = 32;
pub(super) static SPEC: BlockSpec = BlockSpec {
    cells: FIELDS,
    targets,
    fields,
    address,
    field_id,
    decode,
    encode,
    row,
    noun: "Output EQ",
    unknown: "GEQ",
    output: true,
};

fn targets() -> Vec<(String, String, String)> {
    let mut rows = (1..=6)
        .map(|n| {
            (
                format!("bus/{n:02}"),
                format!("Bus {n}"),
                format!("/bus/{n}"),
            )
        })
        .collect::<Vec<_>>();
    rows.push(("main".into(), "Main LR".into(), "/lr".into()));
    rows
}
fn fields(_: &str) -> usize {
    FIELDS
}
fn address(root: &str, index: usize) -> String {
    if index == 0 {
        format!("{root}/eq/mode")
    } else {
        format!("{root}/geq/{}", fx::GEQ_BANDS[index - 1])
    }
}
fn field_id(index: usize) -> String {
    if index == 0 {
        "eq_mode".into()
    } else {
        format!("geq{index:02}_gain")
    }
}
fn decode(_: &str, index: usize, msg: &OscMessage) -> Option<f32> {
    match (index, msg.args.as_slice()) {
        (0, [OscType::Int(i @ 0..=2)]) => Some(*i as f32),
        (_, [OscType::Float(wire)])
            if index > 0 && wire.is_finite() && (0.0..=1.0).contains(wire) =>
        {
            // The firmware's lin(61) bands are spaced at 0.5 dB.
            Some((wire * 60.0).round() * 0.5 - 15.0)
        }
        _ => None,
    }
}
fn encode(_: &str, index: usize, value: f32) -> anyhow::Result<OscType> {
    Ok(if index == 0 {
        anyhow::ensure!(
            value.is_finite() && value.fract() == 0.0 && (0.0..=2.0).contains(&value),
            "Invalid EQ mode"
        );
        OscType::Int(value as i32)
    } else {
        anyhow::ensure!(
            value.is_finite()
                && (-15.0..=15.0).contains(&value)
                && (value * 2.0 - (value * 2.0).round()).abs() < 1e-4,
            "Graphic EQ gain must use 0.5 dB steps"
        );
        OscType::Float((value + 15.0) / 30.0)
    })
}
fn row(target: &str, _: &str, index: usize) -> Row {
    Row {
        preset: true,
        members: vec![target.to_string()],
        surface: "output_geq",
        description: "Changes processing for this mixer output.",
        label: if index == 0 {
            "EQ mode".into()
        } else {
            format!("{} Hz", fx::GEQ_BANDS[index - 1])
        },
        choices: if index == 0 {
            choices(&["PEQ", "GEQ", "TEQ"])
        } else {
            Vec::new()
        },
        range: (index != 0).then(|| DestinationRange {
            min: -15.0,
            max: 15.0,
            unit: "dB".into(),
            decimals: 1,
            step: Some(0.5),
        }),
    }
}
impl XAirDriver {
    pub(super) async fn read_output_geq_snapshot(
        &self,
        target: &str,
    ) -> anyhow::Result<Vec<DestinationControl>> {
        let (_, _, root) = targets()
            .into_iter()
            .find(|(key, _, _)| key == target)
            .ok_or_else(|| anyhow::anyhow!("Unknown GEQ target"))?;
        let _dispatch = self.bus_dispatch.read().await;
        let _lane = self.output_geq_write.lock().await;
        let generation = self.connection_generation.load(Ordering::Acquire);
        let check = || -> anyhow::Result<()> {
            anyhow::ensure!(
                self.connected.load(Ordering::Acquire)
                    && self.connection_generation.load(Ordering::Acquire) == generation,
                "Output EQ session changed"
            );
            Ok(())
        };
        check()?;
        let session = self.session().await?.as_ref().unwrap().clone();
        check()?;
        let mut values = [0.0; FIELDS];
        let mut receipts = [None; FIELDS];
        for pass in 0..2 {
            for i in 0..FIELDS {
                check()?;
                let (at, reply) = session
                    .query_received_timeout(&address(&root, i), TIMEOUT)
                    .await?;
                check()?;
                let value = decode(&root, i, &reply).ok_or_else(|| {
                    anyhow::anyhow!("Invalid output EQ readback: {}", field_id(i))
                })?;
                if pass == 0 {
                    values[i] = value;
                } else {
                    anyhow::ensure!(
                        values[i] == value,
                        "Output EQ changed during capture: {}",
                        field_id(i)
                    );
                    receipts[i] = Some(at);
                }
            }
        }
        let deadline = Instant::now() + TIMEOUT;
        loop {
            check()?;
            let session_guard = self.session().await?;
            anyhow::ensure!(
                session_guard
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &session)),
                "Output EQ session changed"
            );
            {
                let cache = self.output_geq.lock().unwrap();
                anyhow::ensure!(
                    cache.generation == generation,
                    "Output EQ cache session changed"
                );
                if cache.blocks.get(target).is_some_and(|block| {
                    block.cells.iter().enumerate().all(|(i, cell)| {
                        !cell.pending
                            && cell.value == Some(values[i])
                            && cell
                                .observed
                                .zip(receipts[i])
                                .is_some_and(|(at, receipt)| at >= receipt)
                    })
                }) {
                    check()?;
                    return Ok(block_rows(&SPEC, &cache, generation)
                        .into_iter()
                        .filter(|c| c.target == target)
                        .collect());
                }
            }
            drop(session_guard);
            anyhow::ensure!(
                Instant::now() < deadline,
                "Output EQ changed or readback incomplete during capture"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}
