//! Real hardware sessions have no access to either simulator. A route must
//! reach the packing gate before the IDE can arm either programming action.
use super::*;
use client::{Client, Command, FS_LIMIT, State, UART_LIMIT};
use sha2::{Digest, Sha256};
use std::time::Instant;

mod account;
pub use account::Account;
mod client;
mod login;
mod view;

struct Payload {
    bytes: Arc<[u8]>,
    summary: String,
}

impl Payload {
    fn new(bytes: Vec<u8>, label: String, limit: usize) -> Option<Self> {
        if !(1..=limit).contains(&bytes.len()) {
            return None;
        }
        let digest = hex::encode(Sha256::digest(&bytes));
        Some(Self {
            summary: format!("{} · {} bytes · {}", label, bytes.len(), &digest[..12]),
            bytes: bytes.into(),
        })
    }
}

#[derive(Clone, Copy, Default)]
enum Ending {
    #[default]
    CrLf,
    Lf,
    Cr,
    None,
}

impl Ending {
    fn bytes(self) -> &'static [u8] {
        match self {
            Self::CrLf => b"\r\n",
            Self::Lf => b"\n",
            Self::Cr => b"\r",
            Self::None => b"",
        }
    }
}

#[derive(Default)]
struct Terminal {
    cursor: u64,
    bytes: Vec<u8>,
    text: SharedString,
    interrupted: bool,
}

impl Terminal {
    // Decode the retained bytes together. A UTF-8 sequence can span two
    // replies and a queue of unread messages must not grow without bound.
    fn update(&mut self, cursor: u64, lost: bool, bytes: &[u8]) -> bool {
        self.cursor = cursor;
        if lost {
            // The replacement can fill the entire ring, so keep the gap
            // indicator outside it until the user clears the console.
            self.interrupted = true;
            self.bytes.clear();
        } else if bytes.is_empty() {
            return false;
        }
        self.bytes.extend_from_slice(bytes);
        let excess = self.bytes.len().saturating_sub(64 * 1024);
        if excess != 0 {
            self.bytes.drain(..excess);
        }
        let mut text = String::from_utf8_lossy(&self.bytes)
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        text.retain(|ch| matches!(ch, '\n' | '\t') || !ch.is_control());
        if self.interrupted {
            text.insert_str(0, "[UART history interrupted]\n");
        }
        self.text = text.into();
        true
    }
}

// An approval is bound to the exact authenticated client and reservation.
// A matching display name, server URL, or new lease cannot stand in for it.
pub(super) struct Reservation {
    client: Arc<Client>,
    lease: String,
}

impl Reservation {
    pub fn endpoint(&self) -> &str {
        self.client.label()
    }

    pub fn verify(&self, lab: &Lab) -> anyhow::Result<()> {
        let now = lab.reservation()?;
        anyhow::ensure!(
            Arc::ptr_eq(&self.client, &now.client) && self.lease == now.lease,
            "Board reservation changed. Run Build & Flash again."
        );
        Ok(())
    }
}

pub(super) struct Lab {
    account: Entity<Account>,
    line: Entity<InputState>,
    client: Option<Arc<Client>>,
    state: Option<State>,
    alert: Option<String>,
    error: Option<String>,
    message: String,
    pending: bool,
    pub(super) programming: bool,
    confirmation: Option<Command>,
    version: u64,
    terminal: Terminal,
    scroll: ScrollHandle,
    follow: bool,
    ending: Ending,
    bitstream: Option<Payload>,
    firmware: Option<Payload>,
    firmware_project: PathBuf,
    show_preview: bool,
    preview: Option<Arc<RenderImage>>,
    preview_pending: bool,
    preview_error: Option<String>,
    next_preview: Instant,
}

