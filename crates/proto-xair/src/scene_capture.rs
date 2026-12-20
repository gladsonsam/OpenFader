//! Read the current mix in XR18 X AIR Edit's native scene notation. The
//! offline codec remains a pure document transform. No caller-provided path,
//! protected slot, preference, scene load or node write is involved here.
use crate::scene_file::manifest::{nodes, ROWS};
use crate::{osc, scene_file, XAirDriver};
use anyhow::{ensure, Context, Result};
use rosc::OscType;
use std::sync::atomic::Ordering;
use tokio::net::UdpSocket;
use tokio::time::{sleep_until, timeout, Duration, Instant};

const SPACING: Duration = Duration::from_micros(1500);
const REPLY: Duration = Duration::from_millis(450);

/// The console replies with slashless OSC address "node", a single string
/// and a trailing LF inside the string. Reject packets with extra arguments,
/// unexpected rows or nonzero padding. Never copy reply contents to errors.
fn decode<'a>(packet: &'a [u8], path: &str, fields: usize) -> Result<&'a str> {
    let body = packet
        .strip_prefix(b"node\0\0\0\0,s\0\0")
        .context("Unexpected scene reply")?;
    let end = body
        .iter()
        .position(|&b| b == 0)
        .context("Incomplete scene reply")?;
    ensure!(
        body.len() == (end + 1).next_multiple_of(4) && body[end..].iter().all(|&b| b == 0),
        "Invalid scene reply padding"
    );
    let text = std::str::from_utf8(&body[..end]).context("Scene record is not UTF-8")?;
    let row = text.strip_suffix('\n').context("Incomplete scene record")?;
    scene_file::validate_record(row, path, fields)?;
    Ok(text)
}

impl XAirDriver {
    pub fn can_capture_scene_file(&self) -> bool {
        self.connected.load(Ordering::Acquire) && self.has_xr18_profile()
    }

    /// Two fresh ports isolate both passes from subscriptions, ordinary
    /// controls and delayed packets from pass one. Stable reads cannot make
    /// a non-atomic desk transaction atomic.
    pub async fn capture_scene_text(
        &self,
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<String> {
        let _busy = self
            .scene_capture
            .try_lock()
            .context("A scene capture is in progress")?;
        let generation = self.connection_generation.load(Ordering::Acquire);
        let current = || {
            self.can_capture_scene_file()
                && self.connection_generation.load(Ordering::Acquire) == generation
                && check()
        };
        ensure!(current(), "Scene capture session changed");
        let session = self.session().await?.as_ref().unwrap().clone();
        let peer = session.socket().peer_addr()?;
        let mut local = session.socket().local_addr()?;
        local.set_port(0);
        let sockets = [UdpSocket::bind(local).await?, UdpSocket::bind(local).await?];
        let paths = nodes();
        ensure!(paths.len() == ROWS, "Scene manifest incomplete");
        let mut packet = vec![0_u8; 65536];
        let mut first = Vec::with_capacity(ROWS);
        let mut size = 0;
        for (pass, socket) in sockets.iter().enumerate() {
            socket.connect(peer).await?;
            for (index, (path, fields)) in paths.iter().enumerate() {
                let query = osc::encode_message("/node", vec![OscType::String(path[1..].into())])?;
                ensure!(current(), "Scene capture session changed");
                let next = Instant::now() + SPACING;
                socket.send(&query).await?;
                let len = timeout(REPLY, socket.recv(&mut packet))
                    .await
                    .with_context(|| format!("No scene reply for {path}"))??;
                let line = decode(&packet[..len], path, *fields)
                    .with_context(|| format!("Invalid scene reply for {path}"))?;
                if pass == 0 {
                    size += line.len();
                    ensure!(
                        size <= scene_file::MAX_FILE_BYTES,
                        "Scene exceeds size limit"
                    );
                    first.push(line.to_owned());
                } else {
                    ensure!(
                        first[index] == line,
                        "Mix changed at {path}. Capture again."
                    );
                }
                sleep_until(next).await;
            }
        }
        ensure!(current(), "Scene capture session changed");
        Ok(first.concat())
    }
}
