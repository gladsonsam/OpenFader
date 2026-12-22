//! A PEQ gesture can move frequency, gain and Q together. Only the driver
//! encodes a complete band, using the verified current type and any untouched
//! coordinates. A one-dimensional edit still writes just its own leaf.
use super::*;

const fn band(index: usize) -> [&'static str; 5] {
    [
        "eq_on",
        inbound::EQ_TYPE_IDS[index],
        inbound::EQ_FREQ_IDS[index],
        inbound::EQ_GAIN_IDS[index],
        inbound::EQ_Q_IDS[index],
    ]
}

const BANDS: [[&str; 5]; 6] = [band(0), band(1), band(2), band(3), band(4), band(5)];

pub(super) fn fields(field: &str) -> &'static [&'static str] {
    if field == "eq_on" {
        return &["eq_on"];
    }
    BANDS
        .iter()
        .find(|ids| ids.contains(&field))
        .map_or(&[], |ids| ids.as_slice())
}

impl XAirDriver {
    pub fn linked_edit_group(&self, field: &str) -> &'static [&'static str] {
        if !self.known_model() {
            return &[];
        }
        fields(field)
            .get(2..)
            .filter(|ids| ids.contains(&field))
            .unwrap_or_default()
    }
}

fn eq_on(kind: StripKind, msg: &OscMessage, mode: i32) -> anyhow::Result<bool> {
    match (kind, msg.args.as_slice()) {
        (StripKind::In | StripKind::Ret, [OscType::Int(on @ 0..=1)]) => Ok(*on == 1),
        (
            StripKind::Bus | StripKind::Main,
            [OscType::Int(on @ 0..=1), OscType::Int(actual @ 0..=2)],
        ) if *actual == mode => Ok(*on == 1),
        _ => anyhow::bail!("EQ mode unavailable or changed"),
    }
}

pub(super) fn check_mode(msg: &OscMessage, before: &Snapshot) -> anyhow::Result<()> {
    let leaf = msg.addr.strip_suffix("/eq/mode");
    let Some(root) = leaf.or_else(|| msg.addr.strip_suffix("/eq")) else {
        return Ok(());
    };
    let ch = match root {
        "/lr" => inbound::LR_STRIP,
        path if path.starts_with("/bus/") => {
            strip_of_root(path).ok_or_else(|| anyhow::anyhow!("Invalid EQ bus"))?
        }
        _ => return Ok(()),
    };
    if let Some(row) = before.get(&ch) {
        let mode = match row.get("eq_mode") {
            Some(ParamValue::Float(value)) => *value as i32,
            _ => 0,
        };
        if leaf.is_some() {
            anyhow::ensure!(
                msg.args.as_slice() == [OscType::Int(mode)],
                "EQ mode changed"
            );
        } else {
            eq_on(strip_root(ch)?.0, msg, mode)?;
        }
    }
    Ok(())
}

async fn read_row(
    session: &OscSession,
    strip: StripId,
    field: &str,
    independent: bool,
) -> anyhow::Result<Row> {
    let (kind, root) = strip_root(strip.0)?;
    let parent = format!("{root}/eq");
    let mut row = Row::new();
    if field == "eq_on" {
        let msg = session.query(&parent).await?;
        // Only bypass is common to PEQ, graphic EQ and true EQ. Require
        // the displayed non-PEQ mode as a witness for each affected output.
        let mode = match (kind, msg.args.as_slice()) {
            (StripKind::Bus | StripKind::Main, [_, OscType::Int(mode @ 1..=2)]) => {
                row.insert("eq_mode", ParamValue::Float(*mode as f32));
                *mode
            }
            _ => 0,
        };
        row.insert("eq_on", ParamValue::Bool(eq_on(kind, &msg, mode)?));
        return Ok(row);
    }
    let (number, _) = eq_leaf(field)?;
    check_eq_band(kind, number)?;
    let path = format!("{parent}/{number}");
    let (header, values) = if independent {
        // Whole-band writes can generate additional packets at their own
        // address. Confirm the result from separately addressed leaves.
        let [ty, freq, gain, q] = ["type", "f", "g", "q"].map(|name| format!("{path}/{name}"));
        let (header, ty, freq, gain, q) = tokio::try_join!(
            session.query(&parent),
            session.query(&ty),
            session.query(&freq),
            session.query(&gain),
            session.query(&q)
        )?;
        let mut args = Vec::with_capacity(4);
        for packet in [ty, freq, gain, q] {
            anyhow::ensure!(packet.args.len() == 1, "Invalid PEQ leaf");
            args.extend(packet.args);
        }
        (header, OscMessage { addr: path, args })
    } else {
        tokio::try_join!(session.query(&parent), session.query(&path))?
    };
    row.insert("eq_on", ParamValue::Bool(eq_on(kind, &header, 0)?));
    anyhow::ensure!(
        matches!(
            values.args.as_slice(),
            [
                OscType::Int(0..=5),
                OscType::Float(_),
                OscType::Float(_),
                OscType::Float(_)
            ]
        ),
        "Invalid PEQ band readback"
    );
    for (ch, id, value) in parse_inbound(&values) {
        if ch == strip.0 && fields(field).contains(&id) {
            row.insert(id, value);
        }
    }
    anyhow::ensure!(row.len() == fields(field).len(), "Incomplete PEQ band");
    Ok(row)
}

