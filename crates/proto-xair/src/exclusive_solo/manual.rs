//! Manual monitoring shares the exclusive audition's ordered observations.
//! The public target is always a real strip key, including return channels.
use super::*;
use crate::target_solo::MAPPED;
mod write;

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Toggle(usize),
    Release(usize),
    Clear,
}

impl Action {
    fn from_row(row: &DestinationControl) -> anyhow::Result<Self> {
        if row.surface == "solo_clear" {
            return Ok(Self::Clear);
        }
        let index = (0..SIZE)
            .find(|&i| key(i).as_ref() == Some(&row.target))
            .ok_or_else(|| anyhow::anyhow!("Unknown solo strip"))?;
        match row.surface.as_str() {
            "manual_solo" => Ok(Self::Toggle(index)),
            "solo_release" => Ok(Self::Release(index)),
            _ => anyhow::bail!("Unsupported solo action"),
        }
    }

    fn index(self) -> Option<usize> {
        match self {
            Self::Toggle(i) | Self::Release(i) => Some(i),
            Self::Clear => None,
        }
    }
}

impl Cache {
    fn manual_control(&self, action: Action, roster: &[String]) -> Option<DestinationControl> {
        let index = action.index();
        let (target, mask) = if let Some(i) = index {
            (key(i)?, self.manual.mask(i))
        } else {
            ("monitor".to_string(), Some(MAPPED))
        };
        let (surface, id, label) = match action {
            Action::Toggle(_) => ("manual_solo", "solo", "Solo"),
            Action::Release(_) => ("solo_release", "release_solo", "Release solo"),
            Action::Clear => ("solo_clear", "clear_solos", "Clear all solos"),
        };
        // DCA monitoring may affect every member. Keep its complete access scope.
        let members = match (index, mask) {
            (None | Some(50..=53), _) => roster.to_vec(),
            (Some(_), Some(bits)) if bits.count_ones() == 2 => vec![
                key(bits.trailing_zeros() as usize)?,
                key(bits.trailing_zeros() as usize + 1)?,
            ],
            _ => vec![target.clone()],
        };
        let current = self
            .bank
            .filter(|_| self.pending == 0 && self.full_at.is_some_and(|t| t.elapsed() <= FRESH))
            .map(|bank| DestinationValue {
                value: f32::from(index.map_or(bank != 0, |i| bank & (1 << i) != 0)),
                verified: true,
            });
        // Keep the observed switch visible when the key selector, peer,
        // link or unused positions prevent edits. Offer no transition then.
        let editable = self.fresh()
            && self.pending == 0
            && self.bank.is_some_and(|bank| {
                bank & !MAPPED == 0
                    && mask.is_some_and(|bits| {
                        action == Action::Clear
                            || (self.owner.is_none() && (bank & bits == 0 || bank & bits == bits))
                    })
            });
        let choices = [(0., "Off"), (1., "On")]
            .into_iter()
            .filter(|(value, _)| {
                current.as_ref().is_none_or(|v| v.value == *value)
                    || (editable && (matches!(action, Action::Toggle(_)) || *value == 0.))
            })
            .map(|(value, label)| DestinationChoice {
                value,
                label: label.into(),
            })
            .collect();
        Some(DestinationControl {
            active_when: None,
            read_only: false,
            revision: Some(self.manual.revision(mask.unwrap_or(MAPPED))),
            generation: Some(self.generation),
            preset: false,
            members,
            target_label: if index.is_none() {
                "Monitor".to_string()
            } else {
                target.clone()
            },
            target,
            target_name: None,
            send_slot: None,
            surface: surface.into(),
            description: match action {
                Action::Toggle(_) => "Monitoring solo switch.",
                Action::Release(_) => "Release a solo set by another operator.",
                Action::Clear => "Release every operator’s solos. Key listen is separate.",
            }
            .into(),
            id: id.into(),
            label: label.into(),
            tap_tempo: false,
            switch: None,
            gesture: None,
            choices,
            range: None,
            current,
        })
    }
}

fn roster() -> Option<Vec<String>> {
    (0..SIZE)
        .filter(|i| MAPPED & (1 << i) != 0)
        .map(key)
        .collect()
}

impl XAirDriver {
    pub(crate) fn refresh_target_solo(&self, session: Arc<OscSession>) {
        if !self.known_model() {
            return;
        }
        let task = tokio::spawn(async move {
            let _ = session.query_timeout(addrs::SOLO_SW, TIMEOUT).await;
        });
        self.tasks.lock().unwrap().push(task);
    }

    pub(crate) fn target_solo_controls(&self) -> Vec<DestinationControl> {
        if !self.known_model() || !self.connected.load(Ordering::Acquire) {
            return vec![];
        }
        let Some(roster) = roster() else {
            return vec![];
        };
        let c = self.exclusive_solo.lock().unwrap();
        if c.generation != self.connection_generation.load(Ordering::Acquire) {
            return vec![];
        }
        let mut rows = Vec::with_capacity(roster.len() + 1);
        for i in (0..SIZE).filter(|i| MAPPED & (1 << i) != 0) {
            let Some(row) = c.manual_control(Action::Toggle(i), &roster) else {
                return vec![];
            };
            if row.current.as_ref().is_some_and(|v| v.value == 1.) && row.allows_value(0.) {
                rows.extend(c.manual_control(Action::Release(i), &roster));
            }
            rows.push(row);
        }
        rows.extend(c.manual_control(Action::Clear, &roster));
        rows
    }
}
