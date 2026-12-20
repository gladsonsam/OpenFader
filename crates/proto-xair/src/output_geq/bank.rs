//! Verified firmware 1.20 replies: /eq is [on, mode] and /geq is 31
//! normalized floats in the same order as the addressed band leaves.
use super::*;

pub(super) type Values = [f32; FIELDS + 1];
type Updates = Vec<(usize, Option<f32>)>;

fn gain(arg: &OscType) -> Option<f32> {
    let OscType::Float(raw) = arg else {
        return None;
    };
    let n = raw * 60.0;
    ((0.0..=1.0).contains(raw) && (n - n.round()).abs() < 0.0001).then(|| n.round() * 0.5 - 15.0)
}

pub(super) fn decode(msg: &OscMessage) -> Option<(Output, Updates)> {
    let (target, path) = Output::split(&msg.addr)?;
    let fields = match (path, msg.args.as_slice()) {
        ("eq", [OscType::Int(on @ 0..=1), OscType::Int(mode @ 0..=2)]) => {
            vec![(POWER, Some(*on as f32)), (0, Some(*mode as f32))]
        }
        ("eq", _) => vec![(POWER, None), (0, None)],
        ("eq/mode", [OscType::Int(mode @ 0..=2)]) => vec![(0, Some(*mode as f32))],
        ("eq/mode", _) => vec![(0, None)],
        ("eq/on", [OscType::Int(on @ 0..=1)]) => vec![(POWER, Some(*on as f32))],
        ("eq/on", _) => vec![(POWER, None)],
        ("geq", args) => {
            let valid =
                args.len() == fx::GEQ_BANDS.len() && args.iter().all(|arg| gain(arg).is_some());
            (1..FIELDS)
                .map(|i| (i, if valid { gain(&args[i - 1]) } else { None }))
                .collect()
        }
        (leaf, args) => {
            let band = leaf.strip_prefix("geq/")?;
            let slot = fx::GEQ_BANDS.iter().position(|b| *b == band)? + 1;
            vec![(slot, if let [v] = args { gain(v) } else { None })]
        }
    };
    Some((target, fields))
}

struct Bank {
    output: Output,
    values: Values,
    received: [Instant; FIELDS + 1],
}

impl Bank {
    async fn read(session: &OscSession, output: Output) -> anyhow::Result<Self> {
        let root = output.root();
        let eq = format!("{root}/eq");
        let geq = format!("{root}/geq");
        let (header, gains) = tokio::try_join!(
            session.query_received_timeout(&eq, TIMEOUT),
            session.query_received_timeout(&geq, TIMEOUT),
        )?;
        let mut values = [f32::NAN; FIELDS + 1];
        let mut received = [header.0; FIELDS + 1];
        for (at, packet) in [header, gains] {
            let (_, fields) =
                decode(&packet).ok_or_else(|| anyhow::anyhow!("Invalid output EQ reply"))?;
            for (index, value) in fields {
                values[index] = value.ok_or_else(|| anyhow::anyhow!("Invalid output EQ value"))?;
                received[index] = at;
            }
        }
        anyhow::ensure!(values.iter().all(|v| v.is_finite()), "Incomplete output EQ");
        Ok(Self {
            output,
            values,
            received,
        })
    }
}

pub(super) struct Sample {
    primary: Bank,
    peer: Option<Bank>,
}

impl Sample {
    pub(super) async fn read(session: &OscSession, scope: Scope) -> anyhow::Result<Self> {
        let banks = async {
            let primary = Bank::read(session, scope.target);
            if let Some(peer) = scope.peer() {
                let (primary, peer) = tokio::try_join!(primary, Bank::read(session, peer))?;
                Ok(Self {
                    primary,
                    peer: Some(peer),
                })
            } else {
                Ok::<_, anyhow::Error>(Self {
                    primary: primary.await?,
                    peer: None,
                })
            }
        };
        let (_, sample) = tokio::try_join!(scope.verify(session), banks)?;
        Ok(sample)
    }

    pub(super) fn matches(&self, values: &Values) -> bool {
        self.primary.values == *values && self.peer.as_ref().is_none_or(|b| b.values == *values)
    }

    pub(super) fn values(&self) -> anyhow::Result<Values> {
        anyhow::ensure!(
            self.matches(&self.primary.values),
            "Linked output EQ settings differ"
        );
        Ok(self.primary.values)
    }

    // Wait for the ordered observer rather than injecting a second,
    // potentially out-of-order cache update from the querying task.
    pub(super) async fn observed(&self, shared: &Shared, generation: u64) -> anyhow::Result<()> {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            {
                let cache = shared.lock().unwrap();
                anyhow::ensure!(cache.generation == generation, "Output EQ session changed");
                if std::iter::once(&self.primary)
                    .chain(self.peer.as_ref())
                    .all(|bank| {
                        cache.blocks.get(&bank.output).is_some_and(|block| {
                            block.cells.iter().enumerate().all(|(i, cell)| {
                                cell.value == Some(bank.values[i])
                                    && cell.observed.is_some_and(|at| at >= bank.received[i])
                            })
                        })
                    })
                {
                    return Ok(());
                }
            }
            anyhow::ensure!(Instant::now() < deadline, "Output EQ readback incomplete");
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }
}

pub(super) struct Witness {
    scope: Scope,
    updates: StdMutex<broadcast::Receiver<(Instant, OscMessage)>>,
}

impl Witness {
    pub(super) fn new(session: &OscSession, scope: Scope) -> Self {
        Self {
            scope,
            updates: StdMutex::new(session.subscribe_received_updates()),
        }
    }
    /// Observe unsolicited and queried changes in socket order, including an
    /// edit reverted while our preflight was waiting to dispatch.
    pub(super) fn check(&self, before: &Values, after: Option<&Values>) -> anyhow::Result<()> {
        let mut updates = self.updates.lock().unwrap();
        let mut advanced = [false; 2];
        loop {
            let msg = match updates.try_recv() {
                Ok((_, msg)) => msg,
                Err(broadcast::error::TryRecvError::Empty) => return Ok(()),
                Err(_) => anyhow::bail!("Lost output EQ updates"),
            };
            self.scope.check(&msg)?;
            if let Some((out, fields)) = decode(&msg) {
                let Some(member) = self.scope.members().position(|m| m == out) else {
                    continue;
                };
                for (index, value) in fields {
                    if let Some(expected) = after.filter(|state| state[index] != before[index]) {
                        if value == Some(expected[index]) {
                            advanced[member] = true;
                            continue;
                        }
                        anyhow::ensure!(!advanced[member], "Output EQ changed again");
                    }
                    anyhow::ensure!(
                        value == Some(before[index]),
                        "Output EQ changed during edit"
                    );
                }
            }
        }
    }
}
