//! Reviewed setup actions of the connected console.
use super::*;
use anyhow::{bail, ensure, Context, Result};
use openfader_core::setup_action::*;
use std::{
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};

const RESET: &str = "/-action/initall";
const SET_CLOCK: &str = "/-action/setclock";
const READ: Duration = Duration::from_millis(350);

fn action(id: &str, group: &str, label: &str, editable: bool) -> SetupAction {
    SetupAction {
        id: id.into(),
        group: group.into(),
        label: label.into(),
        editable,
        unavailable: None,
    }
}

impl XAirDriver {
    pub fn setup_actions(&self) -> Vec<SetupAction> {
        let Some(facts) = self
            .model_facts()
            .filter(|_| self.connected.load(Ordering::Acquire))
        else {
            return Vec::new();
        };
        let blocked = |mut action: SetupAction, reason: Option<&str>| {
            action.unavailable = reason.map(Into::into);
            action
        };
        let mut actions = Vec::new();
        // Other firmware keeps the plain link switch.
        if self.supports_bus_link_review() {
            actions.push(action("bus_link", "Bus links", "Link buses", false));
        }
        if !facts.usb_audio() {
            actions.push(action(
                "analog_inputs",
                "Inputs",
                "Use analog inputs",
                false,
            ));
        }
        actions.extend([
            action("wifi_access_point", "Wi-Fi", "Access point", true),
            action("wifi_client", "Wi-Fi", "Wi-Fi client", true),
            blocked(
                action("wifi_scan", "Wi-Fi", "Find networks", false),
                Some("This mixer does not report scan results."),
            ),
            blocked(
                action("set_clock", "Mixer", "Set date and time", true),
                match facts.calendar {
                    models::Calendar::Used => None,
                    models::Calendar::Ignored => Some("This mixer ignores the date and time."),
                    models::Calendar::Unknown => Some("Testing needed on this mixer."),
                },
            ),
            blocked(
                action("reset", "Mixer", "Reset mixer", false),
                (!self.firmware_rule(models::known_reset))
                    .then_some("Testing needed on this firmware."),
            ),
        ]);
        actions
    }

    pub async fn read_setup(&self, action: &str) -> Result<Vec<SetupField>> {
        Ok(match action {
            "wifi_access_point" => self.read_wifi(&wifi::ACCESS_POINT).await?,
            "wifi_client" => self.read_wifi(&wifi::CLIENT).await?,
            "set_clock" => vec![SetupField {
                id: "time".into(),
                label: "Time on this device".into(),
                kind: FieldKind::DateTime,
                value: None,
                choices: Vec::new(),
                hint: None,
            }],
            _ => bail!("Nothing to read for this action"),
        })
    }

    pub async fn prepare_setup(
        self: Arc<Self>,
        action: &str,
        values: &Values,
        check: Check<'_>,
    ) -> Result<Box<dyn PreparedSetup>> {
        Ok(match action {
            "bus_link" => Box::new(self.review_bus_link(values, check).await?),
            "analog_inputs" => Box::new(self.review_analog_inputs(values).await?),
            "wifi_access_point" => Box::new(self.review_wifi(&wifi::ACCESS_POINT, values).await?),
            "wifi_client" => Box::new(self.review_wifi(&wifi::CLIENT, values).await?),
            "set_clock" => Box::new(self.review_clock(values)?),
            "reset" => Box::new(self.review_reset(values)?),
            _ => bail!("Setup action unavailable"),
        })
    }

    fn review_clock(self: Arc<Self>, values: &Values) -> Result<ClockReview> {
        ensure!(
            self.model_facts()
                .is_some_and(|m| m.calendar == models::Calendar::Used),
            "This mixer has no date and time"
        );
        ensure!(values.len() == 1, "Invalid date and time");
        let text = values.get("time").context("Missing date and time")?;
        let time = Calendar::parse(text).context("Invalid date and time")?;
        Ok(ClockReview {
            generation: self.connection_generation.load(Ordering::Acquire),
            driver: self,
            time,
            reviewed: Instant::now(),
            review: SetupReview {
                notes: vec![
                    format!("Set the mixer to {}.", text.replace('T', " ")),
                    "The mixer does not report its date and time.".into(),
                ],
                confirm: "Set time".into(),
                ..Default::default()
            },
        })
    }

    fn review_reset(self: Arc<Self>, values: &Values) -> Result<ResetReview> {
        ensure!(values.is_empty(), "Invalid reset");
        ensure!(
            self.firmware_rule(models::known_reset),
            "Reset was not tested on this firmware"
        );
        let lines = |text: &[&str]| text.iter().map(|t| (*t).to_owned()).collect();
        Ok(ResetReview {
            generation: self.connection_generation.load(Ordering::Acquire),
            driver: self,
            review: SetupReview {
                warnings: lines(&[
                    "The current mix is lost and cannot be restored. Save a snapshot first.",
                    "Mute amplifiers first. 48 V switches off on every input.",
                ]),
                lost: lines(&[
                    "All faders, mutes, sends and pans",
                    "Preamp gain and 48 V",
                    "EQ, gate, compressor and effects",
                    "Names, colors, links and groups",
                    "Input and output routing",
                    "Monitor and solo settings",
                ]),
                kept: lines(&[
                    "Snapshots stored in the mixer",
                    "Mixer name and network settings",
                    "Sample rate, USB and MIDI settings",
                ]),
                confirm: "Reset mixer".into(),
                destructive: true,
                ..Default::default()
            },
        })
    }

