//! XR18 shared automix group enable and lock settings.
use super::cell_blocks::{choices, observe, BlockSpec, Row, TIMEOUT};
use super::*;
use std::{sync::atomic::Ordering, time::Instant};

pub(super) static SPEC: BlockSpec = BlockSpec {
    cells: 4,
    targets,
    fields,
    address,
    field_id,
    decode,
    encode,
    row,
    noun: "Automix settings",
    unknown: "automix",
    output: false,
};

fn targets() -> Vec<(String, String, String)> {
    vec![("automix".into(), "Automix".into(), "".into())]
}
fn fields(_: &str) -> usize {
    4
}
fn address(_: &str, index: usize) -> String {
    [
        "/config/amixenable/X",
        "/config/amixenable/Y",
        "/config/amixlock/X",
        "/config/amixlock/Y",
    ][index]
        .into()
}
fn field_id(index: usize) -> String {
    ["enable_x", "enable_y", "lock_x", "lock_y"][index].into()
}
fn decode(_: &str, _: usize, msg: &OscMessage) -> Option<f32> {
    match msg.args.as_slice() {
        [OscType::Int(i @ 0..=1)] => Some(*i as f32),
        _ => None,
    }
}
fn encode(_: &str, _: usize, value: f32) -> anyhow::Result<OscType> {
    anyhow::ensure!(
        value.is_finite() && value.fract() == 0.0 && (0.0..=1.0).contains(&value),
        "Invalid automix setting"
    );
    Ok(OscType::Int(value as i32))
}
fn row(_: &str, _: &str, index: usize) -> Row {
    Row {
        preset: false,
        members: vec![],
        surface: "automix_settings",
        description: "Changes a shared mixer automix group.",
        label: [
            "Group X enabled",
            "Group Y enabled",
            "Group X locked",
            "Group Y locked",
        ][index]
            .into(),
        choices: choices(&["Off", "On"]),
        range: None,
    }
}
impl XAirDriver {
    pub(super) async fn read_automix_snapshot(&self) -> anyhow::Result<[bool; 4]> {
        let _lane = self.automix_settings_write.lock().await;
        let generation = self.connection_generation.load(Ordering::Acquire);
        let session = self.session().await?.as_ref().unwrap().clone();
        let mut values = [false; 4];
        for pass in 0..2 {
            for (i, value) in values.iter_mut().enumerate() {
                anyhow::ensure!(
                    self.connection_generation.load(Ordering::Acquire) == generation,
                    "Automix session changed"
                );
                let reply = session.query_timeout(&address("", i), TIMEOUT).await?;
                let v = decode("", i, &reply)
                    .ok_or_else(|| anyhow::anyhow!("Automix setting unavailable"))?
                    == 1.0;
                if pass == 0 {
                    *value = v;
                } else {
                    anyhow::ensure!(*value == v, "Automix settings changed during capture");
                }
                observe(
                    &SPEC,
                    &self.automix_settings,
                    generation,
                    Instant::now(),
                    &reply,
                );
            }
        }
        anyhow::ensure!(
            self.connection_generation.load(Ordering::Acquire) == generation,
            "Automix session changed"
        );
        Ok(values)
    }
}
