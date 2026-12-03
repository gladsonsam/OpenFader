//! Receive loop, correlated completion, and atomic desk-push ingestion.

use super::*;
use tokio::io::AsyncReadExt;
use tokio::net::tcp::OwnedReadHalf;

/// Read frames until the peer closes, dispatching each to [`dispatch`].
/// Garbage bytes (failed decodes) are skipped one at a time; short reads
/// wait for more data.
pub(super) async fn rx_loop(
    mut read: OwnedReadHalf,
    write: Arc<Mutex<OwnedWriteHalf>>,
    pending: Arc<StdMutex<HashMap<u8, PendingRequest>>>,
    caches: Arc<Caches>,
) {
    let mut buf = Vec::with_capacity(65536);
    let mut tmp = [0u8; 4096];
    loop {
        loop {
            match decode_one(&buf) {
                Ok(Some((msg, used))) => {
                    buf.drain(..used);
                    dispatch(msg, &write, &pending, &caches).await;
                }
                Ok(None) => break, // truncated: read more
                Err(_) => {
                    if buf.is_empty() {
                        break;
                    }
                    buf.drain(..1); // garbage: resync one byte at a time
                }
            }
        }
        match read.read(&mut tmp).await {
            Ok(0) => break, // peer closed
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(_) => break,
        }
    }
    let senders: Vec<oneshot::Sender<PendingResult>> = pending
        .lock()
        .map(|mut p| p.drain().map(|(_, request)| request.tx).collect())
        .unwrap_or_default();
    for tx in senders {
        let _ = tx.send(Err(RequestFailed("connection lost".into())));
    }
}

pub(super) async fn send_frame(
    write: &Arc<Mutex<OwnedWriteHalf>>,
    seq: u8,
    msg_type: MessageType,
    command: Command,
    body: Vec<u8>,
) -> anyhow::Result<()> {
    let msg = Message::new(seq, msg_type, command, body)?;
    let mut guard = write.lock().await;
    guard.write_all(&msg.encode()).await?;
    guard.flush().await?;
    Ok(())
}

fn ingest_value_blocks(store: &StdMutex<ValueStore>, blocks: &[ValueBlock], value_type: u8) {
    // Validate the entire payload first, then apply all of its runs under one
    // lock: values and pending provenance change together in wire order.
    if let Ok(mut s) = store.lock() {
        for block in blocks.iter().filter(|block| block.value_type == value_type) {
            for (i, raw) in block.raws.iter().enumerate() {
                let addr = block.start + i as u32;
                s.sequence = s.sequence.wrapping_add(1);
                let sequence = s.sequence;
                let observed = s.observed.entry(addr).or_insert((*raw, 0, 0));
                if observed.0 != *raw {
                    observed.1 = observed.1.wrapping_add(1);
                    observed.0 = *raw;
                }
                observed.2 = sequence;
                s.values.insert(addr, *raw);
                s.pending.remove(&addr);
            }
        }
    }
}

fn dispatch_values(caches: &Caches, body: &[u8]) {
    let Some(blocks) = parse_value_blocks(body) else {
        return;
    };
    admit_and_dispatch(caches, blocks);
}

fn admit_and_dispatch(caches: &Caches, blocks: Vec<ValueBlock>) -> bool {
    let admission = caches.value_admission.lock().ok().and_then(|a| a.clone());
    if admission.is_some_and(|admit| {
        blocks
            .iter()
            .any(|b| !admit(b.value_type, b.start, &b.raws))
    }) {
        // Reject the complete payload, without changing any last valid raw,
        // observed revision or receipt. A validated later GET must repair it.
        for (kind, store) in [
            (VALUE_TYPE_PARAM, &caches.values),
            (VALUE_TYPE_MUTE_GROUP, &caches.type2_values),
        ] {
            let mut store = store.lock().expect("value cache poisoned");
            for block in blocks.iter().filter(|b| b.value_type == kind) {
                store
                    .pending
                    .extend((0..block.raws.len()).map(|i| block.start + i as u32));
            }
        }
        return false;
    }
    super::diagnostics::record_values(caches, &blocks);
    ingest_value_blocks(&caches.values, &blocks, VALUE_TYPE_PARAM);
    ingest_value_blocks(&caches.type2_values, &blocks, VALUE_TYPE_MUTE_GROUP);
    for block in blocks {
        let _ = caches.push_tx.send(PushEvent::Values {
            value_type: block.value_type,
            start: block.start,
            raws: block.raws,
        });
    }
    true
}

