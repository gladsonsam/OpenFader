//! Mutes and levels of several inputs, one after another as they were
//! reviewed. All of them are read again before and after each change.
use super::*;
use openfader_core::layer_action::{Check, Control, Readback, SceneInput, Setting, State, Step};

/// How far a saved level may lie from a step of the fader, in steps.
pub(super) const OFF_STEP: f32 = 0.01;
/// Nearer pans count as the same.
const SAME_PAN: f32 = 0.11;

/// The levels that a key can set, in dB. Off is always there too.
const LEVELS: [f32; 10] = [-60., -40., -30., -20., -15., -12., -10., -6., -3., 0.];

pub(in crate::drivers) fn is_input<D: DynDriver + ?Sized>(drv: &D, strip: StripId) -> bool {
    drv.topology().iter().any(|family| {
        family.contains(usize::from(strip.0))
            && matches!(family.kind, StripKind::In | StripKind::Ret)
    })
}

/// Positions that the mixer has, never louder than their round number.
pub(in crate::drivers) fn levels<D: GroupedInputs>(drv: &D, strip: StripId) -> Vec<Number> {
    if !is_input(drv, strip) {
        return Vec::new();
    }
    let position = |db: f32| {
        let position = drv.level_position(db).ok()?;
        Some(match drv.level_steps().map(f32::from) {
            Some(steps) => (position * steps).floor() / steps,
            None => position,
        })
    };
    let audible = LEVELS.into_iter().filter_map(position);
    std::iter::once(0.)
        .chain(audible)
        .filter_map(|value| number(drv, value).ok())
        .collect()
}

/// The level as the mixer means it, without the tiny error of its number.
fn clean_level<D: GroupedInputs>(drv: &D, value: f32) -> Result<Number> {
    let value = match drv.level_steps().map(f32::from) {
        Some(steps) => (value * steps).round() / steps,
        None => drv.level_position((drv.level_db(value)? * 100.).round() / 100.)?,
    };
    number(drv, value)
}

fn clean_pan(value: f32) -> Result<Number> {
    ensure!((-100. ..=100.).contains(&value), "Could not read a pan");
    // Adding zero takes the sign from a rounded -0.
    let value = (value * 10.).round() / 10. + 0.;
    let label = match value {
        v if v < 0. => format!("L {}", -v),
        v if v > 0. => format!("R {v}"),
        _ => "C".to_owned(),
    };
    Ok(Number { value, label })
}

/// A saved value of a scene, only where this mixer can have exactly that.
pub(in crate::drivers) fn saved<D: GroupedInputs>(
    drv: &D,
    field: Control,
    value: f32,
) -> Option<Number> {
    match field {
        Control::Fader => {
            openfader_core::validate_fader(value).ok()?;
            let steps = drv.level_steps().map(|steps| value * f32::from(steps));
            if steps.is_some_and(|at| (at - at.round()).abs() > OFF_STEP) {
                return None;
            }
            clean_level(drv, value).ok()
        }
        Control::Pan => clean_pan(value).ok(),
        Control::Mute => None,
    }
}

/// An unlinked input. Its name and source are compared apart from this.
pub(in crate::drivers) fn scene_input() -> SceneInput {
    SceneInput {
        pair: None,
        selectors: BTreeMap::new(),
    }
}

async fn setting<D: GroupedInputs>(drv: &D, strip: StripId, field: Control) -> Result<Setting> {
    Ok(match field {
        Control::Mute => Setting::Mute(flag(drv, strip, "mute").await?),
        Control::Fader => Setting::Fader(clean_level(drv, level(drv, strip).await?)?),
        Control::Pan => match drv.get_param(strip, "pan").await? {
            ParamValue::Float(value) => Setting::Pan(clean_pan(value)?),
            _ => anyhow::bail!("Could not read a pan"),
        },
    })
}

/// A level also matters for a mute, and the other way round.
fn beside(field: Control) -> Control {
    match field {
        Control::Mute => Control::Fader,
        Control::Fader | Control::Pan => Control::Mute,
    }
}

