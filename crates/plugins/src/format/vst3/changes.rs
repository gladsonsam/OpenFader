//! Lists the processor and we exchange with every block. Everything is
//! allocated when they are made; only the audio thread uses them.
use std::cell::Cell;
use vst3::{Class, ComWrapper, Steinberg::Vst::*, Steinberg::*};

const POINTS: usize = 16;

/// The values of one parameter in a block, in order of time.
pub struct Queue {
    id: Cell<u32>,
    len: Cell<usize>,
    points: [Cell<(i32, f64)>; POINTS],
}

impl Class for Queue {
    type Interfaces = (IParamValueQueue,);
}

impl Queue {
    fn add(&self, offset: i32, value: f64) -> usize {
        let len = self.len.get();
        if len == POINTS {
            // No room: the last value counts.
            self.points[POINTS - 1].set((self.points[POINTS - 1].get().0.max(offset), value));
            return POINTS - 1;
        }
        let mut at = len;
        while at > 0 && self.points[at - 1].get().0 > offset {
            self.points[at].set(self.points[at - 1].get());
            at -= 1;
        }
        if at > 0 && self.points[at - 1].get().0 == offset {
            // One value per moment. Close the gap made above.
            self.points[at - 1].set((offset, value));
            for i in at..len {
                self.points[i].set(self.points[i + 1].get());
            }
            return at - 1;
        }
        self.points[at].set((offset, value));
        self.len.set(len + 1);
        at
    }

    fn last(&self) -> Option<(u32, f64)> {
        let last = self.len.get().checked_sub(1)?;
        Some((self.id.get(), self.points[last].get().1))
    }
}

// SAFETY of the functions below: pointers from the plugin are null or point to
// a value of the stated type, as the format demands.
impl IParamValueQueueTrait for Queue {
    unsafe fn getParameterId(&self) -> ParamID {
        self.id.get()
    }

    unsafe fn getPointCount(&self) -> i32 {
        self.len.get() as i32
    }

    unsafe fn getPoint(&self, index: i32, offset: *mut i32, value: *mut f64) -> tresult {
        match usize::try_from(index) {
            Ok(i) if i < self.len.get() && !offset.is_null() && !value.is_null() => {
                let point = self.points[i].get();
                // SAFETY: checked for null.
                unsafe {
                    *offset = point.0;
                    *value = point.1;
                }
                kResultOk
            }
            _ => kInvalidArgument,
        }
    }

    unsafe fn addPoint(&self, offset: i32, value: f64, index: *mut i32) -> tresult {
        if !value.is_finite() {
            return kInvalidArgument;
        }
        let at = self.add(offset, value);
        // SAFETY: null or a place for the number.
        if let Some(index) = unsafe { index.as_mut() } {
            *index = at as i32;
        }
        kResultOk
    }
}

pub struct Changes {
    queues: Box<[ComWrapper<Queue>]>,
    used: Cell<usize>,
    /// Finds the queue of an id at once: the round it was entered in and its
    /// place. At least half stays free. Entries of older rounds do not count.
    index: Box<[Cell<(u64, usize)>]>,
    round: Cell<u64>,
}

impl Class for Changes {
    type Interfaces = (IParameterChanges,);
}

impl Changes {
    pub fn new(params: usize) -> ComWrapper<Self> {
        ComWrapper::new(Self {
            queues: (0..params)
                .map(|_| {
                    ComWrapper::new(Queue {
                        id: Cell::new(0),
                        len: Cell::new(0),
                        points: [const { Cell::new((0, 0.0)) }; POINTS],
                    })
                })
                .collect(),
            used: Cell::new(0),
            index: (0..(params * 2).next_power_of_two())
                .map(|_| Cell::new((0, 0)))
                .collect(),
            round: Cell::new(1),
        })
    }

    pub fn clear(&self) {
        self.used.set(0);
        self.round.set(self.round.get() + 1);
    }

    fn queue(&self, id: u32) -> Option<usize> {
        let (used, round) = (self.used.get(), self.round.get());
        let mask = self.index.len() - 1;
        // Ids are often numbers in a row or multiples of something.
        let mixed = u64::from(id).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
        let mut at = mixed as usize & mask;
        loop {
            let (entered, place) = self.index[at].get();
            if entered != round {
                break;
            }
            if self.queues[place].id.get() == id {
                return Some(place);
            }
            at = (at + 1) & mask;
        }
        let queue = self.queues.get(used)?;
        self.index[at].set((round, used));
        queue.id.set(id);
        queue.len.set(0);
        self.used.set(used + 1);
        Some(used)
    }

    pub fn add(&self, id: u32, offset: i32, value: f64) {
        if let Some(queue) = self.queue(id) {
            self.queues[queue].add(offset, value);
        }
    }

    /// The last value of every parameter in the list.
    pub fn last(&self) -> impl Iterator<Item = (u32, f64)> + '_ {
        self.queues[..self.used.get()]
            .iter()
            .filter_map(|q| q.last())
    }

    fn pointer(&self, index: usize) -> *mut IParamValueQueue {
        self.queues[index]
            .as_com_ref::<IParamValueQueue>()
            .map_or(std::ptr::null_mut(), |q| q.as_ptr())
    }
}

impl IParameterChangesTrait for Changes {
    unsafe fn getParameterCount(&self) -> i32 {
        self.used.get() as i32
    }

    unsafe fn getParameterData(&self, index: i32) -> *mut IParamValueQueue {
        match usize::try_from(index) {
            Ok(i) if i < self.used.get() => self.pointer(i),
            _ => std::ptr::null_mut(),
        }
    }

    unsafe fn addParameterData(
        &self,
        id: *const ParamID,
        index: *mut i32,
    ) -> *mut IParamValueQueue {
        // SAFETY: null or an id.
        let Some(queue) = (unsafe { id.as_ref() }).and_then(|&id| self.queue(id)) else {
            return std::ptr::null_mut();
        };
        // SAFETY: null or a place for the number.
        if let Some(index) = unsafe { index.as_mut() } {
            *index = queue as i32;
        }
        self.pointer(queue)
    }
}

/// Notes are neither sent nor kept, but some plugins need the list.
pub struct NoEvents;

impl Class for NoEvents {
    type Interfaces = (IEventList,);
}

impl IEventListTrait for NoEvents {
    unsafe fn getEventCount(&self) -> i32 {
        0
    }
    unsafe fn getEvent(&self, _: i32, _: *mut Event) -> tresult {
        kInvalidArgument
    }
    unsafe fn addEvent(&self, _: *mut Event) -> tresult {
        kResultOk
    }
}
