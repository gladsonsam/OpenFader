//! The name of the console, and the network settings it has stored.
use crate::{X32Driver, QUERY_TIMEOUT};
use anyhow::{ensure, Context};
use openfader_core::{
    lan::{ActiveNetworkMode, LanCapabilities, LanConfiguration, LanMode, LanSnapshot},
    mixer_name::{Change, NamedMixer, Rules, PRINTABLE},
};
use rosc::OscType;
use tokio::sync::watch;

pub(crate) const NAME: &str = "/-prefs/name";

impl NamedMixer for X32Driver {
    // As long as the name that a console comes with. No limit is documented.
    const RULES: Rules = Rules {
        max_utf8_bytes: 12,
        allowed_characters: Some(PRINTABLE),
    };

    fn connected(&self) -> Option<(u64, &'static str)> {
        let generation = self.route_generation().ok()?;
        let link = self.link.read().unwrap();
        link.as_ref().map(|link| (generation, link.facts.name))
    }

    async fn read(&self) -> anyhow::Result<String> {
        let session = self.session()?;
        let reply = session.query_timeout(NAME, QUERY_TIMEOUT).await?;
        self.ensure_current(&session)?;
        match reply.args.as_slice() {
            [OscType::String(name)] => Ok(name.clone()),
            _ => anyhow::bail!("x32: no name in the answer"),
        }
    }

    async fn write(
        &self,
        name: &str,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        self.session()?
            .send_checked(NAME, vec![OscType::String(name.into())], check)
            .await
    }
}

impl X32Driver {
    pub fn subscribe_mixer_name_changes(&self) -> watch::Receiver<Change> {
        self.name_changes.subscribe()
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
        let (generation, _) = self.connected().context("x32: not connected")?;
        let octets = |name: &'static str| async move {
            let paths = [0, 1, 2, 3].map(|n| format!("/-prefs/ip/{name}/{n}"));
            let [a, b, c, d] = &paths;
            let (a, b, c, d) = tokio::try_join!(
                self.read_int(a),
                self.read_int(b),
                self.read_int(c),
                self.read_int(d),
            )?;
            anyhow::Ok([
                u8::try_from(a)?,
                u8::try_from(b)?,
                u8::try_from(c)?,
                u8::try_from(d)?,
            ])
        };
        let (dhcp, address, mask, gateway) = tokio::try_join!(
            self.read_int("/-prefs/ip/dhcp"),
            octets("addr"),
            octets("mask"),
            octets("gateway"),
        )?;
        let mode = match dhcp {
            0 => LanMode::Static,
            1 => LanMode::Dhcp,
            _ => anyhow::bail!("x32: unknown network mode"),
        };
        ensure!(
            self.connected().is_some_and(|(now, _)| now == generation),
            "x32: connection changed during operation"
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
