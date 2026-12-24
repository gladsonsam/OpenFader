//! What a save of the mix does when the mixer leaves a question without an
//! answer, and what it tells the person who saves.
use super::*;
use std::fmt;

/// How often a save asks for one value. The first that is missing ends it.
const ASKS: usize = 3;
const PAUSE: Duration = Duration::from_millis(100);

/// Ask again when the answer got lost.
pub(super) async fn ask<T, F>(mut read: impl FnMut() -> F) -> anyhow::Result<T>
where
    F: std::future::Future<Output = anyhow::Result<T>>,
{
    let mut asked = 1;
    loop {
        match read().await {
            Err(error) if asked < ASKS && is_timeout_error(&error) => {
                asked += 1;
                tokio::time::sleep(PAUSE).await;
            }
            result => return result,
        }
    }
}

/// Why the mix was not saved, in plain words.
#[derive(Debug)]
struct NotSaved(String);

impl fmt::Display for NotSaved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Could not save: {}. Save again", self.0)
    }
}

impl std::error::Error for NotSaved {}

/// The mixer did not give the value of `what`.
pub(super) fn unread(what: &str, error: &anyhow::Error) -> anyhow::Error {
    openfader_core::diagnostic!("scene capture: {what}: {error:#}");
    let why = if is_timeout_error(error) {
        format!("the mixer did not answer for {what}")
    } else {
        format!("{what} could not be read")
    };
    NotSaved(why).into()
}

/// `what` got another value during the save.
pub(super) fn moved(what: &str) -> anyhow::Error {
    NotSaved(format!("{what} changed meanwhile")).into()
}

/// The same for an error that does not name a setting.
pub(super) fn not_saved(error: anyhow::Error) -> anyhow::Error {
    if error.is::<NotSaved>() {
        return error;
    }
    openfader_core::diagnostic!("scene capture: {error:#}");
    let why = if is_timeout_error(&error) {
        "the mixer did not answer"
    } else if format!("{error:#}").contains("changed") {
        "the mixer changed meanwhile"
    } else {
        "some settings of the mixer could not be read"
    };
    NotSaved(why.into()).into()
}

impl Engine {
    /// Read one value for a save. One that rests for the poll, because the
    /// mixer left it without an answer before, is asked for all the same.
    ///
    /// On a miss, the display getters answer for `fader`, `mute` and `name`.
    /// They include own writes and claim no proof. Any other value is missing
    /// then: a save never takes an old one for the present one.
    pub(super) async fn capture_read_param(
        &self,
        driver: &str,
        ch: StripId,
        param: &str,
    ) -> anyhow::Result<ParamValue> {
        let rested = self.read_rests(driver, ch, param);
        ask(|| async move {
            let error = match self.read_param_now(driver, ch, param).await {
                Ok(value) => {
                    if rested {
                        self.note_read_ok(driver, ch.0, param);
                    }
                    return Ok(value);
                }
                Err(error) => error,
            };
            let drv = self.drv(driver);
            let shown = match param {
                "fader" => drv.get_fader(ch).await.ok().map(ParamValue::Float),
                "mute" => drv.get_mute(ch).await.ok().map(ParamValue::Bool),
                "name" => drv.get_name(ch).await.ok().map(ParamValue::Text),
                _ => None,
            };
            if self.reads_suspended.load(Ordering::Acquire) {
                // The connection is gone, and nobody will answer.
                return shown.ok_or_else(|| anyhow::anyhow!("reads suspended: {param}"));
            }
            shown.ok_or(error)
        })
        .await
    }

    /// A setting of a strip as a person would name it, such as "Ch 1, send 12
    /// position".
    pub(super) fn setting_name(&self, driver: &str, strip: StripId, id: &str) -> String {
        let topo = self.driver_topology(driver);
        let index = usize::from(strip.0);
        let place = match topo.iter().find(|family| family.contains(index)) {
            Some(family) if family.count == 1 => family.name_prefix.to_string(),
            Some(family) => format!("{} {}", family.name_prefix, index - family.first + 1),
            None => format!("Strip {}", index + 1),
        };
        let setting = match openfader_core::access::send_field(id) {
            Some((family, number, leaf)) => {
                let leaf = match leaf {
                    "tap" | "pre" => "position",
                    "on" | "grpon" => "switch",
                    leaf => leaf,
                };
                format!("{family} {number} {leaf}")
            }
            None => match self.registry(driver).find(id) {
                Some(def) => def.label.to_string(),
                None => id.replace('_', " "),
            },
        };
        format!("{place}, {setting}")
    }
}
