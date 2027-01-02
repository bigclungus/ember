//! Use the compiler's immutable load image, never a running CPU's writable RAM.
use super::{Command, Cx, Engine, Event, Files, Ide, Output, Window, Work, asm, ember, project};
use anyhow::{Result, anyhow, bail, ensure};
use ember_latch::rom;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

fn program(out: &Output) -> Result<&ember_asm::Program> {
    if let Some((loc, reason)) = out.diagnostics.first() {
        bail!("{}:{}:{}  {reason}", loc.path, loc.line, loc.col);
    }
    if let Some(error) = &out.build.error {
        bail!("{}: {}", out.entry, error.reason);
    }
    out.build
        .program
        .as_ref()
        .filter(|p| !p.words.is_empty())
        .ok_or_else(|| anyhow!("Build an executable entry with a nonempty image"))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Fpga {
    firmware: Target,
}

#[derive(serde::Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Target {
    entry: String,
    #[serde(default = "word_width")]
    width: u8,
}

fn word_width() -> u8 {
    32
}

/// A checked-in binding wins over active tabs. Only the IDE workspace may
/// supply a source, never an absolute path or a file outside the project.
fn target(files: &Files, selected: &str) -> Result<Target> {
    let Some(text) = files.get(project::FPGA) else {
        ensure!(
            (ember(selected) || asm(selected)) && files.contains_key(selected),
            "Select an Ember or ASM entry"
        );
        return Ok(Target {
            entry: selected.into(),
            width: word_width(),
        });
    };
    let config: Fpga = toml::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| anyhow!("fpga.toml · {e}"))?;
    let target = config.firmware;
    let path = &target.entry;
    ensure!(
        project::valid(path) && (ember(path) || asm(path)),
        "fpga.toml · firmware.entry must be a workspace-relative Ember or ASM path"
    );
    ensure!(
        files.contains_key(path),
        "fpga.toml · Missing firmware entry {path}"
    );
    ensure!(
        matches!(target.width, 8 | 16 | 32),
        "fpga.toml · firmware.width must be 8, 16 or 32 bits"
    );
    Ok(target)
}

fn publish(root: &Path, target: &Target, image: &ember_asm::Program) -> Result<()> {
    rom::publish_with_width(
        root,
        &target.entry,
        &image.words,
        image.memory_bytes,
        image.stack_bytes,
        image.stack_enabled,
        target.width,
    )
}

/// One software snapshot is valid for exactly one programming request. Keep
/// the inputs until programming starts so edits arriving during routing can
/// invalidate the request too. The ordinary CPU build continues independently.
pub(super) struct Flash {
    root: PathBuf,
    target: Target,
    files: Files,
    compiler: Option<Engine>,
    locks: Files,
}

impl Flash {
    fn compile(ide: &Ide, root: &Path, target: Target) -> Result<Self> {
        ensure!(
            !ide.project.guest && ide.project.root.as_deref() == Some(root),
            "Open a local folder containing the software and RTL"
        );
        ensure!(
            ide.folders.conflicts.is_empty(),
            "Resolve workspace file conflicts before building firmware"
        );
        let compiler = Engine::compiler_only();
        compiler.send(Command::Build {
            files: ide.project.files.clone(),
            entry: target.entry.clone(),
            run: None,
        });
        Ok(Self {
            root: root.into(),
            target,
            files: ide.project.files.clone(),
            compiler: Some(compiler),
            locks: Files::new(),
        })
    }

    fn current(&self, ide: &Ide, root: &Path) -> bool {
        !ide.project.guest
            && ide.folders.conflicts.is_empty()
            && ide.project.root.as_deref() == Some(root)
            && root == self.root
            && (self.files.contains_key(project::FPGA) || self.target.entry == ide.build_target())
            && self.files == ide.project.files
    }

    fn result(&mut self) -> Result<Option<Arc<Output>>> {
        let Some(compiler) = &self.compiler else {
            return Ok(None);
        };
        while let Some(event) = compiler.poll() {
            match event {
                Event::Files(files) => {
                    // Preserve the dependency pins produced by a successful
                    // compile without touching the debugger's remote sources.
                    self.locks.extend(files.into_iter().filter(|(path, _)| {
                        (path == "ember.lock" || path.ends_with("/ember.lock"))
                            && super::project::valid(path)
                    }));
                }
                Event::Built(out) => {
                    ensure!(out.entry == self.target.entry, "Firmware entry changed");
                    program(&out)?;
                    return Ok(Some(out));
                }
                Event::Error(message) => bail!("{message}"),
                _ => bail!("Unexpected firmware compiler response"),
            }
        }
        Ok(None)
    }