async fn read<D: GroupedInputs>(drv: &D, strip: StripId, field: Control) -> Result<Readback> {
    let received = Instant::now();
    let (alone, name, source, setting, companion) = tokio::try_join!(
        alone(drv, strip),
        text(drv, strip, "name"),
        source_name(drv, drv.sourced(), strip),
        setting(drv, strip, field),
        setting(drv, strip, beside(field)),
    )?;
    ensure!(alone, "Select unlinked inputs");
    Ok(Readback {
        state: State {
            setting,
            companion: Some(companion),
            name,
            source,
            identity: Value::Null,
        },
        received,
    })
}

fn agrees<D: GroupedInputs>(drv: &D, a: &Setting, b: &Setting) -> bool {
    match (a, b) {
        (Setting::Fader(a), Setting::Fader(b)) => same_level(drv, a.value, b.value),
        (Setting::Pan(a), Setting::Pan(b)) => (a.value - b.value).abs() <= SAME_PAN,
        (a, b) => a == b,
    }
}

/// Read every input. A level that is the same step as in `expected` gets
/// exactly that value, because it can come back with a tiny error.
async fn read_all<D: GroupedInputs>(
    drv: &D,
    fields: &[Control],
    strips: &[StripId],
    expected: Option<&[State]>,
) -> Result<Vec<Readback>> {
    let reads: Vec<_> = strips
        .iter()
        .zip(fields)
        .map(|(&strip, &field)| read(drv, strip, field))
        .collect();
    let mut rows: Vec<Readback> = futures::stream::iter(reads)
        .buffered(AT_ONCE)
        .try_collect()
        .await?;
    for (row, wanted) in rows.iter_mut().zip(expected.unwrap_or_default()) {
        if agrees(drv, &row.state.setting, &wanted.setting) {
            row.state.setting = wanted.setting.clone();
        }
        if let (Some(now), Some(then)) = (&row.state.companion, &wanted.companion) {
            if agrees(drv, now, then) {
                row.state.companion = Some(then.clone());
            }
        }
    }
    Ok(rows)
}

fn as_reviewed(rows: &[Readback], expected: &[State]) -> bool {
    rows.iter().map(|row| &row.state).eq(expected)
}

pub(in crate::drivers) async fn controls<D: GroupedInputs>(
    drv: &D,
    fields: &[Control],
    strips: &[StripId],
    scene: Option<&[SceneInput]>,
    step: Option<Step<'_>>,
    check: Check<'_>,
) -> Result<Vec<Readback>> {
    let pan = fields.contains(&Control::Pan);
    ensure!(
        scene.map_or(!pan, |rows| rows.iter().all(|row| row.pair.is_none())),
        "Select unlinked inputs"
    );
    ensure!(
        !strips.is_empty()
            && fields.len() == strips.len()
            && strips.iter().all(|&strip| is_input(drv, strip)),
        "Choose available inputs"
    );
    check(false)?;
    let Some(step) = step else {
        return read_all(drv, fields, strips, None).await;
    };
    let before = read_all(drv, fields, strips, Some(step.expected)).await?;
    check(false)?;
    ensure!(
        step.index < strips.len()
            && step.desired.control() == fields[step.index]
            && as_reviewed(&before, step.expected),
        "Inputs changed. Review again."
    );
    let strip = strips[step.index];
    let was = &before[step.index].state.setting;
    if was == step.desired {
        return Ok(before);
    }
    if let (Setting::Fader(level), None) = (step.desired, scene) {
        ensure!(levels(drv, strip).contains(level), "Level unavailable");
    }
    let field = step.desired.control();
    let mut tries = 0;
    loop {
        check(true)?;
        drv.set_param(strip, field.field(), step.desired.parameter())
            .await?;
        let now = setting(drv, strip, field).await?;
        if agrees(drv, &now, step.desired) {
            break;
        }
        ensure!(
            agrees(drv, &now, was),
            "An input was changed on the mixer meanwhile"
        );
        tries += 1;
        ensure!(tries < TRIES, "The mixer did not take the change");
    }
    let mut wanted = step.expected.to_vec();
    wanted[step.index].setting = step.desired.clone();
    let after = read_all(drv, fields, strips, Some(&wanted)).await?;
    ensure!(
        as_reviewed(&after, &wanted),
        "Inputs changed meanwhile. Check them."
    );
    check(false)?;
    Ok(after)
}
