//! Restore both stored picks without briefly switching a stereo partner to
//! the wrong dormant input. The preamp preference and link are already live.
use super::*;

impl XAirDriver {
    pub async fn restore_input_reviews(
        &self,
        wanted: &[InputRoute],
        check: &Check<'_>,
    ) -> Result<()> {
        ensure!(
            wanted.len() == usize::from(addrs::INPUT_CHANNELS),
            "Incomplete input routing"
        );
        let mut reviews = Vec::new();
        for first in (0..addrs::INPUT_CHANNELS).step_by(2) {
            check(&[])?;
            let pair = self.input_pair_review(StripId(first)).await?;
            if pair[0].coupled("bank") {
                ensure!(
                    pair[0].route.bank == pair[1].route.bank
                        && wanted[usize::from(first)].bank == wanted[usize::from(first + 1)].bank,
                    "Linked input banks disagree on channels {}–{}",
                    first + 1,
                    first + 2
                );
            }
            reviews.push(pair);
        }
        for (mut pair, &targets) in reviews.into_iter().zip(wanted.as_chunks::<2>().0) {
            let start = pair.map(|s| s.route.bank);
            // First patch the dormant selector on BOTH sides, then switch
            // banks and finally patch the previously active selector.
            for phase in 0..3 {
                for side in 0..2 {
                    let view = pair[side];
                    let mut next = view.route;
                    let target = if phase == 1 {
                        next.bank = targets[side].bank;
                        "bank"
                    } else if (phase == 0) == (start[side] == 0) {
                        next.usb = targets[side].usb;
                        "usb"
                    } else {
                        next.analog = targets[side].analog;
                        "analog"
                    };
                    if next == view.route {
                        continue;
                    }
                    check(&[])?;
                    self.write_input_review(view.strip, target, next, &view.guard("bank"), check)
                        .await?;
                    let mut expected = pair.map(|row| row.route);
                    expected[side] = next;
                    if view.coupled(target) {
                        expected[1 - side].bank = next.bank;
                    }
                    let refreshed = self.input_pair_review(pair[0].strip).await?;
                    for (i, row) in refreshed.iter().enumerate() {
                        ensure!(
                            row.route == expected[i]
                                && row.generation == pair[i].generation
                                && row.linked == pair[i].linked
                                && row.preamp == pair[i].preamp
                                && (row.route != pair[i].route || row.revision == pair[i].revision),
                            "Input routing changed during recall"
                        );
                    }
                    pair = refreshed;
                }
            }
            check(&[])?;
            ensure!(
                pair.map(|row| row.route) == targets
                    && self.input_pair_review(pair[0].strip).await? == pair,
                "Input routing changed during recall"
            );
        }
        check(&[])
    }
}
