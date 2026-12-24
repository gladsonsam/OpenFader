//! Stored input selectors, active banks and guarded routing.
use super::*;
mod review;
pub use review::InputReview;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputRoute {
    pub analog: i32,
    pub usb: i32,
    pub bank: i32,
}

/// The stored selectors and their highest value, in wire and scene order.
pub const SELECTORS: [(&str, i32); 3] = [("analog", 18), ("usb", 17), ("bank", 1)];

/// Scene group and number of one selector value. A cleared selector has none.
fn selector_source(target: &str, value: i64) -> anyhow::Result<Option<(&'static str, i64)>> {
    match target {
        "analog" => match value {
            0..=15 => Ok(Some(("Mic", value + 1))),
            16..=17 => Ok(Some(("Aux", value - 15))),
            18 => Ok(None),
            _ => anyhow::bail!("xair: invalid analog source"),
        },
        "usb" => Ok(Some(("USB", value + 1))),
        "bank" => Ok(Some(("Bank", value + 1))),
        _ => anyhow::bail!("xair: invalid input routing target"),
    }
}

/// The selector value that picks a scene group and number.
pub fn selector_value(target: &str, source: Option<(&str, u8)>) -> anyhow::Result<i32> {
    match (target, source) {
        ("analog", None) => Ok(18),
        ("analog", Some(("Mic", n @ 1..=16))) => Ok(i32::from(n) - 1),
        ("analog", Some(("Aux", n @ 1..=2))) => Ok(i32::from(n) + 15),
        ("usb", Some(("USB", n @ 1..=18))) => Ok(i32::from(n) - 1),
        ("bank", Some(("Bank", n @ 1..=2))) => Ok(i32::from(n) - 1),
        _ => anyhow::bail!("xair: invalid input route"),
    }
}

/// One independently stored input selector and the sources it can pick.
pub struct InputSelector {
    pub target: &'static str,
    pub label: &'static str,
    pub clearable: bool,
    /// Picks the active bank instead of a source.
    pub mode: bool,
    pub groups: Vec<InputSourceGroup>,
}

pub struct InputSourceGroup {
    /// Stored in scenes, so it never follows the model.
    pub key: &'static str,
    pub label: &'static str,
    pub count: usize,
    pub options: Vec<String>,
}

impl InputRoute {
    /// Values in the order of [`SELECTORS`].
    pub fn values(self) -> [i32; 3] {
        [self.analog, self.usb, self.bank]
    }

    pub fn to_json(self) -> serde_json::Value {
        openfader_core::soundcheck_selectors::route_json(self.values())
    }

    pub fn from_json(value: &serde_json::Value, error: &str) -> anyhow::Result<Self> {
        let field = |key: &str| -> anyhow::Result<i32> {
            Ok(i32::try_from(
                value[key]
                    .as_i64()
                    .ok_or_else(|| anyhow::anyhow!("{error}"))?,
            )?)
        };
        Ok(Self {
            analog: field("analog")?,
            usb: field("usb")?,
            bank: field("bank")?,
        })
    }

    /// Scene group and number of one selector. A cleared selector has none.
    pub fn source(self, target: &str) -> anyhow::Result<Option<(&'static str, u8)>> {
        Ok(self.numbered(target)?.map(|(group, n)| (group, n as u8)))
    }

    fn numbered(self, target: &str) -> anyhow::Result<Option<(&'static str, i64)>> {
        let value = match target {
            "analog" => self.analog,
            "usb" => self.usb,
            _ => self.bank,
        };
        selector_source(target, value.into())
    }

    /// Stored pick of one selector, by its scene group and number.
    pub fn pick(self, target: &str) -> anyhow::Result<String> {
        Ok(match self.numbered(target)? {
            Some((group, n)) => format!("{group} {n}"),
            None => "-".to_string(),
        })
    }

