//! A session that can only read.
//!
//! The socket itself refuses every packet that is not known to be a read or a
//! subscription. Drivers, retries and keepalives all send through it, so none
//! of them can change the mixer by mistake. A second connection to the same
//! mixer passes the same [`Guard`].
use crate::osc;
use rosc::OscPacket;
pub use rosc::OscType;
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpStream, UdpSocket};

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
    busy: OnceLock<Busy>,
}

type Busy = Box<dyn Fn() -> bool + Send + Sync>;

/// How often a waiting read asks whether it may go on.
const YIELD_STEP: Duration = Duration::from_millis(10);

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
    /// For a session with a socket of its own, which checks before it sends.
    pub fn count_sent(&self) {
        self.sent.fetch_add(1, Ordering::Relaxed);
    }
    pub fn count_refused(&self) {
        self.refused.fetch_add(1, Ordering::Relaxed);
    }
    pub(crate) fn repeats(&self) {
        self.repeated.fetch_add(1, Ordering::Relaxed);
    }
    /// Let the reads of this session wait while `busy` is true.
    pub fn give_way_to(&self, busy: impl Fn() -> bool + Send + Sync + 'static) {
        let _ = self.busy.set(Box::new(busy));
    }
    pub(crate) async fn way_is_free(&self) {
        while self.busy.get().is_some_and(|busy| busy()) {
            tokio::time::sleep(YIELD_STEP).await;
        }
    }
}

/// Decides what a session may send, and counts it.
#[derive(Clone)]
pub struct Guard {
    access: Access,
    traffic: Arc<Traffic>,
}

impl Guard {
    pub fn new(access: Access) -> Self {
        Self {
            access,
            traffic: Arc::default(),
        }
    }

    pub(crate) fn traffic(&self) -> &Arc<Traffic> {
        &self.traffic
    }

    pub(crate) fn reads_only(&self) -> bool {
        self.access == Access::ReadOnly
    }

    fn admit(&self, harmless: impl FnOnce() -> bool) -> io::Result<()> {
        if self.access == Access::Full || harmless() {
            return Ok(());
        }
        self.traffic.refused.fetch_add(1, Ordering::Relaxed);
        Err(refusal())
    }

    fn sent(&self) {
        self.traffic.sent.fetch_add(1, Ordering::Relaxed);
    }

    /// Ask for meters on the second connection of a WING. That connection can
    /// also change settings, so nothing else gets through.
    pub(crate) async fn ask_for_meters(
        &self,
        stream: &mut TcpStream,
        request: &[u8],
    ) -> io::Result<()> {
        self.admit(|| crate::wing::is_meter_request(request))?;
        stream.write_all(request).await?;
        self.sent();
        Ok(())
    }

    /// Read-only native frames for the change connection.
    pub(crate) async fn ask_for_native_read(
        &self,
        stream: &mut TcpStream,
        request: &[u8],
    ) -> io::Result<()> {
        self.admit(|| crate::wing_push::is_read_request(request))?;
        stream.write_all(request).await?;
        self.sent();
        Ok(())
    }
}

/// The connected socket of a session. The bare socket stays private to this
/// file, because sending on it would pass the check.
pub struct Wire {
    socket: Arc<UdpSocket>,
    guard: Guard,
}

impl Wire {
    pub(crate) fn new(socket: Arc<UdpSocket>, access: Access) -> Self {
        Self {
            socket,
            guard: Guard::new(access),
        }
    }

    pub(crate) fn guard(&self) -> &Guard {
        &self.guard
    }

    pub(crate) fn traffic(&self) -> &Arc<Traffic> {
        self.guard.traffic()
    }

    pub async fn send(&self, packet: &[u8]) -> io::Result<usize> {
        self.guard.admit(|| only_reads(packet))?;
        let sent = self.socket.send(packet).await?;
        self.guard.sent();
        Ok(sent)
    }

    pub fn try_send(&self, packet: &[u8]) -> io::Result<usize> {
        self.guard.admit(|| only_reads(packet))?;
        let sent = self.socket.try_send(packet)?;
        self.guard.sent();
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
        if self.guard.reads_only() {
            return Err(refusal());
        }
        self.socket.peer_addr()
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }
}

fn refusal() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "This connection only reads the mixer",
    )
}

/// Requests of one word that ask for something. Any other word may be a
/// command, such as one that loads or stores a scene. A request for all changes
/// is left out: a mixer serves only a few clients that way.
const QUESTIONS: [&str; 4] = ["/info", "/xinfo", "/status", "/?"];

/// Marks of a request to the whole mixer, such as the one that takes the only
/// subscription of a WING. No setting has them in its address.
const MARKS: [char; 9] = ['*', '%', '?', '[', ']', '{', '}', ',', ' '];

/// The byte that asks for the definition of a node instead of its values.
const DESCRIBE: [u8; 1] = [0xdd];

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
            || part.contains(MARKS)
    };
    let setting = path.contains('/') && !path.split('/').any(acts);
    match message.args.as_slice() {
        [] => QUESTIONS.contains(&address) || setting,
        // Asks a WING what the settings of a node look like.
        [OscType::Blob(request)] => setting && request.as_slice() == DESCRIBE,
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
