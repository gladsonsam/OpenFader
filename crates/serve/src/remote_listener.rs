//! Listeners for other devices, with TLS for the app and without it for browsers.
//! The caller is responsible for authenticating routes.
use crate::remote_access::TlsIdentity;
use axum::Router;
use hyper_util::{
    rt::{TokioExecutor, TokioIo, TokioTimer},
    server::conn::auto::Builder,
    service::TowerToHyperService,
};
use std::{
    collections::HashMap,
    future::Future,
    io,
    net::{IpAddr, Shutdown},
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpListener,
    task::JoinSet,
};
use tokio_rustls::{
    rustls::{
        self,
        pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
    },
    TlsAcceptor,
};

type Sockets = Arc<Mutex<HashMap<u64, Open>>>;

struct Open {
    address: IpAddr,
    control: std::net::TcpStream,
    /// When the client last took something, or when it came. None while the
    /// host has something of it to answer.
    quiet_since: Option<Instant>,
}

/// How many connections may be open at once. Anyone on the network can open
/// some before signing in, and a recording needs free files as well.
const MOST: usize = 240;
/// How many of them one address may have. A browser takes about seven.
const MOST_OF_ONE: usize = 96;
/// How long a connection may take to ask for something, or to ask again. A
/// WebSocket stays open for as long as it is used.
const PATIENCE: Duration = Duration::from_secs(30);
/// A connection that took nothing for this long goes when a new one needs its
/// place. Phones leave such ones behind in weak Wi-Fi, and browsers keep some
/// that they no longer use. The host writes to a WebSocket every few seconds.
const QUIET: Duration = Duration::from_secs(15);

/// Makes a place for one more connection from [address]. Says whether there is
/// one.
fn make_place(open: &mut HashMap<u64, Open>, address: IpAddr) -> bool {
    let of_one = open.values().filter(|o| o.address == address).count();
    let own = of_one >= MOST_OF_ONE;
    if !own && open.len() < MOST {
        return true;
    }
    let quiet = open
        .iter()
        .filter(|(_, o)| !own || o.address == address)
        .filter_map(|(id, o)| Some((*id, o.quiet_since?)))
        .filter(|(_, since)| since.elapsed() >= QUIET)
        .min_by_key(|(_, since)| *since)
        .map(|(id, _)| id);
    let Some(gone) = quiet.and_then(|id| open.remove(&id)) else {
        return false;
    };
    let _ = gone.control.shutdown(Shutdown::Both);
    true
}

// Hyper transfers this IO into an upgraded connection, so its guard survives
// the HTTP connection task and also covers WebSocket lifetimes.
struct Tracked<T> {
    inner: T,
    id: u64,
    sockets: Sockets,
}
impl<T> Tracked<T> {
    fn note(&self, since: Option<Instant>) {
        if let Some(open) = self.sockets.lock().unwrap().get_mut(&self.id) {
            open.quiet_since = since;
        }
    }
}
impl<T> Drop for Tracked<T> {
    fn drop(&mut self) {
        self.sockets.lock().unwrap().remove(&self.id);
    }
}
impl<T: AsyncRead + Unpin> AsyncRead for Tracked<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let result = Pin::new(&mut self.inner).poll_read(cx, buf);
        if buf.filled().len() > before {
            self.note(None);
        }
        result
    }
}
impl<T: AsyncWrite + Unpin> AsyncWrite for Tracked<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.inner).poll_write(cx, buf);
        if matches!(result, Poll::Ready(Ok(1..))) {
            self.note(Some(Instant::now()));
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// Ring builds on every platform without extra tools. It is deprecated only for
/// having no post-quantum key exchange.
#[allow(deprecated)]
pub(crate) fn crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Serve an injected router with TLS until `shutdown` resolves. Shutdown closes
/// every accepted socket, including upgraded connections, before returning.
pub async fn serve<F: Future<Output = ()>>(
    listener: TcpListener,
    app: Router,
    identity: TlsIdentity,
    shutdown: F,
) -> anyhow::Result<()> {
    let config = rustls::ServerConfig::builder_with_provider(crypto_provider())
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(identity.certificate_der)],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(identity.private_key_der)),
        )?;
    let acceptor = TlsAcceptor::from(Arc::new(config));
    // Only this explicitly enabled, configured native TLS listener is
    // compatible with native discovery. Never publish the administration
    // listener or the same-origin browser cookie endpoint. The guard withdraws
    // the service on disable, failure, cancellation or shutdown.
    let _advertisement = match openfader_transport::server_discovery::ServerAdvertisement::start(
        listener.local_addr()?,
    ) {
        Ok(advertisement) => advertisement,
        Err(error) => {
            eprintln!("openfader-serve: server discovery advertisement unavailable: {error}");
            None
        }
    };

    accept(listener, app, Some(acceptor), shutdown).await;
    Ok(())
}

/// The same without TLS, for browsers.
pub(crate) async fn serve_plain<F: Future<Output = ()>>(
    listener: TcpListener,
    app: Router,
    shutdown: F,
) {
    accept(listener, app, None, shutdown).await;
}

