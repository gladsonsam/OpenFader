//! FX rack: 8 slots with `/fx/N/type`, `/fx/N/par/NN` and, for slots 1 to 4,
//! `/fx/N/source/l|r` (protocol reference v4.09-02, appendix p166).
//!
//! Slots 1 to 4 choose from 61 effects and slots 5 to 8 from 34. What a parameter
//! means depends on the effect, which is in [`catalogue`]; [`wire`] converts the
//! values. A write reads the effect again afterwards and fails if it changed.
pub mod catalogue;
mod units;
pub mod wire;
pub mod words;

use crate::X32Driver;
use anyhow::ensure;

/// Slots 1..4: full catalogue (indices 0..60).
pub const FX_TYPES_1_4: &[&str] = &[
    "HALL", "AMBI", "RPLT", "ROOM", "CHAM", "PLAT", "VREV", "VRM", "GATE", "RVRS", "DLY", "3TAP",
    "4TAP", "CRS", "FLNG", "PHAS", "DIMC", "FILT", "ROTA", "PAN", "SUB", "D/RV", "CR/R", "FL/R",
    "D/CR", "D/FL", "MODD", "GEQ2", "GEQ", "TEQ2", "TEQ", "DES2", "DES", "P1A", "P1A2", "PQ5",
    "PQ5S", "WAVD", "LIM", "CMB", "CMB2", "FAC", "FAC1M", "FAC2", "LEC", "LEC2", "ULC", "ULC2",
    "ENH2", "ENH", "EXC2", "EXC", "IMG", "EDI", "SON", "AMP2", "AMP", "DRV2", "DRV", "PIT2", "PIT",
];

/// Slots 5..8: insertable effects only (indices 0..33).
pub const FX_TYPES_5_8: &[&str] = &[
    "GEQ2", "GEQ", "TEQ2", "TEQ", "DES2", "DES", "P1A", "P1A2", "PQ5", "PQ5S", "WAVD", "LIM",
    "FAC", "FAC1M", "FAC2", "LEC", "LEC2", "ULC", "ULC2", "ENH2", "ENH", "EXC2", "EXC", "IMG",
    "EDI", "SON", "AMP2", "AMP", "DRV2", "DRV", "PHAS", "FILT", "PAN", "SUB",
];

pub const FX_SLOTS: u8 = 8;
pub const FX_MAX_PAR: u8 = 64;

fn check_slot(slot: u8) -> anyhow::Result<u8> {
    ensure!((1..=FX_SLOTS).contains(&slot), "x32: FX slot out of range");
    Ok(slot)
}

fn check_par(param: u8) -> anyhow::Result<u8> {
    ensure!(
        (0..FX_MAX_PAR).contains(&param),
        "x32: FX param out of range"
    );
    Ok(param)
}

/// Type table for a slot (1-based).
pub fn fx_types(slot: u8) -> anyhow::Result<&'static [&'static str]> {
    check_slot(slot)?;
    Ok(if slot <= 4 {
        FX_TYPES_1_4
    } else {
        FX_TYPES_5_8
    })
}

pub fn fx_type_name(slot: u8, index: u8) -> Option<&'static str> {
    fx_types(slot).ok()?.get(index as usize).copied()
}

pub fn fx_type_index(slot: u8, name: &str) -> Option<u8> {
    fx_types(slot)
        .ok()?
        .iter()
        .position(|n| *n == name)
        .map(|i| i as u8)
}

/// The effects that the mixer named on one connection. A value alone does not
/// say what it means.
#[derive(Default)]
pub(crate) struct ReportedFx([Option<u8>; FX_SLOTS as usize]);

impl ReportedFx {
    /// After lost messages a slot may hold another effect.
    pub(crate) fn clear(&mut self) {
        self.0 = Default::default();
    }

    /// `(slot, id, value)` of an effect or one of its values that the mixer sent.
    pub(crate) fn note(&mut self, msg: &rosc::OscMessage) -> Option<(u8, String, f32)> {
        let (slot, leaf) = msg.addr.strip_prefix("/fx/")?.split_once('/')?;
        let slot = check_slot(slot.parse().ok()?).ok()?;
        let named = &mut self.0[usize::from(slot) - 1];
        if leaf == "type" {
            let index = u8::try_from(crate::mapping::strict_int(msg).ok()?).ok()?;
            *named = fx_type_name(slot, index).map(|_| index);
            return named.map(|index| (slot, "_fx_type".into(), f32::from(index)));
        }
        let par: u8 = leaf.strip_prefix("par/")?.parse().ok()?;
        let code = fx_type_name(slot, (*named)?)?;
        let [arg] = msg.args.as_slice() else {
            return None;
        };
        let value = wire::decode_fx_par(code, par, arg).ok()?;
        Some((slot, format!("_fx_par{par:02}"), value))
    }
}

