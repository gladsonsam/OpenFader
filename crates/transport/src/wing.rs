//! WING native metering transport (Remote Protocols 3.0.5-1, pp. 82–87).
//! OSC is used for control; this connection owns only channel 3. Change hints
//! use a separate connection in [`crate::wing_push`].
use crate::{backoff::Backoff, read_only::Guard};
use crate::session::keepalive_ticker;
use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::AsyncReadExt,
    net::{TcpStream, UdpSocket},
    sync::{broadcast, mpsc},
    task::JoinHandle,
};

const BANDS_TOKEN: u8 = 0xaa;
/// A meter reply must fit one UDP datagram.
const MAX_METER_DATAGRAM: usize = 1472;
/// The analyzer has this many bands.
pub const WING_BANDS: usize = 120;

#[derive(Clone, Copy, Debug)]
pub struct WingMeterSpec {
    pub token: u8,
    pub index: u8,
}
impl WingMeterSpec {
    fn words(self) -> Option<usize> {
        match self.token {
            0xa0..=0xa4 => Some(8),
            0xa5 => Some(4),
            _ => None,
        }
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub struct WingLevel {
    pub input: f32,
    pub post: f32,
    /// Gain reduction of gate and dynamics as a part of the full scale, which
    /// depends on the model. A strip that has none sends no such words.
    pub reduction: Option<[f32; 2]>,
}
#[derive(Clone, Debug)]
pub struct WingMeterSample {
    pub received: Instant,
    pub levels: Vec<WingLevel>,
}

/// Escape channel selectors in payload data, including UDP port/report bytes.
/// Always escaping DF as DF DE is accepted by the documented receive routine.
fn native_meter_frame(payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0xdf, 0xd3];
    for &b in payload {
        out.push(b);
        if b == 0xdf {
            out.push(0xde);
        }
    }
    out
}
pub fn meter_request(port: u16, report: u32, specs: &[WingMeterSpec]) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(
        !specs.is_empty() && specs.len() <= 128,
        "WING: invalid meter collection size"
    );
    let mut payload = vec![0xd3];
    payload.extend_from_slice(&port.to_be_bytes());
    payload.push(0xd4);
    payload.extend_from_slice(&report.to_be_bytes());
    payload.push(0xdc);
    for spec in specs {
        anyhow::ensure!(
            spec.words().is_some() && spec.index < 128,
            "WING: unsupported meter spec"
        );
        payload.extend_from_slice(&[spec.token, spec.index]);
    }
    payload.push(0xde);
    Ok(native_meter_frame(&payload))
}
/// Ask for the bands of the analyzer, of which the mixer has one.
fn band_request(port: u16, report: u32) -> Vec<u8> {
    let mut payload = vec![0xd3];
    payload.extend_from_slice(&port.to_be_bytes());
    payload.push(0xd4);
    payload.extend_from_slice(&report.to_be_bytes());
    payload.extend_from_slice(&[0xdc, BANDS_TOKEN, 0xde]);
    native_meter_frame(&payload)
}
/// True only for a frame that [`meter_request`] or [`band_request`] can make.
pub(crate) fn is_meter_request(frame: &[u8]) -> bool {
    let Some(rest) = frame.strip_prefix(&[0xdf, 0xd3]) else {
        return false;
    };
    let mut payload = Vec::with_capacity(rest.len());
    let mut bytes = rest.iter();
    while let Some(&byte) = bytes.next() {
        // Anything else after this mark selects another channel.
        if byte == 0xdf && bytes.next() != Some(&0xde) {
            return false;
        }
        payload.push(byte);
    }
    let [0xd3, _, _, 0xd4, _, _, _, _, 0xdc, specs @ .., 0xde] = payload.as_slice() else {
        return false;
    };
    let asks = |spec: &[u8]| match *spec {
        [token, index] => WingMeterSpec { token, index }.words().is_some() && index < 128,
        _ => false,
    };
    if specs == [BANDS_TOKEN] {
        return true;
    }
    !specs.is_empty() && specs.chunks(2).all(asks)
}
pub fn decode_meters(data: &[u8], report: u32, specs: &[WingMeterSpec]) -> Option<Vec<WingLevel>> {
    if data.get(..4)? != report.to_be_bytes() {
        return None;
    }
    let expected = specs
        .iter()
        .try_fold(0usize, |total, spec| total.checked_add(spec.words()?))?;
    if data.len() != 4 + 2 * expected {
        return None;
    }
    let mut pos = 4;
    let mut out = Vec::with_capacity(specs.len());
    for spec in specs {
        let words = spec.words()?;
        let sample = |i: usize| {
            let offset = pos + i * 2;
            let db = i16::from_be_bytes([data[offset], data[offset + 1]]) as f32 / 256.;
            // +dBFS values remain finite and are clamped by display consumers.
            10f32.powf(db / 20.).min(1.)
        };
        // Input, output, then key and gain of the gate and of the dynamics.
        let part = |i: usize| {
            let offset = pos + i * 2;
            let word = i16::from_be_bytes([data[offset], data[offset + 1]]);
            (word != i16::MIN).then(|| f32::from(word).abs() / 256.)
        };
        out.push(WingLevel {
            input: sample(0).max(sample(1)),
            post: sample(2).max(sample(3)),
            reduction: (words == 8).then(|| Some([part(5)?, part(7)?])).flatten(),
        });
        pos += words * 2;
    }
    Some(out)
}

