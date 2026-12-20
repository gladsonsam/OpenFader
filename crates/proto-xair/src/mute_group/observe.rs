use super::*;

pub(super) fn binary(msg: &OscMessage) -> Option<bool> {
    let [arg] = msg.args.as_slice() else {
        return None;
    };
    groups::master(arg)
}

pub(super) fn flags<const N: usize>(msg: &OscMessage) -> Option<[bool; N]> {
    if msg.args.len() != N {
        return None;
    }
    let mut output = [false; N];
    for (arg, flag) in msg.args.iter().zip(&mut output) {
        *flag = groups::master(arg)?;
    }
    Some(output)
}

impl<const N: usize> Sample<[bool; N]> {
    /// A single leaf confirms only that switch. Other positions keep
    /// the original bank timestamp until a complete fresh reply.
    fn leaf(&mut self, parsed: Option<(usize, bool)>) -> bool {
        let Some((index, value)) = parsed.filter(|(i, _)| *i < N) else {
            self.0 = None;
            return true;
        };
        if let Some((array, _)) = &mut self.0 {
            let previous = std::mem::replace(&mut array[index], value);
            previous != value
        } else {
            false
        }
    }
}

impl Cache {
    pub(super) fn update(&mut self, msg: &OscMessage, at: Instant) {
        let addr = msg.addr.as_str();
        let changed = match addr {
            BANK => {
                self.full_at = Some(at);
                self.bank.observe(flags(msg), at)
            }
            HARD => self.hard.observe(binary(msg), at),
            POLICY => self.linked_mute.observe(binary(msg), at),
            "/config/linkcfg" => self.linked_mute.observe(flags::<4>(msg).map(|v| v[3]), at),
            assignments::CHANNEL_LINKS => {
                self.channels.observe(assignments::channel_links(msg), at)
            }
            BUS_LINKS => self.buses.observe(flags(msg), at),
            _ if addr.starts_with("/config/chlink/") => {
                self.channels.leaf(assignments::parse_channel_link(msg))
            }
            _ if addr.starts_with("/config/buslink/") => {
                self.buses.leaf(assignments::parse_bus_link(msg))
            }
            _ if addr.starts_with("/config/mute/") => {
                let update = addr
                    .rsplit('/')
                    .next()
                    .filter(|s| s.len() == 1)
                    .and_then(|v| v.parse::<usize>().ok()?.checked_sub(1))
                    .zip(binary(msg));
                self.bank.leaf(update)
            }
            _ => {
                if let Some(strip) = addr.strip_suffix("/grp/mute").and_then(strip_of_root) {
                    self.masks[strip as usize].observe(groups::mask_from_msg(msg).ok(), at)
                } else if let Some(strip) = addr.strip_suffix("/mix/on").and_then(strip_of_root) {
                    let s = strip as usize;
                    let value = binary(msg);
                    let old = std::mem::replace(&mut self.local[s], value);
                    if (value.is_none() || old.is_some() && old != value)
                        && self.hard.fresh() == Some(false)
                    {
                        if let Some(mask) = self.masks[s].fresh() {
                            for (index, edits) in self.group_edits.iter_mut().enumerate() {
                                if mask & (1 << index) != 0 {
                                    *edits = edits.wrapping_add(1);
                                }
                            }
                        }
                    }
                    false
                } else {
                    return;
                }
            }
        };
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
        if addr == BANK {
            self.received.notify_waiters();
        }
    }
}

pub(super) fn clear(c: &mut Cache) {
    let mut reset = Cache::new(c.generation);
    reset.revision = c.revision.wrapping_add(1);
    reset.group_edits = c.group_edits;
    reset.received = c.received.clone();
    reset.pending = c.pending;
    *c = reset;
    c.received.notify_waiters();
}

pub(crate) fn invalidate(cache: &StdMutex<Cache>, generation: u64) {
    let mut c = cache.lock().unwrap();
    if c.generation == generation {
        clear(&mut c);
    }
}

pub(crate) fn record(cache: &StdMutex<Cache>, msg: &OscMessage, at: Instant, generation: u64) {
    let addr = msg.addr.as_str();
    if !addr.starts_with("/config/")
        && addr != HARD
        && !addr.ends_with("/grp/mute")
        && !addr.ends_with("/mix/on")
    {
        return;
    }
    let mut c = cache.lock().unwrap();
    if c.generation == generation {
        c.update(msg, at);
    }
}
