//! Discovery operations.

use super::*;

impl Engine {
    pub(super) async fn servers_message(&self, request_id: Option<String>) -> Event {
        let result = tokio::time::timeout(
            Duration::from_secs(3),
            self.scanner.scan_servers(Duration::from_secs(2)),
        )
        .await;
        let (list, error) = match result {
            Ok(Ok(list)) => (list, None),
            Ok(Err(error)) => (
                Vec::new(),
                Some(format!("Server discovery unavailable: {error}")),
            ),
            Err(_) => (Vec::new(), Some("Server discovery timed out".to_owned())),
        };
        Event::Servers {
            request_id,
            list,
            scanned_at: now_unix(),
            error,
        }
    }

    /// The model as a person knows it, or nothing where it is the reported one.
    pub(super) fn other_model_name(drv: &dyn DynDriver, model: &str) -> String {
        let name = drv.model_name(model);
        if name == model { String::new() } else { name }
    }

    /// Current `devices` event (link-aware states: the linked console
    /// reads `connected`, other consoles `available`, I/O `in_use`).
    pub(super) fn devices_message(&self) -> Event {
        let link = self.link.read().unwrap();
        let list = self
            .devices
            .read()
            .unwrap()
            .iter()
            .map(|d| {
                let state = if d.kind == "io" {
                    "in_use".to_string()
                } else if link.state == "connected"
                    && link.device_id.as_deref() == Some(d.id.as_str())
                {
                    "connected".to_string()
                } else {
                    d.state.clone()
                };
                DeviceDesc {
                    id: d.id.clone(),
                    name: d.name.clone(),
                    model: d.model.clone(),
                    model_name: self
                        .drivers
                        .values()
                        .find(|row| d.kind == "console" && row.driver.claims_device(&d.id, &d.model))
                        .map(|row| Self::other_model_name(row.driver.as_ref(), &d.model))
                        .unwrap_or_default(),
                    ip: d.ip.clone(),
                    kind: d.kind.clone(),
                    state,
                    fw: d.fw.clone(),
                    via: d.via.clone(),
                }
            })
            .collect();
        Event::Devices {
            list,
            scanned_at: self.scanned_at.load(Ordering::Relaxed),
        }
    }

    /// Verified device entry for the relay's linked desk (hardware drivers
    /// only): the stored connect address answers the driver's own info
    /// query. `None` when never connected, unconfigured, or unreachable
    /// a scan then honestly reports only what broadcast discovery found.
    pub(super) async fn linked_desk_device(&self, driver: &str) -> Option<DeviceDesc> {
        if !self.drv(driver).is_hardware() {
            return None;
        }
        let ip = self.desk_addrs.read().unwrap().get(driver).cloned()?;
        let info = self.drv(driver).query_info().await.ok()?;
        if info.model.trim().is_empty() {
            return None;
        }
        let name = if info.name.trim().is_empty() {
            self.drv(driver).model_name(&info.model)
        } else {
            info.name.clone()
        };
        Some(DeviceDesc {
            id: format!("{driver}-{ip}"),
            name,
            model: info.model,
            model_name: String::new(),
            ip,
            kind: "console".to_string(),
            state: "available".to_string(),
            fw: if info.firmware.trim().is_empty() {
                None
            } else {
                Some(info.firmware)
            },
            via: Some("linked".to_string()),
        })
    }

    /// Directed verify of one desk address WITHOUT switching the link:
    /// unicast `/xinfo` (+ legacy `/info` fallback) at `addr`. Returns the
    /// device row (`via: "manual"`) when the desk answers, `None` on
    /// silence. Broadcast discovery never crosses subnets; this is the
    /// manual-add and cross-subnet path (read-only on the desk).
    pub(super) async fn probe_desk(&self, driver: &str, addr: &str) -> Option<DeviceDesc> {
        let ip = Self::discovery_ip(addr).await?;
        let reply = self
            .real_drv(driver)
            .identify(ip, Duration::from_millis(1800))
            .await?;
        let name = self.real_drv(driver).discovered_name(&reply);
        Some(device_row(reply, "manual", name))
    }

    pub(super) async fn discovery_ip(raw: &str) -> Option<IpAddr> {
        if raw.is_empty() || raw.len() > 255 || raw.chars().any(char::is_whitespace) {
            return None;
        }
        if let Ok(ip) = raw.parse() {
            return Some(ip);
        }
        if let Ok(socket) = raw.parse::<std::net::SocketAddr>() {
            return Some(socket.ip());
        }
        let host = raw.rsplit_once(':').map_or(raw, |(h, _)| h);
        let mut ips =
            tokio::time::timeout(Duration::from_secs(2), tokio::net::lookup_host((host, 0)))
                .await
                .ok()?
                .ok()?;
        ips.find(|s| s.is_ipv4())
            .or_else(|| ips.next())
            .map(|s| s.ip())
    }

