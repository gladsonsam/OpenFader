//! General information, device configuration, and show metadata.

use super::*;
use std::net::Ipv4Addr;

fn be_word(body: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes(body[offset..offset + 4].try_into().unwrap())
}

fn ipv4(word: u32) -> String {
    Ipv4Addr::from(word).to_string()
}

impl MackieSession {
    // ---- device admin (0x0E / 0x0F) ----

    pub async fn request_general_info(
        &self,
        info_type: u32,
        timeout: std::time::Duration,
    ) -> anyhow::Result<Message> {
        self.send_request(
            Command::GeneralInfo,
            info_type.to_be_bytes().to_vec(),
            timeout,
        )
        .await
    }

    /// General-info reply body, rejected with `{label} reply too short`
    /// when it holds fewer than `min_len` bytes.
    async fn general_info_body(
        &self,
        info_type: u32,
        timeout: std::time::Duration,
        min_len: usize,
        label: &str,
    ) -> anyhow::Result<Vec<u8>> {
        let body = self.request_general_info(info_type, timeout).await?.body;
        if body.len() < min_len {
            anyhow::bail!("{label} reply too short");
        }
        Ok(body)
    }

    pub async fn request_firmware_info(
        &self,
        timeout: std::time::Duration,
    ) -> anyhow::Result<Message> {
        self.send_request(Command::FirmwareInfo, vec![], timeout)
            .await
    }

    pub fn info_string(body: &[u8]) -> String {
        if body.len() < 8 {
            return String::new();
        }
        let swapped = word_swap(&body[4..]);
        String::from_utf8_lossy(swapped.split(|b| *b == 0).next().unwrap_or(&[])).to_string()
    }

    pub async fn get_device_name(&self, timeout: std::time::Duration) -> anyhow::Result<String> {
        let body = self.request_general_info(3, timeout).await?.body;
        Ok(Self::info_string(&body))
    }

    pub async fn get_subdevice_name(&self, timeout: std::time::Duration) -> anyhow::Result<String> {
        let body = self.request_general_info(7, timeout).await?.body;
        Ok(Self::info_string(&body))
    }

    pub async fn get_ip_address(&self, timeout: std::time::Duration) -> anyhow::Result<String> {
        let body = self.general_info_body(4, timeout, 8, "IP address").await?;
        Ok(ipv4(be_word(&body, 4)))
    }

    pub async fn get_lock_status(&self, timeout: std::time::Duration) -> anyhow::Result<u32> {
        let body = self.general_info_body(5, timeout, 8, "Lock status").await?;
        Ok(be_word(&body, 4))
    }

    pub async fn get_static_ip_config(
        &self,
        timeout: std::time::Duration,
    ) -> anyhow::Result<(bool, String, String, String)> {
        let body = self
            .general_info_body(6, timeout, 20, "Static IP config")
            .await?;
        Ok((
            be_word(&body, 4) != 0,
            ipv4(be_word(&body, 8)),
            ipv4(be_word(&body, 12)),
            ipv4(be_word(&body, 16)),
        ))
    }

    pub async fn get_network_config(
        &self,
        timeout: std::time::Duration,
    ) -> anyhow::Result<Vec<u32>> {
        let body = self
            .general_info_body(0x12, timeout, 4 + 65 * 4, "Network config")
            .await?;
        Ok((0..65).map(|i| be_word(&body, 4 + i * 4)).collect())
    }

    pub async fn site_survey(
        &self,
        timeout: std::time::Duration,
    ) -> anyhow::Result<Vec<[u32; 11]>> {
        let body = self.request_general_info(0x13, timeout).await?.body;
        if body.len() < 8 {
            return Ok(Vec::new());
        }
        let count = be_word(&body, 4) as usize;
        let max = count.min((body.len().saturating_sub(8)) / 44);
        Ok((0..max)
            .map(|i| std::array::from_fn(|j| be_word(&body, 8 + i * 44 + j * 4)))
            .collect())
    }

    pub async fn get_show_info_guarded(
        &self,
        timeout: std::time::Duration,
        authorize: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<Message> {
        self.send_request_guarded(
            Command::FileInfo,
            5u32.to_be_bytes().to_vec(),
            timeout,
            authorize,
        )
        .await
    }

    pub async fn show_ok(&self) -> anyhow::Result<()> {
        self.send_frame_no_reply(
            MessageType::Request,
            Command::ShowSnapshot,
            10u32.to_be_bytes().to_vec(),
        )
        .await
    }
}