    fn stage(
        &mut self,
        out: &Output,
        ide: &mut Ide,
        root: &Path,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Result<()> {
        ensure!(
            self.current(ide, root) && out.entry == self.target.entry,
            "Firmware inputs changed. Build again."
        );
        let image = program(out)?;
        if !self.locks.is_empty() {
            self.files.extend(self.locks.clone());
            ide.receive(Event::Files(std::mem::take(&mut self.locks)), w, cx);
            ensure!(
                self.current(ide, root),
                "Dependency pins changed. Build again."
            );
        }
        publish(root, &self.target, image)?;
        self.compiler = None;
        Ok(())
    }
}

impl Ide {
    pub(super) fn hardware_progress(
        &self,
        cx: &gpui::App,
    ) -> Option<ember_latch::HardwareProgress> {
        if self
            .flash
            .as_ref()
            .is_some_and(|job| job.compiler.is_some())
        {
            return Some(ember_latch::HardwareProgress::firmware());
        }
        self.rtl.as_ref()?.read(cx).hardware_progress()
    }

    pub(super) fn build_and_flash(&mut self, w: &mut Window, cx: &mut Cx) -> Result<()> {
        ensure!(self.flash.is_none(), "Build & Flash is already in progress");
        ensure!(!self.project.guest, "Fork the shared workspace first");
        let from_rtl = self.rtl_active;
        let rtl = self.enter_rtl(w, cx)?;
        self.rtl_message = None;
        let root = rtl.read(cx).root().to_owned();
        let same_project = self.project.root.as_deref() == Some(&root);
        let entry = self.build_target().to_owned();
        ensure!(
            same_project || from_rtl || entry.is_empty(),
            "The active RTL design is in a different folder. Open the software and RTL in one local folder to embed firmware."
        );
        // A standalone RTL example must never inherit an unrelated project's
        // binary. Firmware-enabled designs always receive a fresh compile.
        if !same_project || (entry.is_empty() && !self.project.files.contains_key(project::FPGA)) {
            return rtl.update(cx, |s, c| s.start_rtl_flash(w, c));
        }
        let target = target(&self.project.files, &entry)?;
        rtl.update(cx, |s, c| s.preflight_flash(w, c))?;
        let message = format!(
            "Building firmware · {} · {} bits",
            target.entry, target.width
        );
        self.flash = Some(Flash::compile(self, &root, target)?);
        self.log(message);
        cx.notify();
        Ok(())
    }

    /// A project or editor mutation drops the old compiler receiver immediately.
    /// Latch owns the last safety check once programming is underway.
    pub(super) fn cancel_firmware(&mut self, cx: &mut Cx) {
        let Some(job) = self.flash.take() else { return };
        if job.compiler.is_none() {
            if let Some(rtl) = &self.rtl {
                rtl.update(cx, |s, c| s.cancel_flash(c));
            }
        } else if self.rtl_active {
            self.rtl_notice("Firmware build canceled. The workspace changed.", cx);
        } else {
            self.log("Firmware build canceled. The workspace changed.");
        }
        cx.notify();
    }

    pub(super) fn poll_flash(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(mut job) = self.flash.take() else {
            return;
        };
        let Some(rtl) = self.rtl.clone() else { return };
        if job.compiler.is_none() && !rtl.read(cx).flash_active() {
            cx.notify();
            return;
        }
        let root = rtl.read(cx).root().to_owned();
        if !job.current(self, &root) {
            self.flash = Some(job);
            self.cancel_firmware(cx);
            return;
        }
        let ready = job.result().and_then(|out| {
            let Some(out) = out else { return Ok(()) };
            let active = self.enter_rtl(w, cx)?;
            ensure!(
                active == rtl && active.read(cx).root() == root,
                "Active RTL project changed"
            );
            rtl.update(cx, |s, c| s.preflight_flash(w, c))?;
            job.stage(&out, self, &root, w, cx)?;
            self.rtl_message = None;
            rtl.update(cx, |s, c| s.start_flash(w, c))
        });
        match ready {
            Ok(()) => self.flash = Some(job),
            Err(error) => {
                let msg = format!("Build & Flash · {error}");
                if self.rtl_active {
                    self.rtl_notice(msg, cx);
                } else {
                    self.error(msg);
                }
                cx.notify();
            }
        }
    }

