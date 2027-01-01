//! The board service owns leases and enforces all operations. Clients never
//! infer ownership from display names or replay a POST after a timeout.
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use std::{
    fs,
    io::{BufRead, Cursor, Read},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub(super) const DEFAULT_URL: &str = "https://apps.clung.us/ember-lab";
pub(super) const UART_LIMIT: usize = 1024 * 1024;
pub(super) const FS_LIMIT: usize = 8 * UART_LIMIT;
const FRAME_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Deserialize, PartialEq)]
pub(super) struct State {
    pub me: String,
    pub holder: Option<String>,
    pub mine: bool,
    pub lease: Option<String>,
    pub remaining: u64,
    pub queue: Vec<String>,
    pub busy: Option<String>,
    pub uart: bool,
    pub baud: u32,
    pub serial: String,
    pub cursor: u64,
    pub lost: bool,
    #[serde(default)]
    pub preview: bool,
    pub programmer: bool,
    pub persistent: bool,
    pub error: Option<String>,
}

impl State {
    pub fn queued(&self) -> bool {
        self.queue.contains(&self.me)
    }

    pub fn controls(&self) -> bool {
        self.mine && self.lease.is_some() && self.busy.is_none()
    }
}

#[derive(Debug)]
pub(super) struct Expired;
impl std::fmt::Display for Expired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Session expired. Sign in again.")
    }
}
impl std::error::Error for Expired {}

/// Only an idempotent board status GET can produce this retry signal.
#[derive(Debug)]
pub(super) struct StatusUnavailable(u16);

impl std::fmt::Display for StatusUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            503 => f.write_str("The FPGA host is offline (HTTP 503)."),
            n => write!(f, "Cannot read board status (HTTP {n})."),
        }
    }
}
impl std::error::Error for StatusUnavailable {}

#[derive(Deserialize, serde::Serialize)]
pub(super) struct Session {
    pub token: String,
    pub expires: Option<u64>,
}

pub(super) struct Client {
    pub url: String,
    token: String,
    http: ureq::Agent,
    oidc: bool,
    expires: Option<SystemTime>,
}

pub(super) fn http(timeout: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(timeout)))
        .build()
        .new_agent()
}

pub(super) fn base(raw: &str) -> Result<String> {
    let url = url::Url::parse(raw.trim()).context("Check the lab settings")?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    ensure!(
        (url.scheme() == "https" || url.scheme() == "http" && local)
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "Use HTTPS or loopback HTTP without credentials, parameters or fragments"
    );
    Ok(url.as_str().trim_end_matches('/').into())
}

pub(super) fn read_bytes(path: &Path, limit: usize) -> Result<Vec<u8>> {
    ensure!(fs::metadata(path)?.is_file(), "Choose a regular file");
    let file = fs::File::open(path).context("Cannot open file")?;
    ensure!(file.metadata()?.is_file(), "Choose a regular file");
    let mut data = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut data)?;
    ensure!(!data.is_empty(), "File is empty");
    ensure!(
        data.len() <= limit,
        "Maximum file size is {} KiB",
        limit / 1024
    );
    Ok(data)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Command {
    Take,
    Release,
    Reset,
    Flash { persistent: bool },
    Upload,
    Line,
}

impl Command {
    fn path(self) -> &'static str {
        match self {
            Self::Take => "take",
            Self::Release => "release",
            Self::Reset => "reset",
            Self::Flash { persistent: true } => "flash?mode=flash",
            Self::Flash { persistent: false } => "flash?mode=sram",
            Self::Upload | Self::Line => "uart",
        }
    }
}

impl Client {
    pub fn new(raw: &str, token: &str) -> Result<Self> {
        let url = base(raw)?;
        let token = token.trim();
        ensure!(
            (32..=128).contains(&token.len())
                && token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
            "Invalid private lab profile"
        );
        Ok(Self {
            url,
            token: token.into(),
            http: http(5),
            oidc: false,
            expires: None,
        })
    }

