//! Shared memory between the process that has the audio and one plugin chain.
use crate::model::{MAX_BLOCK, MAX_CHAIN_CHANNELS};
use serde::{Deserialize, Serialize};
use std::{io, time::Duration};

/// Everything the audio side needs to attach.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkInfo {
    /// Mapping name on Windows, directory with the mapped file elsewhere.
    pub name: String,
    pub sample_rate: u32,
    pub max_block: u32,
    pub channels: u16,
}

/// Outcome of a block handed to a chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    Ready,
    Pending,
    /// The chain stopped, failed or returned something unusable.
    Failed,
}

/// Audio side of one chain. Blocks come back in the order they were sent.
pub struct ChainClient {
    info: LinkInfo,
}

#[allow(unused_variables)]
impl ChainClient {
    /// May block and allocate; not for the audio thread.
    pub fn attach(info: &LinkInfo) -> io::Result<Self> {
        debug_assert!(MAX_BLOCK > 0 && MAX_CHAIN_CHANNELS > 0);
        Err(io::Error::other("not built yet"))
    }
    pub fn info(&self) -> &LinkInfo {
        &self.info
    }
    /// Never blocks. Returns the block's number, or `None` when all places
    /// are in use. `reset` clears the plugins' audio before this block.
    pub fn submit(&mut self, inputs: &[&[f32]], frames: usize, reset: bool) -> Option<u64> {
        None
    }
    /// Never blocks. Copies block `number` out when it is done.
    pub fn collect(&mut self, number: u64, outputs: &mut [&mut [f32]]) -> Block {
        Block::Failed
    }
    /// Waits up to `limit`; not for the audio thread.
    pub fn wait(&mut self, number: u64, outputs: &mut [&mut [f32]], limit: Duration) -> Block {
        Block::Failed
    }
    /// Delay of the whole chain in samples, as last reported.
    pub fn latency(&self) -> u32 {
        0
    }
    /// The host process lives and its audio thread answers.
    pub fn alive(&self) -> bool {
        false
    }
}
