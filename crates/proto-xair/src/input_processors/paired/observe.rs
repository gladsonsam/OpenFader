//! Names, source banks, and the policies actually used by this processor
//! are witnesses. Different routing on the two sides is normal.
use super::*;
use openfader_core::params::LinkedControl;

pub(in super::super) fn valid_group(msg: &OscMessage) -> bool {
    use OscType::{Float as F, Int as I, String as S};
    let args = msg.args.as_slice();
    if msg.addr == "/config/linkcfg" {
        return link_policy::parse(msg).is_some();
    }
    match msg.addr.rsplit_once('/') {
        // Only microphone inputs have a verified gain + phantom container.
        // An aggregate update on a monitored line head invalidates its leaf.
        Some(("/headamp", number)) => {
            number.len() == 2
                && number
                    .parse::<u16>()
                    .is_ok_and(|n| (1..=addrs::INPUT_CHANNELS).contains(&n))
                && matches!(args, [F(_), I(0..=1)])
        }
        Some((_, "config")) => matches!(args, [S(name), I(0..=15), I(0..=18), I(0..=17)]
            if name.len() <= 16 && !name.chars().any(char::is_control)),
        Some((_, "preamp")) => matches!(args, [F(_), I(0..=1), I(0..=1), I(0..=1), F(_)]),
        Some((_, "eq")) => matches!(args, [I(0..=1)]),
        Some((root, _)) if root.ends_with("/eq") => matches!(args, [I(_), F(_), F(_), F(_)]),
        Some((_, "gate")) => matches!(
            args,
            [I(0..=1), I(_), F(_), F(_), F(_), F(_), F(_), I(0..=22)]
        ),
        Some((_, "dyn")) => matches!(
            args,
            [
                I(0..=1),
                I(_),
                I(_),
                I(_),
                F(_),
                I(_),
                F(_),
                F(_),
                F(_),
                F(_),
                F(_),
                F(_),
                I(0..=22),
                I(0..=1)
            ]
        ),
        Some((_, "filter")) => matches!(args, [I(0..=1), I(_), F(_)]),
        _ => false,
    }
}

pub(in super::super) fn leaves(msg: &OscMessage) -> Vec<OscMessage> {
    if msg.addr == "/config/linkcfg" {
        return link_policy::IDS
            .iter()
            .zip(&msg.args)
            .map(|(id, arg)| OscMessage {
                addr: format!("/config/linkcfg/{id}"),
                args: vec![arg.clone()],
            })
            .collect();
    }
    let mut rows = expanded(msg);
    if msg.addr.ends_with("/config") {
        rows.push(OscMessage {
            addr: format!("{}/insrc", msg.addr),
            args: vec![msg.args[2].clone()],
        });
    }
    rows
}

pub(super) struct Scope<'a> {
    pub layouts: [Layout<'a>; 2],
    identity: Vec<String>,
    witnesses: Vec<String>,
    policies: BTreeSet<&'static str>,
}

#[derive(PartialEq)]
pub(super) struct Witnesses {
    pub state: Value,
    pub shared: BTreeSet<&'static str>,
    revisions: Vec<u64>,
}

impl<'a> Scope<'a> {
    pub fn new(driver: &XAirDriver, members: [StripId; 2], processor: &'a str) -> Result<Self> {
        ensure!(
            (matches!(processor, "gate" | "compressor" | "eq")
                || processor == "channel_processing" && driver.channel_processing_guard())
                && members[0] != members[1]
                && members.iter().all(|m| driver.check_channel(m.0).is_ok())
                && assignments::channel_link_address(members[0])?
                    == assignments::channel_link_address(members[1])?,
            "Select both members of one input pair"
        );
        let layouts = [
            Layout::new(driver, members[0], processor, true)?,
            Layout::new(driver, members[1], processor, true)?,
        ];
        let mut policies = BTreeSet::new();
        ensure!(
            layouts[0]
                .fields
                .iter()
                .map(|f| f.0)
                .eq(layouts[1].fields.iter().map(|f| f.0)),
            "Processor layouts differ"
        );
        for &(id, _) in &layouts[0].fields {
            ensure!(driver.paired_preset_field(id), "Unverified pair field {id}");
            if let Some(LinkedControl::Policy { control, .. }) = driver.linked_control(id) {
                policies.insert(control);
            }
        }
        let mut identity = vec!["/config/linkcfg".to_owned()];
        let mut witnesses: Vec<_> = policies
            .iter()
            .map(|id| format!("/config/linkcfg/{id}"))
            .collect();
        for member in members {
            let (_, root) = strip_root(member.0)?;
            for group in ["config", "preamp"] {
                identity.push(format!("{root}/{group}"));
            }
            witnesses.extend(input_identity_paths(&root));
        }
        Ok(Self {
            layouts,
            identity,
            witnesses,
            policies,
        })
    }

