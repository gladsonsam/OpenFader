//! Compare independent Main controls only. The group scope checks assignment,
//! source, links and memberships. The arranger re-reads both controls and
//! validates the native fader detent. No step is ever constructed here.
use super::*;
use openfader_core::layer_action::DraftInput;

impl XAirDriver {
    pub fn mix_draft_connection(&self) -> Option<u64> {
        (self.layer_actions_available() && self.fader_grid().is_some())
            .then(|| self.connection_generation.load(Ordering::Acquire))
    }

    pub fn mix_draft_revision(&self, strip: StripId) -> Option<u64> {
        self.mix_draft_connection()?;
        self.check_channel(strip.0).ok()?;
        Some(
            self.preamp_scope
                .routes
                .get(usize::from(strip.0))?
                .load(Ordering::Acquire),
        )
    }

    // A new fader or mute can be compared as a difference. A new
    // source gain can expose an entirely different level on unmute.
    pub(super) async fn draft_identity(
        &self,
        session: &OscSession,
        generation: u64,
        strip: StripId,
        input: &SceneInput,
        revision: u64,
    ) -> Result<(serde_json::Value, String)> {
        let mode = *input.selectors.get("bank").context("Missing input bank")?;
        let index = *input
            .selectors
            .get(if mode == 1 { "usb" } else { "analog" })
            .context("Missing input source")?;
        let source = preamp::ActiveSource { mode, index };
        let level = self
            .reviewed_input_level(session, generation, strip, &source)
            .await?;
        // A rebase compares both selectors, the active bank and the exact
        // gain/trim, which a line input does not have. The physical address and revisions stay in the private
        // live identity and never become authority in a local document.
        let analog = input
            .selectors
            .get("analog")
            .context("Missing input source")?;
        let usb = input.selectors.get("usb").context("Missing USB source")?;
        let gain = level
            .as_ref()
            .map_or_else(|| "none".to_owned(), |level| format!("{:08x}", level.2));
        let witness = format!("v1:{mode}:{analog}:{usb}:{gain}");
        Ok((
            serde_json::json!([revision, input.selectors, level]),
            witness,
        ))
    }

    pub async fn mix_draft_input(
        &self,
        strip: StripId,
        check: Check<'_>,
    ) -> std::result::Result<DraftInput, &'static str> {
        const UNAVAILABLE: &str = "Input unavailable";
        const CHANGED: &str = "Input changed";
        let connection = self.mix_draft_connection().ok_or(UNAVAILABLE)?;
        let revision = self.mix_draft_revision(strip).ok_or(UNAVAILABLE)?;
        let guard = || -> Result<()> {
            check()?;
            ensure!(
                self.mix_draft_connection() == Some(connection)
                    && self.mix_draft_revision(strip) == Some(revision),
                CHANGED
            );
            Ok(())
        };
        guard().map_err(|_| CHANGED)?;
        let session = self
            .session()
            .await
            .map_err(|_| UNAVAILABLE)?
            .as_ref()
            .ok_or(UNAVAILABLE)?
            .clone();
        let mut rx = session.subscribe_received_updates();
        let sample = read_scope(self.model_facts(), &session, &[strip], false, false)
            .await
            .map_err(|_| UNAVAILABLE)?;
        let (_, root) = strip_root(strip.0).map_err(|_| UNAVAILABLE)?;
        let selector = |suffix: &str| {
            sample
                .int(&format!("{root}/{suffix}"))
                .map_err(|_| UNAVAILABLE)
        };
        if pairs::verify(&sample, strip, None).is_err() {
            return Err("Linked input");
        }
        if selector("mix/lr")? != 1 {
            return Err("Off Main");
        }
        if selector("grp/dca")? != 0 || selector("grp/mute")? != 0 {
            return Err("Mixer group");
        }
        let input = scope(&sample, strip, None).map_err(|_| "No input source")?;
        let mut observed = self
            .layer_controls(
                &[Control::Fader],
                &[strip],
                Some(std::slice::from_ref(&input)),
                None,
                &|sending| {
                    ensure!(!sending, "Read only");
                    guard()
                },
            )
            .await
            .map_err(|_| UNAVAILABLE)?;
        let (identity, source_witness) = self
            .draft_identity(&session, connection, strip, &input, revision)
            .await
            .map_err(|_| UNAVAILABLE)?;
        drain(&mut rx, &sample).map_err(|_| CHANGED)?;
        guard().map_err(|_| CHANGED)?;
        let state = observed.pop().ok_or(UNAVAILABLE)?.state;
        let (Setting::Fader(fader), Some(Setting::Mute(mute))) = (state.setting, state.companion)
        else {
            return Err(UNAVAILABLE);
        };
        // The arranger includes its write-lane revision. An ordinary fader
        // move should appear as a difference, not a different input.
        Ok(DraftInput {
            name: state.name,
            source: state.source,
            identity,
            source_witness: Some(source_witness),
            fader,
            mute,
        })
    }
}
