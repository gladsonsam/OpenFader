//! A session that can only read.
//!
//! The socket itself refuses every packet that is not known to be a read or a
//! subscription. Drivers, retries and keepalives all send through it, so none
//! of them can change the mixer by mistake.
use crate::osc;
use rosc::OscPacket;
pub use rosc::OscType;
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::net::UdpSocket;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Full,
    ReadOnly,
}

/// What a session sent.
#[derive(Default)]
pub struct Traffic {
    sent: AtomicU64,
    repeated: AtomicU64,
    refused: AtomicU64,
}

impl Traffic {
    pub fn sent(&self) -> u64 {
        self.sent.load(Ordering::Relaxed)
    }
    /// Reads that were asked again because no answer came.
    pub fn repeated(&self) -> u64 {
        self.repeated.load(Ordering::Relaxed)
    }
    /// Packets that a read-only session did not let out.
    pub fn refused(&self) -> u64 {
        self.refused.load(Ordering::Relaxed)
    }
    pub(crate) fn repeats(&self) {
        self.repeated.fetch_add(1, Ordering::Relaxed);
    }
}

/// The connected socket of a session. The bare socket stays private to this
/// file, because sending on it would pass the check.
pub struct Wire {
    socket: Arc<UdpSocket>,
    access: Access,
    traffic: Arc<Traffic>,
}

impl Wire {
    pub(crate) fn new(socket: Arc<UdpSocket>, access: Access) -> Self {
        Self {
            socket,
            access,
            traffic: Arc::default(),
        }
    }

    pub(crate) fn traffic(&self) -> &Arc<Traffic> {
        &self.traffic
    }

    pub async fn send(&self, packet: &[u8]) -> io::Result<usize> {
        self.admit(packet)?;
        let sent = self.socket.send(packet).await?;
        self.traffic.sent.fetch_add(1, Ordering::Relaxed);
        Ok(sent)
    }

    pub fn try_send(&self, packet: &[u8]) -> io::Result<usize> {
        self.admit(packet)?;
        let sent = self.socket.try_send(packet)?;
        self.traffic.sent.fetch_add(1, Ordering::Relaxed);
        Ok(sent)
    }

    pub async fn writable(&self) -> io::Result<()> {
        self.socket.writable().await
    }

    pub(crate) async fn recv(&self, packet: &mut [u8]) -> io::Result<usize> {
        self.socket.recv(packet).await
    }

    /// The mixer's address, for flows that open a socket of their own. A
    /// read-only session gives none, because such a socket has no check.
    pub fn peer_addr(&self) -> io::Result<SocketAddr> {
        match self.access {
            Access::Full => self.socket.peer_addr(),
            Access::ReadOnly => Err(refusal()),
        }
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    fn admit(&self, packet: &[u8]) -> io::Result<()> {
        if self.access == Access::Full || only_reads(packet) {
            return Ok(());
        }
        self.traffic.refused.fetch_add(1, Ordering::Relaxed);
        Err(refusal())
    }
}

fn refusal() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "This connection only reads the mixer",
    )
}

/// Requests of one word that ask for something. Any other word may be a
/// command, such as one that loads or stores a scene.
const QUESTIONS: [&str; 5] = ["/info", "/xinfo", "/status", "/xremote", "/?"];

/// True only for packets that are known to change nothing.
fn only_reads(packet: &[u8]) -> bool {
    let Ok(OscPacket::Message(message)) = osc::decode_packet(packet) else {
        return false;
    };
    let address = message.addr.as_str();
    let Some(path) = address.strip_prefix('/') else {
        return false;
    };
    // An address of the settings tree without a value asks for the value.
    // Actions live in that tree too and are left alone completely.
    let acts = |part: &str| {
        part.starts_with("-action")
            || part.starts_with("$action")
            || matches!(part, "" | "load" | "save" | "delete")
    };
    let setting = path.contains('/') && !path.split('/').any(acts);
    match message.args.as_slice() {
        [] => QUESTIONS.contains(&address) || setting,
        [OscType::String(stream), rest @ ..] => {
            address == "/meters"
                && stream.starts_with("/meters/")
                && rest.iter().all(|arg| matches!(arg, OscType::Int(_)))
        }
        _ => false,
    }
}

/// One finished question and the reply to it. `None` when none came.
#[derive(Clone, Debug)]
pub struct Answer {
    pub address: String,
    pub reply: Option<Vec<OscType>>,
}

type Answers = Arc<Mutex<Vec<Answer>>>;

tokio::task_local! {
    static ANSWERS: Answers;
}

/// Run a read and return what the mixer answered to its questions.
pub async fn with_answers<T>(read: impl Future<Output = T>) -> (T, Vec<Answer>) {
    let answers = Answers::default();
    let result = ANSWERS.scope(answers.clone(), read).await;
    let answers = std::mem::take(&mut *answers.lock().unwrap());
    (result, answers)
}

pub(crate) fn note_answer(address: &str, reply: Option<&[OscType]>) {
    let _ = ANSWERS.try_with(|answers| {
        answers.lock().unwrap().push(Answer {
            address: address.to_string(),
            reply: reply.map(<[OscType]>::to_vec),
        });
    });
}
