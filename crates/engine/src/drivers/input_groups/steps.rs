//! Mutes and levels of several inputs, one after another as they were
//! reviewed. All of them are read again before and after each change.
use super::*;
use openfader_core::layer_action::{Check, Control, Readback, SceneInput, Setting, State, Step};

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

async fn setting<D: GroupedInputs>(drv: &D, strip: StripId, field: Control) -> Result<Setting> {
    Ok(match field {
        Control::Mute => Setting::Mute(flag(drv, strip, "mute").await?),
        Control::Fader => Setting::Fader(number(drv, level(drv, strip).await?)?),
        Control::Pan => anyhow::bail!("Pan is not available here"),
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
    ensure!(scene.is_none(), "Choose the whole scene");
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
    if let Setting::Fader(level) = step.desired {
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
