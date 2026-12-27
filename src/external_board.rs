//! Host-driven MMIO bus for the browser simulator. All device state, clocks,
//! input and debug snapshots are owned by the host, outside the processor.
use super::{MemoryAccessError, Word};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Board {
    range: std::ops::Range<Word>,
    shared: Arc<Vec<std::ops::Range<Word>>>,
    pub external_irq: Option<u8>,
    pub waiting: bool,
}

impl Board {
    pub fn new(start: Word, end: Word, hz: Word, _epoch: u64) -> Option<Self> {
        if start >= end || start % 4 != 0 || !(1..=100_000_000).contains(&hz) {
            return None;
        }
        Some(Self {
            range: start..end,
            shared: Default::default(),
            external_irq: None,
            waiting: false,
        })
    }
    pub fn share(&mut self, start: Word, len: Word) -> bool {
        let Some(end) = start.checked_add(len) else {
            return false;
        };
        if start % 4 != 0
            || len == 0
            || len % 4 != 0
            || end > self.range.start
            || self.shared.iter().any(|r| r.start < end && start < r.end)
        {
            return false;
        }
        Arc::make_mut(&mut self.shared).push(start..end);
        true
    }
    pub fn shared(&self, address: Word) -> bool {
        self.shared.iter().any(|r| r.contains(&address))
    }
    pub fn contains(&self, address: Word) -> bool {
        self.range.contains(&address)
    }
    pub fn pending(&self) -> Option<u8> {
        if self.waiting {
            None
        } else {
            self.external_irq
        }
    }
    pub fn peek(&self, address: Word) -> Result<Word, MemoryAccessError> {
        // Never turn a debugger peek into a destructive read on the external bus.
        Err(MemoryAccessError { address })
    }
    pub fn read(&mut self, address: Word) -> Result<Word, MemoryAccessError> {
        Self::external(address, 0, 0)
    }
    pub fn write(&mut self, address: Word, value: Word) -> Result<(), MemoryAccessError> {
        Self::external(address, 1, value).map(|_| ())
    }
    pub(super) fn external(
        address: Word,
        op: Word,
        value: Word,
    ) -> Result<Word, MemoryAccessError> {
        #[link(wasm_import_module = "board")]
        unsafe extern "C" {
            fn transfer(address: Word, op: Word, value: Word) -> f64;
        }
        if address % 4 == 0 || op >= 2 {
            // Synchronous scalar call. The host cannot re-enter the CPU during this transfer.
            let result = unsafe { transfer(address, op, value) };
            if result >= 0.0 {
                return Ok(result as Word);
            }
        }
        Err(MemoryAccessError { address })
    }
}