    /// All three picks, or none when the analog source is unknown.
    pub fn picks(self) -> Option<[(&'static str, String); 3]> {
        Some([
            ("analog", self.pick("analog").ok()?),
            ("usb", self.pick("usb").ok()?),
            ("bank", self.pick("bank").ok()?),
        ])
    }

    /// The route after one selector moves to the requested source.
    pub fn with_pick(self, target: &str, source: Option<(&str, u8)>) -> anyhow::Result<Self> {
        let mut route = self;
        let value = selector_value(target, source)?;
        match target {
            "analog" => route.analog = value,
            "usb" => route.usb = value,
            _ => route.bank = value,
        }
        Ok(route)
    }

    /// Whether a captured guard already holds this pick. A cleared selector
    /// has an empty group and number 0.
    pub fn guard_matches(target: &str, group: &str, index: u8, guard: &serde_json::Value) -> bool {
        guard
            .get(target)
            .and_then(serde_json::Value::as_i64)
            .and_then(|value| selector_source(target, value).ok())
            .is_some_and(|source| source.unwrap_or(("", 0)) == (group, i64::from(index)))
    }

    pub fn active_label(self, model: Option<&models::ModelFacts>) -> String {
        input::source_label(
            model,
            self.bank,
            if self.bank == 0 {
                self.analog
            } else {
                self.usb
            },
        )
    }
}

impl XAirDriver {
    /// Both stored banks and the active selector, each addressable on its own.
    pub fn input_selectors(&self) -> Vec<InputSelector> {
        use input::source_label;
        let model = self.model_facts();
        let names = |sources: std::ops::Range<i32>| -> Vec<String> {
            sources.map(|n| source_label(model, 0, n)).collect()
        };
        let sockets = model.map_or(16, |m| usize::from(m.inputs));
        let mic = if model.is_some_and(|m| m.mic_preamps < m.inputs) {
            "Input"
        } else {
            "Mic"
        };
        let aux = if model.is_some_and(|m| !m.aux_input()) {
            "USB player"
        } else {
            "Aux"
        };
        let mut selectors = vec![(
            "analog",
            "Analog",
            true,
            vec![("Mic", mic, sockets), ("Aux", aux, 2)],
        )];
        if !self.known_model() || self.usb_audio() {
            selectors.push(("usb", "USB return", false, vec![("USB", "USB", 18)]));
            selectors.push(("bank", "Input mode", false, vec![("Bank", "Input mode", 2)]));
        }
        selectors
            .into_iter()
            .map(|(target, label, clearable, groups)| InputSelector {
                target,
                label,
                clearable,
                mode: target == "bank",
                groups: groups
                    .into_iter()
                    .map(|(key, label, count)| InputSourceGroup {
                        key,
                        label,
                        count,
                        options: match key {
                            "Bank" => vec!["Analog".into(), "USB".into()],
                            "Mic" if model.is_some() => names(0..count as i32),
                            "Aux" => names(16..18),
                            _ => Vec::new(),
                        },
                    })
                    .collect(),
            })
            .collect()
    }

    /// Read all three selectors as a coherent sample. A second read rejects a
    /// route that changed during the sample; OSC itself has no atomic read.
    pub async fn input_route(&self, strip: StripId) -> anyhow::Result<InputRoute> {
        let ch = self.check_channel(strip.0)?;
        let generation = self
            .connection_generation
            .load(std::sync::atomic::Ordering::Acquire);
        let session = self.session().await?.as_ref().unwrap().clone();
        let analog = format!("/ch/{ch:02}/config/insrc");
        let usb = input::config_rtnsrc(ch);
        let bank = format!("/ch/{ch:02}/preamp/rtnsw");
        let read = || async {
            let (analog, usb, bank) = tokio::try_join!(
                session.query(&analog),
                session.query(&usb),
                session.query(&bank)
            )?;
            Ok::<_, anyhow::Error>(InputRoute {
                analog: input::source_selector(&analog, 18)?,
                usb: input::source_selector(&usb, 17)?,
                bank: input::source_selector(&bank, 1)?,
            })
        };
        let state = read().await?;
        anyhow::ensure!(
            read().await? == state
                && self
                    .connection_generation
                    .load(std::sync::atomic::Ordering::Acquire)
                    == generation,
            "xair: input route or connection changed while reading"
        );
        Ok(state)
    }
}

impl XAirDriver {
    /// Whether the mixer has the route after a write. The first answers can be
    /// faster than the change, or straddle it.
    async fn route_written(&self, strip: StripId, wanted: InputRoute) -> anyhow::Result<bool> {
        for _ in 0..2 {
            if self.input_route(strip).await.is_ok_and(|route| route == wanted) {
                return Ok(true);
            }
            tokio::time::sleep(std::time::Duration::from_millis(35)).await;
        }
        Ok(self.input_route(strip).await? == wanted)
    }

