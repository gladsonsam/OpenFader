//! A native callback only copies messages into a queue of limited length.

use super::{Message, Port, Ports};
use anyhow::Result;

pub use backend::{ports, Connection};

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
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    const IN: &str = "OpenFader Control";
    const OUT: &str = "OpenFader Feedback";

    /// The last ones count, so the oldest go when the app does not keep up.
    const MOST: usize = 1024;

    fn input() -> Result<MidiInput> {
        MidiInput::new(IN).map_err(|_| anyhow!("MIDI input unavailable"))
    }

    fn output() -> Result<MidiOutput> {
        MidiOutput::new(OUT).map_err(|_| anyhow!("MIDI output unavailable"))
    }

    /// Linux puts the ID behind the name. It is another one when the device was
    /// plugged in again, and the name is what finds it then.
    fn name<T: MidiIO>(io: &T, port: &T::Port, id: &str) -> Option<String> {
        let name = io.port_name(port).ok()?;
        Some(match name.strip_suffix(id) {
            Some(rest) if rest.ends_with(' ') => rest.trim_end().to_string(),
            _ => name,
        })
    }

    fn list<T: MidiIO>(io: &T, id: fn(&T::Port) -> String) -> Vec<Port> {
        io.ports()
            .into_iter()
            .filter_map(|p| {
                let id = id(&p);
                let name = name(io, &p, &id)?;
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
            && self::name(io, &port, id).as_ref() == Some(name))
        .then_some(port)
    }

    pub struct Connection {
        _input: MidiInputConnection<()>,
        output: Option<MidiOutputConnection>,
        inputs: Option<(MidiInput, Port)>,
        outputs: Option<(MidiOutput, Port)>,
        queue: Arc<Mutex<VecDeque<Message>>>,
    }

    impl Connection {
        /// A stale port id or name is an error and never opens another port.
        pub fn open(source: Port, destination: Option<Port>) -> Result<Self> {
            let queue = Arc::new(Mutex::new(VecDeque::new()));
            let received = Arc::clone(&queue);
            let receive = move |_: u64, data: &[u8], _: &mut ()| {
                let Some(message) = crate::midi::message(data) else {
                    return;
                };
                if let Ok(mut queue) = received.lock() {
                    if queue.len() >= MOST {
                        queue.pop_front();
                    }
                    queue.push_back(message);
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
                queue,
            };
            ensure!(session.current(), "MIDI ports changed while opening");
            Ok(session)
        }

        /// Whether both ports are still there.
        pub fn current(&self) -> bool {
            self.inputs
                .as_ref()
                .is_none_or(|(io, port)| resolve(io, port, MidiInputPort::id).is_some())
                && self
                    .outputs
                    .as_ref()
                    .is_none_or(|(io, port)| resolve(io, port, MidiOutputPort::id).is_some())
        }

        /// What came in since the last time, in order.
        pub fn take(&self) -> Vec<Message> {
            self.queue
                .lock()
                .map(|mut queue| queue.drain(..).collect())
                .unwrap_or_default()
        }

        pub fn send(&mut self, message: &Message) -> Result<()> {
            self.output
                .as_mut()
                .ok_or_else(|| anyhow!("No MIDI feedback output"))?
                .send(message)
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

    pub struct Connection;

    impl Connection {
        pub fn open(_: Port, _: Option<Port>) -> Result<Self> {
            anyhow::bail!(UNAVAILABLE)
        }
        pub fn current(&self) -> bool {
            false
        }
        pub fn take(&self) -> Vec<Message> {
            Vec::new()
        }
        pub fn send(&mut self, _: &Message) -> Result<()> {
            anyhow::bail!(UNAVAILABLE)
        }
    }
}
