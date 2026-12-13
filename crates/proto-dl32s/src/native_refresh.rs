//! DL32S range-GET limits proven with the live 307-word meter stream.
//! Monolithic sync sometimes supplies invalid Bool words with a valid checksum.
use openfader_transport::mackie::{
    MackieSession, REQUEST_TIMEOUT, VALUE_TYPE_MUTE_GROUP, VALUE_TYPE_PARAM,
};
use std::collections::BTreeSet;

const READ_CHUNK: u32 = 64;
pub(super) const PARAMETER_COUNT: u32 = 5257;
pub(super) const GLOBAL_COUNT: u32 = 107;

/// Native Bool domains come from this provider's compiled strip schemas.
/// The transport owns no model addresses or permissive Boolean coercion.
pub(super) fn register_admission(session: &MackieSession) {
    let mut bools = BTreeSet::new();
    let tables = crate::strips::topology()
        .into_iter()
        .filter_map(|family| {
            crate::strips::resolve(openfader_core::StripId(family.first as u16))
                .ok()
                .map(|(table, _)| table)
        })
        .chain([
            crate::addrs::dl32s_main(),
            crate::addrs::dl32s_subgroups(),
            crate::addrs::dl32s_auxmasters(),
        ]);
    for table in tables {
        for channel in 1..=table.count {
            for field in table
                .fields
                .iter()
                .filter(|f| f.encoding == crate::addrs::Encoding::Bool)
            {
                if let Ok(address) = table.address(channel, field.key) {
                    bools.insert(address);
                }
            }
        }
    }
    session.set_value_admission(move |kind, start, raws| {
        kind != VALUE_TYPE_PARAM
            || raws
                .iter()
                .enumerate()
                .all(|(i, raw)| !bools.contains(&(start + i as u32)) || *raw <= 1)
    });
}

/// The proven native full sync supplies names. Admit its value payload only
/// through the schema gate, then repair every value with bounded GET evidence.
pub(super) async fn complete(
    session: &MackieSession,
    context: &(dyn Fn() -> bool + Send + Sync),
) -> anyhow::Result<()> {
    let values = session.value_cache();
    let baseline = values.receipt_sequences().2;
    let slots = (1..=75).collect::<Vec<_>>();
    anyhow::ensure!(
        context() && session.is_alive(),
        "DL32S refresh context changed"
    );
    session.request_value_snapshot().await?;
    // Names are proven last in the native full-sync sequence. Await their
    // complete new receipt before repairing values, so a delayed malformed
    // bulk cannot invalidate a bounded GET that completed too early.
    let deadline = tokio::time::Instant::now() + REQUEST_TIMEOUT;
    loop {
        anyhow::ensure!(
            context() && session.is_alive(),
            "DL32S refresh context changed"
        );
        if values
            .verified_names(&slots)
            .is_some_and(|names| names.iter().all(|n| n.2 > baseline))
        {
            break;
        }
        anyhow::ensure!(
            tokio::time::Instant::now() < deadline,
            "DL32S complete name readback unavailable"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    complete_values(session).await?;
    anyhow::ensure!(
        context() && session.is_alive(),
        "DL32S refresh context changed"
    );
    Ok(())
}

/// Refresh only the actual words already guarded by a caller. Adjacent words
/// coalesce into native-safe runs; sparse witnesses never acquire extra words.
pub(super) async fn parameters(session: &MackieSession, addresses: &[u32]) -> anyhow::Result<()> {
    refresh(session, addresses, VALUE_TYPE_PARAM, PARAMETER_COUNT).await
}

pub(super) async fn globals(session: &MackieSession, addresses: &[u32]) -> anyhow::Result<()> {
    refresh(session, addresses, VALUE_TYPE_MUTE_GROUP, GLOBAL_COUNT).await
}

/// Complete occasional relationship/readiness guard; hot DSP edits use their
/// own parameter witnesses instead of requesting this complete plane.
pub(super) async fn complete_values(session: &MackieSession) -> anyhow::Result<()> {
    parameters(session, &(1..=PARAMETER_COUNT).collect::<Vec<_>>()).await?;
    globals(session, &(1..=GLOBAL_COUNT).collect::<Vec<_>>()).await
}

async fn refresh(
    session: &MackieSession,
    addresses: &[u32],
    bank: u8,
    limit: u32,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        addresses.iter().all(|a| (1..=limit).contains(a)),
        "DL32S readback address outside native bank"
    );
    let mut addresses = addresses
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .peekable();
    let mut ranges = Vec::new();
    while let Some(start) = addresses.next() {
        let mut count = 1;
        while count < READ_CHUNK && addresses.peek() == Some(&(start + count)) {
            addresses.next();
            count += 1;
        }
        ranges.push((start, count));
    }
    for batch in ranges.chunks(8) {
        let read = |index: usize| async move {
            if let Some(&(start, count)) = batch.get(index) {
                anyhow::ensure!(session.is_alive(), "DL32S readback session closed");
                session.request_value_range(start, count, bank).await?;
            }
            Ok::<(), anyhow::Error>(())
        };
        let results = tokio::join!(
            read(0),
            read(1),
            read(2),
            read(3),
            read(4),
            read(5),
            read(6),
            read(7)
        );
        for result in [
            results.0, results.1, results.2, results.3, results.4, results.5, results.6, results.7,
        ] {
            result?;
        }
    }
    Ok(())
}
