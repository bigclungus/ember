//! Encrypted mailbox transport matching web/peer-net.ts. A dedicated long-poll
//! thread means a pending receive never delays outgoing keystrokes.
use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, OsRng, Payload, rand_core::RngCore},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::Duration,
};

const ENDPOINT: &str = "https://apps.clung.us/ember/signal";
const CHUNK: usize = 15_000;
const MAX_MESSAGE: usize = 26_000_000;

pub(super) fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

#[derive(Deserialize)]
struct Mail {
    seq: u64,
    from: String,
    body: String,
}
#[derive(Deserialize)]
struct Reply {
    #[serde(default, rename = "ownerOnline")]
    owner_online: Option<bool>,
    peers: Vec<String>,
    messages: Vec<Mail>,
    revision: u64,
}

pub(super) enum Incoming {
    Members(Vec<String>),
    Data(String, Vec<u8>),
    Status(&'static str),
    Ended(&'static str),
}

struct Room {
    owner: bool,
    id: String,
    token: String,
    room: String,
    key: Aes256Gcm,
    http: ureq::Agent,
    queued: AtomicUsize,
    stopped: AtomicBool,
    revoke: AtomicBool,
}

impl Room {
    fn new(owner: bool, secret: &[u8; 32]) -> Self {
        Self {
            owner,
            id: hex::encode(random::<12>()),
            token: hex::encode(random::<32>()),
            room: hex::encode(Sha256::digest(secret)),
            key: Aes256Gcm::new(secret.into()),
            http: ureq::Agent::config_builder()
                .https_only(true)
                .max_redirects(0)
                .timeout_global(Some(Duration::from_secs(23)))
                .build()
                .new_agent(),
            queued: AtomicUsize::new(0),
            stopped: AtomicBool::new(false),
            revoke: AtomicBool::new(false),
        }
    }
    // None is reserved for a stop confirmed by the relay. A missing
    // in-memory room can be recreated by the host after a relay restart.
    fn post(&self, op: &str, mut args: Value) -> Result<Option<ureq::Body>, ureq::Error> {
        args["op"] = json!(op);
        args["token"] = json!(self.token);
        args["room"] = json!(self.room);
        args["id"] = json!(self.id);
        // Match web/peer-net.ts exactly. The relay rejects the charset
        // parameter that ureq adds to send_json by default.
        let mut response = self
            .http
            .post(ENDPOINT)
            .config()
            .http_status_as_error(false)
            .build()
            .content_type("application/json")
            .send_json(args)?;
        let code = response.status().as_u16();
        if response.status().is_success() {
            return Ok(Some(response.into_body()));
        }
        if code == 404
            && response
                .body_mut()
                .with_config()
                .limit(1024)
                .read_json::<Value>()
                .is_ok_and(|v| v["ended"] == true)
        {
            return Ok(None);
        }
        Err(ureq::Error::StatusCode(code))
    }
    fn seal(&self, to: &str, data: &[u8]) -> String {
        let iv = random::<12>();
        let aad = format!("{}{to}", self.id);
        let ciphertext = self
            .key
            .encrypt(
                Nonce::from_slice(&iv),
                Payload {
                    msg: data,
                    aad: aad.as_bytes(),
                },
            )
            .expect("a frame is at most 16 KiB");
        STANDARD.encode([&iv[..], &ciphertext].concat())
    }
    fn unseal(&self, from: &str, packet: &str) -> Option<Vec<u8>> {
        let data = STANDARD.decode(packet).ok()?;
        if !(28..=16412).contains(&data.len()) {
            return None;
        }
        let (iv, ciphertext) = data.split_at(12);
        let aad = format!("{from}{}", self.id);
        self.key
            .decrypt(
                Nonce::from_slice(iv),
                Payload {
                    msg: ciphertext,
                    aad: aad.as_bytes(),
                },
            )
            .ok()
    }
    fn receive(&self, tx: SyncSender<Incoming>) {
        let mut op = if self.owner { "create" } else { "join" };
        let (mut ack, mut revision) = (0u64, -1i64);
        let mut batches = HashMap::<String, Batches>::new();
        let mut online = false;
        let mut retry_secs = 1;
        while !self.stopped.load(Relaxed) {
            let reply = self
                .post(op, json!({"ack":ack,"revision":revision}))
                .and_then(|response| {
                    response
                        .map(|mut body| body.with_config().limit(4_000_000).read_json::<Reply>())
                        .transpose()
                });
            if self.stopped.load(Relaxed) {
                break;
            }
            let reply = match reply {
                Ok(Some(reply)) => reply,
                Ok(None) => {
                    let _ = tx.send(Incoming::Ended("The host stopped sharing"));
                    return;
                }
                Err(err) => {
                    let status = match err {
                        ureq::Error::StatusCode(403) => {
                            let _ = tx.send(Incoming::Ended("Sharing refused by relay (HTTP 403)"));
                            return;
                        }
                        ureq::Error::StatusCode(410 | 404) => {
                            ack = 0;
                            revision = -1;
                            batches.clear();
                            op = if self.owner { "create" } else { "join" };
                            "Rejoining…"
                        }
                        ureq::Error::StatusCode(409) => "Room full (8 people). Retrying…",
                        ureq::Error::StatusCode(429) => "Relay rate limit reached. Retrying…",
                        ureq::Error::StatusCode(500..=599) => "Relay unavailable. Retrying…",
                        ureq::Error::Timeout(_) => "Relay timed out. Retrying…",
                        ureq::Error::HostNotFound => "Relay address not found. Retrying…",
                        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => {
                            "Secure connection failed. Retrying…"
                        }
                        ureq::Error::Json(_) => "Invalid relay reply. Retrying…",
                        _ => "Cannot reach relay. Retrying…",
                    };
                    if tx.send(Incoming::Status(status)).is_err() {
                        return;
                    }
                    online = false;
                    thread::sleep(Duration::from_secs(retry_secs));
                    retry_secs = (retry_secs * 2).min(10);
                    continue;
                }
            };
            retry_secs = 1;
            op = "poll";
            if revision != reply.revision as i64 || !online {
                revision = reply.revision as i64;
                online = true;
                let peers = reply
                    .peers
                    .into_iter()
                    .filter(|id| *id != self.id)
                    .collect::<Vec<_>>();
                batches.retain(|id, _| peers.contains(id));
                if tx.send(Incoming::Members(peers)).is_err() {
                    return;
                }
                if !self.owner && reply.owner_online == Some(false) {
                    let _ = tx.send(Incoming::Status("Waiting for host to reconnect…"));
                }
            }
            for mail in reply.messages {
                if mail.seq <= ack {
                    continue;
                }
                ack = mail.seq;
                let Some(frame) = self.unseal(&mail.from, &mail.body) else {
                    continue;
                };
                if let Some(bytes) = batches.entry(mail.from.clone()).or_default().push(&frame) {
                    if tx.send(Incoming::Data(mail.from, bytes)).is_err() {
                        return;
                    }
                }
            }
        }
    }

    fn send(&self, rx: Receiver<Outgoing>) {
        let mut serial = 0u32;
        'send: while !self.stopped.load(Relaxed) {
            let first = match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(first) => first,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => break,
            };
            // Batch small edits and presence changes by recipient. The server
            // accepts 240k JSON bytes per POST, including base64 expansion.
            thread::sleep(Duration::from_millis(32));
            let mut group = HashMap::<String, Vec<Arc<[u8]>>>::new();
            for Outgoing(to, data) in std::iter::once(first).chain(rx.try_iter().take(31)) {
                group.entry(to).or_default().push(data);
            }
            for (to, messages) in group {
                let mut packets = messages.iter().flat_map(|data| {
                    serial = serial.wrapping_add(1);
                    frames(serial, data)
                });
                loop {
                    if self.stopped.load(Relaxed) {
                        break 'send;
                    }
                    let chunk = packets
                        .by_ref()
                        .take(10)
                        .map(|frame| self.seal(&to, &frame))
                        .collect::<Vec<_>>();
                    if chunk.is_empty() {
                        break;
                    }
                    for _ in 0..3 {
                        match self.post("send", json!({"to":to,"packets":chunk})) {
                            Ok(None) => break 'send,
                            Ok(Some(mut body)) => {
                                let _ = body.read_to_vec();
                                break;
                            }
                            Err(ureq::Error::StatusCode(410)) => break,
                            Err(_) => thread::sleep(Duration::from_millis(600)),
                        }
                    }
                }
                self.queued
                    .fetch_sub(messages.iter().map(|msg| msg.len()).sum(), Relaxed);
            }
        }
        let op = if self.owner && self.revoke.load(Relaxed) {
            "end"
        } else {
            "leave"
        };
        let _ = self.post(op, json!({}));
    }
}