    /// Dispatch a single selector only after the entire prior route and the
    /// currently shared physical sources have been rechecked in the same lane
    /// as gain and phantom writes. The caller owns authorization/session policy.
    pub async fn set_input_route_guarded(
        &self,
        strip: StripId,
        expected: InputRoute,
        desired: InputRoute,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            (0..=18).contains(&desired.analog)
                && (0..=17).contains(&desired.usb)
                && (0..=1).contains(&desired.bank),
            "xair: invalid input route"
        );
        let changes = usize::from(expected.analog != desired.analog)
            + usize::from(expected.usb != desired.usb)
            + usize::from(expected.bank != desired.bank);
        anyhow::ensure!(
            changes <= 1,
            "xair: change only one input selector at a time"
        );
        let _lane = self.preamp_write.lock().await;
        let generation = self
            .connection_generation
            .load(std::sync::atomic::Ordering::Acquire);
        anyhow::ensure!(
            self.input_route(strip).await? == expected,
            "xair: input route changed; reopen the control"
        );
        let ch = self.check_channel(strip.0)?;
        let affected = [expected.analog, desired.analog];
        let mut members = self.stereo_control_members(strip, "gain")?;
        let mut sources = Vec::with_capacity(16);
        for index in 0..16_u16 {
            let source = self.active_source(StripId(index)).await?;
            if source.mode == 0
                && affected.contains(&source.index)
                && source.index < 18
                && !members.contains(&StripId(index))
            {
                members.push(StripId(index));
            }
            sources.push(source);
        }
        if affected.iter().any(|v| (16..=17).contains(v)) && !members.contains(&StripId(35)) {
            members.push(StripId(35));
        }
        check(&members)?;
        anyhow::ensure!(
            self.input_route(strip).await? == expected,
            "xair: input route changed; reopen the control"
        );
        for (index, source) in sources.iter().enumerate() {
            anyhow::ensure!(
                self.active_source(StripId(index as u16)).await? == *source,
                "xair: shared input routes changed; reopen the control"
            );
        }
        anyhow::ensure!(
            self.connection_generation
                .load(std::sync::atomic::Ordering::Acquire)
                == generation,
            "xair: connection changed; reopen the control"
        );
        check(&members)?;
        if changes == 0 {
            return Ok(());
        }
        // A linked channel can change its peer as a side effect. Until the
        // transaction journals and validates both members, refuse the write.
        // Query the desk here rather than relying on the expiring link cache.
        anyhow::ensure!(
            !self.read_stereo_link(strip).await?,
            "xair: linked input routing requires coupled transaction support"
        );
        check(&members)?;
        let (addr, value) = if expected.analog != desired.analog {
            (format!("/ch/{ch:02}/config/insrc"), desired.analog)
        } else if expected.usb != desired.usb {
            (input::config_rtnsrc(ch), desired.usb)
        } else {
            (format!("/ch/{ch:02}/preamp/rtnsw"), desired.bank)
        };
        let session = self.session().await?.as_ref().unwrap().clone();
        anyhow::ensure!(
            self.connection_generation
                .load(std::sync::atomic::Ordering::Acquire)
                == generation,
            "xair: connection changed; reopen the control"
        );
        session.send(&addr, vec![OscType::Int(value)]).await?;
        self.preamp_routes_changed();
        anyhow::ensure!(
            self.route_written(strip, desired).await?,
            "xair: input route sent but not confirmed; mixer may have changed"
        );
        Ok(())
    }
}

impl XAirDriver {
    /// Switch a linked pair's bank with a single physical write. Both complete
    /// routes and the live link state are checked in the preamp write lane.
    pub async fn set_linked_input_bank_guarded(
        &self,
        left: StripId,
        expected: [InputRoute; 2],
        bank: i32,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            left.0 < 16 && left.0.is_multiple_of(2),
            "xair: invalid input pair"
        );
        anyhow::ensure!((0..=1).contains(&bank), "xair: invalid bank");
        anyhow::ensure!(
            expected[0].bank == expected[1].bank,
            "xair: unequal pair banks"
        );
        if self.known_model() {
            let review = self.input_review(left).await?;
            let guard = review.guard("bank");
            anyhow::ensure!(
                review.route == expected[0]
                    && guard["peer"]["analog"] == expected[1].analog
                    && guard["peer"]["usb"] == expected[1].usb
                    && guard["peer"]["bank"] == expected[1].bank,
                "Input pair or preamp link changed"
            );
            return self
                .write_input_review(
                    left,
                    "bank",
                    InputRoute {
                        bank,
                        ..expected[0]
                    },
                    &guard,
                    check,
                )
                .await;
        }
        let members = [left, StripId(left.0 + 1)];
        let _lane = self.preamp_write.lock().await;
        let generation = self
            .connection_generation
            .load(std::sync::atomic::Ordering::Acquire);
        check(&members)?;
        anyhow::ensure!(
            self.read_stereo_link(left).await?,
            "xair: input pair is not linked"
        );
        for (member, route) in members.iter().zip(expected) {
            anyhow::ensure!(
                self.input_route(*member).await? == route,
                "xair: input pair route changed"
            );
        }
        anyhow::ensure!(
            self.read_stereo_link(left).await?,
            "xair: input pair link changed"
        );
        anyhow::ensure!(
            self.connection_generation
                .load(std::sync::atomic::Ordering::Acquire)
                == generation,
            "xair: connection changed"
        );
        check(&members)?;
        if expected[0].bank != bank {
            let ch = self.check_channel(left.0)?;
            let session = self.session().await?.as_ref().unwrap().clone();
            session
                .send(
                    &format!("/ch/{ch:02}/preamp/rtnsw"),
                    vec![OscType::Int(bank)],
                )
                .await?;
            self.preamp_routes_changed();
        }
        anyhow::ensure!(
            self.read_stereo_link(left).await?,
            "xair: input pair link changed"
        );
        for (member, mut route) in members.iter().zip(expected) {
            route.bank = bank;
            anyhow::ensure!(
                self.route_written(*member, route).await?,
                "xair: linked input bank not confirmed"
            );
        }
        check(&members)?;
        anyhow::ensure!(
            self.connection_generation
                .load(std::sync::atomic::Ordering::Acquire)
                == generation,
            "xair: connection changed"
        );
        Ok(())
    }
}
