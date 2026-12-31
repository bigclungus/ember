//! Gowin physical constraints. nextpnr-himbaechel reads a single command
//! per line, starting in column one, and requires KEY=VALUE without spaces.
//! https://github.com/YosysHQ/nextpnr/blob/main/himbaechel/uarch/gowin/cst.cc
use super::{Device, Port, pins, qn88, standards};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Assignment {
    pub port: String,
    pub pin: String,
    pub standard: String,
}

enum Command {
    Loc(String),
    Attributes(Vec<(String, String)>),
}

struct Statement {
    port: String,
    command: Command,
}

impl Statement {
    fn render(&self) -> String {
        let name = &self.port;
        match &self.command {
            Command::Loc(pin) => format!("IO_LOC \"{name}\" {pin};"),
            Command::Attributes(attrs) => {
                let text = attrs
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                format!("IO_PORT \"{name}\" {text};")
            }
        }
    }
}

#[derive(Default)]
struct Line<'a> {
    statements: Vec<Statement>,
    tail: &'a str,
}

impl Line<'_> {
    fn render(&self, eol: &str) -> String {
        let mut lines = self
            .statements
            .iter()
            .map(Statement::render)
            .collect::<Vec<_>>();
        if !self.tail.is_empty() {
            // A trailing comment stays with its statement. If the statement
            // was removed, keep the comment as a standalone line.
            if let Some(last) = lines.last_mut() {
                last.push(' ');
                last.push_str(self.tail);
            } else {
                lines.push(self.tail.to_owned());
            }
        }
        lines.join(eol)
    }
}

fn attributes(mut source: &str) -> Result<Command, &'static str> {
    let mut attrs = Vec::new();
    while !source.is_empty() {
        let Some((key, rest)) = source.split_once('=') else {
            return Err("expected IO_PORT attributes in KEY=VALUE form");
        };
        let key = key.trim();
        let rest = rest.trim_start();
        let (value, remaining) =
            rest.split_at(rest.find(char::is_whitespace).unwrap_or(rest.len()));
        if key.is_empty()
            || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            || value.is_empty()
            || value.contains(['=', '"'])
        {
            return Err("invalid IO_PORT attribute, expected KEY=VALUE");
        }
        attrs.push((key.to_ascii_uppercase(), value.to_ascii_uppercase()));
        source = remaining.trim_start();
    }
    if attrs.is_empty() {
        return Err("IO_PORT needs at least one attribute");
    }
    Ok(Command::Attributes(attrs))
}

/// nextpnr resolves a comma-separated pair by substituting the final _p
/// with _n before an optional bit index. Expose both physical assignments.
fn negative_name(port: &str) -> Option<String> {
    let (name, bit) = port.split_at(port.rfind('[').unwrap_or(port.len()));
    Some(format!("{}_n{bit}", name.strip_suffix("_p")?))
}

// The two supported speed grades share a package. Treat numbered and
// site-addressed pins identically for conflict detection and board labels.
fn location(raw: &str) -> Command {
    let mut name = raw;
    if raw.starts_with("IO") {
        let site = if let Some((stem, suffix)) = raw.split_once('[')
            && let Some(letter) = suffix.strip_suffix(']')
            && letter.len() == 1
        {
            format!("{stem}{letter}")
        } else {
            raw.to_owned()
        };
        if let Some(pin) = qn88::PINS.iter().find(|pin| pin.site == site) {
            name = pin.name;
        }
    }
    Command::Loc(name.to_owned())
}

