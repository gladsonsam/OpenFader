//! `MixerDriver` adapter for the Allen & Heath dLive.

use crate::link::Live;
use crate::strips::Layout;
use crate::{law, models, params, DliveDriver};
use anyhow::{bail, Context};
use openfader_core::params::{ParamDef, ParamPresentation};
use openfader_core::{
    strip_key, FaderLaw, MeterFrame, MixerDriver, MixerInfo, ParamUpdate, ParamValue, StripFamily, StripId,
};
use openfader_transport::read_only::Access;
use std::sync::LazyLock;
use tokio::sync::broadcast;

static UNCONNECTED: LazyLock<Layout> = LazyLock::new(Layout::fixed);

pub struct Destination {
    pub key: String,
    pub label: String,
    pub stereo: bool,
    /// The part of a scene recall that these sends belong to.
    pub recall: &'static str,
}

fn switch(value: ParamValue) -> anyhow::Result<bool> {
    match value {
        ParamValue::Bool(on) => Ok(on),
        _ => bail!("dlive: not a switch"),
    }
}

impl DliveDriver {
    pub(crate) fn live<T>(&self, use_it: impl FnOnce(&Live) -> anyhow::Result<T>) -> anyhow::Result<T> {
        use_it(self.session.read().as_ref().context("dlive: not connected")?)
    }

    fn layout<T>(&self, use_it: impl FnOnce(&Layout) -> T) -> T {
        match self.session.read().as_ref() {
            Some(live) => use_it(&live.state().layout),
            None => use_it(&UNCONNECTED),
        }
    }

    /// Strip number of a member of a family, both from 0.
    fn member(&self, family: &str, index: u8) -> anyhow::Result<StripId> {
        let (first, count) = self.layout(|layout| layout.span(family));
        anyhow::ensure!(usize::from(index) < count, "dlive: {family} {index} does not exist");
        Ok(StripId((first + usize::from(index)) as u16))
    }

    fn count(&self, family: &str) -> u8 {
        self.layout(|layout| layout.span(family).1) as u8
    }

    /// The strips that have this parameter, as far as the mixer told it.
    pub fn applicable_strips(&self, param: &str) -> Vec<u16> {
        if param == "_mute_group" {
            return (0..u16::from(self.count("mgroup"))).collect();
        }
        let guard = self.session.read();
        let state = guard.as_ref().map(Live::state);
        let layout = state.as_ref().map_or(&*UNCONNECTED, |state| &state.layout);
        let has = |at: &u16| match &state {
            Some(state) => state.read(StripId(*at), param).is_ok(),
            None => params::key(layout, &layout.strips[usize::from(*at)], param).is_some(),
        };
        (0..layout.strips.len() as u16).filter(has).collect()
    }

    /// Another number when the mixer told about more parameters.
    pub fn revision(&self) -> u64 {
        self.session.read().as_ref().map_or(0, |live| live.state().revision)
    }

    pub fn strip_place(&self, family: &StripFamily, offset: usize) -> Option<String> {
        self.layout(|layout| layout.strips.get(family.first + offset).map(|strip| strip.title()))
    }

    /// Where the send with this number, from 1, goes.
    pub fn destination(&self, send: u16) -> Option<Destination> {
        self.layout(|layout| {
            let place = *layout.sends.get(usize::from(send).checked_sub(1)?)?;
            let strip = layout.strip(StripId(place))?;
            let (first, _) = layout.span(strip.family.key);
            Some(Destination {
                key: strip_key(strip.family.key, place - first as u16 + 1),
                label: strip.title(),
                stereo: strip.stereo,
                recall: match strip.family.key {
                    "bus" => "sends_bus",
                    "mtx" => "sends_matrix",
                    _ => "sends_fx",
                },
            })
        })
    }
}

impl MixerDriver for DliveDriver {
    fn fader_law(&self) -> Option<FaderLaw> {
        Some(FaderLaw::new(
            law::LOWEST_DB,
            |position| Ok(Some(law::fader_db(position)).filter(|db| db.is_finite())),
            law::db_to_position,
        ))
    }

    fn send_level_position(&self, db: f32) -> anyhow::Result<f32> {
        law::db_to_position(db)
    }

