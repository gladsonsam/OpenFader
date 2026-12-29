//! Strip and send destination lookup by stable key or name.
use super::*;

fn fold_char(c: char, out: &mut String) {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => out.push('a'),
        'æ' => out.push_str("ae"),
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => out.push('c'),
        'ď' | 'đ' | 'ð' => out.push('d'),
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => out.push('e'),
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => out.push('g'),
        'ĥ' | 'ħ' => out.push('h'),
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ǐ' | 'ı' => out.push('i'),
        'ĵ' => out.push('j'),
        'ķ' => out.push('k'),
        'ĺ' | 'ļ' | 'ľ' | 'ł' => out.push('l'),
        'ñ' | 'ń' | 'ņ' | 'ň' => out.push('n'),
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => out.push('o'),
        'œ' => out.push_str("oe"),
        'ŕ' | 'ŗ' | 'ř' => out.push('r'),
        'ś' | 'ŝ' | 'ş' | 'š' => out.push('s'),
        'ß' => out.push_str("ss"),
        'ť' | 'ţ' | 'ŧ' => out.push('t'),
        'þ' => out.push_str("th"),
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ǔ' => out.push('u'),
        'ŵ' => out.push('w'),
        'ý' | 'ÿ' | 'ŷ' => out.push('y'),
        'ź' | 'ż' | 'ž' => out.push('z'),
        _ => out.push(c),
    }
}

/// Case, accents and repeated blanks are ignored for names.
pub(super) fn fold_text(input: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for ch in input.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() {
                gap = true;
            }
            continue;
        }
        for lower in ch.to_lowercase() {
            if ('\u{0300}'..='\u{036f}').contains(&lower) {
                continue;
            }
            let mut folded = String::new();
            fold_char(lower, &mut folded);
            for c in folded.chars() {
                if c.is_whitespace() {
                    if !out.is_empty() {
                        gap = true;
                    }
                } else {
                    if gap {
                        out.push(' ');
                        gap = false;
                    }
                    out.push(c);
                }
            }
        }
    }
    out
}

fn add_alias(list: &mut Vec<String>, text: &str) {
    let folded = fold_text(text);
    if !folded.is_empty() && !list.contains(&folded) {
        list.push(folded);
    }
}

fn words_without_numbers(label: &str) -> Vec<&str> {
    label
        .split_whitespace()
        .filter(|word| !word.chars().any(|c| c.is_ascii_digit()))
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty())
        .collect()
}

fn kind_aliases(kind: &str) -> &'static [&'static str] {
    match kind {
        "in" => &["channel", "channels", "ch", "input", "inputs", "in"],
        "ret" => &["return", "returns", "ret", "rtn"],
        "bus" => &["bus", "buses", "mix", "mixes"],
        "fxsnd" => &["fx send", "fx sends", "fxsend", "send", "sends"],
        "mtx" => &["matrix", "matrices", "mtx", "mtrx"],
        "main" => &["main", "master"],
        "dca" => &["dca", "vca"],
        "fxret" => &["fx return", "fx returns", "fxret", "fx"],
        "st" => &["stereo", "stereo input", "stereo inputs", "st"],
        _ => &[],
    }
}

fn parse_form(query: &str) -> Option<(String, u32)> {
    let trimmed = query.trim();
    let cut = trimmed.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if cut == trimmed.len() {
        return None;
    }
    let number: u32 = trimmed[cut..].parse().ok()?;
    let prefix = trimmed[..cut]
        .trim_end_matches(|c: char| {
            c.is_whitespace() || matches!(c, '-' | '_' | '/' | '#' | '.' | ':')
        })
        .trim();
    if prefix.is_empty() {
        return None;
    }
    Some((fold_text(prefix), number))
}

fn label_start_number(label: &str) -> Option<u32> {
    let start = label.find(|c: char| c.is_ascii_digit())?;
    let tail = &label[start..];
    let end = tail
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(tail.len());
    tail[..end].parse::<u32>().ok()
}