/// How far apart two readings of the same setting can be.
fn reading_eps(code: &str, param: u8) -> f32 {
    match catalogue::param_info(code, param + 1)
        .and_then(|info| info.options)
        .map(|options| options.len())
    {
        Some(n) if n >= 2 => 1.0 / (2 * (n - 1)) as f32 + 1e-6,
        // Continuous: float roundoff only.
        _ => crate::codec::WIRE_EPS,
    }
}

/// Half of the widest step. The mixer keeps continuous settings in 6 to some
/// hundred steps, and the protocol does not tell which setting has how many.
const HALF_STEP: f32 = 0.1;
/// Half a step of most settings.
const SMALL_STEP: f32 = 0.025;

fn is_continuous(code: &str, param: u8) -> bool {
    catalogue::param_info(code, param + 1).is_some_and(|info| info.options.is_none())
}

fn decode_reply(code: &str, param: u8, reply: &rosc::OscMessage) -> anyhow::Result<f32> {
    let [arg] = reply.args.as_slice() else {
        anyhow::bail!("x32: FX parameter reply must carry exactly one argument");
    };
    wire::decode_fx_par(code, param + 1, arg)
}

impl X32Driver {
    fn fx_type_addr(slot: u8) -> anyhow::Result<String> {
        check_slot(slot)?;
        Ok(format!("/fx/{slot}/type"))
    }

    fn fx_par_addr(slot: u8, param: u8) -> anyhow::Result<String> {
        check_slot(slot)?;
        check_par(param)?;
        Ok(format!("/fx/{slot}/par/{:02}", param + 1))
    }

    pub async fn get_fx_type_index(&self, slot: u8) -> anyhow::Result<u8> {
        let index = self.read_int(&Self::fx_type_addr(slot)?).await?;
        let table = fx_types(slot)?;
        ensure!(
            (0..table.len() as i32).contains(&index),
            "x32: FX type index out of range"
        );
        Ok(index as u8)
    }

    pub async fn set_fx_type_index(&self, slot: u8, index: u8) -> anyhow::Result<()> {
        let table = fx_types(slot)?;
        ensure!(
            (index as usize) < table.len(),
            "x32: FX type index out of range for slot {slot}"
        );
        let session = self.session()?;
        let _guard = self.writes.write().await;
        self.ensure_current(&session)?;
        let wanted = i32::from(index);
        let agrees = |reply: &rosc::OscMessage| {
            crate::mapping::strict_int(reply).is_ok_and(|live| live == wanted)
        };
        let path = Self::fx_type_addr(slot)?;
        let Some(reply) = self
            .send_and_read(&session, &path, rosc::OscType::Int(wanted), &agrees)
            .await?
        else {
            return Ok(());
        };
        let actual = crate::mapping::strict_int(&reply).map_err(|e| anyhow::anyhow!("x32: {e}"))?;
        ensure!(
            actual == index as i32,
            "x32: FX type readback did not match the requested write"
        );
        Ok(())
    }

    pub async fn read_fx_par(&self, slot: u8, param: u8) -> anyhow::Result<f32> {
        self.read_fx_par_typed(slot, param, None).await
    }

    pub async fn write_fx_par(&self, slot: u8, param: u8, value: f32) -> anyhow::Result<()> {
        self.write_fx_par_checked(slot, param, value, None).await
    }

    /// Encoded single-param write for scene recall: sends the already
    /// validated `arg`, then re-reads the type leaf (a change mid-row fails
    /// with the expected code named) and the value leaf. Enum readback
    /// must land on the requested option index. A continuous value is sent
    /// again until it reads back exactly; what then still differs is the
    /// mixer's own rounding, up to [`HALF_STEP`].
    pub async fn write_fx_par_encoded(
        &self,
        slot: u8,
        param: u8,
        code: &str,
        expected_index: u8,
        value: f32,
        arg: rosc::OscType,
    ) -> anyhow::Result<f32> {
        check_slot(slot)?;
        check_par(param)?;
        let addr = Self::fx_par_addr(slot, param)?;
        let eps = reading_eps(code, param);
        let agrees = |reply: &rosc::OscMessage| {
            let read = reply.args.first().map(|arg| wire::decode_fx_par(code, param + 1, arg));
            matches!(read, Some(Ok(live)) if (live - value).abs() <= eps)
        };
        let reply = {
            let session = self.session()?;
            let _guard = self.setting_guard(&session, &addr).await;
            self.ensure_current(&session)?;
            let Some(reply) = self.send_and_read(&session, &addr, arg, &agrees).await? else {
                return Ok(value);
            };
            reply
        };
        let live = self.get_fx_type_index(slot).await?;
        ensure!(
            live == expected_index,
            "x32: FX {slot} type changed during recall (expected {code})"
        );
        let actual = decode_reply(code, param, &reply)?;
        // It was sent several times, so what is left is rounding.
        let off = (actual - value).abs();
        ensure!(
            off <= eps || is_continuous(code, param) && off <= HALF_STEP,
            "x32: FX {slot}/{code}/par{:02} readback did not match requested value {value} (observed {actual}, tolerance {eps})",
            param + 1
        );
        Ok(actual)
    }