    fn name(&self) -> &'static str {
        models::DLIVE.name
    }

    fn channel_count(&self) -> usize {
        self.layout(|layout| layout.span("ch").1)
    }

    fn topology(&self) -> Vec<StripFamily> {
        self.layout(Layout::topology)
    }

    fn strip_count(&self) -> usize {
        self.layout(|layout| layout.strips.len())
    }

    fn capabilities(&self) -> &'static [&'static str] {
        self.layout(params::capabilities)
    }

    fn param_defs(&self) -> &'static [ParamDef] {
        &params::DEFS
    }

    fn param_range_overrides(&self) -> &'static [(&'static str, f32, f32)] {
        params::RANGES
    }

    fn param_presentations(&self) -> &'static [ParamPresentation] {
        params::PRESENTATIONS
    }

    fn bus_count(&self) -> u8 {
        self.count("bus")
    }

    fn subgroup_count(&self) -> u8 {
        self.count("grp")
    }

    fn mute_group_count(&self) -> u8 {
        self.count("mgroup")
    }

    fn subscribe_updates(&self) -> Option<broadcast::Receiver<ParamUpdate>> {
        Some(self.session.updates())
    }

    async fn connect(&self, addr: &str) -> anyhow::Result<()> {
        self.session.connect(addr, Access::Full).await.map(drop)
    }

    async fn disconnect(&self) -> anyhow::Result<()> {
        self.session.disconnect().await;
        Ok(())
    }

    async fn query_info(&self) -> anyhow::Result<MixerInfo> {
        self.live(|live| {
            Ok(MixerInfo {
                name: models::display_name(models::DLIVE.name),
                model: models::DLIVE.name.into(),
                firmware: String::new(),
                addr: live.addr.clone(),
            })
        })
    }

    async fn get_param(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        self.live(|live| live.state().read(strip, param))
    }

    async fn set_param(&self, strip: StripId, param: &str, value: ParamValue) -> anyhow::Result<()> {
        self.live(|live| live.write(strip, param, &value, (strip, param)))
    }

    async fn set_fader(&self, strip: StripId, value: f32) -> anyhow::Result<()> {
        self.set_param(strip, "fader", ParamValue::Float(value)).await
    }

    async fn get_fader(&self, strip: StripId) -> anyhow::Result<f32> {
        match self.get_param(strip, "fader").await? {
            ParamValue::Float(value) => Ok(value),
            _ => bail!("dlive: not a level"),
        }
    }

    async fn set_mute(&self, strip: StripId, muted: bool) -> anyhow::Result<()> {
        self.set_param(strip, "mute", ParamValue::Bool(muted)).await
    }

    async fn get_mute(&self, strip: StripId) -> anyhow::Result<bool> {
        switch(self.get_param(strip, "mute").await?)
    }

    async fn set_bus_fader(&self, bus: u8, value: f32) -> anyhow::Result<()> {
        self.set_fader(self.member("bus", bus)?, value).await
    }

    async fn get_bus_fader(&self, bus: u8) -> anyhow::Result<f32> {
        self.get_fader(self.member("bus", bus)?).await
    }

    async fn set_bus_mute(&self, bus: u8, muted: bool) -> anyhow::Result<()> {
        self.set_mute(self.member("bus", bus)?, muted).await
    }

    async fn get_bus_mute(&self, bus: u8) -> anyhow::Result<bool> {
        self.get_mute(self.member("bus", bus)?).await
    }

    async fn set_subgroup_fader(&self, group: u8, value: f32) -> anyhow::Result<()> {
        self.set_fader(self.member("grp", group)?, value).await
    }

    async fn get_subgroup_fader(&self, group: u8) -> anyhow::Result<f32> {
        self.get_fader(self.member("grp", group)?).await
    }

    async fn set_subgroup_mute(&self, group: u8, muted: bool) -> anyhow::Result<()> {
        self.set_mute(self.member("grp", group)?, muted).await
    }

    async fn get_subgroup_mute(&self, group: u8) -> anyhow::Result<bool> {
        self.get_mute(self.member("grp", group)?).await
    }

    async fn set_subgroup_assign(&self, ch: StripId, group: u8, member: bool) -> anyhow::Result<()> {
        let param = format!("_sg{}", u16::from(group) + 1);
        self.set_param(ch, &param, ParamValue::Bool(member)).await
    }

    async fn get_subgroup_assign(&self, ch: StripId, group: u8) -> anyhow::Result<bool> {
        switch(self.get_param(ch, &format!("_sg{}", u16::from(group) + 1)).await?)
    }

    async fn set_main_fader(&self, value: f32) -> anyhow::Result<()> {
        self.set_fader(self.member("main", 0)?, value).await
    }

    async fn get_main_fader(&self) -> anyhow::Result<f32> {
        self.get_fader(self.member("main", 0)?).await
    }

    async fn set_main_mute(&self, muted: bool) -> anyhow::Result<()> {
        self.set_mute(self.member("main", 0)?, muted).await
    }

    async fn get_main_mute(&self) -> anyhow::Result<bool> {
        self.get_mute(self.member("main", 0)?).await
    }

    async fn set_mute_group(&self, group: u8, muted: bool) -> anyhow::Result<()> {
        let strip = self.member("mgroup", group)?;
        let own = (StripId(group.into()), "_mute_group");
        self.live(|live| live.write(strip, "mute", &ParamValue::Bool(muted), own))
    }

    async fn get_mute_group(&self, group: u8) -> anyhow::Result<bool> {
        self.get_mute(self.member("mgroup", group)?).await
    }

    fn native_library(&self) -> Option<serde_json::Value> {
        Some(self.library_inventory())
    }

    async fn native_library_action(
        &self,
        action: &serde_json::Value,
        expected: &serde_json::Value,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<serde_json::Value> {
        self.library_action(action, expected, check).await
    }

    fn poll_meters(&self) -> MeterFrame {
        MeterFrame::silent(self.channel_count())
    }

    fn metered_strips(&self, _family: &StripFamily) -> usize {
        0
    }

    fn input_level(&self, _family: &StripFamily) -> bool {
        false
    }

    fn meter_taps(&self) -> &'static [&'static str] {
        &[]
    }
}
