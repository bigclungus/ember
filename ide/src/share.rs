//! Interoperability with next/share.ts. Yrs transactions stay on the editor
//! thread, all HTTP runs on the two bounded relay queues. No filesystem access.
mod relay;

use crate::project::{self, Files, primary, valid_document, valid_rtl};
use crate::selection::changed_span;
use anyhow::{Context, Result, ensure};
use relay::{Incoming, Relay, random};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};
use yrs::{
    Any, Assoc, Doc, GetString, IndexedSequence, Map, MapRef, OffsetKind, Options, Out, ReadTxn,
    StateVector, StickyIndex, Text, TextRef, Transact, TransactionMut, Update, WriteTxn,
    updates::{decoder::Decode, encoder::Encode},
};

const INVITE: &str = "https://apps.clung.us/ember/#share=";
const BOARD: &str = "board.toml";
const VECTOR: u8 = 1;
const UPDATE: u8 = 2;
const PRESENCE: u8 = 3;

pub enum Event {
    Status(String),
    Project(Files, String),
    Peers(Vec<Peer>),
    Ended(String),
}

#[derive(Clone, Debug)]
pub struct Peer {
    pub name: String,
    pub path: String,
    pub offset: usize,
}

#[derive(Deserialize)]
struct Presence {
    name: String,
    path: String,
    away: bool,
    ranges: Vec<Selection>,
}
#[derive(Deserialize)]
struct Selection {
    head: StickyIndex,
}

fn packet(tag: u8, data: &[u8]) -> Arc<[u8]> {
    [&[tag][..], data].concat().into()
}

fn string(v: Out) -> Option<Arc<str>> {
    if let Out::Any(Any::String(s)) = v {
        Some(s)
    } else {
        None
    }
}

fn set_meta(tx: &mut TransactionMut<'_>, meta: &MapRef, key: &str, value: Option<&str>) {
    if meta.get(tx, key).and_then(string).as_deref() == value {
        return;
    }
    if let Some(s) = value {
        meta.insert(tx, key, s);
    } else {
        meta.remove(tx, key);
    }
}

// Preserve common prefix and suffix to avoid replacing the entire Y.Text and
// moving remote carets on every keypress. Yjs offsets count UTF-16 code units.
fn change(tx: &mut TransactionMut<'_>, text: TextRef, next: &str) {
    let old = text.get_string(tx);
    if old == next {
        return;
    }
    let (prefix, _, suffix) = changed_span(&old, next);
    let start = old[..prefix].encode_utf16().count() as u32;
    let remove = old[prefix..old.len() - suffix].encode_utf16().count() as u32;
    let insert = &next[prefix..next.len() - suffix];
    if remove > 0 {
        text.remove_range(tx, start, remove);
    }
    if !insert.is_empty() {
        text.insert(tx, start, insert);
    }
}

pub(super) fn validate(files: &Files) -> Result<()> {
    ensure!(
        files.len() <= 1024 && files.values().map(String::len).sum::<usize>() <= 16_000_000,
        "Shared workspace too large"
    );
    let mut names = std::collections::BTreeSet::new();
    let mut count = 0;
    for (path, source) in files {
        ensure!(
            valid_document(path)
                && path.split('/').count() <= 32
                && names.insert(path.to_ascii_lowercase()),
            "Unsupported or duplicate shared file path: {path}"
        );
        if valid_rtl(path) {
            count += 1;
            ensure!(
                count <= 300 && source.len() <= 4 * 1024 * 1024,
                "Shared RTL exceeds 300 files or 4 MiB per file"
            );
        }
    }
    for path in files.keys() {
        for (i, _) in path.match_indices('/') {
            ensure!(
                !names.contains(&path[..i].to_ascii_lowercase()),
                "Shared file and folder conflict at {path}"
            );
        }
    }
    Ok(())
}

struct Project {
    doc: Doc,
    paths: MapRef,
    meta: MapRef,
}

