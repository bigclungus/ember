//! A software image is a workspace input to RTL, independent of CPU simulation.
//! Materialize it in private tool directories, never in editable HDL buffers.

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fmt::Write,
    fs,
    io::{ErrorKind, Read},
    path::Path,
    time::SystemTime,
};

const DIR: &str = ".ember-firmware";
const BIN: &str = "firmware.bin";
pub(crate) const HEX: &str = "firmware.hex";
const MANIFEST: &str = "firmware.json";
const FORMAT: &str = "ember-firmware-v1";
const MAX_WORDS: usize = 262144;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    entry: String,
    words: usize,
    // Older exports always used 32-bit elements.
    #[serde(default = "full_width", skip_serializing_if = "is_full_width")]
    width: u8,
    memory_bytes: u32,
    stack_bytes: u32,
    stack_enabled: bool,
    sha256: String,
    hex_sha256: String,
}

pub(crate) struct Image {
    pub entry: String,
    pub width: u8,
    pub elements: usize,
    pub text: String,
    pub digest: String,
}

fn full_width() -> u8 {
    32
}

fn is_full_width(width: &u8) -> bool {
    *width == full_width()
}

fn layout(words: usize, width: u8) -> Result<(usize, usize)> {
    ensure!(
        matches!(width, 8 | 16 | 32),
        "Firmware width must be 8, 16 or 32 bits"
    );
    let elements = words * (32 / width as usize);
    Ok((elements, elements * (width as usize / 4 + 1)))
}

/// Identical to emberc --emit bin, including zero words in sparse sections.
pub fn binary(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn directory(root: &Path) -> Result<bool> {
    let path = root.join(DIR);
    match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
        Ok(meta) => {
            ensure!(
                meta.is_dir() && path.canonicalize()? == path,
                "Unsafe firmware directory"
            );
            Ok(true)
        }
    }
}

fn regular(dir: &Path, name: &str, limit: usize) -> Result<Vec<u8>> {
    let path = dir.join(name);
    ensure!(
        path.symlink_metadata()
            .with_context(|| format!("Cannot open {}", path.display()))?
            .is_file()
            && path.canonicalize()? == path,
        "Invalid {name}"
    );
    let mut data = Vec::new();
    fs::File::open(&path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() <= limit, "{name} exceeds the expected size");
    Ok(data)
}

/// A temporary or manually edited export must never make it into a route.
pub(crate) fn read(root: &Path) -> Result<Option<Image>> {
    if !directory(root)? {
        return Ok(None);
    }
    let dir = root.join(DIR);
    let metadata = regular(&dir, MANIFEST, 16_384)?;
    let info: Manifest = serde_json::from_slice(&metadata)?;
    ensure!(
        info.format == FORMAT && (1..=MAX_WORDS).contains(&info.words),
        "Invalid firmware metadata"
    );
    let bin = regular(&dir, BIN, info.words * 4)?;
    let (elements, hex_size) = layout(info.words, info.width)?;
    let text = regular(&dir, HEX, hex_size)?;
    ensure!(
        bin.len() == info.words * 4
            && text.len() == hex_size
            && digest(&bin) == info.sha256
            && digest(&text) == info.hex_sha256,
        "Modified firmware image. Move {DIR} aside and export again"
    );
    Ok(Some(Image {
        entry: info.entry,
        width: info.width,
        elements,
        text: String::from_utf8(text)?,
        digest: digest(&metadata),
    }))
}

pub(crate) fn current(root: &Path, expected: Option<&str>) -> bool {
    read(root).is_ok_and(|image| image.as_ref().map(|i| i.digest.as_str()) == expected)
}

// Detect new exports without rehashing a megabyte in the render loop. The
// full digest check still runs at the actual hardware handoff.
pub(crate) type Stamp = [Option<(u64, SystemTime)>; 3];
pub(crate) fn stamp(root: &Path) -> Stamp {
    if !root.join(DIR).symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Default::default();
    }
    [MANIFEST, BIN, HEX].map(|name| {
        let meta = root.join(DIR).join(name).symlink_metadata().ok()?;
        Some((meta.len(), meta.modified().ok()?))
    })
}

