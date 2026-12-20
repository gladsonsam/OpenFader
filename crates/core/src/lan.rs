//! Stored LAN preferences; these do not establish the connected address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanMode {
    Static,
    Dhcp,
    DhcpServer,
}

/// Returned only after an authorized read of the current device. Empty
/// guarded_modes means inspection only. Apply is a separate, disruptive
/// operation and must never be inferred from the presence of stored values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct LanCapabilities {
    pub guarded_modes: &'static [LanMode],
    pub apply: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActiveNetworkMode {
    Ethernet,
    WirelessClient,
    AccessPoint,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LanConfiguration {
    pub mode: LanMode,
    pub address: [u8; 4],
    pub mask: [u8; 4],
    pub gateway: [u8; 4],
}

impl LanConfiguration {
    /// Check IPv4 host fields without changing dormant DHCP values. A zero
    /// gateway is valid for a direct connection without a router.
    pub fn validate_change(&self, previous: &Self) -> anyhow::Result<()> {
        if self.mode == LanMode::Dhcp
            && self.address == previous.address
            && self.mask == previous.mask
            && self.gateway == previous.gateway
        {
            return Ok(());
        }
        let mask = u32::from_be_bytes(self.mask);
        let host_bits = !mask;
        anyhow::ensure!(
            (1..=30).contains(&mask.leading_ones()) && host_bits & (host_bits + 1) == 0,
            "Use a contiguous LAN mask with room for hosts"
        );
        let address = u32::from_be_bytes(self.address);
        let host = |ip: u32| {
            let first = ip >> 24;
            (1..224).contains(&first)
                && first != 127
                && ip & host_bits != 0
                && ip & host_bits != host_bits
        };
        anyhow::ensure!(host(address), "Invalid LAN host address");
        let gateway = u32::from_be_bytes(self.gateway);
        anyhow::ensure!(
            gateway == 0
                || (host(gateway)
                    && gateway & mask == address & mask
                    && (self.mode == LanMode::DhcpServer || gateway != address)),
            "Invalid LAN gateway"
        );
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LanSnapshot {
    pub generation: u64,
    pub stored: LanConfiguration,
    pub active_mode: ActiveNetworkMode,
}
#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", tag = "status", content = "detail")]
pub enum LanApplyStatus {
    NotRequested,
    DispatchedUncertain,
    DispatchUncertain(String),
}
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct LanWriteResult {
    pub verified_stored: LanConfiguration,
    pub apply: LanApplyStatus,
}
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct LanWriteError {
    pub message: String,
    /// A dispatch was attempted; some preferences may have been staged.
    pub possibly_staged: bool,
}

impl std::fmt::Display for LanWriteError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for LanWriteError {}