pub(super) async fn read(
    session: &OscSession,
    members: &[StripId],
    field: &str,
    independent: bool,
) -> anyhow::Result<Snapshot> {
    let query = |member| read_row(session, member, field, independent);
    Ok(match members {
        [a] => Snapshot::from([(a.0, query(*a).await?)]),
        [a, b] => {
            let (left, right) = tokio::try_join!(query(*a), query(*b))?;
            Snapshot::from([(a.0, left), (b.0, right)])
        }
        _ => anyhow::bail!("Unknown PEQ participants"),
    })
}

pub(super) fn companions(
    field: &str,
    coedit: Option<&ParamValue>,
    allowed: &'static [&'static str],
) -> anyhow::Result<Row> {
    let Some(coedit) = coedit else {
        return Ok(Row::new());
    };
    let ParamValue::Text(text) = coedit else {
        anyhow::bail!("Expected a PEQ coordinate set");
    };
    anyhow::ensure!(!allowed.is_empty() && text.len() <= 256, "Invalid PEQ edit");
    let extra: BTreeMap<String, f32> = serde_json::from_str(text)?;
    anyhow::ensure!((1..=2).contains(&extra.len()), "Invalid PEQ edit size");
    let mut result = Row::new();
    for (id, value) in extra {
        let &name = allowed
            .iter()
            .find(|name| **name == id && **name != field)
            .ok_or_else(|| anyhow::anyhow!("Only coordinates of one PEQ band may move together"))?;
        result.insert(name, requested(name, ParamValue::Float(value))?);
    }
    Ok(result)
}

fn number(value: &ParamValue) -> anyhow::Result<f32> {
    match value {
        ParamValue::Float(n) => Ok(*n),
        _ => anyhow::bail!("Expected numeric PEQ setting"),
    }
}

pub(super) fn validate(before: &Snapshot, field: &str, extra: &Row) -> anyhow::Result<()> {
    let ids = fields(field);
    if ids.len() <= 1 {
        return Ok(());
    }
    let first = before.first_key_value().unwrap().1;
    for row in before.values() {
        anyhow::ensure!(extra.is_empty() || row == first, "Linked PEQ bands differ");
        let shape = number(&row[ids[1]])?;
        let moving = |id| field == id || extra.contains_key(id);
        anyhow::ensure!(
            !(moving(ids[3]) && matches!(shape, 0. | 5.))
                && !(moving(ids[4]) && !matches!(shape, 2. | 3.)),
            "Inactive PEQ control"
        );
    }
    Ok(())
}

pub(super) fn body(
    strip: StripId,
    field: &str,
    row: &Row,
) -> anyhow::Result<(String, Vec<OscType>)> {
    let (band, _) = eq_leaf(field)?;
    let ids = fields(field);
    let (_, root) = strip_root(strip.0)?;
    let mut args = vec![eq::eqtype_to_arg(number(&row[ids[1]])?)?];
    for &id in &ids[2..] {
        let value = number(&row[id])?;
        let wire = processor_steps::scale(id)
            .and_then(|s| s.exact_wire(id, value))
            .ok_or_else(|| anyhow::anyhow!("Unrepresentable PEQ setting"))?;
        args.push(OscType::Float(wire));
    }
    Ok((format!("{root}/eq/{band}"), args))
}
