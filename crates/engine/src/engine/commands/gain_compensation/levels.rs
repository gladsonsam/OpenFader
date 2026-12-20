//! Bind a provider review and its readbacks to the exact strip and send
//! fields. The same cache barrier as monitor copy protects published values.
use super::*;
use openfader_core::mix_copy;

impl Engine {
    pub(super) fn gain_fields(
        &self,
        req: &Request,
        strip: StripId,
        preview: &Preview,
    ) -> Result<()> {
        let driver = self.drv(&req.driver);
        let eligibility = match req.field.as_deref() {
            Some(field) => driver
                .gain_alternatives()
                .into_iter()
                .find(|e| e.field == field),
            None => driver.gain_eligibility(),
        }
        .context("Input unavailable")?;
        let all = req.all_monitors == Some(true);
        ensure!(
            (!all || eligibility.all_monitors)
                && (all || preview.additional_monitors.is_empty())
                && preview.field == eligibility.field
                && eligibility.sources.contains(&preview.source)
                && preview.trim_db.is_finite()
                && preview.deltas_db.windows(2).all(|w| w[0] < w[1]),
            "Invalid gain scope"
        );
        let mut members = HashSet::new();
        let mut fields = HashSet::from([&preview.field]);
        let mut destinations = Vec::new();
        for monitor in preview.monitors() {
            ensure!(
                !monitor.tap.is_empty()
                    && monitor.send_db.is_finite()
                    && monitor.members.first() == Some(&monitor.destination)
                    && monitor.members.len() == monitor.send_fields.len()
                    && monitor
                        .members
                        .iter()
                        .all(|k| Some(k) != req.key.as_ref() && members.insert(k))
                    && monitor
                        .send_fields
                        .iter()
                        .all(|f| !f.is_empty() && fields.insert(f)),
                "Invalid monitor scope"
            );
            destinations.extend(monitor.members.iter().cloned());
        }
        let expected = self.monitor_level_fields(&req.driver, &destinations, &[strip])?;
        ensure!(
            expected.iter().copied().eq(preview
                .monitors()
                .flat_map(|m| m.send_fields.iter().map(String::as_str))),
            "Monitor routes changed"
        );
        Ok(())
    }
}

// Receipts count whole, ordered physical writes. A stereo level counts
// once, and only if every declared field is present with the exact value.
pub(super) fn verified(
    preview: &Preview,
    key: &str,
    delta: f32,
    progress: &mut Progress,
    started: Instant,
    complete: bool,
) -> Result<mix_copy::Progress> {
    let mut writes = preview
        .monitors()
        .map(|m| {
            (
                m.send_fields.as_slice(),
                m.send_db - delta,
                Some(&m.destination),
            )
        })
        .collect::<Vec<_>>();
    writes.insert(
        if delta < 0.0 { 0 } else { writes.len() },
        (
            std::slice::from_ref(&preview.field),
            preview.trim_db + delta,
            None,
        ),
    );
    ensure!(
        progress.attempted <= writes.len()
            && progress.confirmed <= progress.attempted
            && progress.confirmed + usize::from(progress.pending.is_some()) == progress.attempted
            && progress
                .pending
                .as_ref()
                .is_none_or(|field| *field == writes[progress.confirmed].0[0])
            && (!complete || progress.confirmed == writes.len())
            && progress.trim_db.is_none()
            && progress.send_db.is_none()
            && progress.monitor_levels.is_empty(),
        "Incomplete gain readback"
    );
    let mut reads = progress.readbacks.iter();
    let interval = started..=Instant::now();
    for (fields, level, destination) in writes.into_iter().take(progress.confirmed) {
        for field in fields {
            let read = reads.next().context("Missing monitor readback")?;
            ensure!(
                read.key == key
                    && read.field == *field
                    && read.value == level
                    && interval.contains(&read.started),
                "Monitor readback changed"
            );
        }
        if let Some(bus) = destination {
            if bus == &preview.primary.destination {
                progress.send_db = Some(level);
            }
            if !preview.additional_monitors.is_empty() {
                progress.monitor_levels.insert(bus.clone(), level);
            }
        } else {
            progress.trim_db = Some(level);
        }
    }
    ensure!(reads.next().is_none(), "Extra gain readback");
    Ok(mix_copy::Progress {
        attempted: progress.attempted,
        confirmed: progress.confirmed,
        pending: progress
            .pending
            .as_ref()
            .map(|field| (key.to_owned(), field.clone())),
        readbacks: std::mem::take(&mut progress.readbacks),
    })
}
