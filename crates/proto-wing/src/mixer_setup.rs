//! The name of the console, and the network settings it has stored.
use crate::{WingDriver, QUERY_TIMEOUT};
use anyhow::{ensure, Context};
use openfader_core::{
    lan::{ActiveNetworkMode, LanCapabilities, LanConfiguration, LanMode, LanSnapshot},
    mixer_name::{Change, NamedMixer, Rules, PRINTABLE},
};
use rosc::OscType;
use std::sync::atomic::Ordering;
use tokio::sync::watch;

const NAME: &str = "/$syscfg/consolename";

impl NamedMixer for WingDriver {
    const RULES: Rules = Rules {
        max_utf8_bytes: 16,
        allowed_characters: Some(PRINTABLE),
    };

    fn connected(&self) -> Option<(u64, &'static str)> {
        let link = self.link.read().unwrap();
        let link = link.as_ref()?;
        Some((self.generation.load(Ordering::Acquire), link.facts.name))
    }

    async fn read(&self) -> anyhow::Result<String> {
        self.setup_text(NAME).await
    }

    async fn write(
        &self,
        name: &str,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        self.ensure_writable()?;
        self.session()?
            .send_checked(NAME, vec![OscType::String(name.into())], check)
            .await
    }
}

impl WingDriver {
    /// A console tells one client only about changes, and that is not us. The
    /// name is known from connecting, and after each change made here.
    pub fn subscribe_mixer_name_changes(&self) -> watch::Receiver<Change> {
        self.name_changes.subscribe()
    }

    async fn setup_text(&self, path: &str) -> anyhow::Result<String> {
        let session = self.session()?;
        let reply = session.query_timeout(path, QUERY_TIMEOUT).await?;
        self.ensure_current(&session)?;
        match reply.args.first() {
            Some(OscType::String(text)) => Ok(text.clone()),
            _ => anyhow::bail!("WING: no text in the answer"),
        }
    }

    /// A number comes as its text, its place in the range and its value.
    async fn setup_byte(&self, path: &str) -> anyhow::Result<u8> {
        let session = self.session()?;
        let reply = session.query_timeout(path, QUERY_TIMEOUT).await?;
        self.ensure_current(&session)?;
        match reply.args.last() {
            Some(OscType::Int(value)) => Ok(u8::try_from(*value)?),
            _ => anyhow::bail!("WING: no number in the answer"),
        }
    }

    /// The settings are shown only. It is not known when a console takes new
    /// ones, so changing them could end the connection halfway.
    pub(crate) fn lan_settings(&self) -> Option<LanCapabilities> {
        self.connected().map(|_| LanCapabilities {
            guarded_modes: &[],
            apply: false,
        })
    }

    pub(crate) async fn read_lan_settings(&self) -> anyhow::Result<LanSnapshot> {
        let (generation, _) = self.connected().context("WING: not connected")?;
        let octets = |name: &'static str| async move {
            let paths = [0, 1, 2, 3].map(|n| format!("/$syscfg/{name}{n}"));
            let [a, b, c, d] = &paths;
            let (a, b, c, d) = tokio::try_join!(
                self.setup_byte(a),
                self.setup_byte(b),
                self.setup_byte(c),
                self.setup_byte(d),
            )?;
            anyhow::Ok([a, b, c, d])
        };
        let (mode, address, mask, gateway) = tokio::try_join!(
            self.setup_text("/$syscfg/ipmode"),
            octets("ip"),
            octets("msk"),
            octets("gw"),
        )?;
        let mode = match mode.as_str() {
            "STATIC" => LanMode::Static,
            "DHCP" => LanMode::Dhcp,
            _ => anyhow::bail!("WING: unknown network mode"),
        };
        ensure!(
            self.connected().is_some_and(|(now, _)| now == generation),
            "WING: connection changed during operation"
        );
        Ok(LanSnapshot {
            generation,
            stored: LanConfiguration {
                mode,
                address,
                mask,
                gateway,
            },
            // These consoles have no network but this one.
            active_mode: ActiveNetworkMode::Ethernet,
        })
    }
}
