//! Captured return guard. Both selector rows and the trim share it, bound to
//! the same physical return.
use super::*;
use anyhow::{ensure, Context, Result};
use input::RETURN_TRIM_ID;
use openfader_core::StripKind;
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub const TRIM_SCOPE: &str = "xair:return_scope";

/// Global strips of the stereo returns.
pub fn strips() -> impl Iterator<Item = StripId> {
    XAIR_TOPOLOGY
        .iter()
        .filter(|family| family.kind == StripKind::Ret)
        .flat_map(|family| family.first..family.end())
        .map(|i| StripId(i as u16))
}

pub fn is_strip(strip: StripId) -> bool {
    strips().any(|s| s == strip)
}

pub fn guard(strip: StripId, review: ReturnReview) -> Value {
    json!({
        "strip": strip.0, "members": [strip.0],
        "generation": review.generation, "revision": review.revision,
        (USB_TARGET): review.route.usb_pair, (BANK_TARGET): review.route.bank,
        "trim_db": review.trim_db,
    })
}

pub fn parse_guard(value: &Value) -> Result<(StripId, ReturnReview)> {
    let fields = value
        .as_object()
        .context("expected a stereo return guard")?;
    let number = |field: &str| {
        fields
            .get(field)
            .and_then(Value::as_u64)
            .context("invalid stereo return guard field")
    };
    let strip = StripId(u16::try_from(number("strip")?)?);
    let route = ReturnRoute {
        usb_pair: u8::try_from(number(USB_TARGET)?)?,
        bank: u8::try_from(number(BANK_TARGET)?)?,
    };
    ensure!(
        is_strip(strip) && route.valid(),
        "invalid stereo return guard"
    );
    let review = ReturnReview {
        route,
        generation: number("generation")?,
        revision: number("revision")?,
        trim_db: fields
            .get("trim_db")
            .and_then(Value::as_f64)
            .context("Missing return trim")? as f32,
    };
    let mut expected = guard(strip, review);
    if fields.contains_key("active") {
        expected["active"] = json!(route.bank != 0);
    }
    ensure!(*value == expected, "Invalid stereo return guard");
    Ok((strip, review))
}

/// Expected state for a trim write: the source it belongs to and its value.
pub fn trim_context(strip: StripId, review: ReturnReview) -> BTreeMap<String, ParamValue> {
    BTreeMap::from([
        (
            TRIM_SCOPE.into(),
            ParamValue::Text(guard(strip, review).to_string()),
        ),
        (RETURN_TRIM_ID.into(), ParamValue::Float(review.trim_db)),
    ])
}

impl XAirDriver {
    /// Write the trim only while the captured source and trim are current.
    pub async fn write_return_trim_guarded(
        &self,
        strip: StripId,
        value: ParamValue,
        expected: &BTreeMap<String, ParamValue>,
        check: &(dyn Fn(&[StripId]) -> Result<()> + Send + Sync),
    ) -> Result<()> {
        let (ParamValue::Float(db), Some(ParamValue::Text(scope))) =
            (value, expected.get(TRIM_SCOPE))
        else {
            anyhow::bail!("Expected USB return trim and current source")
        };
        let (captured, review) = parse_guard(&serde_json::from_str(scope)?)?;
        ensure!(
            captured == strip
                && expected.len() == 2
                && expected.get(RETURN_TRIM_ID) == Some(&ParamValue::Float(review.trim_db)),
            "USB return trim or source changed"
        );
        self.write_return_trim_checked(strip, review, db, check)
            .await
    }
}
