//! A physical gain change affects every consumer of the headamp. Verify
//! both the current route and the dormant selectors before offering it.
use super::*;

pub(super) fn rows(
    model: Option<&models::ModelFacts>,
    strip: StripId,
    rows: &mut Vec<(String, &'static str)>,
) -> Result<()> {
    rows.extend([
        ("/config/linkcfg".to_owned(), "bbbb"),
        ("/config/linkcfg/preamp".to_owned(), "b"),
    ]);
    for ch in 0..addrs::INPUT_CHANNELS {
        if ch / 2 != strip.0 / 2 && ch % 2 == 0 {
            rows.push((assignments::channel_link_address(StripId(ch))?.1, "b"));
        }
        if ch == strip.0 {
            continue;
        }
        let root = strip_root(ch)?.1;
        for (leaf, shape) in [
            ("config", "siii"),
            ("config/insrc", "i"),
            ("config/rtnsrc", "i"),
            ("preamp", "fbbbf"),
            ("preamp/rtnsw", "b"),
        ] {
            rows.push((format!("{root}/{leaf}"), shape));
        }
    }
    for port in output_routing::direct_paths(model) {
        rows.extend([(format!("{port}/src"), "i"), (format!("{port}/pos"), "i")]);
    }
    Ok(())
}

pub(super) async fn pin(
    model: Option<&'static models::ModelFacts>,
    session: &Arc<OscSession>,
    sample: &mut Sample,
    strip: StripId,
) -> Result<()> {
    let root = strip_root(strip.0)?.1;
    let source = sample.int(&format!("{root}/config/insrc"))?;
    ensure!(
        sample.int(&format!("{root}/preamp/rtnsw"))? == 0
            && (0..i32::from(addrs::INPUT_CHANNELS)).contains(&source),
        "Independent mic/line input required"
    );
    ensure!(
        model.is_some_and(|m| source < i32::from(m.mic_preamps)),
        "Line gain not supported"
    );
    preamp::signal::pin(model, session, sample, &[strip]).await?;
    let head = u16::try_from(source)? + 1;
    sample
        .query(
            session,
            vec![
                (headamp::headamp_gain(head), "f"),
                (headamp::headamp_phantom(head), "b"),
            ],
        )
        .await?;
    ensure!(
        sample.int(&headamp::headamp_phantom(head))? == 0,
        "48 V active"
    );
    Ok(())
}

// Recheck the active physical source right at dispatch. The full ordered
// observer also covers changes and reversals on other channels and ports.
pub(super) async fn confirm(
    session: &Arc<OscSession>,
    expected: &Sample,
    strip: StripId,
    head: u16,
) -> Result<()> {
    let root = strip_root(strip.0)?.1;
    for path in [
        format!("{root}/config/insrc"),
        format!("{root}/preamp/rtnsw"),
        headamp::headamp_phantom(head),
        headamp::headamp_gain(head),
    ] {
        let msg = session
            .query_timeout(&path, Duration::from_millis(350))
            .await?;
        ensure!(msg.addr == path, "Unexpected input reply");
        expected.agrees(&msg).context("Mic/line input changed")?;
    }
    Ok(())
}

// Mark only the exact expected physical transition. A different reply is
// still an ordinary change for the shared preamp cache and stops this move.
pub(super) async fn readback(
    session: &OscSession,
    path: &str,
    db: f32,
    before: &Sample,
    events: &StdMutex<input_link::Receives>,
) -> Result<OscType> {
    let matches = move |msg: &OscMessage| matches!(msg.args.as_slice(), [OscType::Float(v)] if preamp::mic_gain_db(*v).ok() == Some(db));
    let mut msg = session.query_write_readback(path, matches).await?;
    // As with a direct preamp edit, the first query can still return the
    // previous detent. Only that exact value permits one more read. Never
    // resend a gain change or continue after an unrelated value.
    if msg.addr == path && !matches(&msg) {
        ensure!(
            matches!(msg.args.as_slice(), [OscType::Float(_)])
                && before.values.get(path) == msg.args.first(),
            "Review gain readback"
        );
        // The receive loop enqueues each reply before waking its caller.
        // Consume through the first observation of this address only. An
        // earlier change must agree with the preimage and a later reversal
        // stays queued for the normal post-write comparison.
        loop {
            let (_, observed) = events
                .lock()
                .unwrap()
                .try_recv()
                .context("Missing gain observation")?;
            before.agrees(&observed).context("Signal path changed")?;
            if observed.addr == path {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(35)).await;
        msg = session.query_write_readback(path, matches).await?;
    }
    ensure!(msg.addr == path && matches(&msg), "Review gain readback");
    Ok(msg.args[0].clone())
}
