//! Numeric results from Yosys and nextpnr. Keep mapped cell counts separate
//! from placed resource counts, which can have different packing rules.
use std::path::PathBuf;
mod parse;
mod view;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Default)]
pub(super) struct Report {
    stats: Option<Stats>,
    sources: Vec<(Source, usize)>,
    ports: Vec<(String, String, usize, Option<Source>)>,
    resources: Vec<Resource>,
    clocks: Vec<Clock>,
    incomplete_clocks: bool,
    paths: Vec<CriticalPath>,
    issues: Vec<Issue>,
    target: f64,
    routed: bool,
    failed: bool,
}

#[derive(Clone, Debug)]
struct Stats {
    cells: u64,
    wires: u64,
    wire_bits: u64,
    ports: u64,
    port_bits: u64,
    primitives: Vec<(String, u64)>,
}

#[derive(Clone, Debug)]
struct Resource {
    name: String,
    used: u64,
    available: u64,
}

impl Resource {
    fn ratio(&self) -> Option<f64> {
        (self.available > 0).then(|| self.used as f64 / self.available as f64)
    }
}

#[derive(Clone, Debug)]
struct Clock {
    name: String,
    target: f64,
    achieved: f64,
    opposite_edges: bool,
}

impl Clock {
    fn window(&self) -> f64 {
        if self.opposite_edges { 500. } else { 1000. }
    }
    fn budget(&self) -> f64 {
        self.window() / self.target
    }
    fn slack(&self) -> f64 {
        self.budget() - self.window() / self.achieved
    }
}

#[derive(Clone, Debug)]
struct CriticalPath {
    from: String,
    to: String,
    stages: Vec<Stage>,
    slack: Option<f64>,
}

impl CriticalPath {
    fn total(&self) -> f64 {
        self.stages.iter().map(|s| s.delay).sum()
    }
    fn routing(&self) -> f64 {
        self.stages
            .iter()
            .filter(|s| s.kind == "routing")
            .map(|s| s.delay)
            .sum()
    }
    fn max_stage(&self) -> Option<&Stage> {
        self.stages
            .iter()
            .max_by(|a, b| a.delay.total_cmp(&b.delay))
    }
}

#[derive(Clone, Debug)]
struct Stage {
    from: String,
    to: String,
    kind: String,
    net: String,
    delay: f64,
    source: Option<Source>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Source {
    file: PathBuf,
    line: usize,
}

#[derive(Clone, Debug)]
struct Issue {
    stage: &'static str,
    error: bool,
    message: String,
    source: Option<Source>,
}

impl Report {
    pub(crate) fn aborted(message: String) -> Self {
        Self {
            failed: true,
            issues: vec![Issue {
                stage: "Build",
                error: true,
                message,
                source: None,
            }],
            ..Self::default()
        }
    }

    pub(crate) fn issue_count(&self) -> usize {
        self.issues.len()
    }

    pub(crate) fn issue_counts(&self) -> (usize, usize) {
        // Reports are sorted errors-first when built and after each pack.
        let errors = self.issues.partition_point(|i| i.error);
        (errors, self.issues.len() - errors)
    }

    /// Only clock-to-clock constraints participate. An asynchronous design
    /// with no reported clock cannot pass or fail a frequency requirement.
    pub(super) fn timing_met(&self) -> Option<bool> {
        if self.clocks.is_empty() {
            return None;
        }
        let meets = self.clocks.iter().all(|c| c.achieved >= c.target);
        (!meets || self.routed && !self.incomplete_clocks).then_some(meets)
    }
    pub(super) fn summary(&self) -> String {
        if self.failed && self.timing_met() != Some(false) {
            let stage = self
                .issues
                .iter()
                .find(|i| i.error)
                .map(|i| i.stage)
                .unwrap_or("Build");
            return format!("{stage} failed");
        }
        if self.incomplete_clocks && self.timing_met().is_none() {
            return "Incomplete timing".into();
        }
        if let Some(c) = self.clocks.first() {
            return format!("{:.1} MHz · {:+.2} ns", c.achieved, c.slack());
        }
        if self.routed {
            return "Routed · No timed clock".into();
        }
        if let Some(stats) = &self.stats {
            return format!("{} cells", stats.cells);
        }
        "No report".into()
    }
}
