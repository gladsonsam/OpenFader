//! Check a mixer without changing it.
//!
//! Loads everything the driver expects from the mixer and compares it with what
//! came back. The result is a short text that a person can attach to a report.
//! It holds no names, addresses or serial numbers.
mod reader;

use crate::drivers::RegisteredDriver;
use futures::StreamExt;
use openfader_core::{
    params::{ParamDef, ParamKind},
    ParamValue,
};
use openfader_transport::read_only::{Answer, OscType};
use reader::{ReadOnlyMixer, Setting};
use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write as _,
    time::{Duration, Instant},
};

/// Long enough for a full load over a slow network.
const LIMIT: Duration = Duration::from_secs(180);
/// A mixer that says nothing for this long is gone.
const SILENT: Duration = Duration::from_secs(10);
const METER_WAIT: Duration = Duration::from_secs(3);
/// Lines per kind of problem.
const LINES: usize = 40;
const STEP: Duration = Duration::from_millis(250);

/// Called with the settings read so far and their number. False ends the check.
pub type Progress<'a> = &'a (dyn Fn(usize, usize) -> bool + Send + Sync);

pub struct CheckResult {
    /// Nothing differs from what the driver expects.
    pub passed: bool,
    pub summary: String,
    pub report: String,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Problem {
    NoAnswer,
    NotUnderstood,
    Unexpected,
    NotAsked,
}

impl Problem {
    const ALL: [(Self, &'static str); 4] = [
        (Self::NoAnswer, "No answer"),
        (Self::NotUnderstood, "Answer not understood"),
        (Self::Unexpected, "Unexpected value"),
        (Self::NotAsked, "Not available from the driver"),
    ];
}

/// The same problem on several strips of a family is one line.
struct Finding {
    count: usize,
    example: String,
}

#[derive(Default)]
struct Tally {
    done: usize,
    read: usize,
    unused: usize,
    answered: HashSet<u16>,
    problems: BTreeMap<(Problem, usize, &'static str), Finding>,
}

enum Outcome {
    Read,
    Unused,
    Failed(Problem, String),
}

/// The check needs a driver of its own. The one in use has a connection that
/// can write.
pub fn new_driver(name: &str) -> Option<RegisteredDriver> {
    crate::drivers::registered_drivers(None)
        .into_iter()
        .find(|row| row.name == name)
}

pub async fn check(
    row: RegisteredDriver,
    addr: &str,
    progress: Progress<'_>,
) -> anyhow::Result<CheckResult> {
    let mixer = match ReadOnlyMixer::open(&row, addr).await {
        Ok(mixer) => mixer,
        Err(error) => {
            return match reader::model_at(&row, addr).await {
                Some(model) => Ok(not_accepted(&row, &model)),
                None => Err(error),
            };
        }
    };
    let result = run(&row, &mixer, progress).await;
    mixer.close().await;
    Ok(result)
}

async fn run(row: &RegisteredDriver, mixer: &ReadOnlyMixer, progress: Progress<'_>) -> CheckResult {
    let begun = Instant::now();
    let settings = mixer.settings(row);
    let families = mixer.families();
    let _meters = mixer.start_meters().await;

    let mut tally = Tally::default();
    let mut stopped = None;
    // Built first: a closure inside the stream breaks Send inference.
    let reads: Vec<_> = settings
        .iter()
        .map(|setting| judge(mixer, setting))
        .collect();
    let mut reads = futures::stream::iter(reads).buffer_unordered(mixer.window());
    let mut step = tokio::time::interval(STEP);
    loop {
        tokio::select! {
            next = reads.next() => match next {
                Some((setting, outcome)) => tally.add(setting, outcome),
                None => break,
            },
            _ = step.tick() => {
                if !progress(tally.done, settings.len()) {
                    stopped = Some("stopped by the user");
                } else if mixer.silent_for() > SILENT {
                    stopped = Some("the mixer stopped answering");
                } else if begun.elapsed() > LIMIT {
                    stopped = Some("it took too long");
                }
                if stopped.is_some() {
                    break;
                }
            }
        }
    }
    drop(reads);
    let took = begun.elapsed();

    let mut counts = Vec::new();
    if stopped.is_none() {
        for family in &families {
            let strips = family.first..family.first + family.count;
            let found = strips
                .filter(|s| tally.answered.contains(&(*s as u16)))
                .count();
            counts.push((family.key, found, family.count));
        }
        let (found, count) = mixer.mute_groups().await;
        counts.push(("mute groups", found, count));
        let (found, count) = mixer.effects().await;
        counts.push(("effects", found, count));
    }
    let metering = wait_for_meters(mixer).await;

    let problems = tally.problems.len()
        + counts
            .iter()
            .filter(|(_, found, count)| found != count)
            .count()
        + usize::from(!metering);
    let refused = mixer.traffic().refused();
    let summary = match (stopped, problems) {
        (Some(why), _) => format!("Not complete: {why}"),
        (None, 0) => "No problems found".to_string(),
        (None, 1) => "1 problem found".to_string(),
        (None, n) => format!("{n} problems found"),
    };

    let mut text = String::new();
    let identity = mixer.identity();
    let (model, firmware) = identity
        .as_ref()
        .map_or(("", ""), |id| (id.model.as_str(), id.firmware.as_str()));
    let _ = writeln!(text, "OpenFader mixer check");
    let _ = writeln!(text, "App version: {}", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(
        text,
        "Mixer: {}, firmware {}",
        plain(model),
        plain(firmware)
    );
    let _ = writeln!(text, "Driver: {}", row.name);
    let _ = writeln!(text, "Result: {summary}\n");
    let _ = writeln!(text, "Settings read: {} of {}", tally.read, settings.len());
    let _ = writeln!(text, "Not in use now: {}", tally.unused);
    let _ = writeln!(text, "Time: {:.1} s", took.as_secs_f32());
    let _ = writeln!(text, "Messages sent: {}", mixer.traffic().sent());
    let _ = writeln!(text, "Asked again: {}", mixer.traffic().repeated());
    let _ = writeln!(text, "Connection: read only, {refused} changes blocked");
    let _ = writeln!(
        text,
        "Meters: {}",
        if metering { "arriving" } else { "not arriving" }
    );
    if !counts.is_empty() {
        let _ = writeln!(text, "\nAnswered, of the expected number");
        for (name, found, count) in &counts {
            let _ = writeln!(text, "  {name}: {found} of {count}");
        }
    }
    for (kind, title) in Problem::ALL {
        let rows: Vec<_> = tally
            .problems
            .iter()
            .filter(|((k, ..), _)| *k == kind)
            .collect();
        if rows.is_empty() {
            continue;
        }
        let _ = writeln!(text, "\n{title}");
        for ((_, family, id), finding) in rows.iter().take(LINES) {
            let family = families[*family].key;
            let _ = writeln!(
                text,
                "  {family} {id}, {} times: {}",
                finding.count, finding.example
            );
        }
        if rows.len() > LINES {
            let _ = writeln!(text, "  and {} more", rows.len() - LINES);
        }
    }
    CheckResult {
        passed: stopped.is_none() && problems == 0,
        summary,
        report: text,
    }
}

/// A model the driver does not know is worth a report too.
fn not_accepted(row: &RegisteredDriver, model: &str) -> CheckResult {
    let summary = "Not complete: this model is not known".to_string();
    CheckResult {
        passed: false,
        report: format!(
            "OpenFader mixer check\nApp version: {}\nMixer: {}\nDriver: {}\nResult: {summary}\n",
            env!("CARGO_PKG_VERSION"),
            plain(model),
            row.name
        ),
        summary,
    }
}

impl Tally {
    fn add(&mut self, setting: &Setting, outcome: Outcome) {
        self.done += 1;
        let (problem, example) = match outcome {
            Outcome::Read => {
                self.read += 1;
                self.answered.insert(setting.strip);
                return;
            }
            Outcome::Unused => {
                self.unused += 1;
                return;
            }
            Outcome::Failed(problem, example) => (problem, example),
        };
        if problem == Problem::Unexpected {
            self.answered.insert(setting.strip);
        }
        self.problems
            .entry((problem, setting.family, setting.def.id))
            .and_modify(|finding| finding.count += 1)
            .or_insert(Finding { count: 1, example });
    }
}

async fn judge<'a>(mixer: &ReadOnlyMixer, setting: &'a Setting) -> (&'a Setting, Outcome) {
    let (value, answers) = mixer.read(setting).await;
    let outcome = match value {
        Ok(value) => match misfit(&setting.def, &value) {
            None => Outcome::Read,
            Some(what) => {
                let address = answers.last().map_or("", |a| a.address.as_str());
                Outcome::Failed(Problem::Unexpected, format!("{address} {what}"))
            }
        },
        Err(_) => {
            if let Some(missing) = answers.iter().find(|a| a.reply.is_none()) {
                Outcome::Failed(Problem::NoAnswer, missing.address.clone())
            } else if !mixer.in_use(setting).await {
                Outcome::Unused
            } else if let Some(last) = answers.last() {
                Outcome::Failed(Problem::NotUnderstood, shown(last, setting.def.kind))
            } else {
                Outcome::Failed(Problem::NotAsked, "no question was sent".into())
            }
        }
    };
    (setting, outcome)
}

/// Why a value does not fit the setting. Never quotes a text.
fn misfit(def: &ParamDef, value: &ParamValue) -> Option<String> {
    match (def.kind, value) {
        (ParamKind::Bool, ParamValue::Bool(_)) | (ParamKind::Text, ParamValue::Text(_)) => None,
        (ParamKind::Float | ParamKind::Enum, ParamValue::Float(v)) => {
            // Values arrive in the steps of the mixer, so the ends are not exact.
            let slack = (def.max - def.min).abs() * 0.001;
            let fits = v.is_finite() && (def.min - slack..=def.max + slack).contains(v);
            (!fits).then(|| format!("is {v}, expected {} to {}", def.min, def.max))
        }
        (kind, ParamValue::Float(v)) => Some(format!("is {v}, expected {}", kind.as_str())),
        (kind, ParamValue::Bool(v)) => Some(format!("is {v}, expected {}", kind.as_str())),
        (kind, ParamValue::Text(_)) => Some(format!("is text, expected {}", kind.as_str())),
    }
}

/// An answer without anything a person typed in.
fn shown(answer: &Answer, kind: ParamKind) -> String {
    let reply = answer.reply.as_deref().unwrap_or_default();
    let values: Vec<_> = reply
        .iter()
        .take(4)
        .map(|arg| match arg {
            OscType::Int(v) => v.to_string(),
            OscType::Float(v) => v.to_string(),
            OscType::String(v) if kind != ParamKind::Text && is_code(&answer.address, v) => {
                format!("\"{v}\"")
            }
            OscType::String(v) => format!("text of {} characters", v.chars().count()),
            _ => "data".to_string(),
        })
        .collect();
    format!("{} is {}", answer.address, values.join(", "))
}

/// Short words of the mixer itself, such as the name of an effect model.
fn is_code(address: &str, text: &str) -> bool {
    !address.contains("name")
        && text.len() <= 8
        && text
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b"-./ ".contains(&b))
}

/// Model and firmware come from the network.
fn plain(text: &str) -> String {
    let text: String = text
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || " .-_/+".contains(*c))
        .take(32)
        .collect();
    if text.is_empty() {
        "unknown".into()
    } else {
        text
    }
}

async fn wait_for_meters(mixer: &ReadOnlyMixer) -> bool {
    let begun = Instant::now();
    loop {
        if mixer
            .last_meters()
            .is_some_and(|at| at.elapsed() < Duration::from_secs(2))
        {
            return true;
        }
        if begun.elapsed() > METER_WAIT {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