struct Outgoing(String, Arc<[u8]>);
pub(super) struct Relay {
    room: Arc<Room>,
    tx: SyncSender<Outgoing>,
    pub rx: Receiver<Incoming>,
}

impl Relay {
    #[cfg(all(test, feature = "ui-tests"))]
    pub fn offline() -> Self {
        Self {
            room: Arc::new(Room::new(true, &[0; 32])),
            tx: mpsc::sync_channel(1).0,
            rx: mpsc::sync_channel(1).1,
        }
    }
    pub fn connect(owner: bool, secret: &[u8; 32]) -> Self {
        let room = Arc::new(Room::new(owner, secret));
        let (in_tx, rx) = mpsc::sync_channel(4);
        let (tx, out_rx) = mpsc::sync_channel(128);
        let poll = room.clone();
        let send = room.clone();
        thread::spawn(move || poll.receive(in_tx));
        thread::spawn(move || send.send(out_rx));
        Self { room, rx, tx }
    }
    pub fn send(&self, to: &str, data: Arc<[u8]>) {
        // A saturated sender recovers via periodic state vector exchange.
        let size = data.len();
        if self.room.queued.load(Relaxed) + size <= MAX_MESSAGE {
            self.room.queued.fetch_add(size, Relaxed);
            if self.tx.try_send(Outgoing(to.into(), data)).is_err() {
                self.room.queued.fetch_sub(size, Relaxed);
            }
        }
    }
    pub fn stop(&self) {
        self.room.revoke.store(true, Relaxed);
        self.room.stopped.store(true, Relaxed);
    }
}
impl Drop for Relay {
    fn drop(&mut self) {
        self.room.stopped.store(true, Relaxed);
    }
}

