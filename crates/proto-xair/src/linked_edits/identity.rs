//! XR18 strip label, color, pan and main assignment. Colors are shared on
//! linked pairs even when each side has its own name and pan.
use super::*;

pub(super) fn fields(field: &str) -> &'static [&'static str] {
    match field {
        "name" => &["name"],
        "color" => &["name", "color"],
        "lr_assign" => &["lr_assign"],
        "pan" => &["pan"],
        _ => &[],
    }
}

fn check_shape(kind: StripKind, msg: &OscMessage) -> anyhow::Result<()> {
    use OscType::{Float, Int, String as Text};
    let args = msg.args.as_slice();
    if msg.addr.ends_with("/config") {
        let valid = match kind {
            StripKind::In => matches!(args, [Text(_), Int(0..=15), Int(_), Int(_)]),
            StripKind::Ret => matches!(args, [Text(_), Int(0..=15), Int(_)]),
            StripKind::Bus | StripKind::FxSnd | StripKind::Dca | StripKind::Main => {
                matches!(args, [Text(_), Int(0..=15)])
            }
            _ => false,
        };
        anyhow::ensure!(valid, "Invalid strip identity");
    } else if msg.addr.ends_with("/config/name") {
        look::name_from_msg(msg)?;
    } else if msg.addr.ends_with("/config/color") {
        look::color_from_msg(msg)?;
    } else if msg.addr.ends_with("/mix/lr") {
        anyhow::ensure!(matches!(args, [Int(0..=1)]), "Invalid LR assignment");
    } else if msg.addr.ends_with("/mix/pan") {
        let pan = mix::strip_pan(msg)?;
        anyhow::ensure!(mix::nearest_pan(pan)? == pan, "Invalid pan position");
    } else if msg.addr.ends_with("/mix") {
        anyhow::ensure!(
            matches!(args,[Int(0..=1),Float(fader),Int(0..=1),Float(pan)]
               if (0.0..=1.0).contains(fader) && (0.0..=1.0).contains(pan)),
            "Invalid strip mix"
        );
    }
    Ok(())
}

pub(super) fn check_update(before: &Snapshot, field: &str, msg: &OscMessage) -> anyhow::Result<()> {
    let root = match field {
        "name" | "color" => msg
            .addr
            .strip_suffix("/config")
            .or_else(|| msg.addr.strip_suffix("/config/name"))
            .or_else(|| msg.addr.strip_suffix("/config/color")),
        "lr_assign" => msg
            .addr
            .strip_suffix("/mix")
            .or_else(|| msg.addr.strip_suffix("/mix/lr")),
        "pan" => msg
            .addr
            .strip_suffix("/mix")
            .or_else(|| msg.addr.strip_suffix("/mix/pan")),
        _ => None,
    };
    if let Some(root) = root {
        for &strip in before.keys() {
            let (kind, address) = strip_root(strip)?;
            if root == address {
                check_shape(kind, msg)?;
            }
        }
    }
    Ok(())
}

async fn read_row(
    session: &OscSession,
    strip: StripId,
    field: &str,
    leaves: bool,
) -> anyhow::Result<Row> {
    let (kind, root) = strip_root(strip.0)?;
    let ids = fields(field);
    let mut row = Row::new();
    let mut read = |msg: OscMessage| -> anyhow::Result<()> {
        check_shape(kind, &msg)?;
        for (ch, id, value) in parse_inbound(&msg) {
            if ch == strip.0 && ids.contains(&id) {
                row.insert(id, value);
            }
        }
        Ok(())
    };
    if !leaves {
        let block = if matches!(field, "lr_assign" | "pan") {
            "mix"
        } else {
            "config"
        };
        read(session.query(&format!("{root}/{block}")).await?)?;
    } else if field == "lr_assign" {
        read(session.query(&mix::mix_lr(&root)).await?)?;
    } else if field == "pan" {
        read(session.query(&format!("{root}/mix/pan")).await?)?;
    } else {
        let name = strip_config_name(&root);
        if field == "color" {
            let color = look::strip_color(&root);
            let (name, color) = tokio::try_join!(session.query(&name), session.query(&color))?;
            read(name)?;
            read(color)?;
        } else {
            read(session.query(&name).await?)?;
        }
    }
    anyhow::ensure!(row.len() == ids.len(), "Incomplete strip readback");
    if let Some(ParamValue::Float(pan)) = row.get("pan") {
        anyhow::ensure!(mix::nearest_pan(*pan)? == *pan, "Invalid pan position");
    }
    Ok(row)
}

pub(super) async fn read(
    session: &OscSession,
    members: &[StripId],
    field: &str,
    leaves: bool,
) -> anyhow::Result<Snapshot> {
    let query = |strip| read_row(session, strip, field, leaves);
    Ok(match members {
        [a] => Snapshot::from([(a.0, query(*a).await?)]),
        [a, b] => {
            let (left, right) = tokio::try_join!(query(*a), query(*b))?;
            Snapshot::from([(a.0, left), (b.0, right)])
        }
        _ => anyhow::bail!("Missing strip identity"),
    })
}
