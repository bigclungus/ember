use super::*;
use crate::hardware::Build;
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::Path,
};

// Skip detailed_net_timings, which may dwarf the actual critical paths.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct Routing {
    utilization: BTreeMap<String, Value>,
    fmax: BTreeMap<String, Value>,
    critical_paths: Vec<Value>,
}

// Read only the identifier-to-source map from the synthesized netlist. Many
// segment reports contain a generated cell with no "sources" of its own.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Netlist {
    modules: HashMap<String, Module>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Module {
    cells: HashMap<String, Origin>,
    netnames: HashMap<String, Origin>,
    ports: BTreeMap<String, Port>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Port {
    direction: String,
    bits: Vec<serde::de::IgnoredAny>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Origin {
    attributes: Attributes,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Attributes {
    src: Option<String>,
}

fn json<T: serde::de::DeserializeOwned>(file: &Path) -> Option<T> {
    if fs::metadata(file).ok()?.len() > 96 * 1024 * 1024 {
        return None;
    }
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

fn source(root: &Path, raw: &str) -> Option<Source> {
    for text in raw.split('|') {
        // Yosys uses path:line.column-line.column, including spaces in paths.
        // Skip tool-internal modules and prefer project files.
        let text = text.trim().trim_matches(['\'', '"', '`', '(', ')']);
        for (i, _) in text.match_indices(':') {
            let nr = &text[i + 1..];
            let n = nr.bytes().take_while(u8::is_ascii_digit).count();
            if n == 0 {
                continue;
            }
            let file = text[..i].trim().trim_matches(['\'', '"', '`', '(', ')']);
            if file.is_empty() || file.contains("/share/yosys/") {
                continue;
            }
            let path = root.join(file);
            if !path.starts_with(root)
                || path
                    .components()
                    .any(|part| part == std::path::Component::ParentDir)
            {
                continue;
            }
            let line = nr[..n].parse().ok()?;
            if line != 0 {
                return Some(Source {
                    file: path.components().collect(),
                    line,
                });
            }
        }
    }
    None
}

fn load_origins(build: &Build, report: &mut Report) -> HashMap<String, Source> {
    let Some(netlist) = json::<Netlist>(&build.path("synth.json")) else {
        return HashMap::new();
    };
    let Some((_, module)) = netlist
        .modules
        .into_iter()
        .find(|(k, _)| k.trim_start_matches('\\') == build.top)
    else {
        return HashMap::new();
    };
    let mut counts = BTreeMap::new();
    let mut origins = HashMap::new();
    for (name, origin) in module.cells {
        if let Some(loc) = origin.attributes.src.and_then(|s| source(&build.root, &s)) {
            *counts.entry(loc.clone()).or_insert(0usize) += 1;
            origins.insert(name, loc);
        }
    }
    report.sources = counts.into_iter().collect();
    report.sources.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    for (name, origin) in module.netnames {
        if let Some(loc) = origin.attributes.src.and_then(|s| source(&build.root, &s)) {
            origins.insert(name, loc);
        }
    }
    report.ports = module
        .ports
        .into_iter()
        .map(|(name, port)| {
            let loc = origins.get(&name).cloned();
            (name, port.direction, port.bits.len(), loc)
        })
        .collect();
    origins
}

pub(super) fn parse_stats(input: &Value, top: &str) -> Option<Stats> {
    let stats = input
        .get("design")
        .filter(|v| v.get("num_cells").is_some())
        .or_else(|| {
            input["modules"]
                .as_object()?
                .iter()
                .find(|(k, _)| k.trim_start_matches('\\') == top)
                .map(|(_, v)| v)
        })?;
    let mut primitives: Vec<(String, u64)> = stats["num_cells_by_type"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.trim_start_matches('\\').to_owned(), v.as_u64()?)))
        .collect();
    primitives.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let count = |name: &str| stats[name].as_u64().unwrap_or_default();
    Some(Stats {
        cells: stats["num_cells"].as_u64()?,
        wires: count("num_wires"),
        wire_bits: count("num_wire_bits"),
        ports: count("num_ports"),
        port_bits: count("num_port_bits"),
        primitives,
    })
}

pub(super) fn event(s: &str) -> (bool, &str) {
    if let Some(name) = s.strip_prefix("negedge ") {
        (true, name)
    } else {
        (false, s.trim_start_matches("posedge "))
    }
}

fn endpoint(value: &Value) -> String {
    let cell = value["cell"].as_str().unwrap_or("?");
    if let Some(port) = value["port"].as_str().filter(|s| !s.is_empty()) {
        format!("{cell}.{port}")
    } else {
        cell.into()
    }
}

fn parse_path(input: &Value, root: &Path, map: &HashMap<String, Source>) -> Option<CriticalPath> {
    let from = input["from"].as_str()?.to_owned();
    let to = input["to"].as_str()?.to_owned();
    let mut stages = vec![];
    for step in input["path"].as_array()? {
        let net = step["net"].as_str().unwrap_or_default();
        let src = step["sources"]
            .as_array()
            .and_then(|list| list.iter().find_map(|v| source(root, v.as_str()?)))
            .or_else(|| map.get(net).cloned())
            .or_else(|| map.get(step["to"]["cell"].as_str()?).cloned())
            .or_else(|| map.get(step["from"]["cell"].as_str()?).cloned());
        stages.push(Stage {
            from: endpoint(&step["from"]),
            to: endpoint(&step["to"]),
            kind: step["type"].as_str()?.to_owned(),
            net: net.to_owned(),
            delay: step["delay"].as_f64()?,
            source: src,
        });
    }
    if stages.is_empty() {
        return None;
    }
    Some(CriticalPath {
        from,
        to,
        stages,
        slack: None,
    })
}

pub(super) fn placed_resources(log: &str) -> Vec<Resource> {
    let mut result = vec![];
    let mut parsing = false;
    for line in log.lines() {
        let line = line.strip_prefix("Info:").unwrap_or(line).trim();
        if matches!(line, "Device utilisation:" | "Device utilization:") {
            parsing = true;
            continue;
        }
        if !parsing {
            continue;
        }
        let Some((name, numbers)) = line.split_once(':') else {
            break;
        };
        let Some((used, available)) = numbers.split_once('/') else {
            break;
        };
        let (Ok(used), Some(available)) = (
            used.trim().parse(),
            available
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok()),
        ) else {
            break;
        };
        result.push(Resource {
            name: name.trim().to_owned(),
            used,
            available,
        });
    }
    result
}

fn priority(resource: &Resource) -> (u8, u8) {
    let name = resource.name.as_str();
    let fixed = matches!(name, "VCC" | "GND" | "GSR");
    let group = if resource.used > resource.available && resource.available != 0 {
        0
    } else if fixed {
        3
    } else if resource.used > 0 {
        1
    } else {
        2
    };
    let order = match name {
        "LUT4" => 0,
        "DFF" => 1,
        "ALU" => 2,
        "IOB" => 3,
        "BUFG" => 4,
        "BSRAM" => 5,
        _ => 6,
    };
    (group, order)
}

// Yosys can prefix a diagnostic with an RTL location or an ABC tag.
// Only match severity fields, not "error:" in a warning or command echo.
fn diagnostic(line: &str) -> Option<(bool, &str, &str)> {
    let mut rest = line;
    while let Some((field, tail)) = rest.split_once(':') {
        let kind = field.trim();
        if kind.eq_ignore_ascii_case("info") {
            return None;
        }
        let error = kind.eq_ignore_ascii_case("error")
            || kind.eq_ignore_ascii_case("fatal")
            || kind.eq_ignore_ascii_case("fatal error");
        if error || kind.eq_ignore_ascii_case("warning") {
            let prefix = line[..line.len() - rest.len()]
                .trim_end()
                .trim_end_matches(':');
            return Some((error, prefix, tail.trim()));
        }
        rest = tail.trim_start();
    }
    None
}

fn diagnostic_source(root: &Path, text: &str) -> Option<Source> {
    // CHECK emits "source:" on indented lines. Other passes put the
    // location after "at", "in", or between parentheses in the message.
    for marker in ["source: ", "See ", " at ", "(", " in "] {
        for (offset, _) in text.rmatch_indices(marker) {
            let raw = &text[offset + marker.len()..];
            // The memory lowering pass escapes spaces in its "See" location.
            if marker == "See " && raw.contains("$20") {
                return source(root, &raw.replace("$20", " "));
            }
            if let Some(loc) = source(root, raw) {
                return Some(loc);
            }
        }
    }
    None
}

impl Report {
    pub(in crate::reports) fn parse_route(
        &mut self,
        route: Routing,
        root: &Path,
        map: &HashMap<String, Source>,
    ) {
        self.resources = route
            .utilization
            .into_iter()
            .filter_map(|(name, item)| {
                Some(Resource {
                    name,
                    used: item["used"].as_u64()?,
                    available: item["available"].as_u64()?,
                })
            })
            .collect();
        self.paths = route
            .critical_paths
            .iter()
            .filter_map(|p| parse_path(p, root, map))
            .collect();
        for (name, values) in route.fmax {
            let target = values["constraint"].as_f64().unwrap_or(self.target);
            let achieved = values["achieved"].as_f64().unwrap_or(0.);
            if target <= 0. || achieved <= 0. || !target.is_finite() || !achieved.is_finite() {
                self.incomplete_clocks = true;
                self.issues.push(Issue {
                    stage: "nextpnr",
                    error: false,
                    message: format!("No valid timing result for {name}. Check the routing log."),
                    source: None,
                });
                continue;
            }
            let mut clock = Clock {
                name,
                target,
                achieved,
                opposite_edges: false,
            };
            for path in &mut self.paths {
                let (from_falls, from) = event(&path.from);
                let (to_falls, to) = event(&path.to);
                if from == clock.name && to == clock.name && from != "<async>" {
                    // The timing analyser gives opposite-edge transfers half
                    // the period. Never assign slack to async/CDC paths.
                    clock.opposite_edges = from_falls != to_falls;
                    path.slack = Some(clock.budget() - path.total());
                }
            }
            self.clocks.push(clock);
        }
        self.clocks.sort_by(|a, b| a.slack().total_cmp(&b.slack()));
        self.paths.sort_by(|a, b| match (a.slack, b.slack) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => b.total().total_cmp(&a.total()),
        });
    }

    pub(super) fn messages(&mut self, stage: &'static str, root: &Path, log: &str) {
        let mut seen = std::collections::HashSet::new();
        let mut lines = log.lines().peekable();
        while let Some(line) = lines.next() {
            let Some((error, prefix, body)) = diagnostic(line.trim()) else {
                continue;
            };
            let mut loc = source(root, prefix);
            let mut message = if !prefix.is_empty() && loc.is_none() {
                format!("{prefix}: {body}")
            } else {
                body.to_owned()
            };
            loc = loc.or_else(|| diagnostic_source(root, body));
            // CHECK reports loops and driver conflicts with the actual nets
            // below a common heading. Keep these details before deduplication.
            while let Some(detail) = lines.next_if(|s| {
                s.starts_with(char::is_whitespace)
                    && !s.trim().is_empty()
                    && diagnostic(s.trim()).is_none()
            }) {
                let detail = detail.trim();
                loc = loc.or_else(|| diagnostic_source(root, detail));
                message.push_str(" · ");
                message.push_str(detail);
            }
            if !seen.insert((prefix, error, message.clone())) {
                continue;
            }
            self.issues.push(Issue {
                stage,
                error,
                message,
                source: loc,
            });
        }
    }

    pub(super) fn build_errors(&mut self, root: &Path, error: &str) {
        let stage = if error.starts_with("Pin constraints:") || error.contains("CST") {
            "Constraints"
        } else if self.stats.is_some() && !error.starts_with("No hardware I/O") {
            "nextpnr"
        } else {
            "Yosys"
        };
        for message in error.lines().map(str::trim).filter(|l| !l.is_empty()) {
            self.issues.push(Issue {
                stage,
                error: true,
                source: diagnostic_source(root, message),
                message: message.to_owned(),
            });
        }
    }

    pub(crate) fn update_packing(&mut self, root: &Path, log: &str, error: Option<&str>) {
        // A retry replaces the previous packing attempt, leaving the route intact.
        self.issues.retain(|i| i.stage != "Packing");
        self.messages("Packing", root, log);
        if let Some(message) = error
            && !self.issues.iter().any(|i| i.stage == "Packing" && i.error)
        {
            self.issues.push(Issue {
                stage: "Packing",
                error: true,
                source: None,
                message: message.to_owned(),
            });
        }
        self.issues.sort_by_key(|i| !i.error);
    }

    pub(crate) fn parse(build: &Build) -> Self {
        let mut report = Report {
            stats: json::<Value>(&build.path("stats.json"))
                .as_ref()
                .and_then(|v| parse_stats(v, &build.top)),
            routed: build.routed,
            failed: build.error.is_some(),
            target: build.freq_mhz,
            ..Default::default()
        };
        let report_path = build.path("report.json");
        let origins = load_origins(build, &mut report);
        if let Some(route) = json::<Routing>(&report_path) {
            report.parse_route(route, &build.root, &origins);
        } else if build.routed || report_path.is_file() {
            report.issues.push(Issue {
                stage: "nextpnr",
                error: false,
                source: None,
                message: "Timing report unavailable. Check the routing log.".into(),
            });
        }
        if report.resources.is_empty() {
            report.resources = placed_resources(&build.route_log);
        }
        report.resources.sort_by_key(priority);
        report.messages("Yosys", &build.root, &build.synth_log);
        report.messages("nextpnr", &build.root, &build.route_log);
        if let Some(error) = &build.error
            && !report.issues.iter().any(|i| i.error)
        {
            report.build_errors(&build.root, error);
        }
        if let Some(msg) = &build.pack_blocker
            && build.success
            && build.routed
        {
            report.issues.push(Issue {
                stage: "Packing",
                error: false,
                source: None,
                message: msg.clone(),
            });
        }
        report.issues.sort_by_key(|i| !i.error);
        report
    }
}