fn trailing_number(text: &str) -> Option<u32> {
    let trimmed = text.trim();
    let cut = trimmed.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if cut == trimmed.len() {
        return None;
    }
    trimmed[cut..].parse::<u32>().ok()
}

#[derive(Clone)]
pub(super) struct StripInfo {
    pub(super) key: String,
    pub(super) name: String,
    pub(super) ch: u16,
    pub(super) kind: String,
    pub(super) family_key: String,
    pub(super) number: u32,
    pub(super) place: Option<String>,
    pub(super) aliases: Vec<String>,
}

pub(super) fn build_strip_infos(frames: &[Value]) -> Vec<StripInfo> {
    let topo = frame(frames, "caps")
        .and_then(|caps| caps["topology"].as_array())
        .cloned()
        .unwrap_or_default();
    let strips = frame(frames, "state")
        .and_then(|state| state["strips"].as_array())
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for strip in &strips {
        let Some(key) = strip["key"].as_str().map(str::to_owned) else {
            continue;
        };
        let ch = strip["ch"].as_u64().unwrap_or(0) as u16;
        let name = strip["name"].as_str().unwrap_or("").to_owned();
        let mut aliases = Vec::new();
        add_alias(&mut aliases, &key);
        let mut kind = String::new();
        let mut family_key = String::new();
        let mut number = 1u32;
        let mut place = None;
        if let Some(fam) = topo.iter().find(|fam| {
            let first = fam["first"].as_u64().unwrap_or(u64::MAX) as usize;
            let count = fam["count"].as_u64().unwrap_or(0) as usize;
            (first..first.saturating_add(count)).contains(&usize::from(ch))
        }) {
            family_key = fam["key"].as_str().unwrap_or("").to_owned();
            kind = fam["kind"].as_str().unwrap_or("").to_owned();
            let first = fam["first"].as_u64().unwrap_or(0) as usize;
            let local = (usize::from(ch).saturating_sub(first) + 1) as u32;
            let label = fam["label"].as_str().unwrap_or("");
            number = label_start_number(label)
                .unwrap_or(1)
                .saturating_add(local.saturating_sub(1));
            let prefix = fam["name_prefix"].as_str().unwrap_or("");
            add_alias(&mut aliases, &family_key);
            add_alias(&mut aliases, label);
            let words = words_without_numbers(label);
            if !words.is_empty() {
                add_alias(&mut aliases, &words.join(" "));
                if words.len() > 1 {
                    let initials: String = words
                        .iter()
                        .filter_map(|word| word.chars().next())
                        .collect();
                    add_alias(&mut aliases, &initials);
                }
            }
            add_alias(&mut aliases, prefix);
            for alias in kind_aliases(&kind) {
                add_alias(&mut aliases, alias);
            }
            if let Some((fam_key, _)) = key.split_once('/') {
                add_alias(&mut aliases, fam_key);
            } else {
                add_alias(&mut aliases, &key);
            }
            if let Some(value) = fam["strip_places"]
                .as_array()
                .and_then(|places| places.get(local.saturating_sub(1) as usize))
                .and_then(Value::as_str)
            {
                place = Some(value.to_owned());
                add_alias(&mut aliases, value);
            }
        } else if let Some((fam_key, _)) = key.split_once('/') {
            add_alias(&mut aliases, fam_key);
        } else {
            add_alias(&mut aliases, &key);
        }
        out.push(StripInfo {
            key,
            name,
            ch,
            kind,
            family_key,
            number,
            place,
            aliases,
        });
    }
    out
}

pub(super) fn strip_is_named(info: &StripInfo) -> bool {
    let name = fold_text(&info.name);
    if name.is_empty() {
        return false;
    }
    if name == fold_text(&info.key) {
        return false;
    }
    if info
        .place
        .as_deref()
        .is_some_and(|place| fold_text(place) == name)
    {
        return false;
    }
    let compact = name.replace(' ', "");
    for alias in &info.aliases {
        let alias = alias.replace(' ', "");
        if alias.is_empty() {
            continue;
        }
        if compact == alias {
            return false;
        }
        if let Some(rest) = compact.strip_prefix(alias.as_str()) {
            if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
        }
    }
    true
}

