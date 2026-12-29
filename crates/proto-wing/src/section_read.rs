//! Settings of a strip that depend on the same value are read together. The
//! loaded model is then read once before and once after all of them, and the
//! tags once for all groups.
use crate::{
    groups::{self, group_assignment, tag_mapping},
    mapping::{mapping, root, Mapping},
    WingDriver,
};
use anyhow::Context;
use openfader_core::{MixerDriver, ParamValue, StripId};

const TAGS: &str = "tags";
const PLINKS: &str = "plinks";

impl WingDriver {
    /// What `param` is read together with. `None` keeps the single read.
    pub fn param_section(&self, strip: StripId, param: &str) -> Option<String> {
        if group_assignment(param).is_some() {
            tag_mapping(strip).ok()?;
            return Some(format!("{} {TAGS}", strip.0));
        }
        if crate::control::send_pan_slot(param).is_some()
            && root(strip)
                .ok()
                .is_some_and(|(_, kind)| matches!(kind, openfader_core::StripKind::In | openfader_core::StripKind::Ret))
        {
            return Some(format!("{} {PLINKS}", strip.0));
        }
        // Settings of another model of the same block do not exist now, and
        // the mixer would not answer.
        let (block, model) = mapping(strip, param).ok()?.model?;
        Some(format!("{} {block} {model}", strip.0))
    }

    /// Values of one section from [`Self::param_section`]. A value that did
    /// not arrive is left out, and the caller reads it by itself.
    pub async fn read_section(
        &self,
        section: &str,
    ) -> anyhow::Result<Vec<(u16, &'static str, ParamValue)>> {
        let (strip, shared) = section.split_once(' ').context("WING: no such section")?;
        let strip = StripId(strip.parse()?);
        let offered = MixerDriver::capabilities(self);
        if shared == TAGS {
            let ParamValue::Text(tags) = self.read(&tag_mapping(strip)?).await? else {
                anyhow::bail!("WING: invalid tags")
            };
            return offered
                .iter()
                .filter_map(|&id| Some((id, group_assignment(id)?)))
                .map(|(id, (kind, group))| {
                    let member = groups::member(&tags, kind, group)?;
                    Ok((strip.0, id, ParamValue::Bool(member)))
                })
                .collect();
        }
        let links = shared == PLINKS;
        if links {
            // One strip dump carries every send's pan link, so no extra query
            // is made for each send.
            let session = self.session()?;
            let path = root(strip)?.0;
            if let Ok(text) = crate::changes::node_text(&session, &path).await {
                if self.ensure_current(&session).is_ok() {
                    self.learn_send_pan_links(strip, &text);
                }
            }
        }
        let needed = if links {
            None
        } else {
            Some(shared.split_once(' ').context("WING: no such section")?)
        };
        let fields: Vec<(&'static str, Mapping)> = offered
            .iter()
            .filter_map(|&id| {
                if links {
                    crate::control::send_pan_slot(id)?;
                    let m = mapping(strip, id).ok()?;
                    return Some((id, m));
                }
                let m = mapping(strip, id).ok()?;
                (m.model? == needed?).then_some((id, m))
            })
            .collect();
        let (_, first) = fields.first().context("WING: no such section")?;
        self.check_model(strip, first).await?;
        let reads: Vec<_> = fields.iter().map(|(_, m)| self.read(m)).collect();
        let values = futures::future::join_all(reads).await;
        self.check_model(strip, first).await?;
        let mut found = Vec::new();
        let mut failed = None;
        for ((id, _), value) in fields.iter().zip(values) {
            match value {
                Ok(value) => found.push((strip.0, *id, value)),
                Err(error) => failed = Some(error),
            }
        }
        match failed {
            Some(error) if found.is_empty() => Err(error),
            _ => Ok(found),
        }
    }
}