fn parse_line(source: &str) -> Result<Line<'_>, &'static str> {
    let mut line = Line::default();
    let mut rest = source.trim_start_matches('\u{feff}').trim();
    while !rest.is_empty() {
        let (op, args) = rest.split_at(rest.find(char::is_whitespace).unwrap_or(rest.len()));
        let is_loc = op.eq_ignore_ascii_case("IO_LOC");
        if !is_loc && !op.eq_ignore_ascii_case("IO_PORT") {
            if rest.starts_with("//") || rest.starts_with('#') || rest.starts_with("--") {
                line.tail = rest;
                break;
            }
            if !line.statements.is_empty() {
                return Err("put each command on a separate line, or prefix comments with //");
            }
            if rest.starts_with("/*") || rest.starts_with("*/") {
                return Err(
                    "use // on each commented line, as nextpnr reads pins inside block comments",
                );
            }
            if op.to_ascii_uppercase().starts_with("IO_") {
                return Err("expected IO_LOC or IO_PORT");
            }
            // Clock, placement and other non-pin directives belong to nextpnr.
            line.tail = rest;
            break;
        }
        let (port, args) = args
            .trim_start()
            .strip_prefix('"')
            .and_then(|args| args.split_once('"'))
            .filter(|(name, _)| !name.is_empty())
            .ok_or("expected a quoted port name")?;
        let (args, next) = args.split_once(';').ok_or("missing semicolon")?;
        let args = args.trim();
        if is_loc {
            let locations: Vec<_> = args.split(',').map(str::trim).collect();
            if locations.len() > 2
                || locations
                    .iter()
                    .any(|p| p.is_empty() || p.contains(char::is_whitespace))
            {
                return Err("expected a package pin or differential pin pair");
            }
            line.statements.push(Statement {
                port: port.to_owned(),
                command: location(locations[0]),
            });
            if let Some(second) = locations.get(1) {
                let port = negative_name(port)
                    .ok_or("use a _p port for a pin pair, or give each pin its own IO_LOC")?;
                line.statements.push(Statement {
                    port,
                    command: location(second),
                });
            }
        } else {
            line.statements.push(Statement {
                port: port.to_owned(),
                command: attributes(args)?,
            });
        }
        rest = next.trim_start();
    }
    Ok(line)
}

/// Format the staged copy only. Keep other directives intact and avoid
/// allowing invisible leading whitespace to disable placement constraints.
pub fn normalize_cst(text: &str) -> String {
    let mut result = String::new();
    for source in text.lines() {
        match parse_line(source) {
            Ok(line) => result.push_str(&line.render("\n")),
            Err(_) => result.push_str(source),
        }
        result.push('\n');
    }
    result
}

#[derive(Default)]
struct Parsed {
    assignments: Vec<Assignment>,
    issues: Vec<String>,
}

fn read(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    let mut rows = HashMap::new();
    let mut keys = HashMap::new();
    for (index, source) in text.lines().enumerate() {
        let line_no = index + 1;
        let line = match parse_line(source) {
            Ok(line) => line,
            Err(issue) => {
                parsed.issues.push(format!("CST line {line_no}: {issue}"));
                continue;
            }
        };
        for Statement { port, command } in line.statements {
            let index = *rows.entry(port.clone()).or_insert_with(|| {
                parsed.assignments.push(Assignment {
                    port: port.clone(),
                    ..Default::default()
                });
                parsed.assignments.len() - 1
            });
            let row = &mut parsed.assignments[index];
            match command {
                Command::Loc(pin) => {
                    if !row.pin.is_empty() {
                        parsed
                            .issues
                            .push(format!("CST line {line_no}: duplicate IO_LOC for {port}"));
                    }
                    row.pin = pin;
                }
                Command::Attributes(attrs) => {
                    for (k, v) in attrs {
                        if let Some(prev) = keys.insert((index, k.clone()), line_no) {
                            parsed.issues.push(format!("CST line {line_no}: duplicate {k} for {port} (first set on line {prev})"));
                        }
                        if k == "IO_TYPE" {
                            row.standard = v;
                        }
                    }
                }
            }
        }
    }
    parsed
}

/// List the first occurrence of each port in file order. Partial assignments
/// keep their missing fields empty so the editor can complete them.
pub fn parse_cst(text: &str) -> Vec<Assignment> {
    read(text).assignments
}

/// Replace the targeted pin and IO_TYPE without dropping DRIVE, PULL_MODE,
/// comments, or unrelated lines. Empty pin and standard release the port.
pub fn set_assignment(text: &str, assignment: &Assignment) -> String {
    let port = assignment.port.as_str();
    let pin = assignment.pin.trim();
    let standard = assignment.standard.trim().to_ascii_uppercase();
    if port.is_empty()
        || port.contains(['"', '\n', '\r'])
        || pin.contains([';', '"', '\n', '\r'])
        || standard.contains([';', '"', '\n', '\r'])
    {
        return text.to_owned();
    }
    let mut result = String::new();
    let mut has_loc = false;
    let mut has_type = false;
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    for source in text.split_inclusive('\n') {
        let Ok(mut line) = parse_line(source) else {
            result.push_str(source);
            continue;
        };
        if !line.statements.iter().any(|stmt| stmt.port == port) {
            result.push_str(source);
            continue;
        }
        line.statements.retain_mut(|stmt| {
            if stmt.port != port {
                return true;
            }
            if pin.is_empty() && standard.is_empty() {
                return false;
            }
            match &mut stmt.command {
                Command::Loc(loc) => {
                    if has_loc || pin.is_empty() {
                        return false;
                    }
                    has_loc = true;
                    *loc = pin.to_owned();
                    true
                }
                Command::Attributes(attrs) => {
                    attrs.retain_mut(|(k, v)| {
                        if k != "IO_TYPE" {
                            return true;
                        }
                        if has_type || standard.is_empty() {
                            return false;
                        }
                        has_type = true;
                        *v = standard.clone();
                        true
                    });
                    if !has_type && !standard.is_empty() {
                        attrs.insert(0, ("IO_TYPE".into(), standard.clone()));
                        has_type = true;
                    }
                    !attrs.is_empty()
                }
            }
        });
        let updated = line.render(eol);
        if !updated.is_empty() {
            result.push_str(&updated);
            if source.ends_with('\n') {
                result.push_str(eol);
            }
        }
    }
    if !has_loc && !pin.is_empty() || !has_type && !standard.is_empty() {
        if !result.is_empty() && !result.ends_with('\n') {
            result.push_str(eol);
        }
        if !has_loc && !pin.is_empty() {
            result.push_str(&format!("IO_LOC \"{port}\" {pin};{eol}"));
        }
        if !has_type && !standard.is_empty() {
            result.push_str(&format!("IO_PORT \"{port}\" IO_TYPE={standard};{eol}"));
        }
    }
    result
}