impl Project {
    fn new() -> Self {
        let doc = Doc::with_options(Options {
            offset_kind: OffsetKind::Utf16,
            ..Options::default()
        });
        let paths = doc.get_or_insert_map("paths");
        let meta = doc.get_or_insert_map("project");
        Self { doc, paths, meta }
    }

    fn sync(&self, files: &Files, entry: &str) -> Result<Vec<u8>> {
        validate(files)?;
        let mut tx = self.doc.transact_mut_with("typing");
        let removed = self
            .paths
            .keys(&tx)
            .filter(|p| !p.strip_prefix('/').is_some_and(|p| files.contains_key(p)))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        // Keep the text identity for a single renamed file.
        let rename = if removed.len() == 1 {
            let added = files
                .iter()
                .filter(|(p, _)| {
                    p.as_str() != BOARD && !self.paths.contains_key(&tx, &format!("/{p}"))
                })
                .collect::<Vec<_>>();
            if let [(path, source)] = &added[..] {
                self.paths
                    .get(&tx, &removed[0])
                    .and_then(string)
                    .filter(|id| {
                        tx.get_text(id.clone())
                            .is_some_and(|t| t.get_string(&tx) == source.as_str())
                    })
                    .map(|id| (path.as_str(), id))
            } else {
                None
            }
        } else {
            None
        };
        for path in removed {
            self.paths.remove(&mut tx, &path);
        }
        if let Some((path, id)) = rename {
            self.paths
                .insert(&mut tx, format!("/{path}"), id.to_string());
        }
        for (path, source) in files {
            if path == BOARD {
                continue;
            }
            let key = format!("/{path}");
            let id = self
                .paths
                .get(&tx, &key)
                .and_then(string)
                .unwrap_or_else(|| {
                    let id = hex::encode(random::<12>());
                    self.paths.insert(&mut tx, key, id.clone());
                    id.into()
                });
            let text = tx.get_or_insert_text(id);
            change(&mut tx, text, source);
        }
        set_meta(
            &mut tx,
            &self.meta,
            "board",
            files.get(BOARD).map(String::as_str),
        );
        let root = if entry.is_empty() {
            String::new()
        } else {
            format!("/{entry}")
        };
        set_meta(&mut tx, &self.meta, "entry", Some(&root));
        Ok(tx.encode_update_v1())
    }

    fn receive(&self, bytes: &[u8]) -> Result<Option<(Files, String)>> {
        let mut tx = self.doc.transact_mut();
        let update =
            Update::decode_v1(bytes).map_err(|_| anyhow::anyhow!("Invalid shared update"))?;
        tx.apply_update(update)
            .map_err(|_| anyhow::anyhow!("Cannot merge shared update"))?;
        if tx.encode_update_v1().len() <= 2 {
            return Ok(None);
        }
        drop(tx);
        self.snapshot()
    }

    fn snapshot(&self) -> Result<Option<(Files, String)>> {
        let tx = self.doc.transact();
        let Some(entry) = self.meta.get(&tx, "entry").and_then(string) else {
            return Ok(None);
        };
        let mut files = Files::new();
        ensure!(self.paths.len(&tx) <= 1024, "Too many shared files");
        let mut ids = std::collections::BTreeSet::new();
        let mut total = 0;
        for (path, v) in self.paths.iter(&tx) {
            let path = path.strip_prefix('/').context("Invalid shared path")?;
            let id = string(v).context("Missing shared file identity")?;
            ensure!(
                path != BOARD
                    && id.len() == 24
                    && id.bytes().all(|b| b.is_ascii_hexdigit())
                    && ids.insert(id.clone()),
                "Invalid shared file identity"
            );
            let value = tx
                .get_text(id)
                .map(|text| text.get_string(&tx))
                .unwrap_or_default();
            total += value.len();
            ensure!(total <= 16_000_000, "Shared workspace too large");
            files.insert(path.into(), value);
        }
        if let Some(board) = self.meta.get(&tx, "board").and_then(string) {
            files.insert(BOARD.into(), board.to_string());
        }
        validate(&files)?;
        let root = entry
            .strip_prefix('/')
            .filter(|path| {
                files.contains_key(*path) && (project::ember(path) || project::asm(path))
            })
            .map(str::to_owned)
            .unwrap_or_else(|| primary(&files));
        Ok(Some((files, root)))
    }

