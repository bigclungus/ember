use super::*;

fn library() -> PathBuf {
    project::support().join("Boards")
}

// Keep file names independent of characters in the project path or board name.
fn key(bytes: &[u8]) -> String {
    format!(
        "{:016x}.json",
        bytes
            .iter()
            .fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(*b))
                .wrapping_mul(0x100000001b3))
    )
}
fn settings_path(source: &Path) -> PathBuf {
    project::support()
        .join("Hardware")
        .join(key(source.as_os_str().as_encoded_bytes()))
}
fn make_profile(board: &Profile, name: &str, text: &str) -> Profile {
    let mut next = board.clone();
    next.name = name.to_owned();
    if !text.trim().is_empty() {
        next.cst = text.to_owned();
        for item in device::parse_cst(text) {
            if !item.pin.is_empty() {
                next.labels.entry(item.pin).or_insert(item.port);
            }
        }
    }
    next
}
fn checked_profile(path: &Path) -> Result<Profile> {
    let board: Profile = serde_json::from_str(&project::load(path)?)?;
    ensure!(!board.name.trim().is_empty(), "Provide a board name.");
    ensure!(
        device_for(&board.device).is_some(),
        "Unsupported part {}.",
        board.device
    );
    ensure!(valid_clock(board.clock_mhz), "Set a valid clock_mhz value.");
    Ok(board)
}
impl Panel {
    pub(super) fn load(&mut self, source: &Path) {
        let path = settings_path(source);
        let mut config = fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Settings>(&bytes).ok())
            .filter(|settings| settings.project == source)
            .unwrap_or_default();
        if config.project.as_os_str().is_empty()
            && project::support()
                .join("Examples/uart_probe")
                .canonicalize()
                .ok()
                .as_deref()
                == Some(source)
        {
            // The built-in example has a known clock and wiring. Never
            // overwrite a user's project settings when reopening it.
            config.board = serde_json::from_str(include_str!("../../Boards/Tang Nano 20K.json"))
                .expect("bundled board");
            config.top = "uart_probe".into();
            config.constraints.insert(
                config.top.clone(),
                include_str!("../../examples/UartProbe/uart_probe.cst").into(),
            );
            config.enabled = true;
            config.route = true;
        }
        config.project = source.into();
        if device_for(&config.board.device).is_none() {
            config.board.device = device::DEVICES[0].part.into();
        }
        if !valid_clock(config.board.clock_mhz) {
            config.board.clock_mhz = 50.;
        }
        self.config = config;
        self.refresh_library()
    }
    pub(super) fn refresh_library(&mut self) {
        self.boards = fs::read_dir(library())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| {
                e.path().extension().is_some_and(|x| x == "json")
                    && e.file_type().is_ok_and(|t| t.is_file())
            })
            .filter_map(|e| checked_profile(&e.path()).ok())
            .collect();
        if let Ok(tang) =
            serde_json::from_str::<Profile>(include_str!("../../Boards/Tang Nano 20K.json"))
            && !self.boards.iter().any(|b| b.name == tang.name)
        {
            self.boards.push(tang);
        }
        self.boards.sort_by_key(|b| b.name.to_lowercase());
    }
    pub(super) fn reveal_library(&mut self, c: &mut App) {
        match fs::create_dir_all(library()) {
            Ok(()) => c.open_with_system(&library()),
            Err(e) => self.error = Some(e.to_string()),
        }
    }
    pub(super) fn persist(&mut self) {
        let store = || -> Result<()> {
            if self.config.project.as_os_str().is_empty() {
                return Ok(());
            }
            let path = settings_path(&self.config.project);
            fs::create_dir_all(path.parent().unwrap())?;
            project::atomic(&path, &serde_json::to_vec_pretty(&self.config)?)
        };
        if let Err(e) = store() {
            self.error = Some(format!("Could not save hardware settings · {e}"))
        }
    }
    fn write_profile(&mut self, path: &Path, profile: Profile) {
        let write = || -> Result<()> {
            fs::create_dir_all(library())?;
            project::atomic(path, &serde_json::to_vec_pretty(&profile)?)
        };
        if let Err(e) = write() {
            self.error = Some(format!("Could not save board · {e}"));
            return;
        }
        self.notice = Some(format!("Saved {} to your board library.", profile.name));
        self.config.board = profile;
        self.refresh_library();
        self.persist()
    }
}
impl Latch {
    pub(super) fn save_board(&mut self, name: String, w: &mut Window, c: &mut Context<Self>) {
        let p = &mut self.fpga;
        let profile = make_profile(&p.config.board, &name, p.text());
        let path = library().join(key(name.as_bytes()));
        if path.exists() {
            let prompt=w.prompt(PromptLevel::Warning,&format!("Update “{name}” in your library?"),
                Some("The saved pin labels and constraint template will be replaced. Other projects keep their current settings."),
                &[PromptButton::ok("Update"),PromptButton::cancel("Cancel")],c);
            let version = p.version;
            c.spawn_in(w, async move |view, c| {
                if prompt.await.ok() == Some(0) {
                    let _ = view.update_in(c, |s, _, c| {
                        if version == s.fpga.version {
                            s.fpga.write_profile(&path, profile);
                            c.notify()
                        }
                    });
                }
            })
            .detach();
        } else {
            p.write_profile(&path, profile);
        }
    }
    pub(super) fn import_hardware(&mut self, board: bool, w: &mut Window, c: &mut Context<Self>) {
        let prompt = c.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(if board { "Load Board" } else { "Import CST" }.into()),
        });
        let version = self.fpga.version;
        c.spawn_in(w,async move|view,c|{
            let Ok(Ok(Some(paths)))=prompt.await else{return};
            let Some(path)=paths.first() else{return};
            let replace=view.read_with(c,|s,_|!board&&!s.fpga.text().trim().is_empty()).unwrap_or(false);
            if replace{
                let Ok(answer)=view.update_in(c,|_,w,c|w.prompt(PromptLevel::Warning,"Replace current pin constraints?",
                    Some("Importing this file replaces the working CST for this hardware top. The original file stays unchanged."),
                    &[PromptButton::ok("Replace"),PromptButton::cancel("Cancel")],c))else{return};
                if answer.await.ok()!=Some(0){return}
            }
            let _=view.update_in(c,|s,w,c|{
                if s.fpga.version!=version{s.fpga.error=Some("Project changed during import. Choose the file again.".into());c.notify();return}
                if board{
                    match checked_profile(path){
                        Ok(profile)=>{
                            s.fpga.config.board=profile;s.fpga.config.enabled=true;s.fpga.page=Page::Setup;
                            s.hardware_setting_changed(w,c);
                            s.fpga.notice=Some("Loaded for this project. Save this profile to reuse it.".into());
                        }
                        Err(e)=>s.fpga.error=Some(format!("Board profile · {e}")),
                    }
                }else{
                    match project::load(path){
                        Ok(text) if path.extension().is_some_and(|ext|ext.eq_ignore_ascii_case("cst"))=>{
                            s.fpga.config.enabled=true;
                            s.fpga.change_text(text,w,c);s.fpga.page=Page::Pins;
                            s.hardware_setting_changed(w,c);
                        }
                        Ok(_)=>s.fpga.error=Some("Select a Gowin .cst file.".into()),
                        Err(e)=>s.fpga.error=Some(e.to_string()),
                    }
                }
                c.notify()
            });
        }).detach()
    }
    pub(super) fn export_hw(&mut self, name: &'static str, w: &mut Window, c: &mut Context<Self>) {
        if name == "design.fs" && !self.fpga.ready() {
            self.fpga.error = Some(
                self.fpga
                    .last
                    .as_ref()
                    .and_then(|r| r.build.pack_blocker.clone())
                    .unwrap_or_else(|| {
                        "Run a fully constrained, timing-clean route for the current design first."
                            .into()
                    }),
            );
            return;
        }
        let p = &self.fpga;
        let version = p.version;
        let filename = match name {
            "design.fs" => format!("{}.fs", p.config.top),
            "pins.cst" => format!("{}.cst", p.config.top),
            other => other.to_owned(),
        };
        let prompt = c.prompt_for_new_path(&self.root, Some(&filename));
        c.spawn_in(w, async move |view, c| {
            if let Ok(Ok(Some(mut dest))) = prompt.await {
                let ext = Path::new(name).extension().unwrap();
                if dest.extension().is_none() {
                    dest.set_extension(ext);
                }
                let _ = view.update_in(c, |s, w, c| {
                    let p = &mut s.fpga;
                    if p.version != version {
                        p.error =
                            Some("Design changed. Export the current revision instead.".into())
                    } else if dest.extension() != Some(ext) {
                        p.error = Some(format!("Choose a .{} filename.", ext.to_string_lossy()))
                    } else if name == "design.fs" {
                        s.pack_to(Some(dest), w, c)
                    } else {
                        let bytes = if name == "pins.cst" {
                            Ok(p.text().as_bytes().to_vec())
                        } else {
                            p.last
                                .as_ref()
                                .ok_or_else(|| std::io::Error::other("Build first"))
                                .and_then(|r| fs::read(r.build.path(name)))
                        };
                        match bytes
                            .map_err(anyhow::Error::from)
                            .and_then(|b| project::atomic(&dest, &b))
                        {
                            Ok(()) => p.notice = Some(format!("Saved {}", dest.display())),
                            Err(e) => p.error = Some(format!("{e:#}")),
                        }
                    }
                    c.notify();
                });
            }
        })
        .detach();
    }
    pub(crate) fn pack_to(&mut self, dest: Option<PathBuf>, w: &mut Window, c: &mut Context<Self>) {
        if self.fpga.flight.is_some() {
            return;
        }
        self.pack_result(dest, w, c);
    }
    pub(super) fn pack_result(
        &mut self,
        dest: Option<PathBuf>,
        w: &mut Window,
        c: &mut Context<Self>,
    ) {
        if !self.fpga.ready() || !self.firmware_current() {
            self.cancel_flash(c);
            self.fpga.error = Some(
                "Build and route the current design with valid pins and passing timing first."
                    .into(),
            );
            return;
        }
        let run = self.fpga.last.as_ref().unwrap();
        let version = run.version;
        let build = run.build.clone();
        // Only a freshly routed, approved transaction may continue to SRAM.
        // If cancelled during packing, discard its bytes entirely.
        let plan = self.fpga.flight.clone();
        let automatic = plan.is_some();
        let token = Arc::new(AtomicU8::new(2));
        self.fpga.running = Some(token.clone());
        c.spawn_in(w, async move |view, c| {
            let (packed, log) = c
                .background_executor()
                .spawn(async move {
                    let bytes = hardware::pack(&build).and_then(|path| {
                        if let Some(plan) = plan {
                            plan.verify_files().map_err(|e| format!("{e:#}"))?;
                        }
                        fs::read(path).map_err(|e| e.to_string())
                    });
                    (bytes, hardware::read_log(&build.path("pack.log")))
                })
                .await;
            let _ = view.update_in(c, |s, w, c| {
                let mut offer = None;
                let current = s.firmware_current();
                let p = &mut s.fpga;
                if !p.active(&token) {
                    return;
                }
                p.running = None;
                if version != p.version || !p.ready() || !current {
                    p.error = Some("Design changed during packing. No file was exported.".into());
                } else {
                    let result = packed.and_then(|bytes| {
                        let count = bytes.len();
                        if let Some(path) = &dest {
                            project::atomic(path, &bytes).map_err(|e| e.to_string())?;
                        } else {
                            offer = Some(bytes);
                        }
                        Ok::<_, String>(count)
                    });
                    if let Some(run) = &mut p.last {
                        run.report.update_packing(
                            &run.build.root,
                            &log,
                            result.as_ref().err().map(String::as_str),
                        );
                        p.issue_list.reset(run.report.issue_count());
                    }
                    match result {
                        Ok(count) => {
                            p.notice = Some(format!(
                                "Packed {} KiB · {}",
                                count.div_ceil(1024),
                                dest.as_ref()
                                    .map(|p| p.display().to_string())
                                    .unwrap_or_else(|| "Lab".into())
                            ));
                            p.page = Page::Files;
                        }
                        Err(e) => {
                            p.error = Some(e);
                            p.page = Page::Issues;
                        }
                    }
                }
                if std::mem::take(&mut p.queued) {
                    s.cancel_flash(c);
                    s.build_hardware(false, w, c)
                } else if automatic {
                    s.pack_for_flash_finished(offer, w, c);
                } else if let Some(bytes) = offer {
                    let label = format!("{} · {}", p.config.top, p.config.board.device);
                    s.offer_bitstream(bytes, label, c);
                    s.perform(Op::Lab, w, c);
                }
                c.notify()
            });
        })
        .detach();
        c.notify()
    }
}

#[cfg(test)]
mod tests {
    use super::{Profile, checked_profile, device, fs, key, make_profile};
    #[test]
    fn profile_preserves_descriptive_labels_and_template() {
        let base = Profile {
            device: device::DEVICES[0].part.into(),
            name: "Development board".into(),
            clock_mhz: 25.,
            labels: [("4".into(), "Oscillator".into())].into(),
            ..Default::default()
        };
        let text = "IO_LOC \"testclk\" 4;\nIO_PORT \"testclk\" PULL_MODE=UP IO_TYPE=LVCMOS33;\nIO_LOC \"extra\" 15;\n";
        let profile = make_profile(&base, "Multiple / words", text);
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join(key(profile.name.as_bytes()));
        fs::write(&file, serde_json::to_vec(&profile).unwrap()).unwrap();
        let saved = checked_profile(&file).unwrap();
        assert_eq!(saved.name, "Multiple / words");
        assert_eq!(saved.clock_mhz, 25.);
        assert_eq!(saved.labels["4"], "Oscillator");
        assert_eq!(saved.labels["15"], "extra");
        assert_eq!(make_profile(&saved, "Duplicate", "").cst, text);
    }
}