/// Copy only compatible profile rows into this design. Names and pins in
/// use always win. Preserve per-pin properties such as pull and drive, but
/// do not import placement or clock constraints from a different project.
pub fn apply_profile(text: &str, profile: &str, ports: &[Port]) -> (String, usize) {
    let assigned = parse_cst(text);
    let mut occupied: HashSet<_> = assigned.iter().map(|row| row.pin.as_str()).collect();
    let Parsed {
        assignments: slots,
        issues,
    } = read(profile);
    if !issues.is_empty() {
        // Avoid silently transferring only the valid half of an assignment.
        return (text.to_owned(), 0);
    }
    let mut selected = HashSet::new();
    for row in &slots {
        if !row.pin.is_empty()
            && ports.iter().any(|p| p.name == row.port)
            && !assigned.iter().any(|a| a.port == row.port)
            && occupied.insert(&row.pin)
        {
            selected.insert(row.port.as_str());
        }
    }
    let mut result = text.to_owned();
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    for source in profile.lines() {
        let Ok(mut line) = parse_line(source) else {
            continue;
        };
        line.statements
            .retain(|stmt| selected.contains(stmt.port.as_str()));
        if !line.statements.is_empty() {
            if !result.is_empty() && !result.ends_with('\n') {
                result.push_str(eol);
            }
            result.push_str(&line.render(eol));
            result.push_str(eol);
        }
    }
    (result, selected.len())
}

// DS226E, tables 2-1 and 2-2. The pin picker focuses on ordinary GPIO.
// The user may supply additional IO_TYPEs via CST for dedicated primitives.
const SPECIALIZED: &[&str] = &[
    "PCI33",
    "SSTL25_I",
    "SSTL25_II",
    "SSTL33_I",
    "SSTL33_II",
    "SSTL18_I",
    "SSTL18_II",
    "SSTL15",
    "HSTL18_I",
    "HSTL18_II",
    "HSTL15_I",
    "LVPECL33E",
    "MLVDS25E",
    "BLVDS25E",
    "RSDS25E",
    "LVDS25E",
    "LVDS25",
    "RSDS",
    "MINILVDS",
    "PPLVDS",
    "SSTL15D",
    "SSTL25D_I",
    "SSTL25D_II",
    "SSTL33D_I",
    "SSTL33D_II",
    "SSTL18D_I",
    "SSTL18D_II",
    "HSTL18D_I",
    "HSTL18D_II",
    "HSTL15D_I",
    "LVCMOS12D",
    "LVCMOS15D",
    "LVCMOS18D",
    "LVCMOS25D",
    "LVCMOS33D",
    "MIPI",
];

