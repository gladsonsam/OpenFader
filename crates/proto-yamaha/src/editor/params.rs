//! Gate and compressor values of the editor connection: paths, scaling and readback.

use super::wire::{self, Message, Node, Prop, Raw};
use crate::models::{self, ModelFacts};
use crate::strips::{self, Family};
use anyhow::{anyhow, bail};
use openfader_core::params::{ParamChoice, ParamPresentation};
use openfader_core::{ParamUpdate, ParamValue, StripId};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Instant;
use tokio::sync::broadcast;

const GATE_IDS: &[&str] = &[
    "gate_on",
    "gate_thr",
    "gate_range",
    "gate_att",
    "gate_hold",
    "gate_rel",
];
const COMP_IDS: &[&str] = &[
    "comp_on",
    "comp_thr",
    "comp_ratio",
    "comp_att",
    "comp_rel",
    "comp_knee",
    "comp_makeup",
];

/// Range of every dynamics parameter on the DM7, in the units of the app.
pub(crate) const RANGES: &[(&str, f32, f32)] = &[
    ("gate_thr", GATE_THR_RANGE.0, GATE_THR_RANGE.1),
    ("gate_range", GATE_RANGE_RANGE.0, GATE_RANGE_RANGE.1),
    ("gate_att", GATE_ATT_RANGE.0, GATE_ATT_RANGE.1),
    ("gate_hold", GATE_HOLD_RANGE.0, GATE_HOLD_RANGE.1),
    ("gate_rel", GATE_REL_RANGE.0, GATE_REL_RANGE.1),
    ("comp_thr", COMP_THR_RANGE.0, COMP_THR_RANGE.1),
    ("comp_ratio", COMP_RATIO_RANGE.0, COMP_RATIO_RANGE.1),
    ("comp_att", COMP_ATT_LEGACY_RANGE.0, COMP_ATT_LEGACY_RANGE.1),
    ("comp_rel", COMP_REL_LEGACY_RANGE.0, COMP_REL_LEGACY_RANGE.1),
    ("comp_knee", COMP_KNEE_RANGE.0, COMP_KNEE_RANGE.1),
    ("comp_makeup", COMP_MAKEUP_RANGE.0, COMP_MAKEUP_RANGE.1),
];

const RATIO_INFINITY: f32 = 101.0;
/// Shown for a gate that closes completely. The deepest number is 72 dB.
const CLOSED: f32 = 73.0;
const CLOSED_RAW: i64 = -32768;

const GATE_THR_RANGE: (f32, f32) = (-72.0, 0.0);
const GATE_RANGE_RANGE: (f32, f32) = (0.0, CLOSED);
const GATE_ATT_RANGE: (f32, f32) = (0.0, 120.0);
const GATE_HOLD_RANGE: (f32, f32) = (0.02, 1960.0);
const GATE_REL_RANGE: (f32, f32) = (3.34, 42700.0);
const COMP_THR_RANGE: (f32, f32) = (-60.0, 0.0);
const COMP_RATIO_RANGE: (f32, f32) = (1.0, RATIO_INFINITY);
const COMP_ATT_LEGACY_RANGE: (f32, f32) = (0.0, 120.0);
const COMP_ATT_CLASSIC_RANGE: (f32, f32) = (0.01, 80.0);
const COMP_REL_LEGACY_RANGE: (f32, f32) = (3.34, 42700.0);
const COMP_REL_CLASSIC_RANGE: (f32, f32) = (6.2, 999.0);
const COMP_MAKEUP_RANGE: (f32, f32) = (-20.0, 40.0);
const COMP_KNEE_RANGE: (f32, f32) = (0.0, 5.0);

pub(crate) fn is_param(id: &str) -> bool {
    GATE_IDS.contains(&id) || COMP_IDS.contains(&id)
}

pub(crate) fn param_key(id: &str) -> Option<u8> {
    GATE_IDS
        .iter()
        .chain(COMP_IDS)
        .position(|known| *known == id)
        .and_then(|index| u8::try_from(index).ok())
}