    pub fn signed_in(url: &str, token: &str, expires: Option<u64>) -> Result<Self> {
        ensure!(
            token.len() == 64 && token.bytes().all(|c| c.is_ascii_hexdigit()),
            "Invalid lab session"
        );
        let mut session = Self::new(url, token)?;
        session.oidc = true;
        session.expires = expires
            .map(|ms| {
                UNIX_EPOCH
                    .checked_add(Duration::from_millis(ms))
                    .context("Invalid session expiry")
            })
            .transpose()?;
        ensure!(
            session.url != DEFAULT_URL || session.expires.is_some(),
            "Missing session expiry"
        );
        ensure!(!session.expired(), Expired);
        Ok(session)
    }

    // Only persist the hosted session and its original absolute deadline.
    // Never accept a destination from the credential store.
    pub fn saved_session(&self) -> Option<Vec<u8>> {
        if !self.oidc || self.url != DEFAULT_URL {
            return None;
        }
        let ms = self.expires?.duration_since(UNIX_EPOCH).ok()?.as_millis();
        serde_json::to_vec(&Session {
            token: self.token.clone(),
            expires: Some(ms.try_into().ok()?),
        })
        .ok()
    }

    pub fn from_saved_session(bytes: &[u8]) -> Result<Self> {
        let session: Session = serde_json::from_slice(bytes)?;
        Self::signed_in(DEFAULT_URL, &session.token, session.expires)
    }

    pub fn shared_bearer(&self) -> Option<&str> {
        (self.oidc && self.url == DEFAULT_URL && !self.expired()).then_some(self.token.as_str())
    }

    pub fn remaining(&self) -> Option<Duration> {
        self.expires.map(|expiry| {
            expiry
                .duration_since(SystemTime::now())
                .unwrap_or_default()
                .min(Duration::from_secs(24 * 3600))
        })
    }

    pub fn expired(&self) -> bool {
        self.remaining().is_some_and(|ttl| ttl.is_zero())
    }

    pub fn label(&self) -> &str {
        if self.url == DEFAULT_URL {
            "Ember Lab"
        } else {
            "Private lab"
        }
    }

    pub fn logout(&self) -> Result<()> {
        if !self.oidc {
            return Ok(());
        }
        let response = self
            .http
            .post(format!("{}/logout", self.url))
            .header("Authorization", format!("Bearer {}", self.token))
            .send_empty()?;
        ensure!(
            response.status().is_success() || response.status().as_u16() == 401,
            "Lab sign out failed"
        );
        Ok(())
    }

    pub fn poll(&self, cursor: u64) -> Result<(State, Vec<u8>)> {
        let response = self
            .http
            .get(format!("{}/state?after={cursor}", self.url))
            .header("Authorization", format!("Bearer {}", self.token))
            .call()
            .context("Board server unreachable")?;
        match response.status().as_u16() {
            200 => {}
            401 | 403 => return Err(Expired.into()),
            n @ 502..=504 => return Err(StatusUnavailable(n).into()),
            n => bail!("Cannot read board status (HTTP {n})"),
        }
        let mut state: State = response
            .into_body()
            .with_config()
            .limit(160 * 1024)
            .read_json()
            .context("Invalid board response")?;
        let serial = STANDARD
            .decode(std::mem::take(&mut state.serial))
            .context("Invalid UART data")?;
        ensure!(serial.len() <= 65536, "UART response too large");
        Ok((state, serial))
    }

    pub fn send(&self, command: Command, lease: Option<&str>, bytes: &[u8]) -> Result<String> {
        match command {
            Command::Flash { .. } => ensure!(
                (1..=FS_LIMIT).contains(&bytes.len()),
                "Invalid bitstream size"
            ),
            Command::Line | Command::Upload => ensure!(
                (1..=UART_LIMIT).contains(&bytes.len()),
                "Invalid UART payload"
            ),
            _ => ensure!(bytes.is_empty(), "Unexpected payload"),
        }
        ensure!(
            lease.is_some() || matches!(command, Command::Take | Command::Release),
            "Take control before sending commands"
        );
        let mut req = self
            .http
            .post(format!("{}/{}", self.url, command.path()))
            .config()
            .timeout_global(Some(Duration::from_secs(150)))
            .build()
            .header("Authorization", format!("Bearer {}", self.token))
            .content_type("application/octet-stream");
        if let Some(lease) = lease {
            req = req.header("X-Ember-Lease", lease);
        }
        let response = req
            .send(bytes)
            .context("Result unknown. Check board state before retrying.")?;
        let status = response.status().as_u16();
        if status == 401 {
            return Err(Expired.into());
        }
        let reply = response
            .into_body()
            .with_config()
            .limit(8192)
            .read_json::<serde_json::Value>()
            .context("Result unknown. Check board state before retrying.")?;
        if !(200..300).contains(&status) {
            let detail = reply["error"].as_str().unwrap_or("Rejected by board");
            bail!("{detail} (HTTP {status})");
        }
        Ok(reply["message"].as_str().unwrap_or("Done").into())
    }