    fn firmware_program(&self) -> Result<&ember_asm::Program> {
        ensure!(
            self.work == Work::Idle && self.pending.is_none(),
            "Wait for the current build to finish"
        );
        ensure!(
            self.folders.conflicts.is_empty(),
            "Resolve workspace file conflicts before exporting firmware"
        );
        let out = self
            .output
            .as_ref()
            .filter(|out| !self.changed && out.entry == self.build_target())
            .ok_or_else(|| {
                anyhow::anyhow!("Build the current Ember or ASM entry before exporting firmware")
            })?;
        program(out)
    }

    pub(crate) fn current_binary(&self) -> Result<Vec<u8>> {
        Ok(rom::binary(&self.firmware_program()?.words))
    }

    pub(crate) fn export_firmware(&mut self) -> Result<()> {
        ensure!(!self.project.guest, "Fork the shared workspace first");
        let root = self.project.root.as_deref().ok_or_else(|| {
            anyhow::anyhow!("Open a local folder containing the software and RTL")
        })?;
        let target = target(&self.project.files, self.build_target())?;
        ensure!(
            self.build_target() == target.entry,
            "fpga.toml selects {}. Build that entry before exporting, or use Build & Flash.",
            target.entry
        );
        let program = self.firmware_program()?;
        publish(root, &target, program)?;
        self.log(format!(
            "Exported {} · {} × {} bits · .ember-firmware/firmware.bin and firmware.hex\nUse $readmemh(\"firmware.hex\", mem) in the RTL, then rebuild before packing.",
            target.entry, program.words.len() * 32 / target.width as usize, target.width
        ));
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn validates_workspace_firmware_binding() {
    let mut files = Files::from([
        ("app/main.mbr".into(), "fn main() {}".into()),
        ("boot.asm".into(), "halt".into()),
    ]);
    assert_eq!(target(&files, "boot.asm").unwrap().entry, "boot.asm");
    files.insert(project::FPGA.into(), project::fpga_template("app/main.mbr"));
    let pinned = target(&files, "boot.asm").unwrap();
    assert_eq!(pinned.entry, "app/main.mbr");
    assert_eq!(pinned.width, 32);
    files.insert(
        project::FPGA.into(),
        "[firmware]\nentry = 'boot.asm'".into(),
    );
    assert_eq!(target(&files, "app/main.mbr").unwrap().width, 32);
    for config in [
        "",
        "[firmware]",
        "invalid configuration",
        "[firmware]\nentry = 'missing.mbr'",
        "[firmware]\nentry = '/boot.asm'",
        "[firmware]\nentry = '../boot.asm'",
        "[firmware]\nentry = 'fpga.toml'",
        "[firmware]\nentry = 'boot.asm'\nwidth = 64",
        "[firmware]\nentry = 'boot.asm'\nwidht = 16",
    ] {
        files.insert(project::FPGA.into(), config.into());
        let err = target(&files, "boot.asm").unwrap_err();
        assert!(err.to_string().contains(project::FPGA), "{err}");
    }
}

#[cfg(all(test, feature = "ui-tests"))]
fn compile(ide: &Ide, root: &Path) -> Result<Flash> {
    Flash::compile(ide, root, target(&ide.project.files, ide.build_target())?)
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn exports_only_the_latest_successful_software_build(cx: &mut gpui::TestAppContext) {
    use super::{Action, Project};
    use std::{
        fs,
        time::{Duration, Instant},
    };

    cx.update(gpui_kit::init);
    let folder = tempfile::tempdir().unwrap();
    fs::write(
        folder.path().join("main.asm"),
        "@asm:byte 1,2,3,4\n#8\nhalt",
    )
    .unwrap();
    fs::write(folder.path().join("main.mbr"), "fn main() {}").unwrap();
    let (ide, cx) = cx.add_window_view(|w, cx| {
        Ide::with_project(Project::open(folder.path()).unwrap(), "Ready".into(), w, cx)
    });
    let mut build = |name: &str| {
        cx.update(|w, cx| {
            ide.update(cx, |s, cx| {
                s.open(name, None, w, cx);
                s.act(Action::Build, w, cx);
                assert!(s.export_firmware().is_err());
            });
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if cx.update(|w, cx| {
                ide.update(cx, |s, cx| {
                    s.poll(w, cx);
                    assert!(Instant::now() < deadline, "{}", s.status);
                    s.work == Work::Idle
                })
            }) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        cx.update(|_, cx| {
            ide.update(cx, |s, _| {
                s.export_firmware().unwrap();
                let image = s.current_binary().unwrap();
                let saved = fs::read(folder.path().join(".ember-firmware/firmware.bin")).unwrap();
                assert_eq!(image, saved);
                s.source_changed();
                assert!(s.export_firmware().is_err());
                assert!(s.current_binary().is_err());
                image
            })
        })
    };
    let asm = build("main.asm");
    assert_eq!(&asm[..8], &[1, 2, 3, 4, 0, 0, 0, 0]);
    assert_ne!(asm, build("main.mbr"));
}

#[cfg(all(test, feature = "ui-tests"))]
fn wait_for_firmware(job: &mut Flash) -> Result<Arc<Output>> {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(out) = job.result()? {
            return Ok(out);
        }
        assert!(Instant::now() < deadline, "Firmware compiler timeout");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn build_and_flash_compiles_unsaved_buffers_without_replacing_cpu(cx: &mut gpui::TestAppContext) {
    use super::{Project, Step};
    use std::{
        fs,
        time::{Duration, Instant},
    };

    cx.update(gpui_kit::init);
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    fs::write(root.join("main.asm"), "mov a, 42\nhalt").unwrap();
    fs::write(root.join("main.mbr"), "fn main() {}").unwrap();
    let (ide, cx) = cx.add_window_view(|w, cx| {
        Ide::with_project(Project::open(&root).unwrap(), "Ready".into(), w, cx)
    });
    cx.update(|w, cx| {
        ide.update(cx, |s, cx| {
            s.open("main.asm", None, w, cx);
            s.build(Some(Step::Pause), cx);
        })
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while !cx.update(|w, cx| {
        ide.update(cx, |s, cx| {
            s.poll(w, cx);
            s.frame.is_some()
        })
    }) {
        assert!(Instant::now() < deadline, "CPU did not pause");
        std::thread::sleep(Duration::from_millis(5));
    }
    cx.update(|w, cx| {
        ide.update(cx, |s, cx| {
            let old_image = s.output.clone().unwrap();
            let pc = s.frame.as_ref().unwrap().pc;
            s.put(
                "main.asm".into(),
                "@asm:byte 1,2,3,4\n#8\nhalt".into(),
                w,
                cx,
            );
            s.modified(w, cx);

            let mut job = compile(s, &root).unwrap();
            let out = wait_for_firmware(&mut job).unwrap();
            job.stage(&out, s, &root, w, cx).unwrap();
            let image = root.join(".ember-firmware/firmware.bin");
            let asm = fs::read(&image).unwrap();
            assert_eq!(&asm[..8], &[1, 2, 3, 4, 0, 0, 0, 0]);
            assert_eq!(
                fs::read_to_string(root.join("main.asm")).unwrap(),
                "mov a, 42\nhalt"
            );

            s.open("main.mbr", None, w, cx);
            assert!(!job.current(s, &root));
            let mut job = compile(s, &root).unwrap();
            let out = wait_for_firmware(&mut job).unwrap();
            job.stage(&out, s, &root, w, cx).unwrap();
            assert_ne!(asm, fs::read(image).unwrap());
            assert!(Arc::ptr_eq(&old_image, s.output.as_ref().unwrap()));
            assert_eq!(s.frame.as_ref().unwrap().pc, pc);
            assert!(s.debugging() && s.changed);
        })
    });
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn pinned_ember_ignores_active_asm_and_stages_a_halfword_image(cx: &mut gpui::TestAppContext) {
    use super::Project;
    use std::fs;
    cx.update(gpui_kit::init);
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    fs::create_dir(root.join("os")).unwrap();
    fs::write(root.join("os/main.mbr"), "fn main() {}").unwrap();
    fs::write(root.join("boot.asm"), "halt").unwrap();
    fs::write(root.join("rom.sv"), "module rom; endmodule").unwrap();
    let config = "[firmware]\nentry = 'os/main.mbr'\nwidth = 16";
    fs::write(root.join(project::FPGA), config).unwrap();
    let (ide, cx) = cx.add_window_view(|w, cx| {
        Ide::with_project(Project::open(&root).unwrap(), "Ready".into(), w, cx)
    });
    cx.update(|w, cx| {
        ide.update(cx, |s, cx| {
            s.open("boot.asm", None, w, cx);
            assert_eq!(s.build_target(), "boot.asm");
            let mut job = compile(s, &root).unwrap();
            let out = wait_for_firmware(&mut job).unwrap();
            assert_eq!(out.entry, "os/main.mbr");
            s.open("os/main.mbr", None, w, cx);
            assert!(job.current(s, &root));
            s.open("boot.asm", None, w, cx);
            job.stage(&out, s, &root, w, cx).unwrap();
            assert_eq!(s.build_target(), "boot.asm");
            let dir = root.join(".ember-firmware");
            let image = fs::read_to_string(dir.join("firmware.hex")).unwrap();
            let bytes = rom::binary(&program(&out).unwrap().words);
            assert_eq!(image.lines().count(), bytes.len() / 2);
            for (line, pair) in image.lines().zip(bytes.chunks_exact(2)) {
                assert_eq!(line, format!("{:02X}{:02X}", pair[1], pair[0]));
            }
            assert!(s.export_firmware().is_err());
            s.put(project::FPGA.into(), config.replace("16", "8"), w, cx);
            assert!(!job.current(s, &root));
            assert_eq!(compile(s, &root).unwrap().target.width, 8);
            s.put(
                project::FPGA.into(),
                config.replace("os/", "missing/"),
                w,
                cx,
            );
            assert!(compile(s, &root).is_err());
            assert_eq!(fs::read_to_string(dir.join("firmware.hex")).unwrap(), image);
        })
    });
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn failed_or_obsolete_firmware_cannot_replace_a_good_image(cx: &mut gpui::TestAppContext) {
    use super::Project;
    use std::fs;
    cx.update(gpui_kit::init);
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    fs::write(root.join("main.asm"), "halt").unwrap();
    rom::publish(&root, "main.asm", &[123], 4096, 0, false).unwrap();
    let (ide, cx) = cx.add_window_view(|w, cx| {
        Ide::with_project(Project::open(&root).unwrap(), "Ready".into(), w, cx)
    });
    cx.update(|w, cx| {
        ide.update(cx, |s, cx| {
            let other = tempfile::tempdir().unwrap();
            assert!(compile(s, other.path()).is_err());
            s.folders.conflicts.push("main.asm".into());
            assert!(compile(s, &root).is_err());
            s.folders.conflicts.clear();
            let mut old = compile(s, &root).unwrap();
            let out = wait_for_firmware(&mut old).unwrap();
            assert!(old.stage(&out, s, other.path(), w, cx).is_err());
            s.flash = Some(compile(s, &root).unwrap());
            s.put("main.asm".into(), "bad instruction".into(), w, cx);
            s.modified(w, cx);
            assert!(s.flash.is_none());
            assert!(old.stage(&out, s, &root, w, cx).is_err());
            let mut failed = compile(s, &root).unwrap();
            let error = wait_for_firmware(&mut failed).err().unwrap().to_string();
            assert!(error.contains("main.asm:1:"), "{error}");
            assert_eq!(
                fs::read(root.join(".ember-firmware/firmware.bin")).unwrap(),
                123u32.to_le_bytes()
            );
        })
    });
}

#[cfg(all(test, debug_assertions, feature = "ui-tests"))]
#[gpui::test]
fn hardware_progress_stays_in_both_editors_footer(cx: &mut gpui::TestAppContext) {
    use super::Project;
    use gpui::{px, size};
    cx.update(gpui_kit::init);
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    std::fs::write(root.join("main.mbr"), "fn main() {}").unwrap();
    std::fs::write(root.join("top.sv"), "module top; endmodule\n").unwrap();
    let (ide, cx) = cx.add_window_view(|w, c| {
        Ide::with_project(Project::open(&root).unwrap(), "Ready".into(), w, c)
    });
    for (width, rtl) in [(840., false), (1280., true)] {
        cx.simulate_resize(size(px(width), px(700.)));
        cx.update(|w, c| {
            ide.update(c, |s, c| {
                if rtl {
                    s.enter_rtl(w, c).unwrap();
                }
                // Keep the firmware phase pending without submitting a build
                // or reaching any board endpoint.
                s.flash = Some(Flash {
                    root: root.clone(),
                    files: s.project.files.clone(),
                    target: target(&s.project.files, s.build_target()).unwrap(),
                    compiler: Some(Engine::compiler_only()),
                    locks: Files::new(),
                });
            });
            w.refresh();
            w.draw(c).clear(c);
        });
        let bar = cx.debug_bounds("hardware-progress").unwrap();
        assert!(bar.top() >= px(674.) && bar.bottom() <= px(700.));
        assert!(bar.size.width > px(70.) && bar.right() <= px(width));
        cx.update(|w, c| {
            ide.update(c, |s, _| s.flash = None);
            w.refresh();
            w.draw(c).clear(c);
        });
        assert!(cx.debug_bounds("hardware-progress").is_none());
    }
}
