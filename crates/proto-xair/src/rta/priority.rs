//! Read the desk's complete solo bank. A partial push can invalidate the
//! measurement immediately, but cannot select audio on its own.

use super::*;
use crate::{addrs::SOLO_SW, exclusive_solo::decode_bank, monitor::solo_strip};

#[derive(Clone, Copy)]
pub(super) struct Bank {
    at: Instant,
    mask: u64,
}

impl Bank {
    pub(super) async fn read(session: &OscSession) -> Option<Self> {
        let (at, reply) = session
            .query_received_timeout(SOLO_SW, TIMEOUT)
            .await
            .ok()?;
        Some(Self {
            at,
            mask: decode_bank(&reply)?,
        })
    }

    pub(super) fn conflicts(self, at: Instant, msg: &OscMessage) -> bool {
        if at <= self.at {
            return false;
        }
        let address = msg.addr.as_str();
        if address == SOLO_SW {
            return decode_bank(msg) != Some(self.mask);
        }
        if address == "/node" {
            return matches!(msg.args.as_slice(), [OscType::String(s)] if
                s.lines().any(|line| line.starts_with(SOLO_SW)));
        }
        let Some(leaf) = address.strip_prefix(SOLO_SW) else {
            return false;
        };
        let bit = leaf
            .strip_prefix('/')
            .and_then(|s| s.parse::<usize>().ok())
            .and_then(|n| n.checked_sub(1))
            .filter(|&n| n < crate::target_solo::SIZE);
        let Some(bit) = bit else {
            return true;
        };
        !matches!(msg.args.as_slice(), [OscType::Int(v)] if *v == ((self.mask >> bit) & 1) as i32)
    }

    pub(super) fn fresh(self) -> bool {
        self.at.elapsed() < FRESH
    }
}

pub(super) struct Priority {
    pub(super) base: StripId,
    pub(super) bank: Option<Bank>,
    position: i32,
}

impl Priority {
    pub(super) async fn new(session: &OscSession, base: StripId, position: i32) -> Self {
        Self {
            base,
            position,
            bank: Bank::read(session).await,
        }
    }

    pub(super) async fn refresh(&mut self, session: &OscSession) {
        self.bank = Bank::read(session).await;
    }

    /// Multiple active switches have no unique measured strip. Unknown
    /// switches and non-audio groups must not fall through to the base.
    pub(super) fn target(&self) -> Option<(i32, i32)> {
        let bank = self.bank.filter(|b| b.fresh())?;
        let strip = match bank.mask.count_ones() {
            0 => self.base,
            1 => StripId(solo_strip(
                bank.mask.trailing_zeros() as usize,
                crate::addrs::XAirModel::Xr18,
            )?),
            _ => return None,
        };
        let source = strip_source(strip).ok()?;
        Some((
            source,
            if (0..=15).contains(&source) {
                self.position
            } else {
                0
            },
        ))
    }
}
