//! Names of effect parameters in words that need no manual.
//!
//! A mixer has room for a few letters only, such as "LoMult". Each driver keeps
//! a table of the full words beside its effects; what is common to all is here.

/// Pairs of the mixer's name and the words for it.
pub type Words = [(&'static str, &'static str)];

/// The words for `name`: those of `table`, the frequency of an equalizer band, or
/// the name itself as a sentence is written.
///
/// ```
/// use openfader_core::fx::words::words;
/// assert_eq!(words("LoMult", &[("LoMult", "Low multiply")]), "Low multiply");
/// assert_eq!(words("2k5", &[]), "2.5 kHz");
/// assert_eq!(words("TAIL GAIN", &[]), "Tail gain");
/// ```
pub fn words(name: &str, table: &Words) -> String {
    known(name, table)
        .or_else(|| band(name))
        .unwrap_or_else(|| sentence(name))
}

/// The words for the choices of a parameter. A number stays as it is, except where
/// 0 and 1 are all there is, or it is a frequency with a k in it.
///
/// ```
/// use openfader_core::fx::words::choices;
/// assert_eq!(choices(&["0", "1"], &[]), ["Off", "On"]);
/// assert_eq!(choices(&["LP", "NOTCH", "1k5"], &[("LP", "Low pass")]), ["Low pass", "Notch", "1.5 kHz"]);
/// ```
pub fn choices(names: &[&str], table: &Words) -> Vec<String> {
    if names == ["0", "1"] {
        return vec!["Off".to_string(), "On".to_string()];
    }
    names.iter().map(|name| choice(name, table)).collect()
}

fn choice(name: &str, table: &Words) -> String {
    let kilo = || {
        let number = name.strip_suffix(" Hz").unwrap_or(name);
        band(number).filter(|_| number.contains('k'))
    };
    known(name, table).or_else(kilo).unwrap_or_else(|| {
        // Names of rooms and the like are written out already.
        if name.chars().any(|c| c.is_lowercase() || c.is_ascii_digit()) {
            name.to_string()
        } else {
            sentence(name)
        }
    })
}

/// The mixer's own `name`, where the `words` differ in more than how they are
/// written.
pub fn native(name: &str, words: &str) -> Option<String> {
    let letters = |text: &str| -> String {
        text.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    (letters(name) != letters(words)).then(|| name.to_string())
}

fn known(name: &str, table: &Words) -> Option<String> {
    table
        .iter()
        .find(|(short, _)| *short == name)
        .map(|(_, words)| (*words).to_string())
}

/// "1k25" is written on the bands of a graphic equalizer for 1.25 kHz.
fn band(name: &str) -> Option<String> {
    let digits = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
    if let Some((whole, rest)) = name.split_once('k') {
        return match (digits(whole), rest) {
            (true, "") => Some(format!("{whole} kHz")),
            (true, rest) if digits(rest) => Some(format!("{whole}.{rest} kHz")),
            _ => None,
        };
    }
    name.split('.').all(digits).then(|| format!("{name} Hz"))
}

fn sentence(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for word in name.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        // A side or a number, such as the A of "Gain A".
        if word.chars().count() == 1 || word.chars().any(|c| c.is_ascii_digit()) {
            out.push_str(word);
            continue;
        }
        let mut letters = word.chars();
        if out.is_empty() {
            out.extend(letters.next());
        }
        out.extend(letters.flat_map(char::to_lowercase));
    }
    out
}