async fn connect_meter_connection(
    peer: SocketAddr,
    guard: &Guard,
    requests: &[Vec<u8>],
) -> anyhow::Result<TcpStream> {
    let mut tcp =
        tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(peer)).await??;
    tcp.set_nodelay(true)?;
    for request in requests {
        let asked = guard.ask_for_meters(&mut tcp, request);
        tokio::time::timeout(Duration::from_secs(1), asked).await??;
    }
    Ok(tcp)
}

pub struct WingMeterSession {
    latest: Arc<Mutex<Option<WingMeterSample>>>,
    tx: broadcast::Sender<WingMeterSample>,
    task: JoinHandle<()>,
}
impl WingMeterSession {
    /// `guard` is that of the session beside this connection.
    pub async fn connect(
        peer: SocketAddr,
        specs: Vec<WingMeterSpec>,
        guard: Guard,
    ) -> anyhow::Result<Self> {
        let bind = if peer.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        };
        let udp = UdpSocket::bind(bind).await?;
        let port = udp.local_addr()?.port();
        let report = 0x4f46_0000 | port as u32;
        // One control connection carries every collection, each under its own
        // report id. Keep each collection's reply within one UDP datagram.
        let mut collections = Vec::new();
        let mut start = 0;
        while start < specs.len() {
            let mut end = start;
            let mut words = 0;
            while end < specs.len() {
                let Some(spec_words) = specs[end].words() else {
                    anyhow::bail!("WING: unsupported meter spec");
                };
                if end > start && 4 + 2 * (words + spec_words) > MAX_METER_DATAGRAM {
                    break;
                }
                words += spec_words;
                end += 1;
            }
            anyhow::ensure!(
                4 + 2 * words <= MAX_METER_DATAGRAM,
                "WING: meter collection too large"
            );
            let id = report ^ ((collections.len() as u32) << 16);
            collections.push((id, start..end));
            start = end;
        }
        anyhow::ensure!(!collections.is_empty(), "WING: empty meter collection");
        let mut requests = Vec::with_capacity(collections.len());
        for (id, range) in &collections {
            requests.push(meter_request(port, *id, &specs[range.clone()])?);
        }
        let latest = Arc::new(Mutex::new(None));
        let (tx, _) = broadcast::channel(64);
        let cache = latest.clone();
        let sender = tx.clone();
        let task = tokio::spawn(async move {
            let mut backoff = Backoff::new(Duration::from_secs(1), Duration::from_secs(30));
            loop {
                let mut tcp = match connect_meter_connection(peer, &guard, &requests).await {
                    Ok(tcp) => tcp,
                    Err(_) => {
                        *cache.lock().unwrap() = None;
                        tokio::time::sleep(backoff.next_delay()).await;
                        continue;
                    }
                };
                let mut tick = keepalive_ticker(Duration::from_secs(2));
                let mut control = [0u8; 1024];
                let mut data = [0u8; 8192];
                let mut combined = vec![WingLevel::default(); specs.len()];
                let mut received = vec![None::<Instant>; collections.len()];
                'stream: loop {
                    tokio::select! {
                        _ = tick.tick() => {
                            for request in &requests {
                                let asked = guard.ask_for_meters(&mut tcp, request);
                                if !matches!(tokio::time::timeout(Duration::from_secs(1), asked).await, Ok(Ok(()))) {
                                    break 'stream;
                                }
                            }
                        }
                        result = tcp.read(&mut control) => {
                            if !matches!(result, Ok(n) if n > 0) { break 'stream; }
                        }
                        packet = udp.recv_from(&mut data) => {
                            let Ok((n, from)) = packet else { break 'stream };
                            if from.ip() != peer.ip() { continue; }
                            let Some((index, (_, range), levels)) = collections.iter().enumerate().find_map(|(i, collection)| {
                                decode_meters(&data[..n], collection.0, &specs[collection.1.clone()]).map(|v| (i, collection, v))
                            }) else { continue };
                            backoff.reset();
                            let now = Instant::now();
                            combined[range.clone()].copy_from_slice(&levels);
                            received[index] = Some(now);
                            // Partial and stale sets carry no proof of the missing
                            // readings. Age the aggregate by its oldest component.
                            let oldest = received.iter().try_fold(now, |oldest, at| {
                                Some(oldest.min((*at)?))
                            });
                            let Some(oldest) = oldest.filter(|at| now.duration_since(*at) < Duration::from_secs(1)) else {
                                *cache.lock().unwrap() = None;
                                continue;
                            };
                            let sample = WingMeterSample { received: oldest, levels: combined.clone() };
                            *cache.lock().unwrap() = Some(sample.clone());
                            let _ = sender.send(sample);
                        }
                    }
                }
                *cache.lock().unwrap() = None;
                tokio::time::sleep(backoff.next_delay()).await;
            }
        });
        Ok(Self { latest, tx, task })
    }
    pub fn latest(&self) -> Option<WingMeterSample> {
        self.latest
            .lock()
            .unwrap()
            .clone()
            .filter(|sample| sample.received.elapsed() < Duration::from_secs(1))
    }
    pub fn subscribe(&self) -> broadcast::Receiver<WingMeterSample> {
        self.tx.subscribe()
    }
}
impl Drop for WingMeterSession {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The analyzer of the mixer, over a connection of its own. The mixer has
/// places for a few, so it stays open only while somebody looks.
pub struct WingBandSession {
    frames: mpsc::Receiver<(Instant, Vec<f32>)>,
    task: JoinHandle<()>,
}
impl WingBandSession {
    /// `guard` is that of the session beside this connection.
    pub async fn connect(peer: SocketAddr, guard: Guard) -> anyhow::Result<Self> {
        let bind = if peer.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        };
        let udp = UdpSocket::bind(bind).await?;
        let port = udp.local_addr()?.port();
        let report = 0x4f52_0000 | u32::from(port);
        let request = band_request(port, report);
        let mut tcp =
            tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(peer)).await??;
        tcp.set_nodelay(true)?;
        let asked = guard.ask_for_meters(&mut tcp, &request);
        tokio::time::timeout(Duration::from_secs(1), asked).await??;
        let (tx, frames) = mpsc::channel(4);
        let task = tokio::spawn(async move {
            let mut tick = keepalive_ticker(Duration::from_secs(2));
            let mut control = [0u8; 1024];
            let mut data = [0u8; 1024];
            loop {
                tokio::select! {
                    _ = tick.tick() => {
                        let asked = guard.ask_for_meters(&mut tcp, &request);
                        if !matches!(tokio::time::timeout(Duration::from_secs(1), asked).await, Ok(Ok(()))) { break; }
                    }
                    result = tcp.read(&mut control) => {
                        if !matches!(result, Ok(n) if n > 0) { break; }
                    }
                    packet = udp.recv_from(&mut data) => {
                        let Ok((n, from)) = packet else { break };
                        if from.ip() != peer.ip() { continue; }
                        let Some(bands) = decode_bands(&data[..n], report) else { continue };
                        // A frame that nobody takes is old by the next one.
                        if let Err(mpsc::error::TrySendError::Closed(_)) = tx.try_send((Instant::now(), bands)) { break; }
                    }
                }
            }
        });
        Ok(Self { frames, task })
    }

    /// The next frame in dB, or `None` when the connection has ended.
    pub async fn next(&mut self) -> Option<(Instant, Vec<f32>)> {
        self.frames.recv().await
    }
}
impl Drop for WingBandSession {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// One word for each band, in 1/128 dB.
fn decode_bands(data: &[u8], report: u32) -> Option<Vec<f32>> {
    let words = data.strip_prefix(&report.to_be_bytes())?;
    if words.len() != 2 * WING_BANDS {
        return None;
    }
    let words = words.as_chunks::<2>().0.iter();
    Some(
        words
            .map(|w| f32::from(i16::from_be_bytes(*w)) / 128.)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    const SPECS: &[WingMeterSpec] = &[
        WingMeterSpec {
            token: 0xa0,
            index: 0,
        },
        WingMeterSpec {
            token: 0xa5,
            index: 0,
        },
    ];
    fn packet(report: u32) -> Vec<u8> {
        let mut data = report.to_be_bytes().to_vec();
        for value in [
            -20i16 * 256,
            -10 * 256,
            -30 * 256,
            -40 * 256,
            0,
            0,
            0,
            0,
            -6 * 256,
            -12 * 256,
            -18 * 256,
            -24 * 256,
        ] {
            data.extend_from_slice(&value.to_be_bytes());
        }
        data
    }
    fn unframe(data: &[u8]) -> Vec<u8> {
        assert_eq!(&data[..2], &[0xdf, 0xd3]);
        let mut out = Vec::new();
        let mut i = 2;
        while i < data.len() {
            if data[i] == 0xdf {
                assert_eq!(data[i + 1], 0xde);
                out.push(0xdf);
                i += 2;
            } else {
                out.push(data[i]);
                i += 1;
            }
        }
        out
    }
    #[test]
    fn request_escapes_port_and_report_without_changing_native_channel() {
        let frame = meter_request(0xdfd1, 0xdfd30001, SPECS).unwrap();
        assert_eq!(
            unframe(&frame),
            vec![0xd3, 0xdf, 0xd1, 0xd4, 0xdf, 0xd3, 0, 1, 0xdc, 0xa0, 0, 0xa5, 0, 0xde]
        );
        assert!(meter_request(
            1,
            1,
            &[WingMeterSpec {
                token: 0xaa,
                index: 0
            }]
        )
        .is_err());
    }
    #[test]
    fn meter_lengths_ids_units_and_family_offsets_are_checked() {
        let data = packet(17);
        let levels = decode_meters(&data, 17, SPECS).unwrap();
        assert!((levels[0].input - 10f32.powf(-10. / 20.)).abs() < 0.00001);
        assert!((levels[0].post - 10f32.powf(-30. / 20.)).abs() < 0.00001);
        assert!((levels[1].input - 10f32.powf(-6. / 20.)).abs() < 0.00001);
        assert!((levels[1].post - 10f32.powf(-18. / 20.)).abs() < 0.00001);
        for n in 0..data.len() {
            assert!(decode_meters(&data[..n], 17, SPECS).is_none());
        }
        assert!(decode_meters(&data, 18, SPECS).is_none());
        let mut extra = data;
        extra.extend_from_slice(&[0, 0]);
        assert!(decode_meters(&extra, 17, SPECS).is_none());
    }
    #[tokio::test]
    async fn native_subscription_delivers_only_matching_reports_and_closes_on_drop() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let peer = listener.local_addr().unwrap();
        let (done, closed) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let (mut tcp, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 1024];
            let mut bytes = Vec::new();
            loop {
                let n = tcp.read(&mut request).await.unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&request[..n]);
                if bytes.last() == Some(&0xde) {
                    break;
                }
            }
            let payload = unframe(&bytes);
            assert_eq!(payload[0], 0xd3);
            assert_eq!(payload[3], 0xd4);
            let port = u16::from_be_bytes(payload[1..3].try_into().unwrap());
            let report = u32::from_be_bytes(payload[4..8].try_into().unwrap());
            let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let target = SocketAddr::from(([127, 0, 0, 1], port));
            udp.send_to(&packet(report + 1), target).await.unwrap();
            udp.send_to(&packet(report)[..6], target).await.unwrap();
            udp.send_to(&packet(report), target).await.unwrap();
            loop {
                if tcp.read(&mut request).await.unwrap() == 0 {
                    break;
                }
            }
            let _ = done.send(());
        });
        let guard = Guard::new(crate::read_only::Access::Full);
        let session = WingMeterSession::connect(peer, SPECS.to_vec(), guard)
            .await
            .unwrap();
        let mut rx = session.subscribe();
        let sample = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sample.levels.len(), 2);
        assert_eq!(session.latest().unwrap().received, sample.received);
        drop(session);
        tokio::time::timeout(Duration::from_secs(2), closed)
            .await
            .unwrap()
            .unwrap();
        task.await.unwrap();
    }
}
