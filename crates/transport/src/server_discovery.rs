//! DNS-SD hints for explicitly enabled native and browser hosts, independent of mixers.
//!
//! Wire contract: `_openfader._tcp.local.` with TXT `protocol=openfader-native-v1`
//! and `scheme=https` for native clients, or `protocol=openfader-browser-v1`
//! and `scheme=http` for same-origin browser hosts. SRV supplies the listener port; A/AAAA supply
//! addresses. No credentials or certificate fingerprints are published or trusted.
use mdns_sd::{ResolvedService, ServiceDaemon, ServiceEvent, ServiceInfo};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    net::{IpAddr, SocketAddr},
    time::Duration,
};

pub const SERVICE: &str = "_openfader._tcp.local.";
const PROTOCOL: &str = "openfader-native-v1";
const BROWSER_PROTOCOL: &str = "openfader-browser-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerTransport {
    Native,
    Browser,
}
impl ServerTransport {
    fn scheme(self) -> &'static str {
        match self {
            Self::Native => "https",
            Self::Browser => "http",
        }
    }
    fn protocol(self) -> &'static str {
        match self {
            Self::Native => PROTOCOL,
            Self::Browser => BROWSER_PROTOCOL,
        }
    }
}

/// An untrusted hint only. Clients must retain their normal TLS identity and
/// authentication flow; neither this ID nor the advertised name is an identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredServer {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub transport: ServerTransport,
    pub url: String,
    pub ip: String,
    pub port: u16,
}

fn usable_ip(ip: IpAddr) -> bool {
    !ip.is_loopback()
        && !ip.is_unspecified()
        && !ip.is_multicast()
        && match ip {
            IpAddr::V4(ip) => !ip.is_broadcast(),
            // Link-local IPv6 requires a scope ID, which the URL contract does
            // not carry. Do not return unusable scope-less addresses.
            IpAddr::V6(ip) => !ip.is_unicast_link_local() && ip.to_ipv4_mapped().is_none(),
        }
}

fn service_rows(info: &ResolvedService) -> Vec<DiscoveredServer> {
    if info.ty_domain != SERVICE || info.get_port() == 0 {
        return Vec::new();
    }
    let transport = match (
        info.get_property_val_str("protocol"),
        info.get_property_val_str("scheme"),
    ) {
        (Some(PROTOCOL), Some("https")) => ServerTransport::Native,
        (Some(BROWSER_PROTOCOL), Some("http")) => ServerTransport::Browser,
        _ => return Vec::new(),
    };
    let name: String = info
        .get_fullname()
        .strip_suffix(SERVICE)
        .unwrap_or("OpenFader")
        .trim_end_matches('.')
        .chars()
        .filter(|c| !c.is_control())
        .take(128)
        .collect();
    info.get_addresses()
        .iter()
        .map(|ip| ip.to_ip_addr())
        .filter(|ip| usable_ip(*ip))
        .map(|ip| {
            let addr = SocketAddr::new(ip, info.get_port());
            DiscoveredServer {
                id: format!("server-{}-{addr}", transport.scheme()),
                name: name.clone(),
                kind: "server".into(),
                transport,
                url: format!(
                    "{}://{addr}{}",
                    transport.scheme(),
                    if transport == ServerTransport::Browser {
                        "/"
                    } else {
                        ""
                    }
                ),
                ip: ip.to_string(),
                port: addr.port(),
            }
        })
        .collect()
}

/// Owns a daemon, including cancellation cleanup for an interrupted scan or a
/// stopped listener. Dropping the handle alone does not stop mdns-sd's thread.
struct Daemon(ServiceDaemon);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.shutdown();
    }
}

/// Advertisement lifetime must be contained within the live compatible listener's
/// lifetime. Loopback endpoints are always excluded. Wildcard listeners use
/// automatic interface tracking; specific binds advertise only their address.
/// Failure to advertise must not enable or disable access to the host.
pub struct ServerAdvertisement {
    daemon: Daemon,
    fullname: String,
}
impl ServerAdvertisement {
    pub fn start(bound: SocketAddr) -> anyhow::Result<Option<Self>> {
        Self::start_transport(bound, ServerTransport::Native)
    }

