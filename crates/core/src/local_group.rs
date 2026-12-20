//! Operator-owned input groups. Fader positions and labels are always
//! supplied by the provider. Membership and placement belong to the client.
use crate::layer_action::Number;
use serde::Serialize;

#[derive(Clone, Serialize)]
pub struct Profile {
    pub destination: String,
    pub max_members: usize,
}

/// Candidate inputs for a separately reviewed, single physical Main level.
/// A pair is one control only when the provider verifies both members.
#[derive(Clone, Serialize, PartialEq)]
pub struct MainLevelProfile {
    pub destination: String,
    pub strips: Vec<String>,
    pub intervals: u16,
    pub shared_levels: bool,
}

#[derive(Clone, Serialize, PartialEq)]
pub struct Member {
    pub key: String,
    pub name: String,
    pub source: String,
    pub fader: Number,
    pub muted: bool,
    /// A move leaves this member at silence. Mute still covers pre-fader taps.
    pub silent: bool,
}

#[derive(Clone, Serialize, PartialEq)]
pub struct Move {
    pub offset_db: f64,
    /// Canonical positions, in the same order as the members.
    pub levels: Vec<Number>,
}

#[derive(Clone, Serialize)]
pub struct Capture {
    pub members: Vec<Member>,
    pub moves: Vec<Move>,
    pub can_mute: bool,
}

#[derive(Default, Serialize)]
pub struct Progress {
    pub attempted: Vec<String>,
    pub confirmed: Vec<String>,
    pub pending: Option<String>,
}

/// The server resolves a review index to a provider-owned move. Only the
/// provider retains prior values and can derive an exact restore.
#[derive(Clone, Copy)]
pub enum Action<'a> {
    Move(&'a Move),
    Mute,
    Restore,
}
