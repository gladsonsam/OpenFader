//! Checked reads shared by mix copies, tap edits and monitor groups.
use super::*;

pub(super) fn strip_id(key: &str) -> anyhow::Result<StripId> {
    let index = strip_index_for_key(&XAIR_TOPOLOGY, key)
        .filter(|&i| strip_key_for_index(&XAIR_TOPOLOGY, i).as_deref() == Some(key))
        .ok_or_else(|| anyhow::anyhow!("Unknown mix member {key}"))?;
    Ok(StripId(u16::try_from(index)?))
}

pub(super) fn bus_slot(key: &str) -> anyhow::Result<u8> {
    let (_, root) = strip_root(strip_id(key)?.0)?;
    let slot = root
        .strip_prefix("/bus/")
        .ok_or_else(|| anyhow::anyhow!("Expected a monitor bus"))?;
    mix::aux_slot(slot.parse()?)
}

pub(super) async fn read(session: &OscSession, address: String) -> anyhow::Result<OscType> {
    let msg = session
        .query_timeout(&address, Duration::from_millis(450))
        .await?;
    anyhow::ensure!(
        msg.addr == address && msg.args.len() == 1,
        "Invalid reply at {address}"
    );
    let [arg] = msg
        .args
        .try_into()
        .map_err(|_| anyhow::anyhow!("Invalid reply at {address}"))?;
    Ok(arg)
}

pub(super) async fn unit(session: &OscSession, address: String) -> anyhow::Result<f32> {
    match read(session, address.clone()).await? {
        OscType::Float(v) if (0.0..=1.0).contains(&v) => Ok(v),
        _ => anyhow::bail!("Invalid level or pan at {address}"),
    }
}

pub(super) async fn switch(session: &OscSession, address: String) -> anyhow::Result<bool> {
    match read(session, address.clone()).await? {
        OscType::Int(v @ 0..=1) => Ok(v == 1),
        _ => anyhow::bail!("Invalid switch at {address}"),
    }
}

pub(super) async fn name(session: &OscSession, root: &str) -> anyhow::Result<String> {
    match read(session, strip_config_name(root)).await? {
        OscType::String(name) => Ok(name),
        _ => anyhow::bail!("Invalid strip name at {root}"),
    }
}

pub(super) fn db(v: f32) -> anyhow::Result<Option<f32>> {
    Ok((v != 0.0).then_some(mix::wire_to_send_db(v)?))
}

pub(super) async fn bus_members(session: &OscSession, key: &str) -> anyhow::Result<Vec<String>> {
    let slot = bus_slot(key)?;
    let left = (slot - 1) / 2 * 2 + 1;
    let address = format!("/config/buslink/{left}-{}", left + 1);
    if switch(session, address).await? {
        Ok(vec![
            format!("bus/{left:02}"),
            format!("bus/{:02}", left + 1),
        ])
    } else {
        Ok(vec![key.to_owned()])
    }
}

pub(super) async fn endpoint(session: &OscSession, key: &str) -> anyhow::Result<Endpoint> {
    read_endpoint(session, key, false).await
}

pub(super) async fn copy_destination(session: &OscSession, key: &str) -> anyhow::Result<Endpoint> {
    read_endpoint(session, key, true).await
}

pub(super) async fn read_endpoint(session: &OscSession, key: &str, protect: bool) -> anyhow::Result<Endpoint> {
    let members = if key == "main" {
        vec![key.to_owned()]
    } else {
        bus_members(session, key).await?
    };
    let mut identity = Vec::new();
    let mut muted = None;
    for member in &members {
        let (_, root) = strip_root(strip_id(member)?.0)?;
        let (name, on, fader) = tokio::try_join!(
            name(session, &root),
            switch(session, strip_mix_on(&root)),
            unit(session, strip_mix_fader(&root))
        )?;
        if protect {
            anyhow::ensure!(
                muted.is_none_or(|previous| previous == !on),
                "Mute both linked buses before copying"
            );
            muted = Some(!on);
            let (mask, hard) = protection::group_guard(session, &root).await?;
            identity.push(json!({"name":name,"fader":fader,"mute_mask":mask,"hard":hard}));
        } else {
            identity.push(json!([name, on, fader]));
        }
    }
    if protect && members.len() > 1 {
        let linked = switch(session, "/config/linkcfg/fdrmute".into()).await?;
        anyhow::ensure!(
            linked || muted == Some(true),
            "Mute both linked buses before copying"
        );
        identity.push(json!(linked));
    }
    Ok(Endpoint {
        muted,
        key: key.to_owned(),
        stereo: key == "main" || members.len() == 2,
        members,
        identity: json!(identity),
    })
}

pub(super) async fn monitor(
    session: &OscSession,
    root: &str,
    endpoint: &Endpoint,
) -> anyhow::Result<(Contribution, u16)> {
    let mut members = endpoint.members.iter();
    let first = bus_slot(
        members
            .next()
            .ok_or_else(|| anyhow::anyhow!("Missing monitor bus"))?,
    )?;
    let sample = |slot: u8| async move {
        let (level, subgroup, tap) = tokio::try_join!(
            unit(session, format!("{root}/mix/{slot:02}/level")),
            switch(session, mix::send_grpon(root, slot)?),
            read(session, mix::send_tap(root, slot)?)
        )?;
        let OscType::Int(tap @ mix::TAP_MIN..=mix::TAP_MAX) = tap else {
            anyhow::bail!("Invalid tap on monitor {slot}");
        };
        anyhow::ensure!(
            (level * SEND_INTERVALS - (level * SEND_INTERVALS).round()).abs() < 0.0001,
            "Unknown send level step on monitor {slot}"
        );
        Ok::<_, anyhow::Error>((level, subgroup, tap))
    };
    let (level, group, tap) = sample(first).await?;
    for member in members {
        anyhow::ensure!(
            sample(bus_slot(member)?).await? == (level, group, tap),
            "Coupled monitor levels, taps or assignments disagree at {root}"
        );
    }
    let pan = if endpoint.stereo {
        Some(mix::wire_to_pan(
            unit(session, mix::send_pan(root, first)?).await?,
        )?)
    } else {
        None
    };
    Ok((
        Contribution {
            level_db: db(level)?,
            normalized: level,
            pan,
            tap: Some(TAP_LABELS[tap as usize].to_owned()),
            tap_value: Some(u16::try_from(tap)?),
            on: None,
            subgroup: Some(group),
        },
        u16::try_from(tap)?,
    ))
}