    fn id(&self, path: &str) -> Option<Arc<str>> {
        self.paths
            .get(&self.doc.transact(), &format!("/{path}"))
            .and_then(string)
    }

    fn track(&self, path: &str, history: &mut BTreeMap<Arc<str>, yrs::UndoManager>) {
        let Some(id) = self.id(path) else { return };
        history.entry(id.clone()).or_insert_with(|| {
            let text = self.doc.get_or_insert_text(id);
            let mut manager = yrs::UndoManager::new();
            manager.expand_scope(&self.doc, &text);
            manager.include_origin("typing");
            manager
        });
    }

    fn presence(&self, name: &str, path: &str, index: usize) -> Arc<[u8]> {
        let tx = self.doc.transact();
        let key = if path.is_empty() {
            String::new()
        } else {
            format!("/{path}")
        };
        let head = self
            .paths
            .get(&tx, &key)
            .and_then(string)
            .and_then(|id| tx.get_text(id))
            .and_then(|text| {
                text.sticky_index(&tx, index.min(text.len(&tx) as usize) as u32, Assoc::After)
            });
        let ranges = head
            .map(|head| json!({"anchor":head, "head":head}))
            .into_iter()
            .collect::<Vec<_>>();
        let data = json!({"name":name,"path":key,"ranges":ranges,"away":false});
        packet(PRESENCE, data.to_string().as_bytes())
    }

    fn peers(&self, peers: &BTreeMap<String, Option<Presence>>) -> Vec<Peer> {
        let tx = self.doc.transact();
        peers
            .values()
            .flatten()
            .filter(|p| !p.away)
            .map(|p| Peer {
                name: display_name(&p.name),
                path: p
                    .path
                    .strip_prefix('/')
                    .filter(|path| valid_document(path))
                    .unwrap_or_default()
                    .to_string(),
                offset: p
                    .ranges
                    .first()
                    .and_then(|r| r.head.get_offset(&tx))
                    .map(|o| o.index as usize)
                    .unwrap_or(0),
            })
            .collect()
    }
}

fn display_name(input: &str) -> String {
    let s = input
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(28)
        .collect::<String>();
    if s.is_empty() { "Guest".into() } else { s }
}

pub struct Session {
    project: Project,
    history: BTreeMap<Arc<str>, yrs::UndoManager>,
    ready: bool,
    connected: bool,
    name: String,
    invite: String,
    net: Relay,
    peers: BTreeMap<String, Option<Presence>>,
    pending: VecDeque<Event>,
    last_vector: Instant,
    cursor: (String, usize),
    cursor_dirty: bool,
    last_cursor: Instant,
}