    /// Slot-aware canonical effect identity: the wire index is only
    /// meaningful with its slot domain (index 28 is GEQ on slots 1..4,
    /// DRV on slots 5..8); the global catalogue `code` is stable.
    pub fn fx_effect_code(slot: u8, index: u8) -> anyhow::Result<&'static str> {
        fx_type_name(slot, index).ok_or_else(|| {
            anyhow::anyhow!("x32: FX type index {index} out of range for slot {slot}")
        })
    }

    /// Typed single-query param read with an already-known effect index
    /// (connect burst / poller fast path). `None` (unknown/unreadable type)
    /// falls back to the two-query path via the live type leaf.
    pub async fn read_fx_par_typed(
        &self,
        slot: u8,
        param: u8,
        effect: Option<u8>,
    ) -> anyhow::Result<f32> {
        check_slot(slot)?;
        check_par(param)?;
        let index = match effect {
            Some(i) => i,
            None => self.get_fx_type_index(slot).await?,
        };
        let code = Self::fx_effect_code(slot, index)?;
        let addr = Self::fx_par_addr(slot, param)?;
        let session = self.session()?;
        let msg = session.query_timeout(&addr, crate::QUERY_TIMEOUT).await?;
        self.ensure_current(&session)?;
        decode_reply(code, param, &msg)
    }

    /// Type-bound, race-guarded param write: the live type selects the
    /// encode row, the write carries the documented wire type, and the type
    /// is re-read before the value readback. A type change mid-write (or a
    /// mismatch against `expected_effect`) fails instead of confirming a
    /// value against an unrelated algorithm. Out-of-count pars bail before
    /// any I/O.
    pub async fn write_fx_par_checked(
        &self,
        slot: u8,
        param: u8,
        value: f32,
        expected_effect: Option<u8>,
    ) -> anyhow::Result<()> {
        check_slot(slot)?;
        check_par(param)?;
        let index = self.get_fx_type_index(slot).await?;
        if let Some(expected) = expected_effect {
            ensure!(
                index == expected,
                "x32: FX {slot} type changed during write"
            );
        }
        let code = Self::fx_effect_code(slot, index)?;
        let arg = wire::encode_fx_par(code, param + 1, value)?;
        let addr = Self::fx_par_addr(slot, param)?;
        let before = self.read_fx_par_typed(slot, param, Some(index)).await?;
        self.send(&addr, arg).await?;
        let index_after = self.get_fx_type_index(slot).await?;
        ensure!(
            index_after == index,
            "x32: FX {slot} type changed during write ({} -> {}); value uncertain",
            fx_type_name(slot, index).unwrap_or("?"),
            fx_type_name(slot, index_after).unwrap_or("?")
        );
        let eps = reading_eps(code, param);
        let agrees = |reply: &rosc::OscMessage| {
            decode_reply(code, param, reply).is_ok_and(|read| (read - value).abs() <= eps)
        };
        let session = self.session()?;
        let reply = session.query_written(&addr, crate::QUERY_TIMEOUT, &agrees).await?;
        self.ensure_current(&session)?;
        let actual = decode_reply(code, param, &reply)?;
        let off = (actual - value).abs();
        // The mixer rounds to its own steps. The value from before the write
        // counts only where it can be that step.
        let nearest = if (actual - before).abs() > crate::codec::WIRE_EPS {
            HALF_STEP
        } else {
            SMALL_STEP
        };
        ensure!(
            off <= eps || is_continuous(code, param) && off <= nearest,
            "x32: FX {slot}/{code}/par{:02} readback did not match requested value {value} (observed {actual}, tolerance {eps})",
            param + 1
        );
        Ok(())
    }
}