pub fn publish(
    root: &Path,
    entry: &str,
    words: &[u32],
    memory_bytes: u32,
    stack_bytes: u32,
    stack_enabled: bool,
) -> Result<()> {
    publish_with_width(
        root,
        entry,
        words,
        memory_bytes,
        stack_bytes,
        stack_enabled,
        32,
    )
}

/// The binary image stays byte-for-byte identical for software consumers.
/// Only the lines consumed by $readmemh follow the RTL array element width.
pub fn publish_with_width(
    root: &Path,
    entry: &str,
    words: &[u32],
    memory_bytes: u32,
    stack_bytes: u32,
    stack_enabled: bool,
    width: u8,
) -> Result<()> {
    ensure!(
        root.symlink_metadata()?.is_dir() && root.canonicalize()? == root,
        "Workspace folder changed. Reopen it before export"
    );
    ensure!(
        (1..=MAX_WORDS).contains(&words.len()),
        "Invalid firmware size"
    );
    let folder = root.join(DIR);
    let prior =
        read(root).context("Move the invalid .ember-firmware folder aside before exporting")?;
    if prior.is_some() {
        ensure!(
            fs::read_dir(&folder)?.count() == 3,
            "Move extra files out of {DIR} before exporting"
        );
    }
    let bin = binary(words);
    let (_, hex_size) = layout(words.len(), width)?;
    let mut text = String::with_capacity(hex_size);
    for element in bin.chunks_exact(width as usize / 8) {
        // Little-endian bytes in memory, most significant digit first in hex.
        for byte in element.iter().rev() {
            write!(&mut text, "{byte:02X}")?;
        }
        text.push('\n');
    }
    let info = Manifest {
        format: FORMAT.into(),
        entry: entry.into(),
        words: words.len(),
        width,
        memory_bytes,
        stack_bytes,
        stack_enabled,
        sha256: digest(&bin),
        hex_sha256: digest(text.as_bytes()),
    };
    let metadata = serde_json::to_vec_pretty(&info)?;
    if prior
        .as_ref()
        .is_some_and(|old| old.digest == digest(&metadata))
    {
        return Ok(());
    }
    // Publish whole directories. Keep the previous image until the new one
    // is in place, including when an antivirus or file viewer holds a handle.
    let stage = tempfile::Builder::new()
        .prefix(".ember-export-")
        .tempdir_in(root)?;
    let next = stage.path().join("next");
    let backup = stage.path().join(DIR);
    fs::create_dir(&next)?;
    fs::write(next.join(BIN), bin)?;
    fs::write(next.join(HEX), text)?;
    fs::write(next.join(MANIFEST), metadata)?;
    let Some(old) = prior else {
        fs::rename(&next, &folder)?;
        return Ok(());
    };
    fs::rename(&folder, &backup)?;
    // A concurrent editor may have changed the directory while we wrote
    // the image. Never let TempDir clean up unrecognized files.
    let result = if current(stage.path(), Some(&old.digest))
        && fs::read_dir(&backup).is_ok_and(|files| files.count() == 3)
    {
        fs::rename(&next, &folder)
    } else {
        Err(std::io::Error::other(
            "Firmware changed during export. Try again",
        ))
    };
    if let Err(error) = result {
        if fs::rename(&backup, &folder).is_err() {
            let location = stage.keep().join(DIR);
            anyhow::bail!(
                "Export failed ({error}). Recover previous firmware in {}",
                location.display()
            );
        }
        return Err(error.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_is_little_endian_and_preserves_word_addresses() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        let words = [0x78563412, 0, 0xabcdef01];
        publish(&root, "main.asm", &words, 4096, 128, true)?;
        let folder = root.join(DIR);
        assert_eq!(
            fs::read(folder.join(BIN))?,
            [0x12, 0x34, 0x56, 0x78, 0, 0, 0, 0, 1, 0xef, 0xcd, 0xab]
        );
        let old = read(&root)?.unwrap();
        assert_eq!(old.text, "78563412\n00000000\nABCDEF01\n");
        let dst = tempfile::tempdir()?;
        let hdl = root.join("rtl/top.v");
        let files = vec![(hdl.clone(), "module top; endmodule".into())];
        let (mapping, digest) = crate::project::stage_buffers(dst.path(), &root, files)?;
        assert_eq!(mapping.len(), 2);
        assert_eq!(fs::read_to_string(dst.path().join(HEX))?, old.text);
        assert!(current(&root, digest.as_deref()));
        publish(&root, "main.mbr", &[2, 3], 4096, 128, true)?;
        assert!(!current(&root, digest.as_deref()));
        assert_eq!(fs::read_to_string(dst.path().join(HEX))?, old.text);
        assert_eq!(read(&root)?.unwrap().text, "00000002\n00000003\n");
        Ok(())
    }

    #[test]
    fn narrow_rom_lines_keep_the_binary_and_change_the_route_digest() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        let export = |width| {
            publish_with_width(&root, "app/main.mbr", &[0x78563412], 4096, 128, true, width)
        };
        export(32)?;
        let old = read(&root)?.unwrap();
        assert_eq!(old.width, 32);
        assert_eq!(old.text, "78563412\n");
        export(16)?;
        let image = read(&root)?.unwrap();
        assert_eq!(image.elements, 2);
        assert_eq!(image.text, "3412\n7856\n");
        assert_ne!(old.digest, image.digest);
        export(8)?;
        let byte_image = read(&root)?.unwrap();
        assert_eq!(byte_image.text, "12\n34\n56\n78\n");
        assert_eq!(
            fs::read(root.join(DIR).join(BIN))?,
            [0x12, 0x34, 0x56, 0x78]
        );
        for bad in [0, 4, 64] {
            assert!(export(bad).is_err());
            assert!(current(&root, Some(&byte_image.digest)));
        }
        Ok(())
    }

    #[test]
    fn existing_files_and_modified_exports_are_preserved() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        let folder = root.join(DIR);
        let export = || publish(&root, "main.asm", &[1], 4096, 128, false);
        fs::create_dir(&folder)?;
        fs::write(folder.join(HEX), "hand-written data")?;
        assert!(export().is_err());
        assert_eq!(fs::read_to_string(folder.join(HEX))?, "hand-written data");
        fs::remove_dir_all(&folder)?;
        export()?;
        fs::write(folder.join("notes"), "user-owned")?;
        assert!(export().is_err());
        fs::remove_file(folder.join("notes"))?;
        fs::write(folder.join(HEX), "00000002\n")?;
        assert!(read(&root).is_err() && export().is_err());
        assert_eq!(fs::read_to_string(folder.join(HEX))?, "00000002\n");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn generated_directory_must_not_be_a_symlink() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        let elsewhere = tempfile::tempdir()?;
        std::os::unix::fs::symlink(elsewhere.path(), root.join(DIR))?;
        assert!(publish(&root, "main.asm", &[1], 4096, 128, false).is_err());
        assert!(fs::read_dir(elsewhere.path())?.next().is_none());
        Ok(())
    }
}

