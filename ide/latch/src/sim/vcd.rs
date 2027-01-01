use super::{Signal, TRACE_LIMIT, Trace, clock, io_err};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::Read,
    path::Path,
    sync::Arc,
};

pub(super) fn read(path: &Path, coverage: &str) -> Result<Trace, String> {
    let mut bytes = vec![];
    File::open(path)
        .map_err(|e| format!("Cannot open {}: {e}", path.display()))?
        .take(TRACE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(io_err)?;
    if bytes.len() as u64 > TRACE_LIMIT {
        return Err("Trace exceeds 64 MiB. Reduce the cycle count.".into());
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| "Expected a text VCD trace.")?;
    let mut trace = parse(text, coverage)?;
    trace.vcd = if coverage.is_empty() {
        Arc::from(bytes)
    } else {
        Arc::from(export(text))
    };
    Ok(trace)
}

/// Only our runner's Verilator VCD is rewritten, never an imported trace.
/// Strip the 32-bit branch counters so other waveform viewers see real nets.
fn export(text: &str) -> Vec<u8> {
    let mut output = Vec::with_capacity(text.len());
    let mut ids = HashSet::new();
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("$var ") && trimmed.contains(" vlCoverageLineTrace_") {
            if let Some(id) = trimmed.split_whitespace().nth(3) {
                ids.insert(id);
            }
            continue;
        }
        if trimmed.starts_with('b')
            && trimmed
                .split_once(' ')
                .is_some_and(|(_, id)| ids.contains(id.trim()))
        {
            continue;
        }
        output.extend_from_slice(line.as_bytes());
    }
    output
}

fn scale(unit: &str) -> Result<u64, String> {
    let i = unit.find(|c: char| !c.is_ascii_digit()).unwrap_or(0);
    let count = unit[..i].parse::<u64>().unwrap_or(1);
    let factor = match &unit[i..] {
        "fs" => 1,
        "ps" => 1_000,
        "ns" => 1_000_000,
        "us" => 1_000_000_000,
        "ms" => 1_000_000_000_000,
        "s" => 1_000_000_000_000_000,
        _ => return Err(format!("Unknown VCD timescale {unit}")),
    };
    count
        .checked_mul(factor)
        .filter(|f| *f > 0)
        .ok_or("Invalid VCD timescale.".into())
}