    pub fn stream(&self) -> Result<Option<ureq::BodyReader<'static>>> {
        ensure!(!self.expired(), Expired);
        // A healthy stream can run for hours. Limit each transport read
        // rather than applying the board API's deadline to the entire body.
        let timeout = Some(Duration::from_secs(5));
        let response = self
            .http
            .get(format!("{}/preview.mjpg", self.url))
            .config()
            .timeout_global(None)
            .timeout_resolve(timeout)
            .timeout_connect(timeout)
            .timeout_send_request(timeout)
            .timeout_recv_response(timeout)
            .timeout_per_read(timeout)
            .build()
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Accept", "multipart/x-mixed-replace")
            .header("Accept-Encoding", "identity")
            .call()
            .context("Cannot reach HDMI stream. Retrying…")?;
        match response.status().as_u16() {
            200 => {}
            401 => return Err(Expired.into()),
            // Older standalone servers can still provide snapshots.
            400 | 404 | 405 | 501 | 503 => return Ok(None),
            n => bail!("HDMI stream unavailable (HTTP {n}). Retrying…"),
        }
        let mut parts = response
            .headers()
            .get("content-type")
            .and_then(|h| h.to_str().ok())
            .unwrap_or_default()
            .split(';')
            .map(str::trim);
        if !parts
            .next()
            .is_some_and(|mime| mime.eq_ignore_ascii_case("multipart/x-mixed-replace"))
            || !parts.any(|part| {
                part.split_once('=').is_some_and(|(key, value)| {
                    key.trim().eq_ignore_ascii_case("boundary")
                        && value.trim().trim_matches('"') == "ember-frame"
                })
            })
        {
            return Ok(None);
        }
        Ok(Some(response.into_body().into_reader()))
    }

    pub fn picture(&self) -> Result<image::RgbaImage> {
        ensure!(!self.expired(), Expired);
        let response = self
            .http
            .get(format!("{}/preview.jpg", self.url))
            .header("Authorization", format!("Bearer {}", self.token))
            .call()
            .context("Cannot reach HDMI preview. Retrying…")?;
        match response.status().as_u16() {
            200 => {}
            401 => return Err(Expired.into()),
            404 => {
                bail!("Waiting for HDMI frames. Check the Lab host’s capture and --preview path.")
            }
            n => bail!("HDMI preview unavailable (HTTP {n}). Retrying…"),
        }
        let bytes = response
            .into_body()
            .with_config()
            .limit(FRAME_LIMIT as u64)
            .read_to_vec()
            .context("Could not read HDMI frame. Retrying…")?;
        decode_frame(bytes)
    }
}

// The relay always supplies a length. Never scan arbitrary binary data for
// a delimiter or buffer a complete stream while waiting for a missing header.
pub(super) fn read_frame(input: &mut impl BufRead) -> Result<Vec<u8>> {
    let mut headers = input.by_ref().take(2048);
    let mut line = String::new();
    headers.read_line(&mut line)?;
    ensure!(line == "--ember-frame\r\n", "HDMI stream ended");
    let mut size = None;
    let mut jpeg = false;
    loop {
        line.clear();
        headers.read_line(&mut line)?;
        if line == "\r\n" {
            break;
        }
        let (key, value) = line
            .strip_suffix("\r\n")
            .and_then(|line| line.split_once(':'))
            .context("Invalid HDMI frame headers")?;
        if key.eq_ignore_ascii_case("content-length") {
            ensure!(size.is_none(), "Duplicate HDMI frame length");
            size = Some(value.trim().parse::<usize>()?);
        } else if key.eq_ignore_ascii_case("content-type") {
            ensure!(
                !jpeg && value.trim().eq_ignore_ascii_case("image/jpeg"),
                "Invalid HDMI frame type"
            );
            jpeg = true;
        }
    }
    let size = size.context("Missing HDMI frame length")?;
    ensure!(
        jpeg && (4..=FRAME_LIMIT).contains(&size),
        "Invalid HDMI frame"
    );
    let mut frame = vec![0; size];
    input.read_exact(&mut frame)?;
    let mut end = [0; 2];
    input.read_exact(&mut end)?;
    ensure!(
        frame.starts_with(b"\xff\xd8") && frame.ends_with(b"\xff\xd9") && end == *b"\r\n",
        "Corrupt HDMI frame"
    );
    Ok(frame)
}

