//! Follows which scene of the open show is active, for the markers of a recording.
//!
//! The mixer has one place for a client that wants its changes pushed, and this
//! connection does not take it. So the number is read every second. That shows
//! neither loading the active scene again nor another show with the same number.

use openfader_core::snapshot_history::SnapshotFollower;
use openfader_transport::OscSession;
use rosc::OscType;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

const NUMBER: &str = "/$ctl/lib/$actidx";
const NAME: &str = "/$ctl/lib/$active";
const PERIOD: Duration = Duration::from_secs(1);
const REPLY_LIMIT: Duration = Duration::from_millis(500);
/// Other reads can go first, such as those of a mixer that was just connected.
const NAME_LIMIT: Duration = Duration::from_secs(3);
const SILENCE_LIMIT: Duration = Duration::from_secs(6);

pub(crate) async fn follow(session: Arc<OscSession>, log: SnapshotFollower) {
    let mut current: Option<Option<u32>> = None;
    let mut heard = Instant::now();
    loop {
        match read_number(&session).await {
            Some((at, number)) => {
                heard = at;
                let known = current.replace(number);
                match number {
                    _ if known == Some(number) => {}
                    Some(slot) if known.is_some() => {
                        let name = tokio::time::timeout(NAME_LIMIT, read_name(&session)).await;
                        log.loaded(slot, name.ok().flatten(), None, at);
                    }
                    _ => log.settle(number, at),
                }
            }
            None if heard.elapsed() > SILENCE_LIMIT && current.take().is_some() => log.lost(),
            None => {}
        }
        tokio::time::sleep(PERIOD).await;
    }
}

/// The number of the active scene, counted from 1. The mixer says 0 for none.
async fn read_number(session: &OscSession) -> Option<(Instant, Option<u32>)> {
    let read = session.query_received_shape(NUMBER, REPLY_LIMIT, crate::shared_reads::is_value);
    let (at, msg) = read.await.ok()?;
    let number = msg.args.iter().rev().find_map(|arg| match arg {
        OscType::Int(number) => Some(*number),
        _ => None,
    })?;
    Some((at, u32::try_from(number).ok().filter(|number| *number > 0)))
}

async fn read_name(session: &OscSession) -> Option<String> {
    let read = session.query_received_shape(NAME, REPLY_LIMIT, crate::shared_reads::is_value);
    match read.await.ok()?.1.args.into_iter().next()? {
        OscType::String(name) if !name.is_empty() => Some(name),
        _ => None,
    }
}
