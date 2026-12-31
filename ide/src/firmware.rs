//! Use the compiler's immutable load image, never a running CPU's writable RAM.
use super::{Ide, Work};
use anyhow::{Result, ensure};
use ember_latch::rom;

impl Ide {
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
        ensure!(
            out.diagnostics.is_empty() && out.build.error.is_none(),
            "Fix build errors before exporting firmware"
        );
        out.build
            .program
            .as_ref()
            .filter(|p| !p.words.is_empty())
            .ok_or_else(|| anyhow::anyhow!("Build an executable entry with a nonempty image"))
    }

    pub(crate) fn current_binary(&self) -> Result<Vec<u8>> {
        Ok(rom::binary(&self.firmware_program()?.words))
    }

    pub(crate) fn export_firmware(&mut self) -> Result<()> {
        ensure!(!self.project.guest, "Fork the shared workspace first");
        let root = self.project.root.as_deref().ok_or_else(|| {
            anyhow::anyhow!("Open a local folder containing the software and RTL")
        })?;
        let program = self.firmware_program()?;
        let entry = self.build_target();
        rom::publish(
            root,
            entry,
            &program.words,
            program.memory_bytes,
            program.stack_bytes,
            program.stack_enabled,
        )?;
        self.log(format!(
            "Exported {entry} · {} words · .ember-firmware/firmware.bin and firmware.hex\nUse $readmemh(\"firmware.hex\", mem) in the RTL, then rebuild before packing.",
            program.words.len()
        ));
        Ok(())
    }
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