/// Parse VCD directives and value changes by tokens so headers and
/// timescales can be split over lines. Retain all aliases under the DUT.
pub(super) fn parse(text: &str, coverage: &str) -> Result<Trace, String> {
    let mut trace = Trace::default();
    let mut tick_fs = 1_000_000;
    let mut words = text.split_whitespace();
    let mut scopes = Vec::<&str>::new();
    let mut ids = HashMap::<&str, Vec<usize>>::new();
    let mut width_total = 0usize;
    let mut t = 0;
    let mut sub_ns = false;
    let mut cost = 0usize;
    while let Some(token) = words.next() {
        match token {
            "$scope" | "$var" | "$timescale" | "$upscope" => {
                let fields = words
                    .by_ref()
                    .take_while(|&s| s != "$end")
                    .take(64)
                    .collect::<Vec<_>>();
                match (token, fields.as_slice()) {
                    ("$scope", [_, name, ..]) if scopes.len() < 64 => {
                        scopes.push(name);
                    }
                    ("$upscope", _) => {
                        scopes.pop();
                    }
                    ("$timescale", _) => {
                        tick_fs = scale(&fields.concat())?;
                    }
                    ("$var", [ty, bits, id, name, ..]) => {
                        if scopes.first() == Some(&"$rootio")
                            || matches!(*ty, "real" | "realtime" | "string")
                        {
                            continue;
                        }
                        let width = bits.parse::<usize>().map_err(|_| "Invalid VCD width.")?;
                        if !(1..=65_536).contains(&width) {
                            return Err("Unsupported VCD signal width.".into());
                        }
                        width_total += width;
                        if trace.signals.len() >= 8192 || width_total > 8_000_000 {
                            return Err("Trace contains too many signals.".into());
                        }
                        if let Some(top) = scopes.first()
                            && trace.top.is_empty()
                        {
                            trace.top = top.to_string();
                        }
                        let name = name.trim_start_matches('\\');
                        let path = if scopes.is_empty() {
                            name.to_owned()
                        } else {
                            format!("{}.{name}", scopes.join("."))
                        };
                        if path.len() > 4096 {
                            return Err("VCD signal path is too long.".into());
                        }
                        ids.entry(id).or_default().push(trace.signals.len());
                        trace.signals.push(Signal {
                            name: name.into(),
                            path,
                            width,
                            changes: vec![],
                        });
                    }
                    _ => return Err("Malformed VCD header.".into()),
                }
            }
            "$dumpvars" | "$dumpall" | "$dumpoff" | "$dumpon" | "$end" => {}
            _ if token.starts_with('$') => {
                words.find(|&s| s == "$end");
            }
            _ if token.starts_with('#') => {
                let tick = token[1..]
                    .parse::<u64>()
                    .map_err(|_| "Invalid VCD timestamp.")?;
                let fs = tick as u128 * tick_fs as u128;
                sub_ns |= !fs.is_multiple_of(1_000_000);
                let next =
                    u64::try_from(fs / 1_000_000).map_err(|_| "VCD timestamp is too large.")?;
                if next < t || next > i64::MAX as u64 {
                    return Err("VCD timestamps must increase within the timeline range.".into());
                }
                t = next;
            }
            _ => {
                let (bits, id) = match token.as_bytes()[0] {
                    b'b' | b'B' => (&token[1..], words.next().ok_or("Incomplete VCD vector.")?),
                    b'0' | b'1' | b'x' | b'X' | b'z' | b'Z' => (&token[..1], &token[1..]),
                    b'r' | b'R' | b's' | b'S' => {
                        words.next();
                        continue;
                    }
                    _ => continue,
                };
                let Some(indices) = ids.get(id) else {
                    continue;
                };
                if bits.is_empty()
                    || !bits
                        .bytes()
                        .all(|c| matches!(c, b'0' | b'1' | b'x' | b'X' | b'z' | b'Z'))
                {
                    return Err("Invalid VCD bit value.".into());
                }
                for &index in indices {
                    let signal = &mut trace.signals[index];
                    cost += signal.width + 64;
                    if cost > 128 * 1024 * 1024 {
                        return Err(
                            "Trace contains too many transitions. Reduce the cycle count.".into(),
                        );
                    }
                    let bits = &bits[bits.len().saturating_sub(signal.width)..];
                    let mut value = String::with_capacity(signal.width);
                    let pad = match bits.as_bytes()[0] {
                        b'x' | b'X' => 'x',
                        b'z' | b'Z' => 'z',
                        _ => '0',
                    };
                    value.extend(std::iter::repeat_n(pad, signal.width - bits.len()));
                    value.push_str(bits);
                    value.make_ascii_lowercase();
                    if signal
                        .changes
                        .last()
                        .is_some_and(|(timestamp, _)| *timestamp == t)
                    {
                        signal.changes.pop();
                    }
                    if signal.changes.last().is_none_or(|(_, last)| last != &value) {
                        signal.changes.push((t, value));
                    }
                }
            }
        }
    }
    trace.duration_ns = t;
    line_hits(&mut trace, coverage);
    if trace.signals.is_empty() {
        return Err("No digital signals found. Check the top module and trace settings.".into());
    }
    if sub_ns {
        trace.log.push_str("Timeline shows the final value within each nanosecond. Export VCD for full time resolution.\n");
    }
    for signal in &mut trace.signals {
        if signal.changes.first().is_none_or(|(t, _)| *t > 0) {
            signal.changes.insert(0, (0, "x".repeat(signal.width)));
        }
    }
    if let Some(clk) = trace
        .signals
        .iter()
        .find(|s| s.width == 1 && clock(&s.name))
    {
        trace.edges = clk
            .changes
            .iter()
            .filter_map(|(t, bits)| (bits == "1").then_some(*t))
            .collect();
    }
    if trace.edges.is_empty() {
        trace.edges = trace
            .signals
            .iter()
            .flat_map(|s| s.changes.iter().map(|c| c.0))
            .filter(|&t| t > 0)
            .collect();
        trace.edges.sort_unstable();
        trace.edges.dedup();
    }
    Ok(trace)
}

/// Join the source ranges in Verilator's coverage metadata to the
/// corresponding --trace-coverage counters, then hide those internal nets.
fn line_hits(trace: &mut Trace, coverage: &str) {
    let mut counters = HashMap::<String, Vec<u64>>::new();
    trace.signals.retain(|s| {
        let Some(name) = s.name.strip_prefix("vlCoverageLineTrace_") else {
            return true;
        };
        let bucket = counters.entry(name.to_owned()).or_default();
        bucket.extend(
            s.changes
                .iter()
                .filter_map(|(t, b)| b.contains('1').then_some(*t)),
        );
        false
    });
    let mut slots = 0usize;
    for record in coverage.lines() {
        let fields = record
            .split('\x01')
            .filter_map(|f| f.split_once('\x02'))
            .collect::<HashMap<_, _>>();
        let (Some(&file), Some(&line), Some(&kind), Some(&ranges)) = (
            fields.get("f"),
            fields.get("l"),
            fields.get("o"),
            fields.get("S"),
        ) else {
            continue;
        };
        let file = Path::new(file);
        let Some(stem) = file.file_stem().and_then(|p| p.to_str()) else {
            continue;
        };
        let Some(times) = counters.get(&format!("{stem}__{line}_{kind}")) else {
            continue;
        };
        for r in ranges.split(',') {
            let (a, b) = r.split_once('-').unwrap_or((r, r));
            let (Ok(a), Ok(b)) = (a.parse::<usize>(), b.parse::<usize>()) else {
                continue;
            };
            for number in a..=b {
                slots += 1 + times.len();
                if slots > 2_000_000 {
                    trace.log.push_str("Large trace: partial line coverage.\n");
                    break;
                }
                trace
                    .hits
                    .entry((file.to_owned(), number))
                    .or_default()
                    .extend(times);
            }
        }
        if slots > 2_000_000 {
            break;
        }
    }
    for times in trace.hits.values_mut() {
        times.sort_unstable();
        times.dedup();
    }
}