#[derive(Clone)]
pub(super) struct DestinationInfo {
    pub(super) slot: u16,
    pub(super) key: String,
    pub(super) label: String,
    pub(super) master_key: Option<String>,
    pub(super) name: String,
    pub(super) aliases: Vec<String>,
    pub(super) number: Option<u32>,
    pub(super) allow_self: bool,
}

fn send_field_parts(id: &str) -> Option<(u16, &str)> {
    let rest = id.strip_prefix("send")?;
    let (slot, leaf) = rest.split_once('_')?;
    Some((slot.parse().ok()?, leaf))
}

fn destination_prefix_aliases(prefix: &str) -> &'static [&'static str] {
    match prefix {
        "bus" => &["bus", "buses", "mix", "mixes"],
        "mtx" => &["matrix", "matrices", "mtx", "mtrx"],
        "fx" => &["fx", "effect", "effects"],
        "fxsnd" => &["fx send", "fx sends", "send", "sends"],
        _ => &[],
    }
}

pub(super) fn build_destinations(frames: &[Value], infos: &[StripInfo]) -> Vec<DestinationInfo> {
    let Some(caps) = frame(frames, "caps") else {
        return Vec::new();
    };
    let Some(params) = caps["params"].as_array() else {
        return Vec::new();
    };
    let mut out: Vec<DestinationInfo> = Vec::new();
    for def in params {
        let Some(id) = def["id"].as_str() else {
            continue;
        };
        let Some((slot, leaf)) = send_field_parts(id) else {
            continue;
        };
        if leaf != "level" {
            continue;
        }
        let Some(dest) = def["presentations"]
            .as_array()
            .and_then(|presentations| {
                presentations
                    .iter()
                    .find_map(|presentation| presentation.get("destination"))
            })
        else {
            continue;
        };
        let Some(key) = dest["key"].as_str() else {
            continue;
        };
        if out
            .iter()
            .any(|existing| existing.slot == slot && existing.key == key)
        {
            continue;
        }
        let label = dest["label"].as_str().unwrap_or(key).to_owned();
        let master_key = dest["master_key"].as_str().map(str::to_owned);
        let live = infos.iter().find(|strip| {
            strip.key == key || master_key.as_deref() == Some(strip.key.as_str())
        });
        let name = live
            .map(|strip| strip.name.clone())
            .unwrap_or_else(|| label.clone());
        let number = key
            .split_once('/')
            .and_then(|(_, number)| number.parse::<u32>().ok())
            .or_else(|| trailing_number(&label));
        let mut aliases = Vec::new();
        add_alias(&mut aliases, key);
        add_alias(&mut aliases, &label);
        add_alias(&mut aliases, &name);
        if let Some(live) = live {
            for alias in &live.aliases {
                add_alias(&mut aliases, alias);
            }
        }
        if let Some((prefix, _)) = key.split_once('/') {
            add_alias(&mut aliases, prefix);
            for alias in destination_prefix_aliases(prefix) {
                add_alias(&mut aliases, alias);
            }
        }
        if let Some((prefix, _)) = parse_form(&fold_text(&label)) {
            add_alias(&mut aliases, &prefix);
        }
        if let Some((prefix, _)) = parse_form(&fold_text(&name)) {
            add_alias(&mut aliases, &prefix);
        }
        out.push(DestinationInfo {
            slot,
            key: key.to_owned(),
            label,
            master_key,
            name,
            aliases,
            number,
            allow_self: dest["allow_self"].as_bool().unwrap_or(true),
        });
    }
    out
}

trait NamedItem: Clone {
    fn key(&self) -> &str;
    fn display_name(&self) -> &str;
    fn exact_name_match(&self, folded: &str) -> bool;
    fn partial_name_match(&self, folded: &str) -> bool;
    fn aliases(&self) -> &[String];
    fn number(&self) -> Option<u32>;
}