    pub(super) async fn identify_registered(
        &self,
        addr: &str,
        budget: Duration,
    ) -> Option<DeviceDesc> {
        use futures::{stream::FuturesUnordered, StreamExt};
        let ip = Self::discovery_ip(addr).await?;
        let mut probes: FuturesUnordered<_> = self
            .driver_order
            .iter()
            .map(|name| self.real_drv(name))
            .filter(|driver| driver.is_hardware())
            .map(|driver| async move {
                tokio::time::timeout(budget, driver.identify(ip, budget))
                    .await
                    .ok()
                    .flatten()
            })
            .collect();
        while let Some(result) = probes.next().await {
            if let Some(reply) = result {
                let name = self.real_drv(reply.driver).discovered_name(&reply);
                return Some(device_row(reply, "manual", name));
            }
        }
        None
    }

    /// Probe a supplied host with only verified discovery protocols. DNS and
    /// socket waits are async and bounded by the caller; no driver is linked.
    pub(super) async fn check_recent_host(&self, addr: String) -> DeviceCheck {
        let raw = addr.trim();
        if raw.is_empty()
            || raw.len() > 255
            || raw.chars().any(char::is_whitespace)
            || Self::discovery_ip(raw).await.is_none()
        {
            return DeviceCheck {
                addr,
                status: "invalid".into(),
                device: None,
            };
        }
        let device = self.identify_registered(raw, DIRECT_IDENTIFY_TIMEOUT).await;
        DeviceCheck {
            addr,
            status: if device.is_some() {
                "available"
            } else {
                "no_reply"
            }
            .into(),
            device,
        }
    }

    pub(super) fn merge_device_rows(&self, rows: impl IntoIterator<Item = DeviceDesc>) {
        let mut devices = self.devices.write().unwrap();
        for row in rows {
            if let Some(existing) = devices.iter_mut().find(|d| {
                d.id == row.id
                    || (d.id.split('-').next() == row.id.split('-').next()
                        && d.ip.parse::<IpAddr>().ok().is_some()
                        && d.ip.parse::<IpAddr>().ok() == row.ip.parse::<IpAddr>().ok())
            }) {
                *existing = row;
            } else {
                devices.push(row);
            }
        }
    }

    /// Apply one host check to the stored device list: drop verified
    /// hostname aliases (or mark a miss unverified), then the canonical
    /// upsert. Refresh streams one `devices` frame per completed host;
    /// the old batch merge was this same step run once per result.
    pub(super) fn apply_device_check(&self, result: &DeviceCheck) {
        {
            let mut devices = self.devices.write().unwrap();
            if let Some(row) = &result.device {
                devices.retain(|d| d.ip != result.addr || d.id == row.id);
            } else {
                for device in devices.iter_mut().filter(|d| d.ip == result.addr.trim()) {
                    device.state = "unverified".into();
                }
            }
        }
        if let Some(row) = result.device.clone() {
            self.merge_device_rows([row]);
        }
    }
}

/// Bounded server discovery result, independent of mixer descriptors.
pub type ServerScanFuture<'a> = Pin<
    Box<
        dyn Future<
                Output = anyhow::Result<
                    Vec<openfader_transport::server_discovery::DiscoveredServer>,
                >,
            > + Send
            + 'a,
    >,
>;

/// LAN discovery seam; production preserves registered mixer discovery and
/// separately browses native and browser hosts. Tests can avoid all network IO.
pub trait DeviceScanner: Send + Sync {
    /// Independent server hints. Injected mixer scanners never touch the LAN
    /// unless they explicitly implement this operation too.
    fn scan_servers(&self, _timeout: Duration) -> ServerScanFuture<'_> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn scan<'a>(
        &'a self,
        display: &'a (dyn Fn(&str, &str) -> String + Send + Sync),
        timeout: Duration,
    ) -> Pin<Box<dyn Future<Output = Vec<DeviceDesc>> + Send + 'a>>;
}

/// Production scanner: every registered hardware provider contributes its
/// read-only discovery method. Searches share a bounded deadline.
pub struct RealScanner {
    pub(super) drivers: Vec<Arc<dyn DynDriver>>,
}

impl DeviceScanner for RealScanner {
    fn scan_servers(&self, timeout: Duration) -> ServerScanFuture<'_> {
        Box::pin(openfader_transport::server_discovery::discover_servers(
            timeout,
        ))
    }

    fn scan<'a>(
        &'a self,
        display: &'a (dyn Fn(&str, &str) -> String + Send + Sync),
        timeout: Duration,
    ) -> Pin<Box<dyn Future<Output = Vec<DeviceDesc>> + Send + 'a>> {
        Box::pin(async move {
            let mut out = Vec::new();
            // A search listens for its whole budget. The guard must end later, or
            // it can win the race and throw away every mixer that answered.
            let guard = timeout + Duration::from_millis(500);
            let searches = self.drivers.iter().map(|d| async move {
                tokio::time::timeout(guard, d.discover(timeout))
                    .await
                    .unwrap_or_default()
            });
            for devs in futures::future::join_all(searches).await {
                for d in devs {
                    let name = self
                        .drivers
                        .iter()
                        .find(|driver| driver.name() == d.driver)
                        .map_or_else(
                            || display(d.driver, &d.model),
                            |driver| driver.discovered_name(&d),
                        );
                    push_row(&mut out, device_row(d, "broadcast", name));
                }
            }
            out
        })
    }
}