fn section_of(id: &str) -> Option<Section> {
    if GATE_IDS.contains(&id) {
        Some(Section::Gate)
    } else if COMP_IDS.contains(&id) {
        Some(Section::Comp)
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Gate,
    Comp,
}

impl Section {
    fn ids(self) -> &'static [&'static str] {
        match self {
            Section::Gate => GATE_IDS,
            Section::Comp => COMP_IDS,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Owner {
    Input { x: u16, slot: u8 },
    Mix(u16),
    Stereo(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum RawKey {
    Actor(Owner),
    Select(Owner),
    Type { owner: Owner, bank: u8 },
    On { owner: Owner, bank: u8 },
    Param { owner: Owner, bank: u8, index: u8 },
}

impl RawKey {
    fn owner(self) -> Owner {
        match self {
            RawKey::Actor(owner) | RawKey::Select(owner) => owner,
            RawKey::Type { owner, .. } | RawKey::On { owner, .. } | RawKey::Param { owner, .. } => {
                owner
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DynKind {
    Gate,
    LegacyComp,
    ClassicComp,
    Other,
}

struct View {
    kind: DynKind,
    on: bool,
    bank: u8,
    params: [i64; 6],
}

struct FamilyLayout {
    family_idx: u16,
    dyn_idx: u16,
    actor_idx: u16,
    select_idx: u16,
    bank_idx: u16,
    bank_count: u16,
    on_idx: u16,
    type_idx: u16,
    param_idx: u16,
    param_count: u16,
    value_idx: u16,
}

struct Layout {
    input: Option<FamilyLayout>,
    mix: Option<FamilyLayout>,
    stereo: Option<FamilyLayout>,
}

impl Layout {
    fn build(root: &Node) -> Option<Self> {
        Some(Self {
            input: family_layout(root, "InputChannel"),
            mix: family_layout(root, "Mix"),
            stereo: family_layout(root, "Stereo"),
        })
    }

    fn family_for(&self, owner: Owner) -> Option<&FamilyLayout> {
        match owner {
            Owner::Input { .. } => self.input.as_ref(),
            Owner::Mix(_) => self.mix.as_ref(),
            Owner::Stereo(_) => self.stereo.as_ref(),
        }
    }
}

fn family_layout(root: &Node, name: &str) -> Option<FamilyLayout> {
    let family = root.child(name)?;
    if family.leaf {
        return None;
    }
    let dynamics = family.child("Dynamics")?;
    if dynamics.leaf {
        return None;
    }
    let actor = dynamics
        .child("ActorSelect")
        .or_else(|| dynamics.child("Select"))?;
    let select = dynamics.child("Select").unwrap_or(actor);
    if !actor.leaf || !select.leaf {
        return None;
    }
    let bank = dynamics.child("Bank")?;
    if bank.leaf {
        return None;
    }
    let on = bank.child("On")?;
    let kind = bank.child("Type")?;
    let parameter = bank.child("Parameter")?;
    if parameter.leaf {
        return None;
    }
    let value = parameter.child("Value")?;
    if !on.leaf || !kind.leaf || !value.leaf {
        return None;
    }
    Some(FamilyLayout {
        family_idx: u16::try_from(family.index).ok()?,
        dyn_idx: u16::try_from(dynamics.index).ok()?,
        actor_idx: u16::try_from(actor.index).ok()?,
        select_idx: u16::try_from(select.index).ok()?,
        bank_idx: u16::try_from(bank.index).ok()?,
        bank_count: u16::try_from(bank.count).ok()?,
        on_idx: u16::try_from(on.index).ok()?,
        type_idx: u16::try_from(kind.index).ok()?,
        param_idx: u16::try_from(parameter.index).ok()?,
        param_count: u16::try_from(parameter.count).ok()?,
        value_idx: u16::try_from(value.index).ok()?,
    })
}

/// The dynamics state of one editor connection.
pub(crate) struct Store {
    facts: ModelFacts,
    ready: bool,
    tree: Option<Node>,
    layout: Option<Layout>,
    values: HashMap<RawKey, Raw>,
    announced: HashMap<(u16, &'static str), ParamValue>,
    revision: u64,
    mask: u8,
    updates: broadcast::Sender<ParamUpdate>,
}

impl Store {
    pub fn new(facts: ModelFacts, updates: broadcast::Sender<ParamUpdate>) -> Self {
        Self {
            facts,
            ready: false,
            tree: None,
            layout: None,
            values: HashMap::new(),
            announced: HashMap::new(),
            revision: 0,
            mask: 0,
            updates,
        }
    }

    pub fn ready(&self) -> bool {
        self.ready
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn reset(&mut self) {
        let changed = self.ready || self.mask != 0 || !self.announced.is_empty();
        self.ready = false;
        self.tree = None;
        self.layout = None;
        self.values.clear();
        self.announced.clear();
        self.mask = 0;
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub fn capabilities(&self) -> &'static [&'static str] {
        type Slots = [OnceLock<Vec<&'static str>>; 4];
        static LISTS: [Slots; models::COUNT] =
            [const { [const { OnceLock::new() }; 4] }; models::COUNT];
        let base = crate::params::capabilities(&self.facts);
        if self.mask == 0 {
            return base;
        }
        LISTS[self.facts.model.index()][usize::from(self.mask & 3)].get_or_init(|| {
            let mut list = base.to_vec();
            if self.mask & 1 != 0 {
                list.extend_from_slice(GATE_IDS);
            }
            if self.mask & 2 != 0 {
                list.extend_from_slice(COMP_IDS);
            }
            list
        })
    }

    pub fn applicable(&self, param: &str) -> Vec<u16> {
        let Some(section) = section_of(param) else {
            return Vec::new();
        };
        if !self.ready {
            return Vec::new();
        }
        (0..strips::strip_count(&self.facts) as u16)
            .filter_map(|index| {
                let strip = StripId(index);
                let owner = owner_for(&self.facts, strip, section)?;
                self.view(owner, section).ok()?;
                Some(strip.0)
            })
            .collect()
    }

    pub fn read_value(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        let section = section_of(param)
            .ok_or_else(|| anyhow!("yamaha: {param} is not a dynamics control"))?;
        let owner = owner_for(&self.facts, strip, section)
            .ok_or_else(|| anyhow!("yamaha: {param} is not available on this strip"))?;
        let view = self
            .view(owner, section)
            .map_err(|reason| anyhow!("yamaha: {reason}"))?;
        decode_value(&view, param)
    }

    pub fn write_frames(
        &self,
        strip: StripId,
        param: &str,
        value: &ParamValue,
    ) -> anyhow::Result<Vec<Vec<u8>>> {
        let section = section_of(param)
            .ok_or_else(|| anyhow!("yamaha: {param} is not a dynamics control"))?;
        let owner = owner_for(&self.facts, strip, section)
            .ok_or_else(|| anyhow!("yamaha: {param} is not available on this strip"))?;
        let view = self
            .view(owner, section)
            .map_err(|reason| anyhow!("yamaha: {reason}"))?;
        let encoded = encode_value(&view, param, value)?;
        let layout = self
            .layout
            .as_ref()
            .ok_or_else(|| anyhow!("yamaha: editor connection is not ready"))?;
        let mut owners = vec![owner];
        if matches!(owner, Owner::Stereo(0)) && self.facts.main_positions >= 2 {
            owners.push(Owner::Stereo(1));
        }
        let mut frames = Vec::with_capacity(owners.len());
        for target in owners {
            let family = layout
                .family_for(target)
                .ok_or_else(|| anyhow!("yamaha: dynamics are not reported"))?;
            let (x, slot) = owner_position(target);
            let (index_path, subscripts) = match encoded.target {
                Target::On => (
                    vec![
                        u32::from(family.family_idx),
                        u32::from(family.dyn_idx),
                        u32::from(family.bank_idx),
                        u32::from(family.on_idx),
                    ],
                    vec![u32::from(x), u32::from(slot), u32::from(view.bank), 0],
                ),
                Target::Param(index) => (
                    vec![
                        u32::from(family.family_idx),
                        u32::from(family.dyn_idx),
                        u32::from(family.bank_idx),
                        u32::from(family.param_idx),
                        u32::from(family.value_idx),
                    ],
                    vec![
                        u32::from(x),
                        u32::from(slot),
                        u32::from(view.bank),
                        index,
                        0,
                    ],
                ),
            };
            frames.push(wire::value_set(
                "Mixing",
                &index_path,
                &subscripts,
                encoded.value.clone(),
            ));
        }
        Ok(frames)
    }

    pub fn apply_snapshot(&mut self, blob: &[u8]) -> Result<(), ()> {
        let (root, end) = wire::parse_blob(blob).ok_or(())?;
        if root.name != "Mixing" {
            return Err(());
        }
        let layout = Layout::build(&root).ok_or(())?;
        let facts = self.facts;
        let mut values = HashMap::new();
        {
            let mut keep = |idx: &[usize], subs: &[usize], _leaf: &Node| {
                classify(&facts, &layout, idx, subs).is_some()
            };
            let mut collect = |idx: &[usize], subs: &[usize], raw: Raw| {
                let Some((key, _)) = classify(&facts, &layout, idx, subs) else {
                    return;
                };
                if raw_matches(key, &raw) {
                    values.insert(key, raw);
                }
            };
            wire::walk_values(blob, end, &root, &mut keep, &mut collect)?;
        }
        self.tree = Some(root);
        self.layout = Some(layout);
        self.values = values;
        self.ready = true;
        self.announced.clear();
        self.recompute_mask();
        self.publish_all();
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }

    pub fn apply_delta(&mut self, msg: &Message) {
        if !self.ready {
            return;
        }
        match msg.flags {
            wire::FLAG_SET => self.apply_set(msg),
            wire::FLAG_RANGE => self.apply_range(msg),
            wire::FLAG_BLOCK => self.apply_block(msg),
            _ => {}
        }
    }

    fn apply_set(&mut self, msg: &Message) {
        if root_of(msg) != Some("Mixing") {
            return;
        }
        let Some(index_path) = self.path_prop(msg, 4) else {
            return;
        };
        let Some(subs) = subs_prop(msg, 5) else {
            return;
        };
        let Some(raw) = value_prop(msg, 7) else {
            return;
        };
        let mut dirty = HashSet::new();
        let mut offer = false;
        self.apply_leaf(&index_path, &subs, raw, &mut dirty, &mut offer);
        self.commit(dirty, offer);
    }

    fn apply_range(&mut self, msg: &Message) {
        if root_of(msg) != Some("Mixing") {
            return;
        }
        let Some(index_path) = self.path_prop(msg, 4) else {
            return;
        };
        let Some(start) = subs_prop(msg, 5) else {
            return;
        };
        let Some(end) = subs_prop(msg, 6) else {
            return;
        };
        let Some(values) = range_values(msg) else {
            return;
        };
        let varies = (0..start.len().min(end.len())).find(|index| start[*index] != end[*index]);
        let mut dirty = HashSet::new();
        let mut offer = false;
        for (offset, value) in values.into_iter().enumerate() {
            let mut subs = start.clone();
            if let Some(vary) = varies {
                let Some(next) = start[vary].checked_add(offset) else {
                    break;
                };
                if next > end[vary] {
                    break;
                }
                subs[vary] = next;
            } else if offset > 0 {
                break;
            }
            if subs.len() < end.len() {
                subs.resize(end.len(), 0);
            }
            self.apply_leaf(&index_path, &subs, Raw::Int(value), &mut dirty, &mut offer);
        }
        self.commit(dirty, offer);
    }

    fn apply_block(&mut self, msg: &Message) {
        if root_of(msg) != Some("Mixing") || msg.props.len() < 8 {
            return;
        }
        let Some(base_index) = self.path_prop(msg, 4) else {
            return;
        };
        if base_index.is_empty() {
            return;
        }
        let Some(base_subs) = subs_prop(msg, 5) else {
            return;
        };
        let Some(blob) = msg.props.get(7).and_then(Prop::bytes) else {
            return;
        };
        let Some((subroot, end)) = wire::parse_blob(blob) else {
            return;
        };
        let mut leaves = Vec::new();
        let result = wire::walk_values(
            blob,
            end,
            &subroot,
            &mut |_, _, _| true,
            &mut |path, subs, raw| {
                if leaves.len() < 65_536 {
                    leaves.push((path.to_vec(), subs.to_vec(), raw));
                }
            },
        );
        if result.is_err() {
            return;
        }
        let mut dirty = HashSet::new();
        let mut offer = false;
        for (rel_path, rel_subs, raw) in leaves {
            let mut full_path = base_index.clone();
            full_path.extend(rel_path);
            let mut full_subs = base_subs.clone();
            full_subs.extend(rel_subs);
            self.apply_leaf(&full_path, &full_subs, raw, &mut dirty, &mut offer);
        }
        self.commit(dirty, offer);
    }

    fn apply_leaf(
        &mut self,
        index_path: &[usize],
        subs: &[usize],
        raw: Raw,
        dirty: &mut HashSet<Owner>,
        offer: &mut bool,
    ) {
        let Some((key, changes_offer)) = self
            .layout
            .as_ref()
            .and_then(|layout| classify(&self.facts, layout, index_path, subs))
        else {
            return;
        };
        if !raw_matches(key, &raw) {
            return;
        }
        if self.values.get(&key) == Some(&raw) {
            return;
        }
        self.values.insert(key, raw);
        dirty.insert(key.owner());
        if changes_offer {
            *offer = true;
        }
    }

    fn commit(&mut self, dirty: HashSet<Owner>, offer: bool) {
        if dirty.is_empty() && !offer {
            return;
        }
        for owner in dirty {
            self.publish_owner(owner);
        }
        if offer {
            self.recompute_mask();
            self.revision = self.revision.wrapping_add(1);
        }
    }

    fn recompute_mask(&mut self) {
        let mut mask = 0u8;
        for owner in self.all_owners() {
            for &section in sections_for_owner(owner) {
                if self.view(owner, section).is_ok() {
                    mask |= match section {
                        Section::Gate => 1,
                        Section::Comp => 2,
                    };
                }
            }
        }
        self.mask = mask;
    }

    fn all_owners(&self) -> Vec<Owner> {
        let mut owners = Vec::new();
        for x in 0..self.facts.inputs {
            owners.push(Owner::Input { x, slot: 0 });
            owners.push(Owner::Input { x, slot: 1 });
        }
        for x in 0..self.facts.mono_mixes {
            owners.push(Owner::Mix(x));
        }
        if self.facts.main_positions > 0 {
            owners.push(Owner::Stereo(0));
        }
        owners
    }

    fn publish_all(&mut self) {
        for owner in self.all_owners() {
            self.publish_owner(owner);
        }
    }

    fn publish_owner(&mut self, owner: Owner) {
        let Some(strip) = owner_strip(&self.facts, owner) else {
            return;
        };
        for &section in sections_for_owner(owner) {
            let ids = section.ids();
            match self.view(owner, section) {
                Ok(view) => {
                    for id in ids {
                        match decode_value(&view, id) {
                            Ok(value) => {
                                let key = (strip.0, *id);
                                if self.announced.get(&key) != Some(&value) {
                                    self.announced.insert(key, value.clone());
                                    let _ = self.updates.send(ParamUpdate {
                                        received_at: Instant::now(),
                                        strip,
                                        param: (*id).to_string(),
                                        value,
                                    });
                                }
                            }
                            Err(_) => {
                                self.announced.remove(&(strip.0, *id));
                            }
                        }
                    }
                }
                Err(_) => {
                    for id in ids {
                        self.announced.remove(&(strip.0, *id));
                    }
                }
            }
        }
    }

    fn view(&self, owner: Owner, section: Section) -> Result<View, String> {
        if !self.ready {
            return Err("editor connection is not ready".into());
        }
        let layout = self
            .layout
            .as_ref()
            .ok_or_else(|| "dynamics are not reported".to_string())?;
        let family = layout
            .family_for(owner)
            .ok_or_else(|| "dynamics are not reported".to_string())?;
        let actor = self
            .values
            .get(&RawKey::Actor(owner))
            .or_else(|| self.values.get(&RawKey::Select(owner)));
        let actor = match actor {
            Some(Raw::Int(value)) => *value,
            _ => return Err("dynamics bank is not reported".into()),
        };
        let bank = actor.clamp(0, i64::from(family.bank_count.saturating_sub(1))) as u8;
        let type_name = match self.values.get(&RawKey::Type { owner, bank }) {
            Some(Raw::Text(text)) => text.trim().to_string(),
            _ => return Err("dynamics type is not reported".into()),
        };
        // Ducking and expander have the same values but do something else.
        let kind = if type_name.eq_ignore_ascii_case("GATE") {
            DynKind::Gate
        } else if type_name.eq_ignore_ascii_case("PM Comp") {
            DynKind::LegacyComp
        } else if type_name.eq_ignore_ascii_case("Classic Comp") {
            DynKind::ClassicComp
        } else {
            DynKind::Other
        };
        match section {
            Section::Gate if kind != DynKind::Gate => {
                return Err(match kind {
                    DynKind::Other => format!("dynamics type {type_name} has no gate scale"),
                    _ => "dynamics is not a gate".to_string(),
                });
            }
            Section::Comp if !matches!(kind, DynKind::LegacyComp | DynKind::ClassicComp) => {
                return Err(match kind {
                    DynKind::Other => format!("dynamics type {type_name} has no compressor scale"),
                    _ => "dynamics is not a compressor".to_string(),
                });
            }
            _ => {}
        }
        let on = match self.values.get(&RawKey::On { owner, bank }) {
            Some(Raw::Int(value)) => *value != 0,
            _ => return Err("dynamics state is not reported".into()),
        };
        let count = match kind {
            DynKind::Gate => 5,
            DynKind::LegacyComp | DynKind::ClassicComp => 6,
            DynKind::Other => 0,
        };
        let mut params = [0i64; 6];
        for (index, param) in params.iter_mut().enumerate().take(count) {
            let raw = self
                .values
                .get(&RawKey::Param {
                    owner,
                    bank,
                    index: index as u8,
                })
                .ok_or_else(|| "dynamics values are not reported".to_string())?;
            let Raw::Int(value) = raw else {
                return Err("dynamics values are not reported".into());
            };
            *param = *value;
        }
        Ok(View {
            kind,
            on,
            bank,
            params,
        })
    }

    fn path_prop(&self, msg: &Message, index: usize) -> Option<Vec<usize>> {
        match msg.props.get(index)? {
            Prop::Text(text) => {
                if text.trim().is_empty() {
                    return Some(Vec::new());
                }
                let root = self.tree.as_ref()?;
                name_path(root, text)
            }
            Prop::Numbers { values, .. } => {
                let mut out = Vec::with_capacity(values.len());
                for value in values {
                    out.push(usize::try_from(*value).ok()?);
                }
                Some(out)
            }
            _ => None,
        }
    }
}

fn name_path(root: &Node, text: &str) -> Option<Vec<usize>> {
    let segments: Vec<&str> = text.split('/').filter(|part| !part.is_empty()).collect();
    let skip = segments
        .first()
        .is_some_and(|part| *part == root.name.as_str());
    let segments = if skip { &segments[1..] } else { &segments[..] };
    if segments.is_empty() {
        return Some(Vec::new());
    }
    let mut out = Vec::with_capacity(segments.len());
    let mut node = root;
    for segment in segments {
        let child = node.child(segment)?;
        out.push(child.index);
        node = child;
    }
    Some(out)
}

fn root_of(msg: &Message) -> Option<&str> {
    msg.props.get(1).and_then(Prop::text)
}

fn subs_prop(msg: &Message, index: usize) -> Option<Vec<usize>> {
    let values = msg.props.get(index)?.numbers()?;
    let mut out = Vec::with_capacity(values.len());
    for value in values {
        out.push(usize::try_from(*value).ok()?);
    }
    Some(out)
}

fn value_prop(msg: &Message, index: usize) -> Option<Raw> {
    match msg.props.get(index)? {
        Prop::Text(text) => Some(Raw::Text(text.clone())),
        Prop::Numbers { values, .. } => values.first().map(|value| Raw::Int(*value)),
        Prop::Bytes(bytes) => bytes.first().map(|value| Raw::Int(i64::from(*value))),
    }
}

fn is_markers(prop: Option<&Prop>) -> bool {
    matches!(prop, Some(Prop::Numbers { values, .. }) if !values.is_empty()
        && values.iter().all(|value| *value == 160 || *value == 161))
}

fn range_values(msg: &Message) -> Option<Vec<i64>> {
    let seven = msg.props.get(7);
    let eight = msg.props.get(8);
    let values = if is_markers(eight) && !is_markers(seven) {
        seven?
    } else {
        eight.or(seven)?
    };
    match values {
        Prop::Numbers { width: 4, values } => {
            let swapped = values
                .iter()
                .map(|value| i64::from(i32::from_le_bytes((*value as i32).to_be_bytes())))
                .collect();
            Some(swapped)
        }
        Prop::Numbers { width: 1, values } => Some(values.clone()),
        Prop::Bytes(bytes) => Some(bytes.iter().map(|value| i64::from(*value)).collect()),
        _ => None,
    }
}

fn raw_matches(key: RawKey, raw: &Raw) -> bool {
    match key {
        RawKey::Type { .. } => matches!(raw, Raw::Text(_)),
        _ => matches!(raw, Raw::Int(_)),
    }
}

/// A blob of a whole Mixing area answer or update.
pub(crate) fn snapshot_blob(msg: &Message) -> Option<&[u8]> {
    if !matches!(msg.flags, wire::FLAG_BULK | wire::FLAG_BLOCK) {
        return None;
    }
    if root_of(msg).is_some_and(|root| root != "Mixing") {
        return None;
    }
    if !empty_prop(msg.props.get(4)) {
        return None;
    }
    msg.props
        .iter()
        .filter_map(Prop::bytes)
        .find(|blob| wire::parse_blob(blob).is_some_and(|(root, _)| root.name == "Mixing"))
}

fn empty_prop(prop: Option<&Prop>) -> bool {
    match prop {
        None => true,
        Some(Prop::Text(text)) => text.is_empty(),
        Some(Prop::Bytes(bytes)) => bytes.is_empty(),
        Some(Prop::Numbers { values, .. }) => values.is_empty(),
    }
}

fn classify(
    facts: &ModelFacts,
    layout: &Layout,
    index_path: &[usize],
    subs: &[usize],
) -> Option<(RawKey, bool)> {
    let mut result = None;
    for (tag, family) in [
        (FamilyTag::Input, layout.input.as_ref()),
        (FamilyTag::Mix, layout.mix.as_ref()),
        (FamilyTag::Stereo, layout.stereo.as_ref()),
    ] {
        if let Some(found) =
            family.and_then(|family| classify_in(facts, tag, family, index_path, subs))
        {
            result = Some(found);
            break;
        }
    }
    result
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FamilyTag {
    Input,
    Mix,
    Stereo,
}

fn classify_in(
    facts: &ModelFacts,
    tag: FamilyTag,
    family: &FamilyLayout,
    index_path: &[usize],
    subs: &[usize],
) -> Option<(RawKey, bool)> {
    let x = u16::try_from(*subs.first()?).ok()?;
    let slot = u8::try_from(*subs.get(1)?).ok()?;
    let owner = match tag {
        FamilyTag::Input => {
            if slot > 1 || x >= facts.inputs {
                return None;
            }
            Owner::Input { x, slot }
        }
        FamilyTag::Mix => {
            if slot != 0 || x >= facts.mono_mixes {
                return None;
            }
            Owner::Mix(x)
        }
        FamilyTag::Stereo => {
            if slot != 0
                || usize::from(x)
                    >= usize::from(facts.main_positions) + usize::from(facts.mono_positions)
            {
                return None;
            }
            Owner::Stereo(x)
        }
    };
    let fam = usize::from(family.family_idx);
    let dyn_idx = usize::from(family.dyn_idx);
    let actor = [fam, dyn_idx, usize::from(family.actor_idx)];
    if index_path == &actor[..] {
        return Some((RawKey::Actor(owner), true));
    }
    let select = [fam, dyn_idx, usize::from(family.select_idx)];
    if index_path == &select[..] {
        return Some((RawKey::Select(owner), true));
    }
    let bank = u8::try_from(*subs.get(2)?).ok()?;
    if bank >= largest_bank(family) {
        return None;
    }
    let on = [
        fam,
        dyn_idx,
        usize::from(family.bank_idx),
        usize::from(family.on_idx),
    ];
    if index_path == &on[..] {
        return Some((RawKey::On { owner, bank }, false));
    }
    let kind = [
        fam,
        dyn_idx,
        usize::from(family.bank_idx),
        usize::from(family.type_idx),
    ];
    if index_path == &kind[..] {
        return Some((RawKey::Type { owner, bank }, true));
    }
    let value = [
        fam,
        dyn_idx,
        usize::from(family.bank_idx),
        usize::from(family.param_idx),
        usize::from(family.value_idx),
    ];
    if index_path == &value[..] {
        let index = u8::try_from(*subs.get(3)?).ok()?;
        if u16::from(index) >= family.param_count {
            return None;
        }
        return Some((RawKey::Param { owner, bank, index }, false));
    }
    None
}

fn largest_bank(family: &FamilyLayout) -> u8 {
    u8::try_from(family.bank_count).unwrap_or(u8::MAX)
}

fn owner_position(owner: Owner) -> (u16, u8) {
    match owner {
        Owner::Input { x, slot } => (x, slot),
        Owner::Mix(x) | Owner::Stereo(x) => (x, 0),
    }
}

fn owner_limit(facts: &ModelFacts, owner: Owner) -> bool {
    match owner {
        Owner::Input { x, slot } => slot <= 1 && x < facts.inputs,
        Owner::Mix(x) => x < facts.mono_mixes,
        Owner::Stereo(x) => {
            usize::from(x) < usize::from(facts.main_positions) + usize::from(facts.mono_positions)
        }
    }
}

fn owner_strip(facts: &ModelFacts, owner: Owner) -> Option<StripId> {
    if !owner_limit(facts, owner) {
        return None;
    }
    match owner {
        Owner::Input { x, .. } => strips::strip_of(Family::Ch, usize::from(x), facts),
        Owner::Mix(x) => strips::strip_of(Family::Bus, usize::from(x), facts),
        Owner::Stereo(x) if x < facts.main_positions => strips::strip_of(Family::Main, 0, facts),
        Owner::Stereo(_) => None,
    }
}

fn sections_for_owner(owner: Owner) -> &'static [Section] {
    match owner {
        Owner::Input { slot: 0, .. } => &[Section::Gate],
        Owner::Input { slot: 1, .. } => &[Section::Comp],
        Owner::Input { .. } => &[],
        Owner::Mix(_) => &[Section::Comp],
        Owner::Stereo(0) => &[Section::Comp],
        Owner::Stereo(_) => &[],
    }
}

fn owner_for(facts: &ModelFacts, strip: StripId, section: Section) -> Option<Owner> {
    let (family, index) = strips::resolve(strip, facts)?;
    let x = u16::try_from(index).ok()?;
    match (section, family) {
        (Section::Gate, Family::Ch) if x < facts.inputs => Some(Owner::Input { x, slot: 0 }),
        (Section::Comp, Family::Ch) if x < facts.inputs => Some(Owner::Input { x, slot: 1 }),
        (Section::Comp, Family::Bus) if x < facts.mono_mixes => Some(Owner::Mix(x)),
        (Section::Comp, Family::Main) if index == 0 && facts.main_positions > 0 => {
            Some(Owner::Stereo(0))
        }
        _ => None,
    }
}

struct Encoded {
    target: Target,
    value: Vec<u8>,
}

#[derive(Clone, Copy)]
enum Target {
    On,
    Param(u32),
}

fn decode_value(view: &View, param: &str) -> anyhow::Result<ParamValue> {
    let value = match param {
        "gate_on" => ParamValue::Bool(view.on),
        "gate_thr" => ParamValue::Float(view.params[0] as f32 / 100.0),
        "gate_att" => ParamValue::Float(view.params[1] as f32),
        "gate_range" => {
            let raw = view.params[2];
            if raw == CLOSED_RAW {
                ParamValue::Float(CLOSED)
            } else if (-7200..=0).contains(&raw) {
                ParamValue::Float((-raw) as f32 / 100.0)
            } else {
                bail!("yamaha: gate range {raw} out of range");
            }
        }
        "gate_hold" => ParamValue::Float(view.params[3] as f32 / 1000.0),
        "gate_rel" => ParamValue::Float(view.params[4] as f32 / 1000.0),
        "comp_on" => ParamValue::Bool(view.on),
        "comp_thr" => ParamValue::Float(view.params[0] as f32 / 100.0),
        "comp_makeup" => ParamValue::Float(view.params[5] as f32 / 100.0),
        "comp_knee" => ParamValue::Float(view.params[4] as f32),
        "comp_att" => {
            let raw = view.params[1] as f32;
            ParamValue::Float(match view.kind {
                DynKind::ClassicComp => raw / 1000.0,
                _ => raw,
            })
        }
        "comp_rel" => {
            let raw = view.params[2] as f32;
            ParamValue::Float(match view.kind {
                DynKind::ClassicComp => raw / 10.0,
                _ => raw / 1000.0,
            })
        }
        "comp_ratio" => {
            let raw = view.params[3];
            let value = match view.kind {
                DynKind::ClassicComp => {
                    if raw == 65535 {
                        f64::from(RATIO_INFINITY)
                    } else {
                        raw as f64 / 100.0
                    }
                }
                _ => {
                    if raw == 255 {
                        f64::from(RATIO_INFINITY)
                    } else {
                        raw as f64 / 10.0
                    }
                }
            };
            ParamValue::Float(value as f32)
        }
        _ => bail!("yamaha: {param} is not a dynamics control"),
    };
    Ok(value)
}

fn encode_value(view: &View, param: &str, value: &ParamValue) -> anyhow::Result<Encoded> {
    if matches!(param, "gate_on" | "comp_on") {
        let ParamValue::Bool(on) = value else {
            bail!("yamaha: {param} requires a switch");
        };
        return Ok(Encoded {
            target: Target::On,
            value: wire::prop_switch(*on),
        });
    }
    let ParamValue::Float(number) = value else {
        bail!("yamaha: {param} requires a number");
    };
    let number = *number;
    if !number.is_finite() {
        bail!("yamaha: {param} must be finite");
    }
    let (target, raw) = match param {
        "gate_thr" => (
            Target::Param(0),
            checked_db(number, GATE_THR_RANGE, "gate threshold")?,
        ),
        "gate_att" => (
            Target::Param(1),
            checked_range(number, GATE_ATT_RANGE, "gate attack")?.round() as i64,
        ),
        "gate_range" => {
            let depth = checked_db(number, GATE_RANGE_RANGE, "gate range")?;
            let raw = if depth > 7250 {
                CLOSED_RAW
            } else {
                -depth.min(7200)
            };
            (Target::Param(2), raw)
        }
        "gate_hold" => (
            Target::Param(3),
            (checked_range(number, GATE_HOLD_RANGE, "gate hold")? * 1000.0).round() as i64,
        ),
        "gate_rel" => (
            Target::Param(4),
            (checked_range(number, GATE_REL_RANGE, "gate release")? * 1000.0).round() as i64,
        ),
        "comp_thr" => (
            Target::Param(0),
            checked_db(number, COMP_THR_RANGE, "compressor threshold")?,
        ),
        "comp_makeup" => (
            Target::Param(5),
            checked_db(number, COMP_MAKEUP_RANGE, "compressor gain")?,
        ),
        "comp_knee" => {
            let knee = checked_range(number, COMP_KNEE_RANGE, "compressor knee")?;
            if knee.fract() != 0.0 {
                bail!("yamaha: compressor knee must be a whole number");
            }
            (Target::Param(4), knee.round() as i64)
        }
        "comp_att" => match view.kind {
            DynKind::ClassicComp => {
                let ms = checked_range(number, COMP_ATT_CLASSIC_RANGE, "compressor attack")?;
                (Target::Param(1), (ms * 1000.0).round() as i64)
            }
            _ => {
                let ms = checked_range(number, COMP_ATT_LEGACY_RANGE, "compressor attack")?;
                (Target::Param(1), ms.round() as i64)
            }
        },
        "comp_rel" => match view.kind {
            DynKind::ClassicComp => {
                let ms = checked_range(number, COMP_REL_CLASSIC_RANGE, "compressor release")?;
                (Target::Param(2), (ms * 10.0).round() as i64)
            }
            _ => {
                let ms = checked_range(number, COMP_REL_LEGACY_RANGE, "compressor release")?;
                (Target::Param(2), (ms * 1000.0).round() as i64)
            }
        },
        "comp_ratio" => {
            if !(1.0..=RATIO_INFINITY).contains(&number) {
                bail!("yamaha: compressor ratio out of range");
            }
            let raw = match view.kind {
                DynKind::ClassicComp => {
                    if number >= 100.5 {
                        65535
                    } else if number <= 100.0 {
                        (number * 100.0).round() as i64
                    } else {
                        bail!("yamaha: compressor ratio above 100 is only available as infinity");
                    }
                }
                _ => {
                    if number >= 100.5 {
                        255
                    } else if number <= 25.4 {
                        (number * 10.0).round() as i64
                    } else {
                        bail!("yamaha: compressor ratio above 25.4 is only available as infinity");
                    }
                }
            };
            (Target::Param(3), raw)
        }
        _ => bail!("yamaha: {param} is not a dynamics control"),
    };
    let raw = i32::try_from(raw).map_err(|_| anyhow!("yamaha: {param} out of range"))?;
    Ok(Encoded {
        target,
        value: wire::prop_i32(raw),
    })
}

fn checked_range(value: f32, (low, high): (f32, f32), name: &str) -> anyhow::Result<f32> {
    if !(low..=high).contains(&value) {
        bail!("yamaha: {name} {value} out of range {low}..{high}");
    }
    Ok(value)
}

fn checked_db(value: f32, range: (f32, f32), name: &str) -> anyhow::Result<i64> {
    let value = checked_range(value, range, name)?;
    Ok((f64::from(value) * 100.0).round() as i64)
}

/// Presentation additions for the dynamics controls.
pub(crate) fn presentations() -> &'static [ParamPresentation] {
    static PRESENTATIONS: [ParamPresentation; 3] = [
        ParamPresentation {
            id: "gate_range",
            when: None,
            choices: &[],
            value_labels: &[ParamChoice {
                value: CLOSED,
                label: "\u{221e}",
            }],
            limiter_value: None,
            hidden: false,
            curve: None,
        },
        ParamPresentation {
            id: "comp_ratio",
            when: None,
            choices: &[],
            value_labels: &[ParamChoice {
                value: RATIO_INFINITY,
                label: "\u{221e}:1",
            }],
            limiter_value: Some(RATIO_INFINITY),
            hidden: false,
            curve: None,
        },
        ParamPresentation {
            id: "comp_knee",
            when: None,
            choices: &[
                ParamChoice {
                    value: 0.0,
                    label: "Hard",
                },
                ParamChoice {
                    value: 1.0,
                    label: "Soft 1",
                },
                ParamChoice {
                    value: 2.0,
                    label: "Soft 2",
                },
                ParamChoice {
                    value: 3.0,
                    label: "Soft 3",
                },
                ParamChoice {
                    value: 4.0,
                    label: "Soft 4",
                },
                ParamChoice {
                    value: 5.0,
                    label: "Soft 5",
                },
            ],
            value_labels: &[],
            limiter_value: None,
            hidden: false,
            curve: None,
        },
    ];
    &PRESENTATIONS
}
