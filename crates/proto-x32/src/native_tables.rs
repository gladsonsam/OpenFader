//! Generated node-path tables for X32 native scene/routing archives.
//! Paths are verbatim desk node addresses used with /node reads and `/` writes.
//! Channel/FX preset templates mirror X32GetLib.c PComList/PCfxList.

use std::sync::LazyLock;

/// Channel/FX suffixes drawn from the fixed blocks below.
static AUXIN_SUFFIXES: &[&str] = &[
    "config",
    "preamp",
    "eq",
    "eq/1",
    "eq/2",
    "eq/3",
    "eq/4",
    "mix",
    "mix/01",
    "mix/02",
    "mix/03",
    "mix/04",
    "mix/05",
    "mix/06",
    "mix/07",
    "mix/08",
    "mix/09",
    "mix/10",
    "mix/11",
    "mix/12",
    "mix/13",
    "mix/14",
    "mix/15",
    "mix/16",
    "grp",
];

static FXRTN_SUFFIXES: &[&str] = &[
    "config",
    "eq",
    "eq/1",
    "eq/2",
    "eq/3",
    "eq/4",
    "mix",
    "mix/01",
    "mix/02",
    "mix/03",
    "mix/04",
    "mix/05",
    "mix/06",
    "mix/07",
    "mix/08",
    "mix/09",
    "mix/10",
    "mix/11",
    "mix/12",
    "mix/13",
    "mix/14",
    "mix/15",
    "mix/16",
    "grp",
];

static BUS_SUFFIXES: &[&str] = &[
    "config",
    "dyn",
    "dyn/filter",
    "insert",
    "eq",
    "eq/1",
    "eq/2",
    "eq/3",
    "eq/4",
    "eq/5",
    "eq/6",
    "mix",
    "mix/01",
    "mix/02",
    "mix/03",
    "mix/04",
    "mix/05",
    "mix/06",
    "grp",
];

static MTX_SUFFIXES: &[&str] = &[
    "config",
    "preamp",
    "dyn",
    "dyn/filter",
    "insert",
    "eq",
    "eq/1",
    "eq/2",
    "eq/3",
    "eq/4",
    "eq/5",
    "eq/6",
    "mix",
];

static MAIN_SUFFIXES: &[&str] = &[
    "config",
    "dyn",
    "dyn/filter",
    "insert",
    "eq",
    "eq/1",
    "eq/2",
    "eq/3",
    "eq/4",
    "eq/5",
    "eq/6",
    "mix",
    "mix/01",
    "mix/02",
    "mix/03",
    "mix/04",
    "mix/05",
    "mix/06",
];

fn push_family(out: &mut Vec<String>, root: &str, count: u8, suffixes: &[&str]) {
    for n in 1..=count {
        let prefix = format!("{root}/{n:02}");
        for suffix in suffixes {
            out.push(format!("{prefix}/{suffix}"));
        }
    }
}

fn build_scene_nodes() -> Vec<String> {
    let mut out = vec![
        "/config/chlink".into(),
        "/config/auxlink".into(),
        "/config/fxlink".into(),
        "/config/buslink".into(),
        "/config/mtxlink".into(),
        "/config/mute".into(),
        "/config/linkcfg".into(),
        "/config/mono".into(),
        "/config/solo".into(),
        "/config/talk".into(),
        "/config/talk/A".into(),
        "/config/talk/B".into(),
        "/config/osc".into(),
        "/config/routing/routswitch".into(),
        "/config/routing/IN".into(),
        "/config/routing/AES50A".into(),
        "/config/routing/AES50B".into(),
        "/config/routing/CARD".into(),
        "/config/routing/OUT".into(),
        "/config/routing/PLAY".into(),
        "/config/userctrl/A".into(),
        "/config/userctrl/A/enc".into(),
        "/config/userctrl/A/btn".into(),
        "/config/userctrl/B".into(),
        "/config/userctrl/B/enc".into(),
        "/config/userctrl/B/btn".into(),
        "/config/userctrl/C".into(),
        "/config/userctrl/C/enc".into(),
        "/config/userctrl/C/btn".into(),
        "/config/tape".into(),
        "/config/amixenable".into(),
    ];
    // Scene channel blocks also carry `insert`; preset templates do not.
    for n in 1..=32u8 {
        let prefix = format!("/ch/{n:02}");
        for suffix in CH_PRESET_SUFFIXES {
            if *suffix == "eq" {
                out.push(format!("{prefix}/insert"));
            }
            out.push(format!("{prefix}/{suffix}"));
        }
        out.push(format!("{prefix}/grp"));
        out.push(format!("{prefix}/automix"));
    }
    push_family(&mut out, "/auxin", 8, AUXIN_SUFFIXES);
    push_family(&mut out, "/fxrtn", 8, FXRTN_SUFFIXES);
    push_family(&mut out, "/bus", 16, BUS_SUFFIXES);
    push_family(&mut out, "/mtx", 6, MTX_SUFFIXES);
    for root in ["/main/st", "/main/m"] {
        for suffix in MAIN_SUFFIXES {
            out.push(format!("{root}/{suffix}"));
        }
    }
    for n in 1..=8u8 {
        out.push(format!("/dca/{n}"));
        out.push(format!("/dca/{n}/config"));
    }
    for n in 1..=8u8 {
        out.push(format!("/fx/{n}"));
        if n <= 4 {
            out.push(format!("/fx/{n}/source"));
        }
        out.push(format!("/fx/{n}/par"));
    }
    for n in 1..=16u8 {
        out.push(format!("/outputs/main/{n:02}"));
        out.push(format!("/outputs/main/{n:02}/delay"));
    }
    for n in 1..=6u8 {
        out.push(format!("/outputs/aux/{n:02}"));
    }
    for n in 1..=16u8 {
        out.push(format!("/outputs/p16/{n:02}"));
        out.push(format!("/outputs/p16/{n:02}/iQ"));
    }
    for n in 1..=2u8 {
        out.push(format!("/outputs/aes/{n:02}"));
    }
    for n in 1..=2u8 {
        out.push(format!("/outputs/rec/{n:02}"));
    }
    for n in 0..=127u8 {
        out.push(format!("/headamp/{n:03}"));
    }
    out
}