    pub fn register(
        &self,
        driver: &XAirDriver,
        session: &OscSession,
        generation: u64,
    ) -> Result<()> {
        let mut state = driver.processor_history.lock().unwrap();
        if state
            .as_ref()
            .is_none_or(|history| history.generation != generation)
        {
            *state = Some(History::new(session, generation));
        }
        let history = state.as_mut().unwrap();
        history.drain()?;
        for path in self
            .layouts
            .iter()
            .flat_map(Layout::paths)
            .chain(&self.witnesses)
        {
            history.paths.entry(path.clone()).or_default();
        }
        for group in self
            .layouts
            .iter()
            .flat_map(|layout| &layout.groups)
            .chain(&self.identity)
        {
            history.groups.insert(group.clone());
            history.strict_groups.insert(group.clone());
        }
        Ok(())
    }

    fn stamp(
        &self,
        driver: &XAirDriver,
        generation: u64,
        fresh: Option<&BTreeMap<String, OscType>>,
    ) -> Result<Vec<u64>> {
        ensure!(
            driver.link_policy_pending.load(Ordering::Acquire) == 0,
            "Link policies busy"
        );
        let mut state = driver.processor_history.lock().unwrap();
        let history = state
            .as_mut()
            .filter(|h| h.generation == generation)
            .context("Mixer changed")?;
        history.drain()?;
        self.witnesses
            .iter()
            .map(|path| {
                let cell = history.paths.get(path).context("Missing input witness")?;
                ensure!(
                    cell.raw.is_some() && fresh.is_none_or(|v| v.get(path) == cell.raw.as_ref()),
                    "Input source or link policy changed"
                );
                Ok(cell.revision)
            })
            .collect()
    }

    pub fn current(
        &self,
        driver: &XAirDriver,
        generation: u64,
        witnesses: &Witnesses,
    ) -> Result<()> {
        ensure!(
            self.stamp(driver, generation, None)? == witnesses.revisions,
            "Input source or link policy changed"
        );
        Ok(())
    }

    pub async fn sample(
        &self,
        driver: &XAirDriver,
        session: &OscSession,
        generation: u64,
    ) -> Result<Witnesses> {
        let mut fresh = BTreeMap::new();
        for group in &self.identity {
            let msg = session.query_timeout(group, WAIT).await?;
            ensure!(
                msg.addr == *group && valid_group(&msg),
                "Incomplete stereo input identity"
            );
            for leaf in leaves(&msg) {
                fresh.insert(leaf.addr, leaf.args[0].clone());
            }
        }
        let revisions = self.stamp(driver, generation, Some(&fresh))?;
        let mut policies = BTreeMap::new();
        for id in &self.policies {
            let Some(OscType::Int(v @ 0..=1)) = fresh.get(&format!("/config/linkcfg/{id}")) else {
                anyhow::bail!("Missing input link policy")
            };
            policies.insert(*id, *v == 1);
        }
        let mut shared = BTreeSet::new();
        for &(id, _) in &self.layouts[0].fields {
            match driver
                .linked_control(id)
                .context("Unknown linked processor field")?
            {
                LinkedControl::Independent => continue,
                LinkedControl::Policy { control, .. } if !policies[control] => continue,
                _ => {
                    shared.insert(id);
                }
            }
        }
        let mut state = json!({"policies":policies,"revisions":revisions});
        for (i, layout) in self.layouts.iter().enumerate() {
            let (_, root) = strip_root(layout.strip.0)?;
            let name = look::name_from_msg(&OscMessage {
                addr: strip_config_name(&root),
                args: vec![fresh[&strip_config_name(&root)].clone()],
            })?;
            let input = |suffix: &str| -> Result<i32> {
                let Some(OscType::Int(raw)) = fresh.get(&format!("{root}/{suffix}")) else {
                    anyhow::bail!("Invalid input source")
                };
                Ok(*raw)
            };
            state[if i == 0 { "target" } else { "partner" }] = json!({
                "name":name,"analog":input("config/insrc")?,"usb":input("config/rtnsrc")?,"bank":input("preamp/rtnsw")?,
            });
        }
        Ok(Witnesses {
            state,
            shared,
            revisions,
        })
    }
}
