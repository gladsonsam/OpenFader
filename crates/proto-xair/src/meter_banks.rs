//! Bank identity and wire shape are part of the meter measurement.
use super::{addrs, models, LevelSample, OscMessage, OscType};
use openfader_core::MeterFrame;
use openfader_transport::meters::{parse_meter_blob, parse_xair_meter_blob};
use std::time::{Duration, Instant};

pub(super) const PRIMARY_COUNT: usize = 40;
pub(super) const INPUT_COUNT: usize = 16;
pub(super) const FX_WIDTH: usize = 14;
pub(super) const FX_COUNT: usize = FX_WIDTH * super::fx::SLOT_MAX as usize;
pub(super) const FRESH: Duration = Duration::from_millis(500);

/// Normal subscriptions have a leading slash, batch subscriptions omit it.
pub(super) fn address(msg: &OscMessage) -> &str {
    msg.addr.strip_prefix('/').unwrap_or(&msg.addr)
}

/// A counted level prefix can feed mono inputs, never the derived banks.
/// Legacy linear prefixes have no count word and only non-negative samples.
/// Reject ambiguous/truncated native packets instead of decoding the count
/// or signed dB values as linear levels.
pub(super) fn primary(msg: &OscMessage) -> Option<MeterFrame> {
    if address(msg) != addrs::METER_SUBSCRIBE.strip_prefix('/')? {
        return None;
    }
    let [OscType::Blob(blob)] = msg.args.as_slice() else {
        return None;
    };
    if blob.is_empty() || !blob.len().is_multiple_of(2) || blob.len() > 4 + 2 * PRIMARY_COUNT {
        return None;
    }
    let mut levels = if let Some(values) = parse_xair_meter_blob(blob) {
        values
    } else {
        if blob.len() > 2 * INPUT_COUNT
            || blob
                .as_chunks::<2>()
                .0
                .iter()
                .any(|pair| pair[1] & 0x80 != 0)
            || blob
                .first_chunk::<4>()
                .is_some_and(|prefix| u32::from_le_bytes(*prefix) <= 8192)
        {
            return None;
        }
        parse_meter_blob(blob)
    };
    if levels.len() != PRIMARY_COUNT {
        levels.truncate(INPUT_COUNT);
    }
    Some(MeterFrame { levels })
}

// The advertised socket identities and live wire slices come from the same
// ordered layout. Correlation covers meter lanes, not acoustic or host I/O.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Layout {
    V120,
}

impl Layout {
    pub(super) fn from_info(reply: &OscMessage) -> Option<Self> {
        match reply.args.as_slice() {
            [OscType::String(_), OscType::String(_), OscType::String(model), OscType::String(firmware)]
                if reply.addr == addrs::INFO
                    && models::facts(model).is_some()
                    && models::meter_layout_v120(firmware) =>
            {
                Some(Self::V120)
            }
            _ => None,
        }
    }
}

struct Port {
    target: String,
    lanes: std::ops::Range<usize>,
    mapping: Option<Layout>,
}

fn mono(
    prefix: &'static str,
    lanes: std::ops::Range<usize>,
    mapping: Option<Layout>,
) -> impl Iterator<Item = Port> {
    lanes.enumerate().map(move |(i, lane)| Port {
        target: format!("{prefix}/{:02}", i + 1),
        lanes: lane..lane + 1,
        mapping,
    })
}

fn stereo(target: &str, left: usize, mapping: Option<Layout>) -> Port {
    Port {
        target: target.to_owned(),
        lanes: left..left + 2,
        mapping,
    }
}

pub(super) struct PhysicalBank {
    width: usize,
    ports: Vec<Port>,
}

pub(super) static INPUTS: std::sync::LazyLock<PhysicalBank> =
    std::sync::LazyLock::new(|| PhysicalBank {
        width: 36,
        ports: mono("input/mic", 0..16, None)
            .chain(mono("input/aux", 16..18, None))
            // Each USB input was isolated individually on XR18 firmware 1.20.
            .chain(mono("input/usb", 18..36, Some(Layout::V120)))
            .collect(),
    });

pub(super) static OUTPUTS: std::sync::LazyLock<PhysicalBank> = std::sync::LazyLock::new(|| {
    // Independent stereo side pilots and six coded passes over all 40
    // mono outputs, including the independently routed USB sends.
    let observed = Some(Layout::V120);
    PhysicalBank {
        width: 44,
        ports: mono("physical/aux", 0..6, observed)
            .chain([stereo("physical/main", 6, observed)])
            .chain(mono("physical/p16", 8..24, observed))
            .chain(mono("physical/usb", 24..42, observed))
            .chain([stereo("physical/phones", 42, observed)])
            .collect(),
    }
});

impl PhysicalBank {
    pub(super) fn targets(&self) -> impl Iterator<Item = String> + '_ {
        self.ports.iter().map(|p| p.target.clone())
    }

    pub(super) fn append(
        &self,
        sample: &LevelSample,
        layout: Option<Layout>,
        since: Instant,
        snapshot: &mut openfader_core::OutputMeterSnapshot,
    ) {
        let Some((at, values)) = sample else { return };
        let age = at.elapsed();
        if *at < since || age > FRESH || values.len() != self.width {
            return;
        }
        snapshot.age_ms = snapshot.age_ms.max(age.as_millis() as u64);
        snapshot
            .frames
            .extend(self.ports.iter().map(|p| openfader_core::OutputMeterFrame {
                target: p.target.clone(),
                levels: values[p.lanes.clone()].to_vec(),
                inferred: layout.is_none() || p.mapping != layout,
                compressor_gr: None,
            }));
    }
}

/// Secondary banks do not share the primary packet's timestamp. A new /1
/// cannot revive a missing DCA, USB or physical-output stream.
#[derive(Default)]
pub(super) struct Banks {
    pub(super) generation: u64,
    pub(super) layout: Option<Layout>,
    pub(super) input: LevelSample,
    pub(super) fx: LevelSample,
    pub(super) output: LevelSample,
    pub(super) dca: LevelSample,
}

impl Banks {
    pub(super) fn record(&mut self, msg: &OscMessage, at: Instant, generation: u64) {
        if self.generation != generation {
            return;
        }
        let (slot, count) = match address(msg) {
            "meters/2" => (&mut self.input, INPUTS.width),
            "meters/3" => (&mut self.fx, FX_COUNT),
            "meters/5" => (&mut self.output, OUTPUTS.width),
            "meters/8" => (&mut self.dca, 4),
            _ => return,
        };
        let [OscType::Blob(blob)] = msg.args.as_slice() else {
            return;
        };
        if blob.len() != 4 + 2 * count || slot.as_ref().is_some_and(|(last, _)| at <= *last) {
            return;
        }
        if let Some(levels) = parse_xair_meter_blob(blob).filter(|levels| levels.len() == count) {
            *slot = Some((at, levels));
        }
    }

    pub(super) fn fresh_dca(&self, since: Instant) -> Option<(Instant, [f32; 4])> {
        let (at, data) = self.dca.as_ref()?;
        if *at < since || at.elapsed() > FRESH {
            return None;
        }
        Some((*at, data.as_slice().try_into().ok()?))
    }
}