fn build_route_nodes() -> Vec<String> {
    let mut out = vec![
        "/config/routing/IN".into(),
        "/config/routing/AES50A".into(),
        "/config/routing/AES50B".into(),
        "/config/routing/CARD".into(),
        "/config/routing/OUT".into(),
    ];
    for n in 1..=16u8 {
        out.push(format!("/outputs/main/{n:02}"));
        out.push(format!("/outputs/main/{n:02}/delay"));
    }
    for n in 1..=6u8 {
        out.push(format!("/outputs/aux/{n:02}"));
    }
    for n in 1..=16u8 {
        out.push(format!("/outputs/p16/{n:02}"));
        out.push(format!("/outputs/p16/{n:02}/iQ"));
    }
    for n in 1..=2u8 {
        out.push(format!("/outputs/aes/{n:02}"));
    }
    out
}

/// Full mix-scene node set (~2103 lines in a .scn file).
pub(crate) static SCENE_NODES: LazyLock<Vec<String>> = LazyLock::new(build_scene_nodes);

/// Only later firmware has these. They come first, so that a user input has its
/// source before a block of inputs changes to it.
pub(crate) static SCENE_NODES_LATER: &[&str] = &[
    "/config/userrout/out",
    "/config/userrout/in",
    "/config/dp48",
    "/config/dp48/assign",
    "/config/dp48/grpname",
    "/mtx/01/grp",
    "/mtx/02/grp",
    "/mtx/03/grp",
    "/mtx/04/grp",
    "/mtx/05/grp",
    "/mtx/06/grp",
    "/main/st/grp",
    "/main/m/grp",
];

pub(crate) static ROUTE_NODES_LATER: &[&str] = &[
    "/config/userrout/out",
    "/config/userrout/in",
    "/config/routing/routswitch",
    "/config/routing/PLAY",
];

/// Routing preset node set (.rou file).
pub(crate) static ROUTE_NODES: LazyLock<Vec<String>> = LazyLock::new(build_route_nodes);

/// Channel preset node suffixes appended to `ch/NN/` (X32GetLib.c PComList).
pub(crate) static CH_PRESET_SUFFIXES: &[&str] = &[
    "config",
    "delay",
    "preamp",
    "gate",
    "gate/filter",
    "dyn",
    "dyn/filter",
    "eq",
    "eq/1",
    "eq/2",
    "eq/3",
    "eq/4",
    "mix",
    "mix/01",
    "mix/02",
    "mix/03",
    "mix/04",
    "mix/05",
    "mix/06",
    "mix/07",
    "mix/08",
    "mix/09",
    "mix/10",
    "mix/11",
    "mix/12",
    "mix/13",
    "mix/14",
    "mix/15",
    "mix/16",
];

/// Effect preset node suffixes appended to `fx/N/` (X32GetLib.c PCfxList).
pub(crate) static FX_PRESET_SUFFIXES: &[&str] = &["type", "source", "par"];
