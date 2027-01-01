use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub fn support() -> PathBuf {
    std::env::var_os("LATCH_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            directories::ProjectDirs::from("us", "Clung", "Ember")
                .map(|d| d.data_local_dir().join("Latch"))
                .unwrap_or_else(|| std::env::temp_dir().join("ember-latch"))
        })
}
pub fn label(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
pub fn is_source(p: &Path) -> bool {
    matches!(p.extension().and_then(|v| v.to_str()), Some("v" | "sv"))
}
pub fn allowed(p: &Path) -> bool {
    is_source(p)
        || matches!(
            p.extension().and_then(|v| v.to_str()),
            Some("vh" | "svh" | "mem" | "hex" | "binmem")
        )
}
pub fn collect(root: &Path) -> Result<Vec<PathBuf>> {
    fn visit(dir: &Path, depth: usize, paths: &mut Vec<PathBuf>) -> Result<()> {
        if depth > 8 {
            return Ok(());
        }
        for f in fs::read_dir(dir).with_context(|| dir.display().to_string())? {
            let f = f?;
            let p = f.path();
            let name = label(&p);
            if name.starts_with('.')
                || matches!(
                    name.as_str(),
                    "obj_dir" | "dist" | "build" | "target" | "node_modules"
                )
            {
                continue;
            }
            let ty = f.file_type()?;
            if ty.is_dir() {
                visit(&p, depth + 1, paths)?
            } else if ty.is_file() && allowed(&p) {
                paths.push(p);
                ensure!(
                    paths.len() <= 300,
                    "Open a smaller project folder (up to 300 files)"
                );
            }
        }
        Ok(())
    }
    if root.is_file() {
        ensure!(
            allowed(root),
            "Choose a Verilog or SystemVerilog file, a memory file, or a project folder."
        );
        return Ok(vec![root.to_owned()]);
    }
    let mut paths = vec![];
    visit(root, 0, &mut paths)?;
    paths.sort();
    Ok(paths)
}
pub fn load(p: &Path) -> Result<String> {
    ensure!(
        p.metadata()
            .with_context(|| format!("Cannot open {}", p.display()))?
            .len()
            <= 4 * 1024 * 1024,
        "{} exceeds the 4 MB editor limit",
        label(p)
    );
    fs::read_to_string(p).with_context(|| format!("Can't read {}", p.display()))
}
pub fn save(p: &Path, before: &str, text: &str) -> Result<()> {
    ensure!(
        load(p)? == before,
        "{} has changed on disk. Use Save As to keep your edits.",
        p.display()
    );
    atomic(p, text.as_bytes())
}

/// Save an in-memory addition only on an explicit host save. Recheck each
/// parent since the folder may have been replaced since the last scan.
pub(super) fn create(root: &Path, path: &Path, text: &str) -> Result<()> {
    ensure!(
        root.is_absolute() && root.canonicalize()? == root,
        "RTL folder changed"
    );
    let relative = path.strip_prefix(root)?;
    ensure!(
        allowed(relative)
            && relative
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_))),
        "Invalid RTL path"
    );
    let mut parent = root.to_path_buf();
    for part in relative.parent().context("Invalid RTL destination")? {
        parent.push(part);
        match parent.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => fs::create_dir(&parent)?,
            Err(e) => return Err(e.into()),
            Ok(m) => ensure!(m.is_dir(), "Invalid RTL directory"),
        }
        ensure!(parent.canonicalize()? == parent, "RTL directory changed");
    }
    let mut tmp = tempfile::NamedTempFile::new_in(&parent)?;
    tmp.write_all(text.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path)?;
    Ok(())
}
/// Stage private copies for tools so unsaved buffers can be tested and
/// synthesized without altering a project or following parent components.
pub fn stage_buffers(
    dir: &Path,
    root: &Path,
    mut buffers: Vec<(PathBuf, String)>,
) -> std::io::Result<(Vec<(PathBuf, PathBuf)>, Option<String>)> {
    let base = dir.canonicalize()?;
    let mut mapping = Vec::new();
    let firmware = crate::rom::read(root).map_err(std::io::Error::other)?;
    let digest = if let Some(image) = firmware {
        let path = root.join(crate::rom::HEX);
        if buffers.iter().any(|(p, _)| p == &path) {
            return Err(std::io::Error::other(
                "Rename the project's firmware.hex before using the Ember export",
            ));
        }
        buffers.push((path, image.text));
        Some(image.digest)
    } else {
        // Test snapshots reuse a private directory until the list of HDL
        // files changes. Never feed them a deleted firmware export.
        let old = base.join(crate::rom::HEX);
        if old.is_file() {
            fs::remove_file(old)?;
        }
        None
    };
    for (index, (path, text)) in buffers.into_iter().enumerate() {
        let relative = path
            .strip_prefix(root)
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from(format!("external-{index}")).join(label(&path)));
        if relative
            .components()
            .any(|p| !matches!(p, std::path::Component::Normal(_)))
        {
            return Err(std::io::Error::other("Invalid relative project path"));
        }
        let dst = base.join(relative);
        fs::create_dir_all(dst.parent().unwrap())?;
        fs::write(&dst, text)?;
        mapping.push((dst, path));
    }
    Ok((mapping, digest))
}
pub fn atomic(p: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(p.parent().unwrap())?;
    if let Ok(m) = p.metadata() {
        tmp.as_file().set_permissions(m.permissions())?;
    }
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(p)?;
    Ok(())
}
#[derive(Default, Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Session {
    pub path: PathBuf,
    pub file: PathBuf,
    pub top: String,
    pub cycles: usize,
    pub breaks: BTreeMap<PathBuf, Vec<usize>>,
    pub dock: f32,
    pub right: f32,
    pub looped: bool,
    pub bench: Option<String>,
}
impl Session {
    pub fn read() -> Self {
        fs::read(support().join("session.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    pub fn write(&self) -> Result<()> {
        fs::create_dir_all(support())?;
        atomic(&support().join("session.json"), &serde_json::to_vec(self)?)
    }
}
const COUNTER: &[(&str, &str)] = &[
    (
        "rtl/counter.v",
        include_str!("../examples/Counter/rtl/counter.v"),
    ),
    (
        "sim/tb_counter.sv",
        include_str!("../examples/Counter/sim/tb_counter.sv"),
    ),
];
pub fn example() -> Result<PathBuf> {
    materialize("counter_lab", COUNTER)
}

pub fn uart_probe() -> Result<PathBuf> {
    materialize(
        "uart_probe",
        &[
            (
                "uart_probe.v",
                include_str!("../examples/UartProbe/uart_probe.v"),
            ),
            (
                "tb_uart_probe.sv",
                include_str!("../examples/UartProbe/tb_uart_probe.sv"),
            ),
            (
                "uart_probe.cst",
                include_str!("../examples/UartProbe/uart_probe.cst"),
            ),
        ],
    )
}

fn materialize(name: &str, files: &[(&str, &str)]) -> Result<PathBuf> {
    let root = support().join("Examples").join(name);
    for (rel, body) in files {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap())?;
        if !path.exists() {
            fs::File::create_new(path)?.write_all(body.as_bytes())?
        }
    }
    Ok(root)
}
pub fn pristine(root: &Path, paths: &[PathBuf]) -> bool {
    support()
        .join("Examples/counter_lab")
        .canonicalize()
        .ok()
        .as_deref()
        == Some(root)
        && paths.len() == COUNTER.len()
        && COUNTER.iter().all(|(rel, body)| {
            let path = root.join(rel);
            paths.contains(&path) && load(&path).ok().as_deref() == Some(*body)
        })
}
pub fn template(file: &Path) -> String {
    if !is_source(file) {
        return String::new();
    }
    let name = module_identifier(file);
    format!("module {name} (\n  input wire clk,\n  input wire rst\n);\n\nendmodule\n")
}

pub fn bench_template(file: &Path) -> String {
    let name = module_identifier(file);
    format!(
        "{}timescale 1ns/1ps\nmodule {name};\n\n  initial begin\n    \n    $finish;\n  end\n\nendmodule\n",
        char::from(96)
    )
}

fn module_identifier(file: &Path) -> String {
    let mut name = file
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .replace(|c: char| !c.is_ascii_alphanumeric() && c != '_', "_");
    if !name.starts_with(|c: char| c.is_ascii_alphabetic())
        || matches!(
            name.as_str(),
            "module"
                | "wire"
                | "logic"
                | "reg"
                | "always"
                | "interface"
                | "program"
                | "input"
                | "output"
        )
    {
        name.insert_str(0, "m_")
    }
    name
}
pub fn parse_value(text: &str, width: usize) -> Result<u64> {
    let mut s = text.trim().to_ascii_lowercase().replace('_', "");
    let base = if s.starts_with("0x") {
        16
    } else if s.starts_with("0b") {
        2
    } else {
        10
    };
    if base != 10 {
        s.drain(..2);
    }
    let v = u64::from_str_radix(&s, base).context("Enter decimal, 0x hex or 0b binary")?;
    ensure!(
        width <= 64 && (width == 64 || v < (1u64 << width)),
        "Value must fit a {width}-bit port"
    );
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn staged_source_requires_a_new_file_inside_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let file = root.join("rtl/lib/top.sv");
        create(&root, &file, "module top; endmodule").unwrap();
        assert!(create(&root, &file, "override").is_err());
        assert_eq!(load(&file).unwrap(), "module top; endmodule");
        assert!(create(&root, &root.join("../escape.v"), "bad").is_err());

        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(outside.path(), root.join("alias")).unwrap();
            assert!(create(&root, &root.join("alias/escape.v"), "bad").is_err());
            assert!(!outside.path().join("escape.v").exists());
        }
    }
    #[test]
    fn new_bench_has_no_stimulus_or_fake_result() {
        let template = bench_template(Path::new("tb sample.sv"));
        assert!(template.contains("module tb_sample;"));
        assert!(template.contains("$finish;"));
        assert!(!template.contains("PASS"));
    }
    #[test]
    fn input_width_and_radix() {
        assert_eq!(parse_value("0xF_F", 8).unwrap(), 255);
        assert_eq!(parse_value("0b110", 3).unwrap(), 6);
        assert_eq!(parse_value("18446744073709551615", 64).unwrap(), u64::MAX);
        assert!(parse_value("256", 8).is_err());
        assert!(parse_value("1", 128).is_err());
    }
    #[test]
    fn project_file_roundtrip_and_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("3 bits.sv");
        let src = template(&path);
        assert!(src.starts_with("module m_3_bits "));
        fs::write(&path, &src).unwrap();
        assert_eq!(collect(dir.path()).unwrap(), vec![path.clone()]);
        save(&path, &src, "// revised").unwrap();
        assert!(save(&path, &src, "// stale").is_err());
        assert_eq!(load(&path).unwrap(), "// revised");
    }
    #[test]
    fn headers_and_memory_images_are_not_translation_units() {
        for ext in ["vh", "svh", "mem", "hex"] {
            let p = PathBuf::from(format!("file.{ext}"));
            assert!(allowed(&p) && !is_source(&p));
        }
    }
}
