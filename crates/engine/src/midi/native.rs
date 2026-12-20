//! A native callback copies mapped CCs or the first CC for an explicit
//! learn request. Only the local owner can authorize a mapping or feedback.

use super::{Control, Port, Ports};
use anyhow::Result;
use std::collections::BTreeSet;
use std::time::Instant;

pub use backend::ports;
pub(super) use backend::Connection;

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "ios",
    target_os = "windows"
))]
mod backend {
    use super::*;
    use anyhow::{anyhow, ensure};
    #[cfg(not(target_os = "windows"))]
    use midir::ext::{VirtualInput, VirtualOutput};
    use midir::{
        Ignore, MidiIO, MidiInput, MidiInputConnection, MidiInputPort, MidiOutput,
        MidiOutputConnection, MidiOutputPort,
    };
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, Receiver},
        Arc,
    };

    const IN: &str = "OpenFader Control";
    const OUT: &str = "OpenFader Feedback";

    fn input() -> Result<MidiInput> {
        MidiInput::new(IN).map_err(|_| anyhow!("MIDI input unavailable"))
    }

    fn output() -> Result<MidiOutput> {
        MidiOutput::new(OUT).map_err(|_| anyhow!("MIDI output unavailable"))
    }

    fn list<T: MidiIO>(io: &T, id: fn(&T::Port) -> String) -> Vec<Port> {
        io.ports()
            .into_iter()
            .filter_map(|p| {
                let name = io.port_name(&p).ok()?;
                let id = id(&p);
                (!name.is_empty() && !id.is_empty() && id != "0")
                    .then_some(Port::Existing { id, name })
            })
            .collect()
    }

    /// Enumeration is explicit. There is no default port.
    pub fn ports() -> Result<Ports> {
        Ok(Ports {
            inputs: list(&input()?, MidiInputPort::id),
            outputs: list(&output()?, MidiOutputPort::id),
            virtual_ports: !cfg!(target_os = "windows"),
        })
    }

    fn resolve<T: MidiIO>(io: &T, choice: &Port, id_of: fn(&T::Port) -> String) -> Option<T::Port> {
        let Port::Existing { id, name } = choice else {
            return None;
        };
        let mut matches = io.ports().into_iter().filter(|p| id_of(p) == *id);
        let port = matches.next()?;
        (matches.next().is_none()
            && !id.is_empty()
            && id != "0"
            && !name.is_empty()
            && io.port_name(&port).ok().as_ref() == Some(name))
        .then_some(port)
    }

    pub(crate) struct Connection {
        _input: MidiInputConnection<()>,
        output: Option<MidiOutputConnection>,
        inputs: Option<(MidiInput, Port)>,
        outputs: Option<(MidiOutput, Port)>,
        overflow: Arc<AtomicBool>,
        queue: Receiver<([u8; 3], Instant)>,
    }

    impl Connection {
        pub(crate) fn open(
            source: Port,
            destination: Option<Port>,
            mapped: BTreeSet<Control>,
        ) -> Result<Self> {
            Self::connect(source, destination, Some(mapped))
        }

        pub(crate) fn learn(source: Port) -> Result<Self> {
            Self::connect(source, None, None)
        }

        fn connect(
            source: Port,
            destination: Option<Port>,
            mapped: Option<BTreeSet<Control>>,
        ) -> Result<Self> {
            let (tx, queue) = sync_channel(128);
            let overflow = Arc::new(AtomicBool::new(false));
            let dropped = Arc::clone(&overflow);
            let mut captured = false;
            let receive = move |_: u64, data: &[u8], _: &mut ()| {
                let Some((key, _)) = Control::decode(data) else {
                    return;
                };
                match &mapped {
                    Some(controls) if !controls.contains(&key) => return,
                    Some(_) => {}
                    None if captured => return,
                    None => captured = true,
                }
                if tx
                    .try_send(([data[0], data[1], data[2]], Instant::now()))
                    .is_err()
                {
                    dropped.store(true, Ordering::Release);
                }
            };
            let mut reader = input()?;
            reader.ignore(Ignore::All);
            let inputs;
            let connection = match source {
                Port::Existing { .. } => {
                    let port = resolve(&reader, &source, MidiInputPort::id)
                        .ok_or_else(|| anyhow!("MIDI input changed"))?;
                    inputs = Some((input()?, source));
                    reader
                        .connect(&port, IN, receive, ())
                        .map_err(|_| anyhow!("MIDI input could not be opened"))?
                }
                #[cfg(not(target_os = "windows"))]
                Port::Virtual => {
                    inputs = None;
                    reader
                        .create_virtual(IN, receive, ())
                        .map_err(|_| anyhow!("Virtual MIDI input unavailable"))?
                }
                #[cfg(target_os = "windows")]
                Port::Virtual => anyhow::bail!("Virtual MIDI input unavailable on this platform"),
            };
            let mut outputs = None;
            let writer = match destination {
                None => None,
                Some(choice) => {
                    let writer = output()?;
                    let port = match choice {
                        Port::Existing { .. } => {
                            let port = resolve(&writer, &choice, MidiOutputPort::id)
                                .ok_or_else(|| anyhow!("MIDI output changed"))?;
                            outputs = Some((output()?, choice));
                            writer
                                .connect(&port, OUT)
                                .map_err(|_| anyhow!("MIDI output could not be opened"))?
                        }
                        #[cfg(not(target_os = "windows"))]
                        Port::Virtual => writer
                            .create_virtual(OUT)
                            .map_err(|_| anyhow!("Virtual MIDI output unavailable"))?,
                        #[cfg(target_os = "windows")]
                        Port::Virtual => {
                            anyhow::bail!("Virtual MIDI output unavailable on this platform")
                        }
                    };
                    Some(port)
                }
            };
            let session = Self {
                _input: connection,
                output: writer,
                inputs,
                outputs,
                overflow,
                queue,
            };
            ensure!(session.current(), "MIDI ports changed while opening");
            Ok(session)
        }

        pub(crate) fn current(&self) -> bool {
            !self.overflow.load(Ordering::Acquire)
                && self
                    .inputs
                    .as_ref()
                    .is_none_or(|(io, port)| resolve(io, port, MidiInputPort::id).is_some())
                && self
                    .outputs
                    .as_ref()
                    .is_none_or(|(io, port)| resolve(io, port, MidiOutputPort::id).is_some())
        }

        pub(crate) fn next(&self) -> Option<([u8; 3], Instant)> {
            self.queue.try_recv().ok()
        }

        pub(crate) fn send(&mut self, cc: &[u8; 3]) -> Result<()> {
            self.output
                .as_mut()
                .ok_or_else(|| anyhow!("No MIDI feedback output"))?
                .send(cc)
                .map_err(|_| anyhow!("MIDI feedback failed"))
        }
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "ios",
    target_os = "windows"
)))]
mod backend {
    use super::*;
    const UNAVAILABLE: &str = "Native MIDI is unavailable on this platform";

    pub fn ports() -> Result<Ports> {
        anyhow::bail!(UNAVAILABLE)
    }

    pub(crate) struct Connection;

    impl Connection {
        pub(crate) fn open(_: Port, _: Option<Port>, _: BTreeSet<Control>) -> Result<Self> {
            anyhow::bail!(UNAVAILABLE)
        }
        pub(crate) fn learn(_: Port) -> Result<Self> {
            anyhow::bail!(UNAVAILABLE)
        }
        pub(crate) fn current(&self) -> bool {
            false
        }
        pub(crate) fn next(&self) -> Option<([u8; 3], Instant)> {
            None
        }
        pub(crate) fn send(&mut self, _: &[u8; 3]) -> Result<()> {
            anyhow::bail!(UNAVAILABLE)
        }
    }
}