impl Lab {
    pub fn new(account: Entity<Account>, w: &mut Window, c: &mut Context<Latch>) -> Self {
        let account = Account::for_lab(account, c);
        c.observe_in(&account, w, |s, _, w, c| s.sync_account(w, c))
            .detach();
        let line = c.new(|c| InputState::new(w, c).placeholder("Transmit on UART · Enter sends"));
        c.subscribe_in(&line, w, |s, _, event, w, c| {
            if matches!(event, InputEvent::PressEnter { .. }) && s.tab == DockTab::Lab && s.dock {
                s.run_lab_command(Command::Line, w, c);
            }
        })
        .detach();
        Self {
            client: account.read(c).client().cloned(),
            account,
            line,
            state: None,
            alert: None,
            error: None,
            message: String::new(),
            pending: false,
            programming: false,
            confirmation: None,
            version: 0,
            terminal: Terminal::default(),
            scroll: ScrollHandle::new(),
            follow: true,
            ending: Ending::default(),
            bitstream: None,
            firmware: None,
            firmware_project: PathBuf::new(),
            show_preview: false,
            preview: None,
            preview_pending: false,
            preview_error: None,
            next_preview: Instant::now(),
        }
    }

    pub fn reservation(&self) -> anyhow::Result<Reservation> {
        use anyhow::{bail, ensure};
        let Some(client) = &self.client else {
            bail!("Connect in Lab and take control, then run Build & Flash again.");
        };
        ensure!(
            !self.pending && self.confirmation.is_none(),
            "Finish the pending Lab command first."
        );
        ensure!(!client.expired(), client::Expired);
        let Some(state) = &self.state else {
            bail!("Wait for Lab to connect, then run Build & Flash again.");
        };
        if state.queued() {
            bail!("You’re in the queue. Run Build & Flash when you have control.");
        }
        ensure!(
            state.mine,
            "Take control or join the queue in Lab. Then run Build & Flash again."
        );
        ensure!(
            state.controls(),
            "Wait for the board to be idle, then run Build & Flash again."
        );
        ensure!(
            state.programmer,
            "The board programmer is unavailable. Check the Lab host."
        );
        Ok(Reservation {
            client: client.clone(),
            lease: state.lease.clone().unwrap(),
        })
    }

    pub fn flash_notice(&mut self, message: String) {
        self.alert = Some(message);
    }

    pub fn invalidate(&mut self) {
        self.bitstream = None;
        self.confirmation = None;
    }

    fn authorized(&self, op: Command) -> bool {
        if self.pending || self.client.as_ref().is_none_or(|v| v.expired()) {
            return false;
        }
        let Some(s) = &self.state else { return false };
        match op {
            Command::Take => !s.mine && !s.queued(),
            Command::Release => s.queued() || s.controls(),
            Command::Reset => s.controls() && s.programmer,
            Command::Flash { persistent } => {
                s.controls()
                    && s.programmer
                    && (!persistent || s.persistent)
                    && self.bitstream.is_some()
            }
            Command::Line => s.controls() && s.uart,
            Command::Upload => s.controls() && s.uart && self.firmware.is_some(),
        }
    }

    pub(super) fn clear_preview(&mut self, w: &mut Window) {
        self.preview_error = None;
        if let Some(image) = self.preview.take() {
            let _ = w.drop_image(image);
        }
    }
}

impl Latch {
    pub fn offer_bitstream(&mut self, bytes: Vec<u8>, label: String, c: &mut Context<Self>) {
        self.lab.bitstream = Payload::new(bytes, label, FS_LIMIT);
        self.lab.confirmation = None;
        self.lab.alert = self
            .lab
            .bitstream
            .is_none()
            .then(|| "Expected a non-empty .fs up to 8 MiB".into());
        c.notify();
    }

    pub fn offer_firmware(&mut self, bytes: Vec<u8>, label: String, c: &mut Context<Self>) {
        self.lab.firmware = Payload::new(bytes, label, UART_LIMIT);
        self.lab.firmware_project.clone_from(&self.source);
        self.lab.confirmation = None;
        self.lab.alert = self
            .lab
            .firmware
            .is_none()
            .then(|| "Expected a non-empty firmware image up to 1 MiB".into());
        c.notify();
    }

