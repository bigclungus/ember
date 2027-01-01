//! Desktop chat checks use frozen editor buffers, never model-supplied disk
//! paths. Staging isolates edits and cache entries. It is NOT a sandbox:
//! Verilator can access local files, and a model can execute native code.
use crate::{Latch, project, sim};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub struct Target {
    pub active: bool,
    top: String,
    cycles: usize,
    drives: Vec<sim::Drive>,
}

impl Latch {
    pub fn check_target(&self, active: bool) -> Target {
        Target {
            active,
            top: self.top.clone(),
            cycles: self.cycles,
            drives: self.drives.clone(),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Lint,
    Simulate,
    Test,
}

pub struct Plan {
    action: Action,
    files: Vec<(PathBuf, String)>,
    top: String,
    cycles: usize,
    drives: Vec<sim::Drive>,
}

impl Plan {
    /// Resolve the exact files and top before asking the user for approval.
    /// This stage neither runs tools nor reads the filesystem.
    pub fn new<'a>(
        action: Action,
        source: &str,
        target: &Target,
        snapshot: impl Iterator<Item = (&'a str, &'a str)>,
    ) -> Result<Self> {
        let mut files = vec![];
        let mut bytes = 0;
        for (path, code) in snapshot {
            ensure!(
                project::allowed(Path::new(path))
                    && !path.contains(['\\', ':'])
                    && !path.chars().any(char::is_control)
                    && path
                        .split('/')
                        .all(|s| !s.is_empty() && !s.starts_with('.')),
                "Invalid RTL snapshot path"
            );
            bytes += code.len();
            ensure!(
                files.len() < 300 && code.len() <= 4 * 1024 * 1024 && bytes <= 16 * 1024 * 1024,
                "RTL checks support up to 300 files, 4 MiB per file and 16 MiB total."
            );
            files.push((PathBuf::from(path), code.to_owned()));
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        let (path, explicit) = if files.iter().any(|(p, _)| p == Path::new(source)) {
            (source, None)
        } else {
            source
                .rsplit_once('#')
                .map_or((source, None), |(path, name)| (path, Some(name)))
        };
        let selected = Path::new(path);
        ensure!(
            path.is_empty() || files.iter().any(|(p, _)| p == selected),
            "Choose a workspace RTL path, for example rtl/top.sv or rtl/core.sv#cpu."
        );
        // A header is not a translation unit. Use the selected design for it.
        let applies = |p: &Path| !project::is_source(selected) || p == selected;
        let names: Vec<String> = if action == Action::Test {
            sim::benches(&files)
                .into_iter()
                .filter(|b| applies(&b.path))
                .map(|b| b.top)
                .collect()
        } else {
            files
                .iter()
                .filter(|(p, _)| project::is_source(p) && applies(p))
                .flat_map(|(_, s)| sim::module_lines(s).into_iter().map(|(name, _)| name))
                .collect()
        };
        let stem = selected.file_stem().and_then(|s| s.to_str());
        let top = if let Some(name) = explicit {
            names.iter().find(|n| n.as_str() == name)
        } else if names.len() == 1 {
            names.first()
        } else {
            names
                .iter()
                .find(|n| **n == target.top)
                .or_else(|| names.iter().find(|n| Some(n.as_str()) == stem))
        }
        .with_context(|| {
            let kind = if action == Action::Test {
                "testbench"
            } else {
                "module"
            };
            let options = names
                .iter()
                .take(20)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            format!("Select a declared {kind} with source path.sv#name. Candidates: {options}")
        })?;
        ensure!(top.len() <= 128, "RTL module name too long");
        Ok(Self {
            action,
            files,
            top: top.clone(),
            cycles: if target.cycles == 0 {
                20
            } else {
                target.cycles.min(10_000)
            },
            drives: if *top == target.top {
                target.drives.clone()
            } else {
                vec![]
            },
        })
    }

    pub fn warning(&self) -> String {
        let action = match self.action {
            Action::Lint => "Lint",
            Action::Simulate => "Build and simulate",
            Action::Test => "Run testbench",
        };
        format!(
            "{action} {} with Verilator using {} workspace files, including unsaved, agent and collaborator edits. Only allow trusted HDL. Tools and generated code run with your permissions and can access local files. Diagnostics and program output go to the chat model.",
            self.top,
            self.files.len()
        )
    }

    /// Call only after explicit local confirmation for this one plan.
    pub fn run_confirmed(self, cancelled: &AtomicBool) -> Result<String> {
        ensure!(!cancelled.load(Ordering::Relaxed), "Cancelled");
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let mut files = vec![];
        for (path, text) in self.files {
            let dest = root.join(path);
            fs::create_dir_all(dest.parent().unwrap())?;
            fs::write(&dest, text)?;
            files.push(dest);
        }
        let request = sim::Request {
            root: Some(root.clone()),
            files,
            top: self.top.clone(),
            cycles: self.cycles,
            drives: self.drives,
        };
        let clean = |s: String| {
            s.replace(
                &format!("{}{}", root.display(), std::path::MAIN_SEPARATOR),
                "",
            )
        };
        let top = self.top;
        let cancel = Some(cancelled);
        match self.action {
            Action::Lint => {
                let log = sim::lint_checked(&request, cancel)
                    .map_err(|e| anyhow::Error::msg(clean(e)))?;
                Ok(format!("Linted {top} with Verilator\n{}", clean(log)))
            }
            Action::Simulate => {
                let trace = sim::simulate(request, None, None, cancel)
                    .map_err(|e| anyhow::Error::msg(clean(e)))?
                    .context("No waveform generated")?;
                Ok(format!(
                    "Finished Verilator simulation of {top}, {} ns, {} signals, {} steps\n{}",
                    trace.duration_ns,
                    trace.signals.len(),
                    trace.edges.len(),
                    clean(trace.log)
                ))
            }
            Action::Test => {
                let result = sim::test_checked(request, cancel);
                let detail = format!(
                    "{top} · {} passed, {} failed, {} unreached\n{}",
                    result.passed,
                    result.failed,
                    result.untested,
                    clean(result.log)
                );
                if result.verdict != sim::Verdict::Pass {
                    bail!("Verilator test {:?} · {detail}", result.verdict);
                }
                Ok(format!("Passed Verilator test {detail}"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_snapshot_top_and_rejects_ambiguous_or_missing_sources() {
        let pair = ("rtl/pair.sv", "module a; endmodule\nmodule b; endmodule");
        let default = Target::default();
        let plan = |source| Plan::new(Action::Lint, source, &default, [pair].into_iter());
        assert!(plan("rtl/pair.sv").is_err());
        assert!(plan("rtl/pair.sv#missing").is_err());
        assert!(plan("rtl/missing.sv#a").is_err());
        assert_eq!(plan("rtl/pair.sv#b").unwrap().top, "b");
        let selected = Target {
            top: "a".into(),
            cycles: 48,
            ..Target::default()
        };
        let chosen = Plan::new(Action::Simulate, "", &selected, [pair].into_iter()).unwrap();
        assert_eq!(chosen.top, "a");
        assert_eq!(chosen.cycles, 48);
        for bad in [
            "../pair.sv",
            "/tmp/pair.sv",
            "dir/../pair.sv",
            "C:/pair.sv",
            "dir\\pair.sv",
            "fake.mbr",
        ] {
            assert!(Plan::new(Action::Lint, "", &selected, [(bad, pair.1)].into_iter()).is_err());
        }
        let large = " ".repeat(4 * 1024 * 1024 + 1);
        assert!(
            Plan::new(
                Action::Lint,
                "",
                &selected,
                [("a.sv", large.as_str())].into_iter()
            )
            .is_err()
        );
        let stopped = chosen.run_confirmed(&AtomicBool::new(true)).unwrap_err();
        assert_eq!(stopped.to_string(), "Cancelled");
    }

    #[test]
    fn checks_nested_verilog_and_systemverilog_from_buffers() {
        let inputs = [
            (
                "rtl/flag.v",
                "`include \"def.svh\"\nmodule flag(output wire value); assign value = `ONE; endmodule",
            ),
            ("rtl/def.svh", "`define ONE 1'b1\n"),
            (
                "tb/check.sv",
                "module bench; wire v; flag dut(v); initial begin #1; assert(v); $finish; end endmodule",
            ),
        ];
        let plan = |action, source| {
            Plan::new(action, source, &Target::default(), inputs.into_iter()).unwrap()
        };
        let bench = plan(Action::Test, "tb/check.sv");
        assert_eq!(bench.top, "bench");
        assert!(bench.warning().contains("3 workspace files"));
        if sim::available().is_none() {
            return;
        }
        let run = |plan: Plan| plan.run_confirmed(&AtomicBool::new(false)).unwrap();
        assert!(run(plan(Action::Lint, "rtl/flag.v")).starts_with("Linted flag"));
        assert!(
            run(plan(Action::Simulate, "rtl/flag.v"))
                .starts_with("Finished Verilator simulation of flag")
        );
        assert!(run(bench).starts_with("Passed Verilator test bench · 1 passed"));
    }
}