    pub(super) fn setup_session(&self, generation: u64, check: Check<'_>) -> Result<()> {
        ensure!(
            self.connected.load(Ordering::Acquire)
                && self.known_model()
                && self.connection_generation.load(Ordering::Acquire) == generation
                && check(),
            "Mixer session or access changed"
        );
        Ok(())
    }
}

/// A plain local calendar time; the console knows no time zone.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Calendar {
    /// Days since 1 January 2000.
    days: u32,
    seconds: u32,
}

impl Calendar {
    fn month_days(year: u32, month: u32) -> u32 {
        match month {
            2 if year.is_multiple_of(4) => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        }
    }

    /// `YYYY-MM-DDTHH:MM:SS`, in the years the console format can carry.
    fn parse(text: &str) -> Option<Self> {
        let pattern = b"0000-00-00T00:00:00";
        let digits = text.len() == pattern.len()
            && text.bytes().zip(pattern).all(|(c, p)| match p {
                b'0' => c.is_ascii_digit(),
                p => c == *p,
            });
        let part = |range: std::ops::Range<usize>| text.get(range)?.parse::<u32>().ok();
        let (year, month, day) = (part(0..4)?, part(5..7)?, part(8..10)?);
        let (hour, minute, second) = (part(11..13)?, part(14..16)?, part(17..19)?);
        if !digits
            || !(2000..=2099).contains(&year)
            || !(1..=12).contains(&month)
            || !(1..=Self::month_days(year, month)).contains(&day)
            || hour > 23
            || minute > 59
            || second > 59
        {
            return None;
        }
        let years: u32 = (2000..year)
            .map(|y| if y % 4 == 0 { 366 } else { 365 })
            .sum();
        let months: u32 = (1..month).map(|m| Self::month_days(year, m)).sum();
        Some(Self {
            days: years + months + day - 1,
            seconds: hour * 3600 + minute * 60 + second,
        })
    }

    fn later(self, by: Duration) -> Self {
        let total = self.seconds + by.as_secs() as u32;
        Self {
            days: self.days + total / 86_400,
            seconds: total % 86_400,
        }
    }

    /// `YYYYMMDDHHMMSS`, the form of the console.
    fn wire(self) -> String {
        let (mut days, mut year, mut month) = (self.days, 2000, 1);
        loop {
            let length = Self::month_days(year, month);
            if days < length {
                break;
            }
            days -= length;
            month += 1;
            if month > 12 {
                (year, month) = (year + 1, 1);
            }
        }
        let s = self.seconds;
        format!(
            "{year:04}{month:02}{:02}{:02}{:02}{:02}",
            days + 1,
            s / 3600,
            s / 60 % 60,
            s % 60
        )
    }
}

struct ClockReview {
    driver: Arc<XAirDriver>,
    generation: u64,
    time: Calendar,
    reviewed: Instant,
    review: SetupReview,
}

impl PreparedSetup for ClockReview {
    fn review(&self) -> &SetupReview {
        &self.review
    }
    fn apply<'a>(
        self: Box<Self>,
        secret: Option<Secret>,
        check: Check<'a>,
        attempted: &'a mut bool,
    ) -> Applying<'a> {
        Box::pin(async move {
            ensure!(secret.is_none(), "Unexpected secret");
            let session = self.driver.session().await?.as_ref().unwrap().clone();
            let allowed = || self.driver.setup_session(self.generation, check);
            allowed()?;
            let time = self.time.later(self.reviewed.elapsed()).wire();
            *attempted = true;
            session
                .send_checked(SET_CLOCK, vec![OscType::String(time)], &allowed)
                .await?;
            Ok(SetupReceipt {
                message: "Time sent. The mixer does not confirm it.".into(),
                ..Default::default()
            })
        })
    }
}

struct ResetReview {
    driver: Arc<XAirDriver>,
    generation: u64,
    review: SetupReview,
}

impl PreparedSetup for ResetReview {
    fn review(&self) -> &SetupReview {
        &self.review
    }
    fn apply<'a>(
        self: Box<Self>,
        secret: Option<Secret>,
        check: Check<'a>,
        attempted: &'a mut bool,
    ) -> Applying<'a> {
        Box::pin(async move {
            ensure!(secret.is_none(), "Unexpected secret");
            let driver = &self.driver;
            let allowed = || driver.setup_session(self.generation, check);
            // Let every edit in flight finish first.
            let _dispatch = driver.bus_dispatch.write().await;
            let _processor = driver.processor_lane.write().await;
            let session = driver.session().await?.as_ref().unwrap().clone();
            allowed()?;
            let mut rx = session.subscribe_received_updates();
            *attempted = true;
            session
                .send_checked(RESET, vec![OscType::Int(1)], &allowed)
                .await?;
            // The console clears the action once it is done.
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let (_, msg) = rx
                        .recv()
                        .await
                        .context("Reset result unknown. Check the mixer.")?;
                    if msg.addr == RESET && msg.args == [OscType::Int(0)] {
                        return Ok::<_, anyhow::Error>(());
                    }
                }
            })
            .await
            .context("Reset not confirmed. Check the mixer.")??;
            for address in ["/lr/mix/fader", "/ch/01/mix/fader"] {
                let reply = session.query_timeout(address, READ).await?;
                ensure!(
                    reply.args == [OscType::Float(0.0)],
                    "Reset not confirmed. Check the mixer."
                );
            }
            driver.preamp_routes_changed();
            allowed()?;
            Ok(SetupReceipt {
                confirmed: true,
                message: "Mixer reset.".into(),
                reread: true,
                ..Default::default()
            })
        })
    }
}