    fn choose_firmware(&mut self, w: &mut Window, c: &mut Context<Self>) {
        let project = self.source.clone();
        let prompt = c.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select raw firmware".into()),
        });
        c.spawn_in(w, async move |view, c| {
            let Ok(Ok(Some(mut paths))) = prompt.await else {
                return;
            };
            let Some(path) = paths.pop() else { return };
            let name = label(&path);
            let result = c
                .background_executor()
                .spawn(async move { client::read_bytes(&path, UART_LIMIT) })
                .await;
            let _ = c.update(|_, c| {
                view.update(c, |s, c| {
                    if project != s.source {
                        return;
                    }
                    match result {
                        Ok(bytes) => s.offer_firmware(bytes, name, c),
                        Err(e) => s.lab.alert = Some(e.to_string()),
                    }
                    c.notify();
                })
            });
        })
        .detach();
    }

    fn sign_in(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if self.lab.pending {
            return;
        }
        self.lab.alert = None;
        self.lab.account.update(c, |a, c| a.sign_in(w, c));
    }

    fn expire_lab(&mut self, c: &mut Context<Self>) {
        if let Some(old) = &self.lab.client {
            self.lab.account.update(c, |a, c| a.expire_client(old, c));
        }
    }

    fn disconnect_lab(&mut self, c: &mut Context<Self>) {
        if !self.lab.pending {
            self.lab.account.update(c, |a, c| a.sign_out(c));
        }
    }

    // The account may have been opened before this workspace existed, and
    // either pane can sign it out. Never carry a lease or a console over
    // to a subsequent identity. An already submitted command keeps its
    // pending flag until its callback returns.
    fn sync_account(&mut self, w: &mut Window, c: &mut Context<Self>) {
        let next = self.lab.account.read(c).client().cloned();
        match (&self.lab.client, &next) {
            (None, None) => return c.notify(),
            (Some(a), Some(b)) if Arc::ptr_eq(a, b) => return,
            _ => {}
        }
        self.cancel_flash(c);
        self.lab.version += 1;
        self.lab.message.clear();
        self.lab.client = next;
        self.lab.state = None;
        self.lab.alert = None;
        self.lab.error = None;
        self.lab.clear_preview(w);
        self.lab.show_preview = false;
        self.lab.preview_pending = false;
        self.lab.confirmation = None;
        self.lab.terminal = Terminal::default();
        self.lab.line.update(c, |q, c| q.set_value("", w, c));
        if self.tab == DockTab::Lab && self.dock {
            self.start_lab(w, c);
        }
        c.notify();
    }

    // A single poll at a time. Hidden tabs only poll while waiting for a
    // reservation or holding one. Polling never renews or claims a lease.
    pub fn start_lab(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if self.lab.firmware_project != self.source {
            self.lab.firmware = None;
        }
        let Some(client) = self.lab.client.clone() else {
            return;
        };
        self.lab.version += 1;
        let version = self.lab.version;
        self.lab.confirmation = None;
        if !self.flash_active() {
            self.lab.state = None;
        }
        self.lab.clear_preview(w);
        self.lab.preview_pending = false;
        self.lab.next_preview = Instant::now();
        c.spawn_in(w, async move |view, c| {
            // A user may return to their code while /take is still in
            // flight. Fetch the new queue position at least once, then
            // maintain it across brief outages for the server grace period.
            let mut queue_until = Instant::now() + Duration::from_secs(30);
            loop {
                let Ok(Ok(Some(cursor))) = c.update(|_, c| {
                    view.update(c, |s, _| {
                        let lab = &s.lab;
                        let visible = !s.suspended && s.tab == DockTab::Lab && s.dock;
                        (lab.version == version
                            && lab.client.is_some()
                            && (visible || Instant::now() < queue_until))
                            .then_some(lab.terminal.cursor)
                    })
                }) else {
                    break;
                };
                let server = client.clone();
                let reply = c
                    .background_executor()
                    .spawn(async move { server.poll(cursor) })
                    .await;
                let Ok(Ok(Some(delay))) = c.update(|w, c| {
                    view.update(c, |s, c| {
                        let lab = &mut s.lab;
                        if lab.version != version || lab.client.is_none() {
                            return None;
                        }
                        let visible = !s.suspended && s.tab == DockTab::Lab && s.dock;
                        let mut delay = if visible { 180 } else { 1500 };
                        let changed;
                        match reply {
                            Ok((state, bytes)) => {
                                queue_until = Instant::now()
                                    + Duration::from_secs(if state.queued() || state.mine {
                                        30
                                    } else {
                                        0
                                    });
                                changed = lab.state.as_ref() != Some(&state) || !bytes.is_empty();
                                if lab.state.as_ref().and_then(|s| s.lease.as_ref())
                                    != state.lease.as_ref()
                                {
                                    lab.confirmation = None;
                                }
                                if lab.terminal.update(state.cursor, state.lost, &bytes)
                                    && lab.follow
                                {
                                    lab.scroll.scroll_to_bottom();
                                }
                                // The flag is a snapshot of frame freshness. The camera
                                // can start between polls, or a bridge can omit the hint.
                                let was_live = lab.state.as_ref().is_some_and(|s| s.preview);
                                if !visible || (was_live && !state.preview) {
                                    lab.clear_preview(w);
                                }
                                let fetch = visible
                                    && !s.zoomed
                                    && lab.show_preview
                                    && !lab.preview_pending
                                    && ((state.preview && !was_live)
                                        || Instant::now() >= lab.next_preview);
                                lab.state = Some(state);
                                lab.error = None;
                                if fetch {
                                    s.fetch_preview(w, c);
                                }
                            }
                            Err(e) if e.is::<client::Expired>() => {
                                // Finish any device operation before relinquishing its session.
                                if lab.pending {
                                    return Some(1000);
                                }
                                s.expire_lab(c);
                                return None;
                            }
                            Err(e) => {
                                let message = format!("{e} Reconnecting…");
                                changed = lab.error.as_ref() != Some(&message);
                                lab.error = Some(message);
                                lab.state = None;
                                lab.clear_preview(w);
                                lab.confirmation = None;
                                delay = 2500;
                            }
                        }
                        if visible && changed {
                            c.notify();
                        }
                        Some(delay)
                    })
                }) else {
                    break;
                };
                c.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
            }
        })
        .detach();
    }

    fn fetch_preview(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if self.lab.preview_pending {
            return;
        }
        let Some(client) = self.lab.client.clone() else {
            return;
        };
        let version = self.lab.version;
        self.lab.preview_pending = true;
        self.lab.next_preview = Instant::now() + Duration::from_millis(350);
        c.spawn_in(w, async move |view, c| {
            let frame = c
                .background_executor()
                .spawn(async move { client.picture() })
                .await;
            let _ = c.update(|w, c| {
                view.update(c, |s, c| {
                    let lab = &mut s.lab;
                    if lab.version != version {
                        return;
                    }
                    lab.preview_pending = false;
                    lab.clear_preview(w);
                    if !lab.show_preview
                        || lab.state.is_none()
                        || s.tab != DockTab::Lab
                        || !s.dock
                        || s.suspended
                        || s.zoomed
                    {
                        return;
                    }
                    match frame {
                        Ok(image) => {
                            lab.preview =
                                Some(Arc::new(RenderImage::new(vec![image::Frame::new(image)])));
                        }
                        Err(e) if e.is::<client::Expired>() && !lab.pending => {
                            s.expire_lab(c);
                            return;
                        }
                        Err(e) => {
                            lab.preview_error = Some(e.to_string());
                            lab.next_preview = Instant::now() + Duration::from_secs(3);
                        }
                    }
                    c.notify();
                })
            });
        })
        .detach();
    }

    // Consume the same guarded command as a manual SRAM load, without a
    // second prompt. The server rechecks this lease before and after upload.
    pub(super) fn load_approved_sram(
        &mut self,
        grant: &Reservation,
        bytes: Vec<u8>,
        label: String,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        grant.verify(&self.lab)?;
        self.offer_bitstream(bytes, label, c);
        let op = Command::Flash { persistent: false };
        anyhow::ensure!(
            self.lab.authorized(op),
            "Cannot stage this SRAM image. Check Lab and rebuild."
        );
        self.lab.confirmation = Some(op);
        self.run_lab_command(op, w, c);
        self.lab.confirmation = None;
        anyhow::ensure!(
            self.lab.programming,
            "Could not start programming. Verify the design and lease."
        );
        self.perform(Op::Lab, w, c);
        Ok(())
    }

    fn run_lab_command(&mut self, op: Command, w: &mut Window, c: &mut Context<Self>) {
        if op == Command::Release {
            self.cancel_flash(c);
        }
        // A lease change, new image or source edit cancels confirmation even
        // if an old click event was already enqueued.
        if matches!(op, Command::Flash { .. } | Command::Upload | Command::Reset)
            && self.lab.confirmation != Some(op)
        {
            return;
        }
        if matches!(op, Command::Flash { .. }) && (!self.fpga.ready() || !self.firmware_current()) {
            self.lab.invalidate();
            self.lab.alert =
                Some("Design or firmware changed. Route and pack again before programming.".into());
            c.notify();
            return;
        }
        let lab = &mut self.lab;
        if !lab.authorized(op) {
            return;
        }
        let Some(client) = lab.client.clone() else {
            return;
        };
        let lease = lab.state.as_ref().and_then(|s| s.lease.clone());
        let draft = (op == Command::Line).then(|| lab.line.read(c).value());
        let bytes: Arc<[u8]> = match op {
            Command::Flash { .. } => lab.bitstream.as_ref().unwrap().bytes.clone(),
            Command::Upload => lab.firmware.as_ref().unwrap().bytes.clone(),
            Command::Line => {
                let mut data = lab.line.read(c).value().as_bytes().to_vec();
                data.extend_from_slice(lab.ending.bytes());
                if data.is_empty() {
                    return;
                }
                data.into()
            }
            _ => Arc::from([]),
        };
        lab.confirmation = None;
        lab.pending = true;
        lab.alert = None;
        lab.programming = matches!(op, Command::Flash { .. });
        lab.message = match op {
            Command::Flash { .. } => "Programming…",
            Command::Upload => "Transmitting…",
            _ => "Waiting for board…",
        }
        .into();
        c.notify();
        let owner = client.clone();
        c.spawn_in(w, async move |view, c| {
            let result = c
                .background_executor()
                .spawn(async move { client.send(op, lease.as_deref(), &bytes) })
                .await;
            let _ = c.update(|w, c| {
                view.update(c, |s, c| {
                    let lab = &mut s.lab;
                    lab.pending = false;
                    lab.programming = false;
                    if !lab.client.as_ref().is_some_and(|v| Arc::ptr_eq(v, &owner)) {
                        c.notify();
                        return;
                    }
                    lab.message.clear();
                    if matches!(&result, Err(e) if e.is::<client::Expired>()) {
                        s.expire_lab(c);
                        return;
                    }
                    match result {
                        Ok(message) => {
                            if !matches!(op, Command::Take | Command::Release) {
                                lab.message = message;
                            }
                            // Keep anything typed while the previous line was on the wire.
                            if draft.is_some_and(|value| lab.line.read(c).value() == value) {
                                lab.line.update(c, |q, c| q.set_value("", w, c));
                            }
                        }
                        Err(e) => lab.alert = Some(e.to_string()),
                    }
                    if matches!(op, Command::Take | Command::Release) {
                        s.start_lab(w, c);
                    }
                    c.notify();
                })
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::Terminal;

    #[test]
    fn terminal_is_bounded_and_handles_utf8_across_polls() {
        let mut log = Terminal::default();
        log.update(8, false, b"ok\r\n\xc3");
        log.update(9, false, b"\xa9");
        assert_eq!(log.text.to_string(), "ok\né");
        log.update(10, true, b"hi");
        assert!(log.text.contains("interrupted"));
        log.update(65546, false, &vec![b'x'; 65536]);
        assert_eq!(log.bytes.len(), 65536);
        assert!(log.text.starts_with("[UART history interrupted]"));
    }
}

#[cfg(all(test, feature = "ui-tests", target_os = "linux"))]
impl Lab {
    pub(super) fn reserve_fixture(&mut self, url: &str) {
        let client = Client::new(url, &"a".repeat(40)).unwrap();
        client.send(Command::Take, None, &[]).unwrap();
        self.state = Some(client.poll(0).unwrap().0);
        self.client = Some(Arc::new(client));
    }
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn approval_requires_identical_client_and_current_lease(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let (view, cx) = cx.add_window_view(|w, c| Latch::new(Some(dir.path().to_owned()), w, c));
    cx.update(|_, c| {
        view.update(c, |s, _| {
            let lab = &mut s.lab;
            let client = || Arc::new(Client::new(client::DEFAULT_URL, &"a".repeat(40)).unwrap());
            lab.client = Some(client());
            lab.state = Some(
                serde_json::from_value(serde_json::json!({
                    "me":"one", "holder":"one","mine":true,"lease":"first",
                    "remaining":550,"queue":[],"busy":null,"uart":true,"baud":115200,
                    "serial":"","cursor":0,"lost":false,"preview":false,
                    "programmer":true,"persistent":true,"error":null
                }))
                .unwrap(),
            );
            let grant = lab.reservation().unwrap();
            assert!(grant.verify(lab).is_ok());
            lab.state.as_mut().unwrap().busy = Some("sram".into());
            assert!(grant.verify(lab).is_err());
            lab.state.as_mut().unwrap().busy = None;
            lab.state.as_mut().unwrap().lease = Some("second".into());
            assert!(grant.verify(lab).is_err());
            let second = lab.reservation().unwrap();
            lab.client = Some(client());
            assert!(second.verify(lab).is_err());
            lab.pending = true;
            assert!(lab.reservation().is_err());
            lab.pending = false;
            lab.state.as_mut().unwrap().mine = false;
            assert!(lab.reservation().is_err());
        })
    });
}

#[cfg(all(test, debug_assertions, feature = "ui-tests", target_os = "linux"))]
#[gpui::test]
fn hdmi_viewer_can_open_before_capture_starts(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let picture = dir.path().join("preview.jpg");
    let (_host, url) = client::tests::host(Some(&picture)).unwrap();
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|w, c| Latch::new(Some(dir.path().to_owned()), w, c));
    cx.update(|w, c| {
        view.update(c, |s, c| {
            s.lab.client = Some(Arc::new(Client::new(&url, &"a".repeat(40)).unwrap()));
            s.perform(Op::Lab, w, c);
        });
    });
    cx.run_until_parked();
    let click = cx.debug_bounds("lab-hdmi").unwrap().center();
    cx.simulate_click(click, Modifiers::default());
    cx.run_until_parked();
    cx.read(|c| {
        let lab = &view.read(c).lab;
        let state = lab.state.as_ref().unwrap();
        assert!(!state.mine && !state.preview);
        assert!(lab.show_preview && lab.preview.is_none() && lab.preview_error.is_some());
    });

    // The next /state reports a fresh frame. Resume without another click
    // or waiting for the slower retry timer after the initial 404.
    image::RgbImage::new(16, 9).save(&picture).unwrap();
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    cx.read(|c| {
        let lab = &view.read(c).lab;
        assert!(lab.preview_error.is_none());
        assert_eq!(
            lab.preview.as_ref().unwrap().as_bytes(0).unwrap().len(),
            16 * 9 * 4
        );
    });
    cx.update(|w, c| view.update(c, |s, _| s.suspend(w)));
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    cx.read(|c| assert!(view.read(c).lab.preview.is_none()));
    cx.update(|w, c| view.update(c, |s, c| s.resume(w, c)));
    cx.run_until_parked();
    cx.read(|c| assert!(view.read(c).lab.preview.is_some()));
    fs::remove_file(&picture).unwrap();
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    cx.read(|c| {
        let lab = &view.read(c).lab;
        assert!(lab.show_preview && lab.preview.is_none());
    });
    cx.simulate_click(click, Modifiers::default());
    cx.run_until_parked();
    cx.read(|c| assert!(!view.read(c).lab.show_preview));
}