#[cfg(test)]
mod tools {
    use super::*;
    use crate::{hardware, project, sim};

    #[test]
    fn firmware_halfwords_reach_the_traced_data_ram() -> Result<()> {
        if sim::available().is_none() {
            return Ok(());
        }
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        let source = root.join("data_ram.sv");
        fs::write(
            &source,
            r#"module data_ram #(
    parameter int DEPTH = 256,
    parameter int DATA_WIDTH = 16,
    localparam int ADDR_WIDTH = (DEPTH > 1) ? $clog2(DEPTH) : 1
) (
    input logic clk, input logic write_enable,
    input logic [ADDR_WIDTH-1:0] addr,
    input logic [DATA_WIDTH-1:0] write_data,
    output logic [DATA_WIDTH-1:0] read_data
);
  logic [DATA_WIDTH-1:0] store [0:DEPTH-1];
  initial $readmemh("firmware.hex", store);
  always @(posedge clk) begin
    if (write_enable) store[addr] <= write_data;
    read_data <= store[addr];
  end
endmodule"#,
        )?;
        let mut words = vec![0; 128];
        words[0] = 0x56781234;
        words[127] = 0xABCD0000;
        publish_with_width(&root, "os/main.mbr", &words, 4096, 256, true, 16)?;
        let req = sim::Request {
            root: Some(root.clone()),
            files: vec![source],
            top: "data_ram".into(),
            cycles: 3,
            drives: vec![
                sim::Drive {
                    signal: "write_enable".into(),
                    at_ns: 10,
                    value: 1,
                },
                sim::Drive {
                    signal: "write_data".into(),
                    at_ns: 10,
                    value: 0xBEAF,
                },
            ],
        };
        let trace = sim::run_with_firmware(req, read(&root)?).map_err(anyhow::Error::msg)?;
        let (memories, _) = crate::memory_trace::index(&trace);
        let store = memories.iter().find(|m| m.path.ends_with("store")).unwrap();
        assert_eq!((store.entries.len(), store.width), (256, 16));
        for (pos, t, value) in [
            (0, 5, 0x1234),
            (1, 5, 0x5678),
            (255, 5, 0xABCD),
            (0, 20, 0xBEAF),
        ] {
            assert_eq!(store.bits(&trace, pos, t), format!("{value:016b}"));
        }
        Ok(())
    }

    // No programmer is involved. Exercise both the interactive model cache
    // and the independent snapshots used for verification and synthesis.
    #[test]
    fn firmware_reaches_verilator_benches_and_yosys() -> Result<()> {
        let root_dir = tempfile::tempdir()?;
        let root = root_dir.path().canonicalize()?;
        let source = root.join("rtl/rom.v");
        fs::create_dir(root.join("rtl"))?;
        let rtl = r#"module rom(input clk, input [1:0] address, output reg [31:0] q);
  reg [31:0] mem [0:3];
  initial $readmemh("firmware.hex", mem);
  always @(posedge clk) q <= mem[address];
endmodule"#;
        fs::write(&source, rtl)?;
        let bench = r#"module tb;
  reg clk = 0;
  wire [31:0] q;
  rom dut(clk, 2'd0, q);
  initial begin
    #1 clk = 1;
    #1 assert(q == 32'h00001234) else $fatal(1);
    $finish;
  end
endmodule"#;
        let project = tempfile::tempdir()?;
        let mut inputs = vec![(source.clone(), rtl.to_owned())];
        inputs.push((root.join("sim/tb.sv"), bench.to_owned()));
        for value in [0xABCD, 0x1234] {
            publish(&root, "main.asm", &[value, 1, 2, 3], 4096, 256, true)?;
            if sim::available().is_some() {
                let req = sim::Request {
                    root: Some(root.clone()),
                    files: vec![source.clone()],
                    top: "rom".into(),
                    cycles: 2,
                    drives: vec![],
                };
                let trace =
                    sim::run_with_firmware(req, read(&root)?).map_err(anyhow::Error::msg)?;
                let port = trace.signals.iter().find(|sig| sig.name == "q").unwrap();
                assert_eq!(port.value_at(10), format!("{value:032b}"));
            }
        }
        let (mapping, _) = project::stage_buffers(project.path(), &root, inputs)?;
        let files: Vec<_> = mapping.into_iter().map(|(p, _)| p).collect();
        if sim::available().is_some() {
            let test = sim::test(sim::Request {
                root: Some(project.path().canonicalize()?),
                top: "tb".into(),
                cycles: 2,
                files: files.clone(),
                drives: vec![],
            });
            assert_eq!(test.verdict, sim::Verdict::Pass, "{}", test.log);
        }
        if hardware::tools().yosys.is_some() {
            let build = hardware::build(
                hardware::Request {
                    root: Some(project.path().canonicalize()?),
                    files,
                    top: "rom".into(),
                    cst: None,
                    freq_mhz: 27.,
                    route: false,
                    device: "GW2AR-LV18QN88C8/I7".into(),
                },
                |_| {},
            )
            .map_err(anyhow::Error::msg)?;
            assert!(build.success, "{}", build.log);
            assert_eq!(
                fs::read_to_string(build.path("project/firmware.hex"))?,
                read(&root)?.unwrap().text
            );
        }
        Ok(())
    }
}
