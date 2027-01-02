//! One user confirmation authorizes one new route for one specific session.
//! Normal builds, auto-build, file export and "Pack → Lab" never enter this path.
use super::*;

const TANG_PART: &str = "GW2AR-LV18QN88C8/I7";

pub(super) struct Plan {
    grant: lab::Reservation,
    software: bool,
    version: u64,
    firmware: Option<String>,
    top: String,
    project: PathBuf,
    saved: BTreeMap<PathBuf, String>,
}

impl Plan {
    // Check the original disk contents off the UI thread immediately after
    // packing. The hardware tool consumes editor buffers (which may be dirty).
    // A conflicting external edit or new/deleted HDL file cancels the handoff.
    pub(super) fn verify_files(&self) -> Result<()> {
        verify_saved(&self.project, &self.saved)
    }

    fn current(&self, s: &Latch) -> Result<()> {
        self.grant.verify(&s.lab)?;
        let p = &s.fpga;
        ensure!(
            self.version == p.version
                && self.project == s.source
                && self.top == p.config.top
                && p.config.board.device == TANG_PART
                && rom::current(&s.root, self.firmware.as_deref()),
            "The design or firmware changed. Run Build & Flash again."
        );
        Ok(())
    }

    fn routed(&self, s: &Latch) -> Result<()> {
        self.current(s)?;
        let p = &s.fpga;
        let Some(run) = &p.last else {
            anyhow::bail!("Hardware build failed. See Issues.");
        };
        ensure!(
            p.ready()
                && run.build.top == self.top
                && run.build.device == TANG_PART
                && run.firmware == self.firmware,
            "A fresh, successful route is required. Check Pins and Issues."
        );
        check_timing(run.report.timing_met())
    }
}

fn check_timing(result: Option<bool>) -> Result<()> {
    ensure!(
        result == Some(true),
        "Build & Flash requires passing clock timing. See Timing."
    );
    Ok(())
}

fn verify_saved(source: &Path, saved: &BTreeMap<PathBuf, String>) -> Result<()> {
    let paths = project::collect(source)?;
    ensure!(
        paths.len() == saved.len(),
        "The HDL file list changed on disk. Refresh the project and rebuild."
    );
    for path in paths {
        ensure!(
            saved.get(&path) == Some(&project::load(&path)?),
            "{} changed on disk. Refresh the project and rebuild.",
            label(&path)
        );
    }
    Ok(())
}

impl Latch {
    pub fn hardware_progress(&self) -> Option<HardwareProgress> {
        if self.lab.programming {
            return Some(HardwareProgress {
                label: "Programming FPGA…",
                step: self.lab.program_steps,
                total: self.lab.program_steps,
            });
        }
        let p = &self.fpga;
        let job = p.running.as_ref()?;
        Some(job.progress(p.flight.as_ref().map(|plan| plan.software)))
    }