async fn answer<T>(stream: T, app: Router)
where
    T: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut builder = Builder::new(TokioExecutor::new()).http1_only();
    builder
        .http1()
        .timer(TokioTimer::new())
        .header_read_timeout(PATIENCE);
    let _ = builder
        .serve_connection_with_upgrades(TokioIo::new(stream), TowerToHyperService::new(app))
        .await;
}

async fn accept<F: Future<Output = ()>>(
    listener: TcpListener,
    app: Router,
    acceptor: Option<TlsAcceptor>,
    shutdown: F,
) {
    let sockets: Sockets = Arc::default();
    let mut tasks = JoinSet::new();
    let mut next_id = 0u64;
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            _ = &mut shutdown => break,
            Some(_) = tasks.join_next(), if !tasks.is_empty() => {},
            accepted = listener.accept() => {
                let (stream, peer) = match accepted {
                    Ok(v) => v,
                    // One client that left again, or no free socket just now.
                    // The others stay and new ones can come later.
                    Err(e) => {
                        if !matches!(
                            e.kind(),
                            io::ErrorKind::ConnectionAborted
                                | io::ErrorKind::ConnectionReset
                                | io::ErrorKind::ConnectionRefused
                        ) {
                            eprintln!("openfader-serve: a client could not connect: {e}");
                            tokio::time::sleep(Duration::from_secs(1)).await;
                        }
                        continue;
                    }
                };
                let address = peer.ip().to_canonical();
                if !make_place(&mut sockets.lock().unwrap(), address) {
                    continue;
                }
                let result = (|| -> io::Result<_> {
                    crate::configure_accepted(&stream)?;
                    let stream = stream.into_std()?;
                    let control = stream.try_clone()?;
                    Ok((tokio::net::TcpStream::from_std(stream)?, control))
                })();
                let (stream, control) = match result { Ok(v) => v, Err(_) => continue };
                let id = next_id;
                next_id = next_id.wrapping_add(1);
                sockets.lock().unwrap().insert(id, Open { address, control, quiet_since: Some(Instant::now()) });
                let tracked = Tracked { inner: stream, id, sockets: sockets.clone() };
                let acceptor = acceptor.clone();
                let app = app.clone().layer(axum::Extension(axum::extract::ConnectInfo(peer)));
                tasks.spawn(async move {
                    let Some(acceptor) = acceptor else {
                        return answer(tracked, app).await;
                    };
                    if let Ok(Ok(stream)) = tokio::time::timeout(Duration::from_secs(5), acceptor.accept(tracked)).await {
                        answer(stream, app).await;
                    }
                });
            }
        }
    }
    for open in sockets.lock().unwrap().values() {
        let _ = open.control.shutdown(Shutdown::Both);
    }
    tasks.abort_all();
    while tasks.join_next().await.is_some() {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::ws::WebSocketUpgrade, routing::get};
    use futures::StreamExt;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio_rustls::{
        rustls::{pki_types::ServerName, ClientConfig, RootCertStore},
        TlsConnector,
    };

    fn identity() -> TlsIdentity {
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        TlsIdentity {
            certificate_der: cert.cert.der().to_vec(),
            private_key_der: cert.signing_key.serialize_der(),
        }
    }
    fn connector(identity: &TlsIdentity) -> TlsConnector {
        let mut roots = RootCertStore::empty();
        roots
            .add(CertificateDer::from(identity.certificate_der.clone()))
            .unwrap();
        TlsConnector::from(Arc::new(
            ClientConfig::builder_with_provider(crypto_provider())
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_root_certificates(roots)
                .with_no_client_auth(),
        ))
    }
    async fn connect(
        addr: std::net::SocketAddr,
        identity: &TlsIdentity,
    ) -> io::Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>> {
        connector(identity)
            .connect(
                ServerName::try_from("localhost").unwrap(),
                tokio::net::TcpStream::connect(addr).await?,
            )
            .await
    }
    #[tokio::test]
    async fn tls_routes_trust_and_shutdown_upgrades() {
        let identity = identity();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = Router::new()
            .route("/", get(|| async { "injected route" }))
            .route(
                "/ws",
                get(|ws: WebSocketUpgrade| async {
                    ws.on_upgrade(
                        |mut socket| async move { while socket.recv().await.is_some() {} },
                    )
                }),
            );
        let (stop, shutdown) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(serve(listener, app, identity.clone(), async {
            let _ = shutdown.await;
        }));
        let mut client = connect(addr, &identity).await.unwrap();
        client
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut response = Vec::new();
        // TLS peers may close without close_notify after the HTTP response.
        let _ = client.read_to_end(&mut response).await;
        assert!(String::from_utf8_lossy(&response).contains("injected route"));
        assert!(connect(addr, &super::tests::identity()).await.is_err());
        let stream = connect(addr, &identity).await.unwrap();
        let (mut ws, _) = tokio_tungstenite::client_async("wss://localhost/ws", stream)
            .await
            .unwrap();
        stop.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(2), server)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let end = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .unwrap();
        assert!(end.is_none() || end.unwrap().is_err());
        assert!(tokio::net::TcpStream::connect(addr).await.is_err());
    }
}
