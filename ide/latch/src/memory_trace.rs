//! Shared index for Inspect and Memory. Keep the trace's signal IDs instead
//! of materializing a second copy of the RAM for each playback timestamp.
use crate::sim::Trace;
use std::{borrow::Cow, collections::HashMap, fmt::Write};

pub(super) enum Item {
    Signal(usize),
    Array(usize),
}

pub(super) struct Memory {
    pub path: String,
    pub width: usize,
    /// (signal ID, unpacked HDL indices), ordered by the actual index tuple.
    /// An entry's position need not equal its address.
    pub entries: Vec<(usize, Vec<i64>)>,
}

impl Memory {
    pub fn find(&self, indices: &[i64]) -> Option<usize> {
        self.entries
            .binary_search_by(|(_, addr)| addr.as_slice().cmp(indices))
            .ok()
    }

    pub fn address(&self, pos: usize) -> String {
        let indices = &self.entries[pos].1;
        if let [index] = indices.as_slice() {
            let sign = if *index < 0 { "-" } else { "" };
            return format!("{sign}{:#x}", index.unsigned_abs());
        }
        let mut address = String::new();
        for index in indices {
            let _ = write!(address, "[{index}]");
        }
        address
    }

    /// MSB first, as in VCD. Preserve X, Z and values wider than a host word.
    pub fn bits<'a>(&self, trace: &'a Trace, pos: usize, now: u64) -> Cow<'a, str> {
        let signal = &trace.signals[self.entries[pos].0];
        let value = signal.value_at(now);
        // A signal without a sample yet returns just "x".
        if value.len() == self.width {
            Cow::Borrowed(value)
        } else {
            Cow::Owned("x".repeat(self.width))
        }
    }
}

// Only unpacked elements end in an integer index. Packed ranges and scopes
// like alu[3].sum are still ordinary signals.
fn element(path: &str) -> Option<(&str, Vec<i64>)> {
    let mut base = path;
    let mut indices = Vec::new();
    while let Some((prefix, index)) = base.strip_suffix(']').and_then(|v| v.rsplit_once('[')) {
        let Ok(index) = index.parse::<i64>() else {
            break;
        };
        indices.push(index);
        base = prefix;
    }
    indices.reverse();
    (!indices.is_empty() && !base.is_empty()).then_some((base, indices))
}

/// Return the memories plus the interleaved scalar/array order used by Inspect.
pub(super) fn index(trace: &Trace) -> (Vec<Memory>, Vec<Item>) {
    let mut groups = HashMap::new();
    let mut memories = vec![];
    let mut items = vec![];
    for (i, signal) in trace.signals.iter().enumerate() {
        let Some((base, indices)) = element(&signal.path) else {
            items.push(Item::Signal(i));
            continue;
        };
        let slot = *groups.entry(base).or_insert_with(|| {
            let slot = memories.len();
            memories.push(Memory {
                path: base.to_owned(),
                width: signal.width,
                entries: vec![],
            });
            items.push(Item::Array(slot));
            slot
        });
        let memory = &mut memories[slot];
        // An imported trace can use arbitrary names. Don't silently pad a
        // mismatched signal into a word or mix different array dimensions.
        if memory.width != signal.width
            || memory
                .entries
                .first()
                .is_some_and(|(_, a)| a.len() != indices.len())
        {
            items.push(Item::Signal(i));
        } else {
            memory.entries.push((i, indices));
        }
    }
    for memory in &mut memories {
        memory.entries.sort_by(|a, b| a.1.cmp(&b.1));
    }
    (memories, items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::Signal;

    #[test]
    fn indices_accept_nested_arrays_but_not_bit_ranges_or_module_scopes() {
        assert_eq!(
            element("tb.s.mem[9][-12]"),
            Some(("tb.s.mem", vec![9, -12]))
        );
        assert_eq!(element("tb.u[2].sig"), None);
        assert_eq!(element("tb.bus[31:0]"), None);
    }

    #[test]
    fn addresses_follow_hdl_indices_even_when_sparse_signed_or_nested() {
        let trace = Trace {
            signals: [
                "tb.a.store[19]",
                "tb.b.store[3][-1]",
                "tb.a.store[-3]",
                "tb.a.store[2]",
                "tb.b.store[2][5]",
                "tb.b.store[3][0]",
            ]
            .map(|path| Signal {
                path: path.into(),
                width: 16,
                ..Default::default()
            })
            .into(),
            ..Default::default()
        };
        let (memories, _) = index(&trace);
        assert_eq!(memories.len(), 2);
        let a = &memories[0];
        assert_eq!(a.path, "tb.a.store");
        assert_eq!(a.address(0), "-0x3");
        assert_eq!(a.address(2), "0x13");
        assert_eq!(a.find(&[0]), None);
        assert_eq!(a.find(&[2]), Some(1));
        let b = &memories[1];
        assert_eq!(b.find(&[3, -1]), Some(1));
        assert_eq!(b.address(1), "[3][-1]");
        assert_eq!(b.entries[1].0, 1);
    }

    #[test]
    fn cursor_uses_full_width_samples_including_unknowns_and_high_impedance() {
        let initial = "x01z".repeat(20);
        let trace = Trace {
            signals: vec![Signal {
                path: "top.ram[10]".into(),
                width: 80,
                changes: vec![(5, initial.clone()), (15, "1".repeat(80))],
                ..Default::default()
            }],
            ..Default::default()
        };
        let (memories, _) = index(&trace);
        let ram = &memories[0];
        assert_eq!(ram.bits(&trace, 0, 0), "x".repeat(80));
        assert_eq!(ram.bits(&trace, 0, 5), initial);
        assert_eq!(ram.bits(&trace, 0, 15), "1".repeat(80));
        assert_eq!(ram.bits(&trace, 0, 14), initial);
    }
}