    pub fn flash_status(&self) -> Option<&'static str> {
        self.flash_active().then(|| {
            self.hardware_progress()
                .map_or("Awaiting confirmation…", |progress| progress.label)
        })
    }

    pub fn flash_active(&self) -> bool {
        self.lab.programming || self.fpga.flight.is_some()
    }

    // Once the POST has been submitted, the board service must finish the
    // operation. Before that point, invalidate every pending continuation.
    pub fn cancel_flash(&mut self, c: &mut Context<Self>) {
        if self.fpga.flight.take().is_some() {
            self.fpga.version += 1;
            self.lab.invalidate();
            self.lab
                .flash_notice("Build & Flash cancelled. No image sent.".into());
            self.fpga.notice = Some("Build & Flash cancelled. No image sent.".into());
            c.notify();
        }
    }

    fn flash_failed(&mut self, error: anyhow::Error, c: &mut Context<Self>) {
        self.fpga.flight = None;
        self.fpga.notice = None;
        let message = format!("Build & Flash stopped. {error:#}");
        self.fpga.error = Some(message.clone());
        self.lab.flash_notice(message);
        c.notify();
    }

    fn check_hardware(&mut self) -> Result<()> {
        let p = &mut self.fpga;
        ensure!(
            self.docs.iter().any(|d| project::is_source(&d.path)),
            "Open a project with Verilog or SystemVerilog sources."
        );
        ensure!(
            p.config.enabled,
            "Enable Hardware and configure the Tang Nano 20K first."
        );
        ensure!(
            !p.config.top.is_empty() && self.docs.iter().any(|d| d.modules.contains(&p.config.top)),
            "Choose the hardware top in Setup."
        );
        ensure!(
            p.config.board.device == TANG_PART,
            "Choose the Tang Nano 20K device ({TANG_PART}) in Setup."
        );
        ensure!(
            valid_clock(p.config.board.clock_mhz),
            "Set the target clock in Setup."
        );
        ensure!(
            !p.text().trim().is_empty(),
            "Assign the hardware pins or import a CST file in Pins."
        );
        p.tools = hardware::tools();
        ensure!(p.tools.yosys.is_some(), "Install Yosys or set LATCH_YOSYS.");
        ensure!(
            p.tools.nextpnr.is_some(),
            "Install nextpnr-himbaechel or set LATCH_NEXTPNR."
        );
        ensure!(
            p.tools.pack.is_some(),
            "Install gowin_pack or set LATCH_GOWIN_PACK."
        );
        Ok(())
    }

    /// Called before compiling software, then again before asking to program.
    /// No build is queued on a future handoff. A reservation must be held now.
    pub fn preflight_flash(&mut self, w: &mut Window, c: &mut Context<Self>) -> Result<()> {
        ensure!(!self.memory_only, "{}", crate::LOCAL_TOOLS);
        ensure!(
            !self.flash_active(),
            "Build & Flash is already in progress."
        );
        ensure!(
            self.fpga.running.is_none(),
            "Wait for the current hardware build to finish."
        );
        if let Err(e) = self.check_hardware() {
            self.hardware_action(Action::Show, w, c);
            self.fpga.page = Page::Setup;
            self.fpga.error = Some(e.to_string());
            c.notify();
            return Err(e);
        }
        if let Err(e) = self.lab.reservation() {
            self.perform(Op::Lab, w, c);
            self.lab.flash_notice(e.to_string());
            c.notify();
            return Err(e);
        }
        Ok(())
    }

    /// Use a freshly exported Ember/ASM image.
    pub fn start_flash(&mut self, w: &mut Window, c: &mut Context<Self>) -> Result<()> {
        self.confirm_flash(true, w, c)
    }

    /// A standalone RTL project such as the UART probe has no software image.
    pub fn start_rtl_flash(&mut self, w: &mut Window, c: &mut Context<Self>) -> Result<()> {
        self.confirm_flash(false, w, c)
    }

    fn confirm_flash(
        &mut self,
        software: bool,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> Result<()> {
        self.preflight_flash(w, c)?;
        self.refresh_firmware(w, c);
        let image = rom::read(&self.root)?;
        ensure!(
            !software || image.is_some(),
            "Build and export the software image before programming."
        );
        let firmware = match &image {
            Some(image) => format!(
                "{} → firmware.hex ({} × {} bits, {}). Check that the design loads it with $readmemh.",
                image.entry,
                image.elements,
                image.width,
                &image.digest[..12]
            ),
            None => "Standalone RTL with no exported firmware.".to_owned(),
        };
        let p = &mut self.fpga;
        let grant = self.lab.reservation()?;
        let detail = format!(
            "Tang Nano 20K · {}\n{} · {} MHz\n{}\n\nVerify pin assignments first. This will synthesize the current editor buffers, route, pack and replace the running design in SRAM. Persistent flash stays intact.",
            grant.endpoint(),
            p.config.top,
            p.config.board.clock_mhz,
            firmware
        );
        let plan = Arc::new(Plan {
            grant,
            software,
            version: p.version,
            firmware: image.map(|i| i.digest),
            top: p.config.top.clone(),
            project: self.source.clone(),
            saved: self
                .docs
                .iter()
                .map(|d| (d.path.clone(), d.saved.clone()))
                .collect(),
        });
        // Cancel any pending idle build, including the one scheduled by export.
        p.waiting = false;
        p.queued = false;
        p.flight = Some(plan.clone());
        let prompt = w.prompt(
            PromptLevel::Warning,
            "Build & Flash to SRAM?",
            Some(&detail),
            &[
                PromptButton::ok("Build & Flash"),
                PromptButton::cancel("Cancel"),
            ],
            c,
        );
        c.spawn_in(w, async move |view, c| {
            let approved = prompt.await.ok() == Some(0);
            let _ = view.update_in(c, |s, w, c| {
                if !s
                    .fpga
                    .flight
                    .as_ref()
                    .is_some_and(|p| Arc::ptr_eq(p, &plan))
                {
                    return;
                }
                if !approved {
                    s.fpga.flight = None;
                    c.notify();
                    return;
                }
                if let Err(e) = plan.current(s) {
                    s.flash_failed(e, c);
                    return;
                }
                s.tab = DockTab::Hardware;
                s.dock = true;
                s.zoomed = false;
                s.fpga.config.route = true;
                s.build_hardware(true, w, c);
            });
        })
        .detach();
        c.notify();
        Ok(())
    }

    pub(super) fn route_for_flash_finished(&mut self, w: &mut Window, c: &mut Context<Self>) {
        let Some(plan) = &self.fpga.flight else {
            return;
        };
        if let Err(e) = plan.routed(self) {
            if self
                .fpga
                .last
                .as_ref()
                .is_some_and(|r| r.build.success && r.report.timing_met() != Some(true))
            {
                self.fpga.page = Page::Timing;
            }
            self.flash_failed(e, c);
            return;
        }
        self.pack_result(None, w, c);
    }

    pub(super) fn pack_for_flash_finished(
        &mut self,
        bytes: Option<Vec<u8>>,
        w: &mut Window,
        c: &mut Context<Self>,
    ) {
        let Some(plan) = self.fpga.flight.take() else {
            return;
        };
        let result = (|| -> Result<()> {
            plan.routed(self)?;
            let data = bytes.ok_or_else(|| {
                anyhow::anyhow!(
                    "{}",
                    self.fpga
                        .error
                        .as_deref()
                        .unwrap_or("Packing failed. Check Issues.")
                )
            })?;
            self.load_approved_sram(
                &plan.grant,
                data,
                format!("{} · {TANG_PART}", plan.top),
                w,
                c,
            )?;
            self.lab.program_steps = HardwareProgress::programming(plan.software).total;
            Ok(())
        })();
        if let Err(e) = result {
            self.flash_failed(e, c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{check_timing, verify_saved};
    use std::{collections::BTreeMap, fs};

    #[test]
    fn automatic_load_requires_a_positive_timing_result() {
        assert!(check_timing(Some(true)).is_ok());
        assert!(check_timing(Some(false)).is_err());
        assert!(check_timing(None).is_err());
    }

    #[test]
    fn disk_edits_and_file_set_changes_cancel_the_handoff() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let file = root.join("cpu.sv");
        let saved = BTreeMap::from([(file.clone(), "old".to_owned())]);
        fs::write(&file, "old").unwrap();
        assert!(verify_saved(&root, &saved).is_ok());
        fs::write(&file, "new").unwrap();
        assert!(verify_saved(&root, &saved).is_err());
        fs::write(&file, "old").unwrap();
        fs::write(root.join("added.vh"), "").unwrap();
        assert!(verify_saved(&root, &saved).is_err());
        fs::remove_file(&file).unwrap();
        assert!(verify_saved(&root, &saved).is_err());
    }
}

// The actual Lab server checks credentials and ownership. The only
// programmer on this private test port validates bytes and records one
// upload. Neither openFPGALoader nor a serial device is used.
#[cfg(all(test, feature = "ui-tests", target_os = "linux"))]
#[gpui::test]
fn build_and_flash_once_to_reserved_sram(cx: &mut gpui::TestAppContext) {
    exercise_sram_upload(cx, false);
}

#[cfg(all(test, feature = "ui-tests", target_os = "linux"))]
#[gpui::test]
fn build_and_flash_once_to_reserved_sram_with_rom(cx: &mut gpui::TestAppContext) {
    exercise_sram_upload(cx, true);
}

#[cfg(all(test, feature = "ui-tests", target_os = "linux"))]
fn exercise_sram_upload(cx: &mut gpui::TestAppContext, software: bool) {
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};

    let tools = hardware::tools();
    if tools.yosys.is_none() || tools.nextpnr.is_none() || tools.pack.is_none() {
        return;
    }
    struct Host(Child);
    impl Drop for Host {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let source = if software {
        // Keep the ROM in the synthesized design by driving a pin from it.
        r#"module uart_probe(input wire clk, input wire uart_rx, output reg uart_tx);
  reg [31:0] mem [0:3];
  initial $readmemh("firmware.hex", mem);
  reg [1:0] address = 0;
  always @(posedge clk) begin
    address <= address + 1'b1;
    uart_tx <= uart_rx ^ mem[address][0];
  end
endmodule"#
    } else {
        include_str!("../../examples/UartProbe/uart_probe.v")
    };
    fs::write(root.join("uart_probe.v"), source).unwrap();
    let received = root.join("received.fs");
    let mut host = Host(
        Command::new("python3")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lab"))
            .args([
                "-B",
                "-u",
                "-c",
                r#"
from server import Bench, Server
from board import UART, validate_fs
import sys
class Sink:
    loader = True
    allow_flash = True
    def run(self, op, data):
        assert op == "sram"
        validate_fs(data)
        with open(sys.argv[1], "xb") as f:
            f.write(data)
with Server(("127.0.0.1",0), Bench(UART(None,115200), Sink()), {"holder":"a"*40}) as server:
    print(server.server_port)
    server.serve_forever()
"#,
            ])
            .arg(&received)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut port = String::new();
    BufReader::new(host.0.stdout.take().unwrap())
        .read_line(&mut port)
        .unwrap();
    let url = format!("http://127.0.0.1:{}", port.trim().parse::<u16>().unwrap());
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|w, c| Latch::new(Some(root.clone()), w, c));
    cx.update(|w, c| {
        view.update(c, |s, c| {
            let p = &mut s.fpga;
            p.config.enabled = true;
            p.config.board =
                serde_json::from_str(include_str!("../../Boards/Tang Nano 20K.json")).unwrap();
            p.config.constraints.insert(
                p.config.top.clone(),
                include_str!("../../examples/UartProbe/uart_probe.cst").into(),
            );
            assert!(s.preflight_flash(w, c).is_err());
            assert!(s.tab == DockTab::Lab);
            s.lab.reserve_fixture(&url);
            assert!(s.start_flash(w, c).is_err()); // no firmware export
            s.start_rtl_flash(w, c).unwrap();
            assert!(s.flash_active());
            assert!(s.start_rtl_flash(w, c).is_err());
        })
    });
    cx.cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!received.exists());
    cx.update(|w, c| {
        view.update(c, |s, c| {
            s.start_rtl_flash(w, c).unwrap();
            s.hardware_changed(w, c);
            assert!(!s.flash_active());
        })
    });
    cx.cx.simulate_prompt_answer("Build & Flash");
    cx.run_until_parked();
    assert!(!received.exists());
    if software {
        let export =
            |first| rom::publish(&root, "boot.asm", &[first, 0, 1, 1], 4096, 256, true).unwrap();
        export(0x04030200);
        cx.update(|w, c| view.update(c, |s, c| s.start_flash(w, c).unwrap()));
        // Replace the assembly image while the first confirmation is open.
        // Approval of that prompt must never program either image.
        export(0x04030201);
        cx.cx.simulate_prompt_answer("Build & Flash");
        cx.run_until_parked();
        cx.read(|c| {
            let s = view.read(c);
            assert!(!s.flash_active());
            assert!(s.fpga.running.is_none() && s.fpga.last.is_none());
        });
        assert!(!received.exists());
        cx.update(|w, c| view.update(c, |s, c| s.start_flash(w, c).unwrap()));
    } else {
        cx.update(|w, c| view.update(c, |s, c| s.start_rtl_flash(w, c).unwrap()));
    }
    cx.cx.simulate_prompt_answer("Build & Flash");
    cx.run_until_parked();
    cx.read(|c| {
        let s = view.read(c);
        assert!(!s.flash_active());
        assert!(
            s.tab == DockTab::Lab,
            "{:?} {:?}",
            s.fpga.error,
            s.fpga.report().map(|r| r.summary())
        );
        assert!(s.fpga.ready());
        let run = s.fpga.last.as_ref().unwrap();
        if software {
            let image = rom::read(&root).unwrap().unwrap();
            assert_eq!(run.firmware.as_deref(), Some(image.digest.as_str()));
            assert_eq!(
                fs::read_to_string(run.build.path("project/firmware.hex")).unwrap(),
                image.text
            );
            assert!(image.text.starts_with("04030201\n"));
        }
        assert!(fs::read(&received).unwrap() == fs::read(run.build.path("design.fs")).unwrap());
    });
}