fn frames(serial: u32, data: &[u8]) -> impl Iterator<Item = Vec<u8>> + '_ {
    let count = data.len().div_ceil(CHUNK) as u16;
    data.chunks(CHUNK).enumerate().map(move |(seq, part)| {
        let mut frame = vec![1];
        frame.extend(serial.to_be_bytes());
        frame.extend((seq as u16).to_be_bytes());
        frame.extend(count.to_be_bytes());
        frame.extend(part);
        frame
    })
}

#[derive(Default)]
struct Batches {
    size: usize,
    data: HashMap<u32, Vec<Option<Vec<u8>>>>,
}
impl Batches {
    fn push(&mut self, frame: &[u8]) -> Option<Vec<u8>> {
        // Tag zero carries WebRTC signaling. The browser switches to relay
        // transport automatically on reception of a tag-one data packet.
        if frame.len() < 9 || frame[0] != 1 {
            return None;
        }
        let id = u32::from_be_bytes(frame[1..5].try_into().ok()?);
        let seq = u16::from_be_bytes([frame[5], frame[6]]) as usize;
        let count = u16::from_be_bytes([frame[7], frame[8]]) as usize;
        if seq >= count || count > 2048 {
            return None;
        }
        if self.data.len() > 6 || self.size + frame.len() > MAX_MESSAGE {
            *self = Self::default();
        }
        let parts = self.data.entry(id).or_insert_with(|| vec![None; count]);
        if parts.len() != count || parts[seq].is_some() {
            return None;
        }
        parts[seq] = Some(frame[9..].to_vec());
        self.size += frame.len() - 9;
        if !parts.iter().all(Option::is_some) {
            return None;
        }
        let data = self
            .data
            .remove(&id)?
            .into_iter()
            .flatten()
            .flatten()
            .collect::<Vec<_>>();
        self.size -= data.len();
        Some(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registration_matches_the_web_relay_content_type_and_stops_on_denial() {
        use ureq::{
            Body, SendBody,
            http::{Request, Response},
            middleware::MiddlewareNext,
        };

        // Intercept the final request, after ureq has serialized the body and
        // applied its default headers. Never send test credentials off-device.
        fn denied(
            req: Request<SendBody>,
            _: MiddlewareNext,
        ) -> Result<Response<Body>, ureq::Error> {
            assert_eq!(req.method(), "POST");
            assert_eq!(req.uri(), ENDPOINT);
            assert_eq!(req.headers()["content-type"], "application/json");
            Err(ureq::Error::StatusCode(403))
        }
        let mut room = Room::new(true, &[23; 32]);
        room.http = ureq::Agent::config_builder()
            .middleware(denied)
            .build()
            .new_agent();
        let (tx, rx) = mpsc::sync_channel(1);
        let worker = thread::spawn(move || room.receive(tx));
        assert!(
            matches!(rx.recv_timeout(Duration::from_secs(5)), Ok(Incoming::Ended(reason)) if reason.contains("403"))
        );
        worker.join().unwrap();
    }

    #[test]
    fn missing_room_rejoins_until_the_host_explicitly_stops() {
        use ureq::{
            Body, SendBody,
            http::{Request, Response},
            middleware::MiddlewareNext,
        };
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        fn response(
            _: Request<SendBody>,
            _: MiddlewareNext,
        ) -> Result<Response<Body>, ureq::Error> {
            let (code, json) = match CALLS.fetch_add(1, Relaxed) {
                0 => (404, "{}"),
                1 => (200, r#"{"peers":[],"revision":1,"messages":[]}"#),
                _ => (404, r#"{"ended":true}"#),
            };
            Ok(Response::builder()
                .status(code)
                .body(Body::builder().data(json))
                .unwrap())
        }
        let mut guest = Room::new(false, &[9; 32]);
        guest.http = ureq::Agent::config_builder()
            .middleware(response)
            .build()
            .new_agent();
        let (tx, rx) = mpsc::sync_channel(3);
        let worker = thread::spawn(move || guest.receive(tx));
        let next = || rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(next(), Incoming::Status("Rejoining…")));
        assert!(matches!(next(), Incoming::Members(_)));
        assert!(matches!(
            next(),
            Incoming::Ended("The host stopped sharing")
        ));
        worker.join().unwrap();
    }

    #[test]
    fn browser_mailbox_envelope() {
        // Fixture from Node's AES-256-GCM with the web/peer-net.ts frame,
        // IV prefix, sender + receiver AAD and appended authentication tag.
        let mut guest = Room::new(false, &[23; 32]);
        guest.id = "b".repeat(24);
        let packet = "ERERERERERERERERVFQbK8rRAZ0Cw3BDiRWMLNEGPHK8FpIKqpnf";
        let frame = guest.unseal(&"a".repeat(24), packet).unwrap();
        assert_eq!(Batches::default().push(&frame), Some(vec![2, 3]));
    }
    #[test]
    fn sealed_packets_bind_endpoints_and_reassemble_out_of_order() {
        let host = Room::new(true, &[23; 32]);
        let guest = Room::new(false, &[23; 32]);
        let source = vec![7; CHUNK + 42];
        let frames: Vec<_> = frames(0x01020304, &source).collect();
        let mut batches = Batches::default();
        assert_eq!(&frames[1][..9], &[1, 1, 2, 3, 4, 0, 1, 0, 2]);
        let packet = host.seal(&guest.id, &frames[1]);
        assert!(guest.unseal("another-peer", &packet).is_none());
        let frame = guest.unseal(&host.id, &packet).unwrap();
        assert!(batches.push(&frame).is_none());
        assert!(batches.push(&frame).is_none());
        assert_eq!(batches.push(&frames[0]).unwrap(), source);
    }
}
