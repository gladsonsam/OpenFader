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

/// Settings of one strip that a save reads at the same time.
pub(super) const SETTINGS_AT_ONCE: usize = 8;

/// What the strips of one save have in common.
pub(super) struct StripCapture<'a> {
    pub(super) driver: &'a str,
    pub(super) generation: u64,
    pub(super) drv: &'a dyn DynDriver,
    pub(super) topo: &'a [openfader_core::StripFamily],
    pub(super) caps: &'a [&'static str],
    pub(super) native: Option<&'a openfader_core::native_processor::NativeProcessorSnapshot>,
    pub(super) at_once: usize,
}

type Values = BTreeMap<String, ParamValue>;
/// A value that belongs to a source, with what identified that source.
pub(super) type RoutedValue = (StripId, &'static str, Values);

struct Setting {
    id: &'static str,
    value: ParamValue,
    /// Read right before the value.
    context: Vec<(&'static str, ParamValue)>,
    routed: Option<Values>,
}

impl Engine {
    /// One strip for a save. An unreadable value ends the save, so that no
    /// partial scene is kept.
    pub(super) async fn capture_strip(
        &self,
        from: &StripCapture<'_>,
        fam: &openfader_core::StripFamily,
        s: usize,
    ) -> anyhow::Result<(StoredStrip, Vec<RoutedValue>)> {
        use futures::stream::{StreamExt, TryStreamExt};
        let StripCapture { driver, drv, topo, .. } = *from;
        let strip = StripId(s as u16);
        let read = |id: &'static str| async move {
            let value = self.capture_read_param(driver, strip, id).await;
            value.map_err(|error| self.missing(driver, strip, id, error))
        };
        let mut params = HashMap::new();
        let mut context = BTreeMap::new();
        // Pin provider-required identities before sampling this strip. The
        // context read below verifies them even if no writable control was
        // applicable to the observed source.
        for &id in drv.scene_strip_context(fam.kind) {
            anyhow::ensure!(
                from.caps.contains(&id) && drv.param_read_only(id),
                "snapshot capture incomplete: invalid strip context {id}"
            );
            context.insert(id, read(id).await?);
        }
        let (fader, mute, name) = futures::try_join!(read("fader"), read("mute"), read("name"))?;
        let (ParamValue::Float(fader), ParamValue::Bool(mute), ParamValue::Text(name)) =
            (fader, mute, name)
        else {
            anyhow::bail!(
                "snapshot capture incomplete: strip {s} level, mute or name unavailable"
            );
        };
        let reg = self.registry(driver);
        let key = openfader_core::strip_key_for_index(topo, s);
        let mut reads = Vec::new();
        for &id in from.caps {
            if matches!(id, "fader" | "mute" | "name") || drv.param_read_only(id) {
                continue;
            }
            let covered = from.native.is_some_and(|snapshot| {
                key.as_deref()
                    .is_some_and(|key| providers::native_processors::covers(snapshot, key, id))
            });
            let scoped = reg
                .find(id)
                .map(|def| drv.param_applies_at(def, fam, strip))
                .unwrap_or(true);
            if !covered && scoped {
                reads.push(self.capture_setting(from, strip, id));
            }
        }
        let settings: Vec<_> = futures::stream::iter(reads)
            .buffered(from.at_once)
            .try_collect()
            .await?;
        let mut routed = Vec::new();
        for setting in settings.into_iter().flatten() {
            for (id, value) in setting.context {
                if *context.entry(id).or_insert_with(|| value.clone()) != value {
                    return Err(moved(&self.setting_name(driver, strip, id)));
                }
            }
            params.insert(setting.id.to_string(), param_value_json(&setting.value));
            routed.extend(setting.routed.map(|values| (strip, setting.id, values)));
        }
        for (id, value) in context {
            if read(id).await? != value {
                return Err(moved(&self.setting_name(driver, strip, id)));
            }
            params.insert(id.to_string(), param_value_json(&value));
        }
        // Legacy documents use an empty name to mean no name capture.
        // An explicit parameter preserves a deliberately blank name.
        if name.is_empty() {
            params.insert("name".to_string(), json!(""));
        }
        // Fail fast when the desk changes meanwhile. The commit barrier
        // re-validates before publish in any case.
        self.ensure_capture_session(from.generation)?;
        let strip = StoredStrip { strip: s as u16, key, name, fader, mute, params };
        Ok((strip, routed))
    }

    /// One setting of a strip, or `None` where it has no meaning now.
    async fn capture_setting(
        &self,
        from: &StripCapture<'_>,
        strip: StripId,
        id: &'static str,
    ) -> anyhow::Result<Option<Setting>> {
        let StripCapture { driver, drv, .. } = *from;
        let missing = |id: &str, error| self.missing(driver, strip, id, error);
        // Inapplicable fields must not trigger source-context reads.
        let applies = ask(|| drv.capture_param_applicable(strip, id)).await;
        if !applies.map_err(|error| missing(id, error))? {
            return Ok(None);
        }
        let mut context = Vec::new();
        for &field in drv.param_write_context(id) {
            let value = self.capture_read_param(driver, strip, field).await;
            context.push((field, value.map_err(|error| missing(field, error))?));
        }
        // Pin the source and the value together. Keep this transient identity
        // out of the saved library document.
        if drv.route_guarded_params().contains(&id) {
            let values = ask(|| drv.scene_route_param_context(strip, id, &[], None)).await;
            let values = values.map_err(|error| missing(id, error))?;
            let value = values.get(id).cloned().ok_or_else(|| {
                anyhow::anyhow!("snapshot capture incomplete: strip {} {id} unavailable", strip.0)
            })?;
            return Ok(Some(Setting { id, value, context, routed: Some(values) }));
        }
        let value = match drv.capture_param_override(strip, id).await {
            Some(Ok(value)) => Ok(value),
            Some(Err(_)) => {
                ask(|| async move {
                    let value = drv.capture_param_override(strip, id).await;
                    value.unwrap_or_else(|| Err(anyhow::anyhow!("setting unavailable")))
                })
                .await
            }
            None => self.capture_read_param(driver, strip, id).await,
        };
        let value = value.map_err(|error| missing(id, error))?;
        Ok(Some(Setting { id, value, context, routed: None }))
    }

    /// A setting of this strip that a save could not read.
    fn missing(
        &self,
        driver: &str,
        strip: StripId,
        id: &str,
        error: anyhow::Error,
    ) -> anyhow::Error {
        unread(&self.setting_name(driver, strip, id), &error)
    }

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
            let error = match self.read_param(driver, ch, param).await {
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