    /// Browser-only hints must open in a browser. Native clients cannot reuse
    /// this listener's cookie/same-origin session as a native TLS connection.
    pub fn start_browser(bound: SocketAddr) -> anyhow::Result<Option<Self>> {
        Self::start_transport(bound, ServerTransport::Browser)
    }

    fn start_transport(
        bound: SocketAddr,
        transport: ServerTransport,
    ) -> anyhow::Result<Option<Self>> {
        if bound.port() == 0 || (!bound.ip().is_unspecified() && !usable_ip(bound.ip())) {
            return Ok(None);
        }
        Self::start_with_daemon(bound, Daemon(ServiceDaemon::new()?), transport)
    }

    fn start_with_daemon(
        bound: SocketAddr,
        daemon: Daemon,
        transport: ServerTransport,
    ) -> anyhow::Result<Option<Self>> {
        // Use a process/port scoped public label, never the desktop bearer or
        // the certificate identity. DNS-SD handles name conflicts by probing.
        let label = format!("OpenFader-{}-{}", std::process::id(), bound.port());
        let hostname = format!("openfader-{}-{}.local.", std::process::id(), bound.port());
        let properties = [
            ("protocol", transport.protocol()),
            ("scheme", transport.scheme()),
        ];
        let mut info = if bound.ip().is_unspecified() {
            ServiceInfo::new(
                SERVICE,
                &label,
                &hostname,
                "",
                bound.port(),
                &properties[..],
            )?
            .enable_addr_auto()
        } else {
            ServiceInfo::new(
                SERVICE,
                &label,
                &hostname,
                bound.ip(),
                bound.port(),
                &properties[..],
            )?
        };
        // Do not advertise an address family the listener cannot accept.
        // IPv6 wildcard is conservatively IPv6-only (dual-stack is OS-specific).
        info.set_interfaces(vec![mdns_sd::IfKind::Predicate(mdns_sd::IfPredicate::new(
            move |interface| {
                let ip = interface.ip();
                usable_ip(ip)
                    && ip.is_ipv4() == bound.is_ipv4()
                    && (bound.ip().is_unspecified() || ip == bound.ip())
            },
        ))]);
        let fullname = info.get_fullname().to_owned();
        daemon.0.register(info)?;
        Ok(Some(Self { daemon, fullname }))
    }
}
impl Drop for ServerAdvertisement {
    fn drop(&mut self) {
        let _ = self.daemon.0.unregister(&self.fullname);
    }
}

/// Bounded, cancellable browse. Returns explicit transport errors; an empty
/// successful list means no compatible listener replied in the budget.
pub async fn discover_servers(budget: Duration) -> anyhow::Result<Vec<DiscoveredServer>> {
    let daemon = Daemon(ServiceDaemon::new()?);
    browse(daemon, budget).await
}