fn ingest_names(store: &StdMutex<NameStore>, pairs: &[(u32, String)]) {
    // One lock: desk insert + pending clear are atomic (same contract).
    if let Ok(mut s) = store.lock() {
        for (slot, name) in pairs {
            s.sequence = s.sequence.wrapping_add(1);
            let sequence = s.sequence;
            let observed = s.observed.entry(*slot).or_insert((name.clone(), 0, 0));
            if observed.0 != *name {
                observed.0 = name.clone();
                observed.1 = observed.1.wrapping_add(1);
            }
            observed.2 = sequence;
            s.received.insert(*slot, name.clone());
            s.names.insert(*slot, name.clone());
            s.pending.remove(slot);
        }
    }
}

fn complete_pending(
    pending: &Arc<StdMutex<HashMap<u8, PendingRequest>>>,
    seq: u8,
    result: PendingResult,
) {
    let request = pending.lock().map(|mut p| p.remove(&seq)).unwrap_or(None);
    if let Some(request) = request {
        let _ = request.tx.send(result);
    }
}

async fn dispatch(
    msg: Message,
    write: &Arc<Mutex<OwnedWriteHalf>>,
    pending: &Arc<StdMutex<HashMap<u8, PendingRequest>>>,
    caches: &Caches,
) {
    // Only a correlated range GET can promote a ShowStatus response into
    // native values. Validate before ingestion, still in receive wire order.
    let value_read = (msg.msg_type == MessageType::Response)
        .then(|| {
            pending
                .lock()
                .ok()
                .and_then(|p| p.get(&msg.seq).and_then(|r| r.value_read))
        })
        .flatten();
    if let Some(read) = value_read {
        if !read.validate(&msg) {
            complete_pending(
                pending,
                msg.seq,
                Err(RequestFailed(
                    "invalid correlated value GET response".into(),
                )),
            );
            return;
        }
    }
    if value_read.is_none() {
        super::diagnostics::record_info(caches, &msg);
    }
    if msg.msg_type != MessageType::Error {
        if let Some(read) = value_read {
            // GET response counts are ordinary explicit counts, independent
            // of CHANNEL_VALUES sparse/stream marker bits.
            let blocks = vec![ValueBlock {
                start: read.start,
                value_type: read.value_type,
                raws: msg.body[8..]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|word| u32::from_be_bytes(*word))
                    .collect(),
            }];
            if !admit_and_dispatch(caches, blocks) {
                complete_pending(
                    pending,
                    msg.seq,
                    Err(RequestFailed(
                        "native value GET payload rejected by provider schema".into(),
                    )),
                );
                return;
            }
        } else if msg.command == Command::ChannelValues {
            dispatch_values(caches, &msg.body);
        }
        if msg.command == Command::ChannelNames && msg.body.len() > 8 {
            if let Some(pairs) = parse_name_table(&msg.body) {
                ingest_names(&caches.names, &pairs);
                let _ = caches.push_tx.send(PushEvent::Names { pairs });
            }
        }
        if msg.command == Command::ShowSnapshot
            && matches!(msg.msg_type, MessageType::Request | MessageType::Broadcast)
        {
            ingest_snapshot(caches, &msg.body);
        }
    }
    match msg.msg_type {
        MessageType::Request => {
            let reply_body: Vec<u8> = match msg.command {
                Command::ClientHandshake => HANDSHAKE_REPLY.to_vec(),
                Command::GeneralInfo => GENERAL_INFO_REPLY.to_vec(),
                Command::ChannelInfoControl => msg.body.get(..4).unwrap_or(&[]).to_vec(),
                Command::ShowSnapshot => msg.body.get(..4).unwrap_or(&[]).to_vec(),
                _ => Vec::new(),
            };
            let _ = send_frame(
                write,
                msg.seq,
                MessageType::Response,
                msg.command,
                reply_body,
            )
            .await;
        }
        MessageType::Broadcast => {}
        MessageType::Response | MessageType::Error => {
            if msg.msg_type == MessageType::Error {
                complete_pending(
                    pending,
                    msg.seq,
                    Err(RequestFailed("mixer returned ERROR".into())),
                );
            } else {
                complete_pending(pending, msg.seq, Ok(msg));
            }
        }
    }
}

fn ingest_snapshot(caches: &Caches, body: &[u8]) {
    match parse_snapshot_push(body) {
        Some(SnapshotEvent::Recall(slot)) => {
            *caches
                .current_snapshot
                .lock()
                .expect("snapshot cache poisoned") = Some(slot);
            *caches
                .current_snapshot_pushed
                .lock()
                .expect("snapshot cache poisoned") = Some(slot);
            let _ = caches.push_tx.send(PushEvent::SnapshotRecall(slot));
        }
        Some(SnapshotEvent::Rename(slot, name)) => {
            caches
                .snapshot_names
                .lock()
                .expect("snapshot cache poisoned")
                .insert(slot, name.clone());
            caches
                .snapshot_names_pushed
                .lock()
                .expect("snapshot cache poisoned")
                .insert(slot, name.clone());
            let _ = caches
                .push_tx
                .send(PushEvent::SnapshotRename { slot, name });
        }
        None => {}
    }
}