/// Before routing, require explicit physical locations and I/O standards for
/// every top-level bit. This cannot tell whether the PCB wiring matches.
pub fn validate(device: &Device, ports: &[Port], text: &str) -> Vec<String> {
    let capacity = pins(device).len();
    if ports.len() > capacity {
        return vec![format!(
            "The top module has {} I/O bits. {} provides at most {capacity} user pins.",
            ports.len(),
            device.package
        )];
    }
    let Parsed {
        assignments,
        mut issues,
    } = read(text);
    let mut used = HashMap::new();
    let mut banks = HashMap::new();
    for row in &assignments {
        let name = &row.port;
        if !ports.iter().any(|p| p.name == *name) {
            issues.push(format!("Unknown top-level port “{name}” in CST"));
            continue;
        }
        let standard = row.standard.as_str();
        let gpio = standards(device).contains(&standard);
        if !standard.is_empty() && !gpio && !SPECIALIZED.contains(&standard) {
            issues.push(format!("{name} has an unsupported IO_TYPE “{standard}”"));
        }
        if row.pin.is_empty() {
            continue;
        }
        let Some(pin) = pins(device).iter().find(|p| p.name == row.pin) else {
            issues.push(format!(
                "Pin {} for {name} is not a user I/O on {}",
                row.pin, device.package
            ));
            continue;
        };
        if let Some(previous) = used.insert(pin.name, name) {
            issues.push(format!(
                "Pin {} is assigned to both {previous} and {name}",
                pin.name
            ));
        }
        if gpio {
            // Apicula's BankDesc checks IO_TYPE for all single-ended buffers,
            // including inputs. It treats LVTTL33 as an alias of LVCMOS33.
            let kind = if standard == "LVTTL33" {
                "LVCMOS33"
            } else {
                standard
            };
            let (other, prev) = banks.entry(pin.bank).or_insert((kind, row));
            if *other != kind {
                issues.push(format!(
                    "Bank {} IO_TYPE conflict in gowin_pack: {} ({}) and {name} ({standard})",
                    pin.bank, prev.port, prev.standard
                ));
            }
        }
    }
    if ports.is_empty() {
        issues.push("No top-level I/O ports were found".into());
    }
    for port in ports {
        let name = &port.name;
        let row = assignments.iter().find(|row| row.port == *name);
        if row.is_none_or(|r| r.pin.is_empty()) {
            issues.push(format!("Assign a package pin to {name} (IO_LOC)"));
        } else if row.is_none_or(|r| r.standard.is_empty()) {
            issues.push(format!("Set the I/O standard for {name} (IO_PORT IO_TYPE)"));
        }
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::DEVICES;

    fn assignment(port: &str, pin: &str, standard: &str) -> Assignment {
        Assignment {
            port: port.into(),
            pin: pin.into(),
            standard: standard.into(),
        }
    }

    fn outputs(names: &[&str]) -> Vec<Port> {
        names
            .iter()
            .map(|name| Port {
                name: name.to_string(),
                direction: "output".into(),
            })
            .collect()
    }

    #[test]
    fn normalizes_for_nextpnr_without_dropping_options() {
        let text = "\u{feff}  io_port\t\"q[2]\" IO_TYPE = lvCMOS33 DRIVE=4;\t// led\r\n \
            \tio_loc \"q[2]\" IO[B]30A;\n";
        assert!(!validate(&DEVICES[0], &outputs(&["q[2]"]), text).is_empty());
        let text = text.replace("IO[B]30A", "IOB30[A]");
        assert_eq!(parse_cst(&text), [assignment("q[2]", "35", "LVCMOS33")]);
        let normalized = normalize_cst(&text);
        assert_eq!(
            normalized,
            "IO_PORT \"q[2]\" IO_TYPE=LVCMOS33 DRIVE=4; // led\nIO_LOC \"q[2]\" 35;\n"
        );
        assert_eq!(normalized, normalize_cst(&normalized));
        assert!(validate(&DEVICES[0], &outputs(&["q[2]"]), &normalized).is_empty());
    }

    #[test]
    fn detects_missing_bad_duplicate_and_unconnected_pins() {
        let text = r#"
            IO_LOC "a" 35;
            IO_LOC "b" IOB30A;
            IO_LOC "c" 1;
            IO_PORT "c" IO_TYPE=UNKNOWN;
            IO_LOC "d" 36;
            IO_LOC "d" 37;
            IO_PORT "d" IO_TYPE=LVCMOS18 IO_TYPE=LVCMOS25;
            IO_LOC "e" 38
            IO_PORT "other" IO_TYPE=LVCMOS33;
        "#;
        let issues = validate(&DEVICES[0], &outputs(&["a", "b", "c", "d", "e"]), text).join("\n");
        for part in [
            "assigned to both a and b",
            "Pin 1",
            "unsupported IO_TYPE",
            "duplicate IO_LOC",
            "duplicate IO_TYPE",
            "line 9: missing semicolon",
            "Unknown top-level port",
            "pin to e",
            "standard for a",
        ] {
            assert!(issues.contains(part), "{part} missing from {issues}");
        }
    }

    #[test]
    fn reports_impossible_pin_count_and_rejects_disabled_blocks() {
        let wide = outputs(&["bit"; 67]);
        assert!(validate(&DEVICES[0], &wide, "")[0].contains("66 user pins"));
        let block = "/*\nIO_LOC \"test\" 35; IO_PORT \"test\" IO_TYPE=LVCMOS33;\n*/";
        let ports = outputs(&["test"]);
        assert!(validate(&DEVICES[0], &ports, block)[0].contains("block comments"));
        assert_eq!(apply_profile("", block, &ports), (String::new(), 0));
    }

    #[test]
    fn checks_packer_bank_rules_and_aliases() {
        let mut ports = outputs(&["a", "b"]);
        let text = set_assignment("", &assignment("a", "25", "LVTTL33"));
        let text = set_assignment(&text, &assignment("b", "26", "LVCMOS33"));
        assert!(validate(&DEVICES[0], &ports, &text).is_empty());
        let text = text.replace("LVCMOS33", "LVCMOS18");
        assert!(validate(&DEVICES[0], &ports, &text)[0].contains("Bank 5"));
        ports[0].direction = "input".into();
        ports[1].direction = "input".into();
        assert!(validate(&DEVICES[0], &ports, &text)[0].contains("gowin_pack"));
        let moved = set_assignment(&text, &assignment("b", "35", "LVCMOS18"));
        assert!(validate(&DEVICES[0], &ports, &moved).is_empty());
    }

    #[test]
    fn edits_order_independently_and_preserves_cst_fields_and_comments() {
        let text = "// title\r\nCLOCK_LOC \"clk\" BUFG;\r\n";
        let text = set_assignment(text, &assignment("a", "", "LVCMOS18"));
        assert!(text.contains("IO_PORT \"a\" IO_TYPE=LVCMOS18;\r\n"));
        assert!(!text.contains("IO_LOC"));
        let text = format!("{text}IO_PORT \"a\" PULL_MODE=UP; // pull\r\n");
        let updated = set_assignment(&text, &assignment("a", "38", "LVCMOS33"));
        assert!(updated.contains("PULL_MODE=UP; // pull\r\n"));
        assert_eq!(parse_cst(&updated), [assignment("a", "38", "LVCMOS33")]);
        assert!(validate(&DEVICES[0], &outputs(&["a"]), &updated).is_empty());
        let unset = set_assignment(&updated, &assignment("a", "39", ""));
        assert!(!unset.contains("IO_TYPE"));
        assert!(unset.contains("PULL_MODE=UP"));
        assert!(unset.contains("IO_LOC \"a\" 39;"));
        let released = set_assignment(&unset, &assignment("a", "", ""));
        assert_eq!(
            released,
            "// title\r\nCLOCK_LOC \"clk\" BUFG;\r\n// pull\r\n"
        );
    }

    #[test]
    fn expands_two_pin_differential_constraints_and_multiple_statements() {
        let text = "IO_LOC \"x_p[2]\" 35, 36; IO_PORT \"x_p[2]\" IO_TYPE=LVDS25; IO_PORT \"x_n[2]\" IO_TYPE=LVDS25;";
        let staged = normalize_cst(text);
        assert_eq!(staged.lines().count(), 4);
        assert_eq!(
            parse_cst(&staged),
            [
                assignment("x_p[2]", "35", "LVDS25"),
                assignment("x_n[2]", "36", "LVDS25")
            ]
        );
        assert!(validate(&DEVICES[0], &outputs(&["x_p[2]", "x_n[2]"]), &staged).is_empty());
    }

    #[test]
    fn imports_only_relevant_unused_profile_pins_including_electrical_options() {
        let base = "IO_LOC \"a\" 35; IO_PORT \"a\" IO_TYPE=LVCMOS33;";
        let profile = r#"
          CLOCK_LOC "clk" BUFG;
          IO_LOC "a" 36;
          IO_LOC "b" IOB30A;
          IO_LOC "c" 25;
          IO_PORT "c" IO_TYPE=LVCMOS33 DRIVE=4 PULL_MODE=UP; // preserve
          IO_LOC "absent" 42;
        "#;
        let (text, count) = apply_profile(base, profile, &outputs(&["a", "b", "c"]));
        assert_eq!(count, 1);
        assert!(text.starts_with(base));
        assert!(text.contains("DRIVE=4 PULL_MODE=UP; // preserve"));
        assert!(!text.contains("absent"));
        assert!(!text.contains("CLOCK_LOC"));
        assert_eq!(
            parse_cst(&text),
            [
                assignment("a", "35", "LVCMOS33"),
                assignment("c", "25", "LVCMOS33")
            ]
        );
        assert_eq!(
            apply_profile(&text, profile, &outputs(&["a", "b", "c"])),
            (text, 0)
        );
    }
}
