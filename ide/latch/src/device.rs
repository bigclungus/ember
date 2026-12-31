//! FPGA package facts and project constraints. No board wiring is inferred here.
use serde_json::Value;

#[path = "device/cst.rs"]
mod cst;
#[path = "device/qn88.rs"]
mod qn88;

pub use cst::{Assignment, apply_profile, normalize_cst, parse_cst, set_assignment, validate};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Device {
    pub part: &'static str,
    pub family: &'static str,
    pub package: &'static str,
    pub resources: &'static [(&'static str, &'static str)],
}

pub const DEVICES: &[Device] = &[
    qn88::DEVICE,
    Device {
        part: "GW2AR-LV18QN88C7/I6",
        ..qn88::DEVICE
    },
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Pin {
    pub name: &'static str,
    pub bank: u8,
    pub clock: bool,
    /// Dedicated or multiplexed functions. Check the schematic before using as GPIO.
    pub function: &'static str,
    site: &'static str,
}

pub fn pins(device: &Device) -> &'static [Pin] {
    match (device.family, device.package) {
        ("GW2A-18C", "QFN88") => qn88::PINS,
        _ => &[],
    }
}

/// General-purpose single-ended choices. The CST reader also understands
/// specialized standards (memory interfaces and differential pairs).
pub fn standards(device: &Device) -> &'static [&'static str] {
    match device.family {
        "GW2A-18C" => &[
            "LVCMOS33", "LVCMOS25", "LVCMOS18", "LVCMOS15", "LVCMOS12", "LVTTL33",
        ],
        _ => &[],
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Port {
    pub name: String,
    pub direction: String,
}

/// Expand only the selected top's physical port bits, in increasing subscript
/// order. Yosys always uses the least numerical index as 'offset', including
/// for ascending ranges. A [0:0] vector is distinguished by a net attribute.
pub fn ports(synth: &Value, top: &str) -> Vec<Port> {
    let module = &synth["modules"][top];
    let mut result = Vec::new();
    let Some(ports) = module["ports"].as_object() else {
        return result;
    };
    for (name, port) in ports {
        let Some(bits) = port["bits"].as_array() else {
            continue;
        };
        let Some(direction) = port["direction"].as_str() else {
            continue;
        };
        let offset = port["offset"].as_i64().unwrap_or(0);
        let single = &module["netnames"][name]["attributes"]["single_bit_vector"];
        let vector = bits.len() > 1
            || offset != 0
            || single.as_str().is_some_and(|s| s.ends_with('1'))
            || single.as_u64() == Some(1);
        for index in 0..bits.len() {
            let Some(bit) = offset.checked_add(index as i64) else {
                continue;
            };
            result.push(Port {
                name: if vector {
                    format!("{name}[{bit}]")
                } else {
                    name.clone()
                },
                direction: direction.to_owned(),
            });
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn package_has_only_bonded_io() {
        for device in DEVICES {
            let table = pins(device);
            assert_eq!(table.len(), 66);
            let numbers: std::collections::HashSet<_> = table.iter().map(|p| p.name).collect();
            assert_eq!(numbers.len(), 66);
            assert!(!numbers.contains("1"));
            assert!(!numbers.contains("89"));
            assert!(
                table
                    .iter()
                    .any(|p| p.name == "35" && p.bank == 4 && p.clock)
            );
            assert!(
                table
                    .iter()
                    .any(|p| p.name == "4" && p.function.contains("PLL"))
            );
            assert!(table.iter().all(|p| p.bank < 8));
        }
    }

    #[test]
    fn expands_nonzero_ascending_and_singleton_ranges() {
        let synth = json!({"modules":{"top":{
            "ports":{
                "clk":{"direction":"input", "bits":[2]},
                "x":{"direction":"inout", "offset":2, "upto":1, "bits":[3,4,5]},
                "y":{"direction":"output", "offset":-1, "bits":[6,7]},
                "z":{"direction":"output", "bits":[8]}
            },
            "netnames":{"z":{"attributes":{"single_bit_vector":"0001"}}}
        }}});
        let p = ports(&synth, "top");
        assert_eq!(
            p.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["clk", "x[2]", "x[3]", "x[4]", "y[-1]", "y[0]", "z[0]"]
        );
        assert_eq!(p[1].direction, "inout");
        assert!(ports(&synth, "other").is_empty());
    }
}
