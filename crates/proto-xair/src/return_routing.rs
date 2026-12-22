//! XR18 stereo USB returns. Each /rtn/{aux,1..4} has one stereo selector
//! and one source switch. The local source is fixed, with no insrc leaf.
use super::*;
mod review;
pub(crate) use review::Cache;
pub use review::ReturnReview;
use std::sync::atomic::Ordering;

/// Firmware parameters.txt lists U0102 through U1718 and OFF/ON.
pub const USB_PAIR_COUNT: u8 = 9;
pub const BANK_COUNT: u8 = 2;
/// Existing routing row shared by the USB trim and targeted return send.
pub const USB_TARGET: &str = "return_usb";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReturnRoute {
    pub usb_pair: u8,
    pub bank: u8,
}

impl ReturnRoute {
    pub fn valid(self) -> bool {
        self.usb_pair < USB_PAIR_COUNT && self.bank < BANK_COUNT
    }

    async fn sample(session: &OscSession, root: &str) -> anyhow::Result<Self> {
        let pair = format!("{root}/config/rtnsrc");
        let bank = format!("{root}/preamp/rtnsw");
        let (pair, bank) = tokio::try_join!(session.query(&pair), session.query(&bank))?;
        Ok(Self {
            usb_pair: input::source_selector(&pair, i32::from(USB_PAIR_COUNT - 1))? as u8,
            bank: input::source_selector(&bank, i32::from(BANK_COUNT - 1))? as u8,
        })
    }
}

/// Unsolicited selectors and their aggregate nodes invalidate both rows.
/// The engine obtains a new coherent read instead of merging partial pushes.
pub(super) fn changed_strip(address: &str) -> Option<StripId> {
    if !address.starts_with("/rtn/") {
        return None;
    }
    [
        "/config/rtnsrc",
        "/preamp/rtnsw",
        "/preamp/rtntrim",
        "/config",
        "/preamp",
    ]
    .into_iter()
    .find_map(|suffix| address.strip_suffix(suffix).and_then(strip_of_root))
    .map(StripId)
}

impl XAirDriver {
    /// The USB side of a stereo return needs the audio interface. Models with
    /// a USB stick port keep only the fixed local source.
    pub fn supports_return_routing(&self) -> bool {
        self.model_facts()
            .is_some_and(|m| m.usb == models::UsbPort::Interface)
    }

    /// Every model answers the return selectors and trim. Reviews that copy a
    /// return's sends still watch them where they cannot be edited.
    pub(crate) fn observes_returns(&self) -> bool {
        self.known_model()
    }

    fn return_route_root(&self, strip: StripId) -> anyhow::Result<String> {
        let (kind, root) = strip_root(strip.0)?;
        anyhow::ensure!(
            self.observes_returns() && kind == openfader_core::StripKind::Ret,
            "xair: stereo return routing unavailable on this strip"
        );
        Ok(root)
    }

    /// OSC offers no atomic selector read. Refuse an unstable pair of samples.
    pub async fn return_route(&self, strip: StripId) -> anyhow::Result<ReturnRoute> {
        let root = self.return_route_root(strip)?;
        let generation = self.connection_generation.load(Ordering::Acquire);
        let session = self.session().await?.as_ref().unwrap().clone();
        let state = ReturnRoute::sample(&session, &root).await?;
        anyhow::ensure!(
            ReturnRoute::sample(&session, &root).await? == state
                && self.connection_generation.load(Ordering::Acquire) == generation,
            "xair: stereo return route or connection changed while reading"
        );
        Ok(state)
    }

    /// A trim gesture applies only to the source and stereo pair reviewed
    /// by its owner. Serialize it with both selector writes, including edits
    /// to the stored pair while USB is inactive.
    pub async fn write_return_trim_checked(
        &self,
        strip: StripId,
        review: ReturnReview,
        db: f32,
        check: &(dyn Fn(&[StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let arg = OscType::Float(input::return_trim_to_wire(db)?);
        let desired = ReturnReview {
            trim_db: db,
            ..review
        };
        self.write_return_checked(strip, review, desired, ("preamp/rtntrim", arg), check)
            .await
    }

    /// Switch only one selector. In particular, editing the stored USB pair
    /// while the local source is active must never switch to USB.
    pub async fn set_return_route_guarded(
        &self,
        strip: StripId,
        review: ReturnReview,
        desired: ReturnRoute,
        check: &(dyn Fn(&[StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let expected = review.route;
        anyhow::ensure!(
            expected.valid() && desired.valid(),
            "invalid stereo return route"
        );
        anyhow::ensure!(
            expected.usb_pair == desired.usb_pair || expected.bank == desired.bank,
            "change one stereo return selector at a time"
        );
        let (leaf, value) = if expected.usb_pair != desired.usb_pair {
            ("config/rtnsrc", desired.usb_pair)
        } else {
            ("preamp/rtnsw", desired.bank)
        };
        let arg = OscType::Int(i32::from(value));
        let wanted = ReturnReview {
            route: desired,
            ..review
        };
        self.write_return_checked(strip, review, wanted, (leaf, arg), check)
            .await
    }

    async fn write_return_checked(
        &self,
        strip: StripId,
        review: ReturnReview,
        mut wanted: ReturnReview,
        (leaf, arg): (&str, OscType),
        check: &(dyn Fn(&[StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.supports_return_routing(),
            "xair: this model has no USB return source"
        );
        let root = self.return_route_root(strip)?;
        let _lane = self.preamp_write.lock().await;
        let authorize = || {
            self.require_return_review(strip, review)?;
            check(&[strip])
        };
        authorize()?;
        let session = self.session().await?.as_ref().unwrap().clone();
        anyhow::ensure!(
            self.return_review(strip).await? == review,
            "xair: stereo return changed; reopen the control"
        );
        authorize()?;
        if review == wanted {
            return Ok(());
        }
        let path = format!("{root}/{leaf}");
        let mut pending = review::Pending::new(self, strip, review);
        if let Some(slot) = fx_return_slot(strip.0).filter(|_| wanted.route != review.route) {
            self.send_fx_route(
                &session,
                fx_routes::Change::Return(slot, review.route, &mut pending.sent),
                &path,
                arg,
                &authorize,
            )
            .await?;
        } else {
            session.send_checked(&path, vec![arg], &authorize).await?;
            pending.sent = true;
        }

        wanted.revision = review.revision.wrapping_add(1);
        async {
            self.settle_return(strip, &session, &root, review, wanted)
                .await?;
            check(&[strip])
        }
        .await
        .map_err(|error| anyhow::anyhow!("Stereo return result uncertain. {error}"))?;
        pending.sent = false;
        Ok(())
    }
}