pub(super) fn decode_frame(bytes: Vec<u8>) -> Result<image::RgbaImage> {
    let mut decoder = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(2160);
    limits.max_alloc = Some(64 * 1024 * 1024);
    decoder.limits(limits);
    let mut pixels = decoder
        .decode()
        .context("Invalid HDMI frame. Retrying…")?
        .into_rgba8();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2); // GPUI uses BGRA.
    }
    Ok(pixels)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub fn gateway_fixture(
        steps: &'static [(&'static str, u16)],
    ) -> (Client, std::thread::JoinHandle<()>) {
        use std::{
            io::{BufReader, Write},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let lab = Client::new(
            &format!("http://{}", listener.local_addr().unwrap()),
            &"t".repeat(40),
        )
        .unwrap();
        let task = std::thread::spawn(move || {
            for &(prefix, status) in steps {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(&stream);
                let mut request = String::new();
                while reader.read_line(&mut request).unwrap() > 0 && !request.ends_with("\r\n\r\n")
                {
                }
                assert!(request.starts_with(prefix));
                let body = if status == 200 {
                    serde_json::json!({
                        "me":"one","holder":null,"mine":false,"lease":null,
                        "remaining":0,"queue":[],"busy":null,"uart":true,"baud":115200,
                        "serial":"","cursor":77,"lost":false,"preview":false,
                        "programmer":true,"persistent":false,"error":null
                    })
                } else {
                    serde_json::json!({"error":"Unavailable"})
                }
                .to_string();
                write!(stream, "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",body.len(),body).unwrap();
            }
        });
        (lab, task)
    }

    #[test]
    fn gateway_errors_only_mark_transient_status_gets_for_retry() {
        const GET: &str = "GET /state?after=77 ";
        let (lab, task) = gateway_fixture(&[
            ("POST /take ", 504),
            (GET, 502),
            (GET, 503),
            (GET, 504),
            (GET, 401),
        ]);
        let error = lab.send(Command::Take, None, &[]).unwrap_err();
        assert!(error.to_string().contains("504") && !error.is::<StatusUnavailable>());
        for code in ["502", "503", "504"] {
            assert!(
                lab.poll(77).is_err_and(|e| {
                    e.is::<StatusUnavailable>() && e.to_string().contains(code)
                })
            );
        }
        assert!(lab.poll(77).is_err_and(|e| e.is::<Expired>()));
        task.join().unwrap();
    }

    #[test]
    fn hdmi_stream_rejects_unbounded_or_corrupt_parts() {
        for (fields, payload) in [
            ("Content-Length: 2097153", &[][..]),
            (
                "Content-Length: 4\r\nContent-Length: 4",
                b"\xff\xd8\xff\xd9\r\n",
            ),
            ("Content-Length: 4", b"\xff\xd8\xff\xd9"),
            ("Content-Length: 4", b"aaaa\r\n"),
            ("Content-Length: 4", b"\xff\xd8\xff\xd9xx"),
            ("X-Other: 4", b"\xff\xd8\xff\xd9\r\n"),
        ] {
            let mut data = format!("--ember-frame\r\nContent-Type: image/jpeg\r\n{fields}\r\n\r\n")
                .into_bytes();
            data.extend_from_slice(payload);
            assert!(read_frame(&mut Cursor::new(data)).is_err());
        }
        let mut huge = Cursor::new(format!("--ember-frame\r\nX: {}", "x".repeat(8192)));
        assert!(read_frame(&mut huge).is_err());
        assert_eq!(huge.position(), 2048);
    }

    #[test]
    fn hdmi_stream_reads_multiple_frames_and_handles_legacy_servers() -> Result<()> {
        use std::{
            io::{BufReader, Write},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let lab = Client::new(
            &format!("http://{}", listener.local_addr()?),
            &"t".repeat(40),
        )?;
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg).encode(
            &[255, 0, 0],
            1,
            1,
            image::ExtendedColorType::Rgb8,
        )?;
        let mut frames = Vec::new();
        for _ in 0..2 {
            write!(
                frames,
                "--ember-frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
                jpeg.len()
            )?;
            frames.extend_from_slice(&jpeg);
            frames.extend_from_slice(b"\r\n");
        }
        let task = std::thread::spawn(move || {
            for (status, mime, data) in [
                (
                    200,
                    "multipart/x-mixed-replace; boundary=ember-frame",
                    frames.as_slice(),
                ),
                (200, "text/plain", &[]),
                (404, "application/json", &[]),
                (401, "application/json", &[]),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(&stream);
                let mut request = String::new();
                while reader.read_line(&mut request).unwrap() > 0 && !request.ends_with("\r\n\r\n")
                {
                }
                assert!(request.starts_with("GET /preview.mjpg "));
                assert!(
                    request
                        .to_ascii_lowercase()
                        .contains(&format!("authorization: bearer {}", "t".repeat(40)))
                );
                assert!(!request.to_ascii_lowercase().contains("x-ember-lease"));
                write!(stream, "HTTP/1.1 {status} test\r\nConnection: close\r\nContent-Type: {mime}\r\nTransfer-Encoding: chunked\r\n\r\n").unwrap();
                for chunk in data.chunks(127) {
                    write!(stream, "{:x}\r\n", chunk.len()).unwrap();
                    stream.write_all(chunk).unwrap();
                    stream.write_all(b"\r\n").unwrap();
                }
                stream.write_all(b"0\r\n\r\n").unwrap();
            }
        });
        let mut stream = BufReader::with_capacity(3, lab.stream()?.unwrap());
        for _ in 0..2 {
            let bytes = read_frame(&mut stream)?;
            assert_eq!(bytes, jpeg);
            let pixels = decode_frame(bytes)?;
            assert_eq!(pixels.dimensions(), (1, 1));
            assert!(pixels.as_raw()[2] > 245 && pixels.as_raw()[0] < 10);
        }
        assert!(read_frame(&mut stream).is_err());
        assert!(lab.stream()?.is_none());
        assert!(lab.stream()?.is_none());
        assert!(lab.stream().is_err_and(|e| e.is::<Expired>()));
        task.join().unwrap();
        Ok(())
    }

    // Exercise the actual host protocol without opening any USB devices.
    #[cfg(target_os = "linux")]
    pub fn host(preview: Option<&Path>) -> Result<(impl Drop, String)> {
        use std::io::{BufRead, BufReader};
        use std::process::{Child, Command as Process, Stdio};
        struct Fixture(Child);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let mut proc = Fixture(
            Process::new("python3")
                .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lab"))
                .args([
                    "-B",
                    "-u",
                    "-c",
                    r#"
from server import Bench, Server
from board import UART
from types import SimpleNamespace
from pathlib import Path
import sys
uart = UART(None, 115200)
uart.ring.extend(b"OK\r\n")
uart.cursor += 4
pic = Path(sys.argv[1]) if len(sys.argv) > 1 else None
bench = Bench(uart, SimpleNamespace(loader=None, allow_flash=False), pic)
with Server(("127.0.0.1", 0), bench, {"one": "a"*40, "two": "b"*40}) as server:
    print(server.server_port)
    server.serve_forever()
"#,
                ])
                .args(preview)
                .stdout(Stdio::piped())
                .spawn()?,
        );
        let mut port = String::new();
        BufReader::new(proc.0.stdout.take().unwrap()).read_line(&mut port)?;
        let url = format!("http://127.0.0.1:{}", port.trim().parse::<u16>()?);
        Ok((proc, url))
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn lab_service_hands_off_between_two_ides() -> Result<()> {
        let (_host, url) = host(None)?;
        let first = Client::new(&url, &"a".repeat(40))?;
        let second = Client::new(&url, &"b".repeat(40))?;
        first.send(Command::Take, None, &[])?;
        let (holder, serial) = first.poll(0)?;
        assert!(holder.controls() && serial == b"OK\r\n");
        second.send(Command::Take, None, &[])?;
        let (guest, _) = second.poll(holder.cursor)?;
        assert!(guest.queued() && guest.lease.is_none());
        assert!(
            second
                .send(Command::Reset, holder.lease.as_deref(), &[])
                .is_err()
        );
        first.send(Command::Release, holder.lease.as_deref(), &[])?;
        let (next, _) = second.poll(holder.cursor)?;
        assert!(next.controls() && next.lease != holder.lease);
        second.send(Command::Release, next.lease.as_deref(), &[])?;
        Ok(())
    }

    #[test]
    fn lab_rejects_unsafe_urls_and_missing_credentials() {
        let key = "x".repeat(40);
        for raw in [
            "http://example.org",
            "http://127.0.0.1.example.org",
            "https://user:secret@host",
            "https://host/?pass",
            "file:///tmp",
        ] {
            assert!(Client::new(raw, &key).is_err());
        }
        assert!(Client::new(DEFAULT_URL, "").is_err());
        assert!(Client::new(DEFAULT_URL, &key).is_ok());
        assert!(Client::new("https://lab.example/board", &key).is_ok());
    }

    #[test]
    fn writes_require_lease_and_correct_sizes_before_connecting() {
        let lab = Client::new(DEFAULT_URL, &"y".repeat(40)).unwrap();
        assert!(
            lab.send(Command::Reset, None, &[])
                .unwrap_err()
                .to_string()
                .contains("control")
        );
        assert!(
            lab.send(Command::Upload, Some("lease"), &vec![0; UART_LIMIT + 1])
                .unwrap_err()
                .to_string()
                .contains("payload")
        );
        assert!(
            lab.send(Command::Flash { persistent: false }, Some("lease"), &[])
                .unwrap_err()
                .to_string()
                .contains("bitstream")
        );
    }

    #[test]
    fn controls_use_the_current_lease_and_preserve_binary_data() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
        };
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let lab = Client::new(
            &format!("http://{}", server.local_addr().unwrap()),
            &"t".repeat(40),
        )
        .unwrap();
        let upload = b"\0\xfffirmware\r\n";
        let task = std::thread::spawn(move || {
            for step in 0..3 {
                let (mut stream, _) = server.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(&stream);
                let mut request = String::new();
                while reader.read_line(&mut request).unwrap() > 0 && !request.ends_with("\r\n\r\n")
                {
                }
                let headers = request.to_lowercase();
                assert!(headers.contains(&format!("authorization: bearer {}", "t".repeat(40))));
                let body = match step {
                    0 => {
                        assert!(request.starts_with("POST /take "));
                        assert!(!headers.contains("x-ember-lease:"));
                        serde_json::json!({"message":"reserved"})
                    }
                    1 => {
                        assert!(request.starts_with("GET /state?after=75 "));
                        serde_json::json!({
                            "me":"user","holder":"user","mine":true,"lease":"current",
                            "remaining":540,"queue":["next"],"busy":null,"uart":true,"baud":115200,
                            "serial":"AQI=","cursor":77,"lost":false,"preview":false,
                            "programmer":true,"persistent":true,"error":null
                        })
                    }
                    _ => {
                        assert!(request.starts_with("POST /uart "));
                        assert!(headers.contains("x-ember-lease: current"));
                        assert!(headers.contains(&format!("content-length: {}", upload.len())));
                        let mut body = vec![0; upload.len()];
                        reader.read_exact(&mut body).unwrap();
                        assert_eq!(&body[..], upload);
                        serde_json::json!({"message":"sent"})
                    }
                }
                .to_string();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",body.len(),body).unwrap();
            }
        });
        assert_eq!(lab.send(Command::Take, None, &[]).unwrap(), "reserved");
        let (state, serial) = lab.poll(75).unwrap();
        assert_eq!(serial, [1, 2]);
        assert!(state.controls());
        assert_eq!(
            lab.send(Command::Upload, state.lease.as_deref(), upload)
                .unwrap(),
            "sent"
        );
        task.join().unwrap();
    }
}