impl NamedItem for StripInfo {
    fn key(&self) -> &str {
        &self.key
    }
    fn display_name(&self) -> &str {
        &self.name
    }
    fn exact_name_match(&self, folded: &str) -> bool {
        fold_text(&self.name) == folded
    }
    fn partial_name_match(&self, folded: &str) -> bool {
        fold_text(&self.name).contains(folded)
    }
    fn aliases(&self) -> &[String] {
        &self.aliases
    }
    fn number(&self) -> Option<u32> {
        Some(self.number)
    }
}

impl NamedItem for DestinationInfo {
    fn key(&self) -> &str {
        &self.key
    }
    fn display_name(&self) -> &str {
        &self.name
    }
    fn exact_name_match(&self, folded: &str) -> bool {
        fold_text(&self.name) == folded || fold_text(&self.label) == folded
    }
    fn partial_name_match(&self, folded: &str) -> bool {
        fold_text(&self.name).contains(folded) || fold_text(&self.label).contains(folded)
    }
    fn aliases(&self) -> &[String] {
        &self.aliases
    }
    fn number(&self) -> Option<u32> {
        self.number
    }
}

fn one_named<T: NamedItem>(cands: &[&T], query: &str, what: &str) -> anyhow::Result<T> {
    if cands.len() == 1 {
        return Ok((*cands[0]).clone());
    }
    let listed: Vec<String> = cands
        .iter()
        .take(20)
        .map(|item| format!("{} ({})", item.key(), item.display_name()))
        .collect();
    let more = if cands.len() > 20 {
        format!(" and {} more", cands.len() - 20)
    } else {
        String::new()
    };
    anyhow::bail!(
        "{what} {query:?} matches several: {}{more}. Use the stable key.",
        listed.join(", ")
    )
}

fn resolve_named<T: NamedItem>(
    items: &[T],
    query: &str,
    what: &str,
    help: &str,
) -> anyhow::Result<T> {
    let folded = fold_text(query);
    if folded.is_empty() {
        anyhow::bail!("{what} is empty.");
    }
    let exact_key: Vec<&T> = items
        .iter()
        .filter(|item| item.key() == query.trim() || fold_text(item.key()) == folded)
        .collect();
    if !exact_key.is_empty() {
        return one_named(&exact_key, query, what);
    }
    let exact_name: Vec<&T> = items
        .iter()
        .filter(|item| item.exact_name_match(&folded))
        .collect();
    if !exact_name.is_empty() {
        return one_named(&exact_name, query, what);
    }
    // Before partial names: "ch 1" must not find a strip named "Ch 10".
    if let Some((prefix, number)) = parse_form(&folded) {
        let compact_prefix = prefix.replace(' ', "");
        let forms: Vec<&T> = items
            .iter()
            .filter(|item| {
                item.number() == Some(number)
                    && item.aliases().iter().any(|alias| {
                        alias.as_str() == prefix || alias.replace(' ', "") == compact_prefix
                    })
            })
            .collect();
        if !forms.is_empty() {
            return one_named(&forms, query, what);
        }
    }
    let partial: Vec<&T> = items
        .iter()
        .filter(|item| item.partial_name_match(&folded))
        .collect();
    if !partial.is_empty() {
        return one_named(&partial, query, what);
    }
    let alias_exact: Vec<&T> = items
        .iter()
        .filter(|item| item.aliases().iter().any(|alias| alias == &folded))
        .collect();
    if !alias_exact.is_empty() {
        return one_named(&alias_exact, query, what);
    }
    anyhow::bail!("No {} matches {query:?}. {help}", what.to_lowercase())
}

pub(super) fn resolve_strip(frames: &[Value], query: &str) -> anyhow::Result<StripInfo> {
    let infos = build_strip_infos(frames);
    resolve_named(&infos, query, "Strip", "Use overview to see keys and names.")
}

pub(super) fn resolve_destination(frames: &[Value], query: &str) -> anyhow::Result<DestinationInfo> {
    let infos = build_strip_infos(frames);
    let destinations = build_destinations(frames, &infos);
    if destinations.is_empty() {
        anyhow::bail!("This mixer advertises no send destinations.");
    }
    resolve_named(
        &destinations,
        query,
        "Send destination",
        "Use sends or overview.",
    )
}