impl Session {
    pub fn host(name: &str, files: &Files, entry: &str) -> Result<Self, String> {
        let project = Project::new();
        project.sync(files, entry).map_err(|e| e.to_string())?;
        Ok(Self::new(project, true, name, random()))
    }
    pub fn join(name: &str, link: &str) -> Result<Self, String> {
        let mut secret = [0u8; 32];
        let key = link
            .trim()
            .strip_prefix(INVITE)
            .ok_or("Expected an Ember invitation link")?;
        hex::decode_to_slice(key, &mut secret).map_err(|_| "Invalid Ember invitation")?;
        Ok(Self::new(Project::new(), false, name, secret))
    }
    fn new(project: Project, owner: bool, name: &str, secret: [u8; 32]) -> Self {
        Self::with_relay(project, owner, name, secret, Relay::connect(owner, &secret))
    }
    #[cfg(all(test, feature = "ui-tests"))]
    pub(crate) fn offline(files: &Files, entry: &str) -> Self {
        let project = Project::new();
        project.sync(files, entry).unwrap();
        Self::with_relay(project, true, "Test", [0; 32], Relay::offline())
    }
    #[cfg(all(test, feature = "ui-tests"))]
    pub(crate) fn test_snapshot(&self) -> (Files, String) {
        self.project.snapshot().unwrap().unwrap()
    }
    fn with_relay(project: Project, owner: bool, name: &str, secret: [u8; 32], net: Relay) -> Self {
        Self {
            project,
            history: BTreeMap::new(),
            ready: owner,
            connected: false,
            name: display_name(name),
            invite: format!("{INVITE}{}", hex::encode(secret)),
            net,
            peers: BTreeMap::new(),
            pending: VecDeque::new(),
            last_vector: Instant::now(),
            cursor: (String::new(), 0),
            cursor_dirty: true,
            last_cursor: Instant::now(),
        }
    }
    pub fn link(&self) -> &str {
        &self.invite
    }
    pub fn connected(&self) -> bool {
        self.connected
    }
    pub fn stop(&self) {
        self.net.stop();
    }
    pub fn set_name(&mut self, name: &str) {
        if name != self.name {
            self.name = display_name(name);
            self.cursor_dirty = true;
        }
    }
    pub fn presence(&mut self, path: &str, utf16_offset: usize) {
        if self.cursor.0 != path || self.cursor.1 != utf16_offset {
            self.cursor = (path.to_string(), utf16_offset);
            self.cursor_dirty = true;
        }
    }
    pub fn sync(&mut self, files: &Files, entry: &str) -> Result<(), String> {
        if !self.ready {
            return Err("Waiting for host".into());
        }
        self.project.track(&self.cursor.0, &mut self.history);
        let update = self.project.sync(files, entry).map_err(|e| e.to_string())?;
        if update.len() > 2 {
            self.broadcast(packet(UPDATE, &update));
        }
        self.cursor_dirty = true;
        Ok(())
    }
    pub fn history(&mut self, path: &str, redo: bool) -> Result<Option<(Files, String)>> {
        let Some(id) = self.project.id(path) else {
            return Ok(None);
        };
        let Some(manager) = self.history.get_mut(&id) else {
            return Ok(None);
        };
        let before = self.project.doc.transact().state_vector();
        let changed = if redo {
            manager.redo_blocking()
        } else {
            manager.undo_blocking()
        };
        if !changed {
            return Ok(None);
        }
        let update = self
            .project
            .doc
            .transact()
            .encode_state_as_update_v1(&before);
        self.broadcast(packet(UPDATE, &update));
        self.cursor_dirty = true;
        self.project.snapshot()
    }
    fn broadcast(&self, data: Arc<[u8]>) {
        for id in self.peers.keys() {
            self.net.send(id, data.clone());
        }
    }
    fn vectors(&mut self) {
        self.broadcast(packet(
            VECTOR,
            &self.project.doc.transact().state_vector().encode_v1(),
        ));
        self.last_vector = Instant::now();
        self.cursor_dirty = true;
    }
    fn incoming(&mut self, msg: Incoming) -> Result<()> {
        match msg {
            Incoming::Status(status) => {
                self.connected = false;
                self.pending.push_back(Event::Status(status.into()));
            }
            Incoming::Ended(reason) => {
                self.connected = false;
                self.pending.push_back(Event::Ended(reason.into()));
            }
            Incoming::Members(ids) => {
                self.connected = true;
                self.peers.retain(|id, _| ids.contains(id));
                for id in ids {
                    self.peers.entry(id).or_insert(None);
                }
                self.vectors();
                self.pending
                    .push_back(Event::Status("Connected via relay".into()));
                self.pending
                    .push_back(Event::Peers(self.project.peers(&self.peers)));
            }
            Incoming::Data(id, data) => {
                let Some((&kind, bytes)) = data.split_first() else {
                    return Ok(());
                };
                if !self.peers.contains_key(&id) {
                    return Ok(());
                }
                match kind {
                    VECTOR => {
                        if let Ok(vector) = StateVector::decode_v1(bytes) {
                            let update = self
                                .project
                                .doc
                                .transact()
                                .encode_state_as_update_v1(&vector);
                            if update.len() > 2 {
                                self.net.send(&id, packet(UPDATE, &update));
                            }
                            self.cursor_dirty = true;
                        }
                    }
                    UPDATE => {
                        if let Some((files, entry)) = self.project.receive(bytes)? {
                            self.ready = true;
                            self.pending.push_back(Event::Project(files, entry));
                            self.pending
                                .push_back(Event::Peers(self.project.peers(&self.peers)));
                            self.cursor_dirty = true;
                        }
                    }
                    PRESENCE if bytes.len() <= 32_000 => {
                        if let Ok(p) = serde_json::from_slice::<Presence>(bytes) {
                            self.peers.insert(id, Some(p));
                            self.pending
                                .push_back(Event::Peers(self.project.peers(&self.peers)));
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }
    pub fn poll(&mut self) -> Option<Event> {
        if self.last_vector.elapsed() >= Duration::from_secs(15) {
            self.vectors();
        }
        if self.ready
            && self.cursor_dirty
            && self.last_cursor.elapsed() >= Duration::from_millis(50)
        {
            self.broadcast(
                self.project
                    .presence(&self.name, &self.cursor.0, self.cursor.1),
            );
            self.last_cursor = Instant::now();
            self.cursor_dirty = false;
        }
        while self.pending.is_empty() {
            let msg = self.net.rx.try_recv().ok()?;
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.incoming(msg))) {
                Ok(Ok(())) => {}
                _ => {
                    self.net.stop();
                    return Some(Event::Ended("Invalid shared workspace update".into()));
                }
            }
        }
        self.pending.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn browser_yjs_13_6_27_snapshot() {
        // Y.encodeStateAsUpdate for next/share.ts's paths and project maps.
        // A large client ID and surrogate pair exercise wire compatibility.
        let snapshot = hex::decode(concat!(
            "010380d0acf30e002801057061746873092f6d61696e2e6d6272017718",
            "313131313131313131313131313131313131313131313131",
            "28010770726f6a65637405656e7472790177092f6d61696e2e6d6272040118",
            "313131313131313131313131313131313131313131313131",
            "0761f09f9880626300"
        ))
        .unwrap();
        let project = Project::new();
        let (files, entry) = project.receive(&snapshot).unwrap().unwrap();
        assert_eq!(entry, "main.mbr");
        assert_eq!(files[&entry], "a😀bc");
        let peer: Presence = serde_json::from_value(json!({
            "name":"Web","path":"/main.mbr","away":false,
            "ranges":[{"head":{"type":null,"tname":"111111111111111111111111",
                "item":{"client":4000000000u32,"clock":5},"assoc":0}}]
        }))
        .unwrap();
        assert_eq!(
            project.peers(&BTreeMap::from([("web".into(), Some(peer))]))[0].offset,
            3
        );
    }
    #[test]
    fn shared_files_utf16_concurrent_edits_and_board() {
        let a = Project::new();
        let b = Project::new();
        let mut files = Files::from([
            ("src/main.mbr".into(), "😀abc".into()),
            ("board.toml".into(), "hz = 5".into()),
        ]);
        let start = a.sync(&files, "src/main.mbr").unwrap();
        assert_eq!(
            b.receive(&start).unwrap(),
            Some((files.clone(), "src/main.mbr".into()))
        );
        assert_eq!(b.receive(&start).unwrap(), None);
        let presence = b.presence("Alex", "src/main.mbr", 3);
        let peer = serde_json::from_slice::<Presence>(&presence[1..]).unwrap();
        let peers = BTreeMap::from([("Alex".into(), Some(peer))]);
        assert_eq!(a.peers(&peers)[0].offset, 3);
        files.insert("src/main.mbr".into(), "😀aBc".into());
        let left = a.sync(&files, "src/main.mbr").unwrap();
        files.insert("src/main.mbr".into(), "😀abc!".into());
        let right = b.sync(&files, "src/main.mbr").unwrap();
        let merged = a.receive(&right).unwrap().unwrap();
        assert_eq!(merged, b.receive(&left).unwrap().unwrap());
        assert_eq!(merged.0["src/main.mbr"], "😀aBc!");
    }
    #[test]
    fn undo_preserves_remote_edits() {
        let a = Project::new();
        let b = Project::new();
        let files = |text: &str| Files::from([("main.mbr".into(), text.to_owned())]);
        let start = a.sync(&files("abc"), "main.mbr").unwrap();
        b.receive(&start).unwrap();
        let mut history = BTreeMap::new();
        a.track("main.mbr", &mut history);
        a.sync(&files("aBc"), "main.mbr").unwrap();
        let other = b.sync(&files("abc!"), "main.mbr").unwrap();
        a.receive(&other).unwrap();
        let manager = history.values_mut().next().unwrap();
        assert!(manager.undo_blocking());
        assert_eq!(a.snapshot().unwrap().unwrap().0, files("abc!"));
        assert!(manager.redo_blocking());
        assert_eq!(a.snapshot().unwrap().unwrap().0, files("aBc!"));
    }
    #[test]
    fn rejects_traversal_and_foreign_links() {
        let a = Project::new();
        assert!(
            a.sync(&Files::from([("../bad.mbr".into(), String::new())]), "")
                .is_err()
        );
        assert!(Session::join("Alex", "https://another.example/#share=x").is_err());
    }
}

/// Opt in explicitly. This creates a fresh, short-lived room on the deployed
/// relay, shares only synthetic data, and runs the real web client under Node.
#[cfg(test)]
#[test]
#[ignore = "requires Node and access to the public Ember relay"]
fn web_peer_round_trip() {
    use std::{process::Command, thread};
    let path = "rtl/top.sv";
    let files = |s: &str| {
        Files::from([
            (path.to_owned(), s.to_owned()),
            ("main.mbr".into(), "fn main() {}".into()),
            ("rom.hex".into(), "ab".into()),
        ])
    };
    let mut session = Session::host("NativeTest", &files("hello from native"), "main.mbr").unwrap();
    session.presence(path, 2);
    let deadline = Instant::now() + Duration::from_secs(50);
    let mut peer = None;
    let mut seen = false;
    let mut sent = false;
    let mut received = false;
    while Instant::now() < deadline {
        while let Some(event) = session.poll() {
            match event {
                Event::Status(s) => eprintln!("Relay status {s}"),
                Event::Ended(reason) => panic!("Session ended early ({reason})"),
                Event::Peers(peers) => seen |= peers.iter().any(|p| p.name == "WebTest"),
                Event::Project(current, entry) => {
                    assert_eq!(entry, "main.mbr");
                    if sent {
                        assert_eq!(current, files("hello from native & web!!"));
                        received = true;
                    } else {
                        assert_eq!(current, files("hello from native & web"));
                        session
                            .sync(&files("hello from native & web!"), "main.mbr")
                            .unwrap();
                        sent = true;
                    }
                }
            }
        }
        if let Some(child) = &mut peer {
            let child: &mut std::process::Child = child;
            if let Some(status) = child.try_wait().unwrap() {
                session.stop();
                assert!(
                    status.success() && seen && received,
                    "web exit {status}, peer seen {seen}, sent {sent}, received {received}"
                );
                thread::sleep(Duration::from_millis(400));
                return;
            }
        } else if session.connected() {
            peer = Some(
                Command::new("node")
                    .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/web-peer.mjs"))
                    .env("EMBER_TEST_INVITE", session.link())
                    .spawn()
                    .unwrap(),
            );
        }
        thread::sleep(Duration::from_millis(16));
    }
    if let Some(mut child) = peer {
        let _ = child.kill();
        let _ = child.wait();
    }
    session.stop();
    panic!("Live sharing timed out");
}