async fn browse(daemon: Daemon, budget: Duration) -> anyhow::Result<Vec<DiscoveredServer>> {
    let monitor = daemon.0.monitor()?;
    let receiver = daemon.0.browse(SERVICE)?;
    let deadline = tokio::time::Instant::now() + budget;
    let mut services = BTreeMap::new();
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => break,
            event = monitor.recv_async() => {
                if let mdns_sd::DaemonEvent::Error(error) = event? { return Err(error.into()); }
            }
            event = receiver.recv_async() => match event? {
                ServiceEvent::ServiceResolved(info) => {
                    services.insert(info.get_fullname().to_owned(), service_rows(&info));
                }
                ServiceEvent::ServiceRemoved(_, fullname) => { services.remove(&fullname); }
                _ => {}
            }
        }
    }
    let mut rows = BTreeMap::new();
    for row in services.into_values().flatten() {
        rows.insert(row.id.clone(), row);
    }
    Ok(rows.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn info(protocol: &str, scheme: &str, port: u16) -> ResolvedService {
        ServiceInfo::new(
            SERVICE,
            "Fixture",
            "fixture.local.",
            "192.0.2.3,127.0.0.1,::1,fe80::1,2001:db8::1",
            port,
            &[("protocol", protocol), ("scheme", scheme)][..],
        )
        .unwrap()
        .as_resolved_service()
    }
    #[test]
    fn server_discovery_rejects_incompatible_and_private_endpoints() {
        assert!(service_rows(&info("other", "https", 8845)).is_empty());
        assert!(service_rows(&info(PROTOCOL, "http", 8845)).is_empty());
        assert!(service_rows(&info(PROTOCOL, "https", 0)).is_empty());
        assert!(
            ServerAdvertisement::start("127.0.0.1:8845".parse().unwrap())
                .unwrap()
                .is_none()
        );
        assert!(ServerAdvertisement::start("[::1]:8845".parse().unwrap())
            .unwrap()
            .is_none());
    }
    #[test]
    fn server_discovery_uses_actual_port_and_safe_ip_urls() {
        let rows = service_rows(&info(PROTOCOL, "https", 49201));
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().any(|row| row.url == "https://192.0.2.3:49201"));
        assert!(rows
            .iter()
            .any(|row| row.url == "https://[2001:db8::1]:49201"));
        assert!(rows
            .iter()
            .all(|row| row.kind == "server" && row.port == 49201));
    }
    #[test]
    fn server_discovery_browser_only_is_an_explicit_browser_hint() {
        let rows = service_rows(&info(BROWSER_PROTOCOL, "http", 49202));
        assert_eq!(rows.len(), 2);
        assert!(
            rows.iter()
                .all(|row| row.transport == ServerTransport::Browser
                    && row.url.starts_with("http://"))
        );
        assert!(service_rows(&info(BROWSER_PROTOCOL, "https", 49202)).is_empty());
    }

    /// Uses its own mDNS port and a local TCP fixture, never mixer ports or
    /// existing host services. Explicit because CI may block multicast.
    #[tokio::test]
    #[ignore = "requires a local multicast-capable IPv4 interface"]
    async fn server_discovery_isolated_roundtrip_and_withdrawal() {
        let ip = if_addrs::get_if_addrs()
            .unwrap()
            .into_iter()
            .filter(|interface| {
                interface.oper_status == if_addrs::IfOperStatus::Up && !interface.is_p2p
            })
            .map(|interface| interface.ip())
            .find(|ip| ip.is_ipv4() && usable_ip(*ip))
            .expect("multicast LAN interface");
        let listener = tokio::net::TcpListener::bind((ip, 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let mdns_port = udp.local_addr().unwrap().port();
        drop(udp);
        let advertiser = Daemon(ServiceDaemon::new_with_port(mdns_port).unwrap());
        let browser = Daemon(ServiceDaemon::new_with_port(mdns_port).unwrap());
        let advertisement =
            ServerAdvertisement::start_with_daemon(addr, advertiser, ServerTransport::Native)
                .unwrap()
                .unwrap();
        let rows = browse(browser, Duration::from_secs(4)).await.unwrap();
        assert!(rows.iter().any(|row| row.url == format!("https://{addr}")));
        // The advertised port belongs to the live bound fixture.
        let connection = tokio::net::TcpStream::connect(addr).await.unwrap();
        let (_, peer) = listener.accept().await.unwrap();
        assert!(peer.ip().is_ipv4());
        drop(connection);
        drop(advertisement);
        drop(listener);
        tokio::time::sleep(Duration::from_millis(500)).await;
        let browser = Daemon(ServiceDaemon::new_with_port(mdns_port).unwrap());
        assert!(browse(browser, Duration::from_secs(2))
            .await
            .unwrap()
            .is_empty());
    }
}
