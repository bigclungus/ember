//! The board service owns leases and enforces all operations. Clients never
//! infer ownership from display names or replay a POST after a timeout.
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use std::{
    fs,
    io::{Cursor, Read},
    path::Path,
    time::Duration,
};

pub(super) const DEFAULT_URL: &str = "http://127.0.0.1:9173";
pub(super) const UART_LIMIT: usize = 1024 * 1024;
pub(super) const FS_LIMIT: usize = 8 * UART_LIMIT;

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

#[derive(Deserialize)]
struct Credentials {
    url: String,
    token: String,
}

pub(super) struct Client {
    pub url: String,
    token: String,
    http: ureq::Agent,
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
    pub fn local() -> Result<Self> {
        if let Ok(token) = std::env::var("EMBER_LAB_TOKEN") {
            let url = std::env::var("EMBER_LAB_URL").unwrap_or_else(|_| DEFAULT_URL.into());
            return Self::new(&url, &token);
        }
        // Keep the two values together. Never send a saved token to a URL
        // supplied by a project, a redirect, or the editable connection form.
        let path = std::env::home_dir()
            .filter(|p| p.is_absolute())
            .context("No home directory")?
            .join(".config/ember/lab.json");
        let bytes = read_bytes(&path, 16 * 1024)
            .context("Enter a URL and token, or configure ~/.config/ember/lab.json")?;
        let profile: Credentials = serde_json::from_slice(&bytes)
            .context("Expected url and token in ~/.config/ember/lab.json")?;
        Self::new(&profile.url, &profile.token)
    }

    pub fn new(raw: &str, token: &str) -> Result<Self> {
        let url = url::Url::parse(raw.trim()).context("Check the board URL")?;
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
        let token = token.trim();
        ensure!(
            (32..=128).contains(&token.len())
                && token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
            "Enter your 32–128 character board token"
        );
        Ok(Self {
            url: url.as_str().trim_end_matches('/').into(),
            token: token.into(),
            http: ureq::Agent::config_builder()
                .max_redirects(0)
                .http_status_as_error(false)
                .timeout_global(Some(Duration::from_secs(5)))
                .build()
                .new_agent(),
        })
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
            401 | 403 => bail!("Access denied. Check your board token."),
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

    pub fn picture(&self) -> Result<image::RgbaImage> {
        let response = self
            .http
            .get(format!("{}/preview.jpg", self.url))
            .header("Authorization", format!("Bearer {}", self.token))
            .call()
            .context("HDMI preview unavailable")?;
        ensure!(response.status().is_success(), "HDMI capture unavailable");
        let bytes = response
            .into_body()
            .with_config()
            .limit(2 * 1024 * 1024)
            .read_to_vec()?;
        let mut decoder =
            image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Jpeg);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(4096);
        limits.max_image_height = Some(2160);
        limits.max_alloc = Some(64 * 1024 * 1024);
        decoder.limits(limits);
        let mut pixels = decoder.decode()?.into_rgba8();
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2); // GPUI uses BGRA.
        }
        Ok(pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Exercise the actual host protocol without opening any USB devices.
    #[cfg(target_os = "linux")]
    #[test]
    fn lab_service_hands_off_between_two_ides() -> Result<()> {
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
uart = UART(None, 115200)
uart.ring.extend(b"OK\r\n")
uart.cursor += 4
with Server(("127.0.0.1", 0), Bench(uart, SimpleNamespace(loader=None, allow_flash=False)),
            {"one": "a"*40, "two": "b"*40}) as server:
    print(server.server_port)
    server.serve_forever()
"#,
                ])
                .stdout(Stdio::piped())
                .spawn()?,
        );
        let mut port = String::new();
        BufReader::new(proc.0.stdout.take().unwrap()).read_line(&mut port)?;
        let url = format!("http://127.0.0.1:{}", port.trim().parse::<u16>()?);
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
