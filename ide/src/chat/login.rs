//! Pocket ID uses the system browser. Only the one-time code returns over
//! loopback. The verifier stays in this process until the HTTPS relay request.
use super::relay::{Job, Relay, Reply};
use aes_gcm::aead::{OsRng, rand_core::RngCore};
use anyhow::{Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

const ORIGIN: &str = "https://apps.clung.us/ember";
const FINISH: &str = r#"<!doctype html><meta charset="utf-8"><title>Ember desktop</title>
<p>Completing sign-in…</p>
<script>
const code = location.hash.slice(1);
history.replaceState(null, '', location.pathname);
const message = document.querySelector('p');
fetch(location.pathname, {method:'POST', body:code, credentials:'omit', redirect:'error'})
  .then(r => {if (!r.ok) throw Error(); message.textContent="Return to Ember desktop to continue."})
  .catch(() => message.textContent="Sign-in expired. Try again from Ember desktop.");
</script>"#;

pub(super) struct Login {
    listener: TcpListener,
    verifier: String,
    challenge: String,
    host: String,
}

impl Login {
    pub fn start() -> Result<(Self, String, String)> {
        let mut random = [0; 32];
        OsRng
            .try_fill_bytes(&mut random)
            .map_err(|_| anyhow::anyhow!("System randomness unavailable"))?;
        let verifier = hex::encode(random);
        let challenge = hex::encode(Sha256::digest(verifier.as_bytes()));
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let url = format!("{ORIGIN}/connected#desktop.{challenge}.{}", addr.port());
        let short = challenge[..8].to_string();
        Ok((
            Self {
                listener,
                verifier,
                challenge,
                host: addr.to_string(),
            },
            url,
            short,
        ))
    }

    pub fn connect(self, job: &Job) -> Result<()> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(300) {
            if job.cancelled.load(Ordering::Relaxed) {
                return Ok(());
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    // Ignore unsolicited connections, browser probes and stale responses.
                    if let Ok(Some(code)) = self.receive(stream) {
                        drop(self.listener);
                        if job.cancelled.load(Ordering::Relaxed) {
                            return Ok(());
                        }
                        let relay = Relay::new(
                            &format!("{ORIGIN}/relay"),
                            format!("{}.{code}", self.verifier),
                        )?;
                        let _ = job
                            .tx
                            .send(Reply::Progress("Loading Pocket ID models…".into()));
                        let models = relay.models()?;
                        if job
                            .tx
                            .send(Reply::Connected(relay.clone(), models))
                            .is_err()
                        {
                            relay.disconnect();
                        }
                        return Ok(());
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(70))
                }
                Err(e) => return Err(e.into()),
            }
        }
        bail!("Pocket ID sign-in expired. Try again.")
    }

    fn receive(&self, mut socket: TcpStream) -> Result<Option<String>> {
        socket.set_nonblocking(false)?;
        let deadline = Instant::now() + Duration::from_secs(2);
        socket.set_write_timeout(Some(Duration::from_secs(1)))?;
        let mut buf = [0; 8192];
        let mut n = 0;
        let header_len = loop {
            socket.set_read_timeout(Some(
                deadline
                    .checked_duration_since(Instant::now())
                    .ok_or_else(|| anyhow::anyhow!("Timeout"))?,
            ))?;
            let len = socket.read(&mut buf[n..])?;
            ensure!(len != 0, "Missing headers");
            n += len;
            if let Some(i) = buf[..n].windows(4).position(|w| w == b"\r\n\r\n") {
                break i + 4;
            }
        };
        let mut lines = std::str::from_utf8(&buf[..header_len])?.lines();
        let first = lines.next().unwrap_or_default();
        let header = |key: &str| {
            lines
                .clone()
                .filter_map(|line| line.split_once(':'))
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v.trim())
        };
        ensure!(header("Host") == Some(&self.host), "Wrong host");
        let path = format!("/finish/{} HTTP/1.1", self.challenge);
        let (body, code) = if first == format!("GET {path}") {
            (FINISH, None)
        } else {
            ensure!(
                first == format!("POST {path}")
                    && header("Origin") == Some(format!("http://{}", self.host).as_str())
                    && header("Content-Length") == Some("64")
                    && header("Transfer-Encoding").is_none(),
                "Unexpected request"
            );
            let mut code = [0; 64];
            let prefix = &buf[header_len..n];
            ensure!(prefix.len() <= code.len(), "Request too long");
            code[..prefix.len()].copy_from_slice(prefix);
            let mut filled = prefix.len();
            while filled < code.len() {
                socket.set_read_timeout(Some(
                    deadline
                        .checked_duration_since(Instant::now())
                        .ok_or_else(|| anyhow::anyhow!("Timeout"))?,
                ))?;
                let len = socket.read(&mut code[filled..])?;
                ensure!(len != 0, "Truncated code");
                filled += len;
            }
            ensure!(
                code.iter()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
                "Invalid code"
            );
            ("", Some(std::str::from_utf8(&code)?.to_owned()))
        };
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Security-Policy: default-src 'none'; connect-src 'self'; script-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'\r\nCache-Control: no-store\r\nReferrer-Policy: same-origin\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )?;
        Ok(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn browser_handoff_checks_both_challenge_and_local_origin() -> Result<()> {
        let (login, url, short) = Login::start()?;
        assert!(!url.contains(&login.verifier));
        assert!(url.contains(&short));
        login.listener.set_nonblocking(false)?;
        let attempt = |id: &str, origin: &str, code: &str| -> Result<Option<String>> {
            let mut client = TcpStream::connect(&login.host)?;
            write!(
                client,
                "POST /finish/{id} HTTP/1.1\r\nHost: {}\r\nOrigin: {origin}\r\nContent-Length: 64\r\n\r\n{code}",
                login.host
            )?;
            let (socket, _) = login.listener.accept()?;
            login.receive(socket)
        };
        let origin = format!("http://{}", login.host);
        let code = "a".repeat(64);
        assert!(attempt(&login.challenge, "https://example.org", &code).is_err());
        assert!(attempt("old", &origin, &code).is_err());
        assert!(attempt(&login.challenge, &origin, &"!".repeat(64)).is_err());
        assert_eq!(attempt(&login.challenge, &origin, &code)?, Some(code));
        Ok(())
    }
}