/// One discovery reply as a device row. Same mapping for broadcast, the
/// unicast verify (manual add), the linked desk and the /24 sweep; only
/// `via` differs. No sim rows ever come from here.
pub(super) fn device_row(
    d: openfader_transport::discovery::DiscoveredDevice,
    via: &str,
    display_name: String,
) -> DeviceDesc {
    let ip = d.addr.ip().to_string();
    DeviceDesc {
        id: format!("{}-{ip}", d.driver),
        name: display_name,
        model: d.model,
        model_name: String::new(),
        ip,
        kind: "console".to_string(),
        state: "available".to_string(),
        fw: None,
        via: Some(via.to_string()),
    }
}

/// Append `row` unless a row for the same IP is already listed (first row
/// wins: broadcast beats linked beats manual beats sweep).
pub(super) fn push_row(out: &mut Vec<DeviceDesc>, row: DeviceDesc) {
    if !out.iter().any(|d| d.ip == row.ip) {
        out.push(row);
    }
}

#[cfg(test)]
mod server_discovery_tests {
    use super::*;
    struct ServerScanner {
        fail: bool,
    }
    impl DeviceScanner for ServerScanner {
        fn scan<'a>(
            &'a self,
            _: &'a (dyn Fn(&str, &str) -> String + Send + Sync),
            _: Duration,
        ) -> Pin<Box<dyn Future<Output = Vec<DeviceDesc>> + Send + 'a>> {
            Box::pin(async { Vec::new() })
        }
        fn scan_servers(&self, _: Duration) -> ServerScanFuture<'_> {
            Box::pin(async move {
                if self.fail {
                    anyhow::bail!("fixture transport unavailable");
                }
                Ok(vec![
                    openfader_transport::server_discovery::DiscoveredServer {
                        id: "server-https-192.0.2.4:49201".into(),
                        name: "Fixture".into(),
                        kind: "server".into(),
                        transport: openfader_transport::server_discovery::ServerTransport::Native,
                        url: "https://192.0.2.4:49201".into(),
                        ip: "192.0.2.4".into(),
                        port: 49201,
                    },
                ])
            })
        }
    }
    #[tokio::test]
    async fn servers_are_correlated_without_a_mixer_or_connection_change() {
        let engine = Engine::new(EngineConfig {
            scanner: Some(Arc::new(ServerScanner { fail: false })),
            ..Default::default()
        });
        // Commands are accepted only from an attached client.
        let client = engine.attach(None).await;
        let mut out = Vec::new();
        let reply = engine
            .apply(
                Cmd::DiscoverDevices {
                    request_id: "request-7".into(),
                },
                &client.id,
                &mut out,
            )
            .await
            .unwrap()
            .unwrap();
        let event = out
            .iter()
            .find(|e| matches!(e, Event::Servers { .. }))
            .unwrap();
        let json = serde_json::to_value(event).unwrap();
        assert_eq!(json["type"], "servers");
        assert_eq!(json["request_id"], "request-7");
        assert_eq!(json["list"][0]["url"], "https://192.0.2.4:49201");
        assert_eq!(json["list"][0]["kind"], "server");
        assert!(json["error"].is_null());
        assert!(engine.devices.read().unwrap().is_empty());
        assert!(
            matches!(reply, Event::DeviceOperationComplete { results, error: None, .. } if results.is_empty())
        );
    }
    #[tokio::test]
    async fn server_transport_errors_remain_separate_from_mixer_completion() {
        let engine = Engine::new(EngineConfig {
            scanner: Some(Arc::new(ServerScanner { fail: true })),
            ..Default::default()
        });
        // Commands are accepted only from an attached client.
        let client = engine.attach(None).await;
        let mut out = Vec::new();
        let reply = engine
            .apply(
                Cmd::DiscoverDevices {
                    request_id: "failed-server-transport".into(),
                },
                &client.id,
                &mut out,
            )
            .await
            .unwrap()
            .unwrap();
        assert!(out.iter().any(
            |event| matches!(event, Event::Servers { list, error: Some(error), .. }
            if list.is_empty() && error.contains("fixture transport unavailable"))
        ));
        assert!(matches!(
            reply,
            Event::DeviceOperationComplete { error: None, .. }
        ));
    }
}
