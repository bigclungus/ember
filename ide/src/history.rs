//! Local, per-file revision history. A file has one full head. Each older
//! version stores only the splice that reverses the next edit.
use crate::ui::history_view::Browser;
use crate::{Files, project};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

const BUDGET: usize = 24 * 1024 * 1024;
const MAX_EDITS: usize = 50_000;

#[derive(Default)]
pub(crate) struct History {
    pub files: BTreeMap<String, Timeline>,
    pub browser: Option<Browser>,
    pub warning: String,
    renamed: bool,
    seeded: bool,
    count: usize,
    bytes: usize,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Stamp {
    pub time: i64,
    pub reason: String,
    pub line: usize,
    pub hint: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Timeline {
    pub current: Option<String>,
    pub stamp: Stamp,
    past: VecDeque<Change>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Change {
    stamp: Stamp,
    offset: usize,
    remove: usize,
    insert: String,
    absent: bool,
}

impl Change {
    fn cost(&self) -> usize {
        self.insert.len() + self.stamp.reason.len() + self.stamp.hint.len() + 128
    }
}

fn now() -> i64 {
    #[cfg(target_family = "wasm")]
    {
        js_sys::Date::now() as i64
    }
    #[cfg(not(target_family = "wasm"))]
    {
        chrono::Local::now().timestamp_millis()
    }
}
impl Stamp {
    pub fn when(&self) -> String {
        #[cfg(target_family = "wasm")]
        {
            let d = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(self.time as f64));
            format!(
                "{:02}/{:02} {:02}:{:02}:{:02}",
                d.get_month() + 1,
                d.get_date(),
                d.get_hours(),
                d.get_minutes(),
                d.get_seconds()
            )
        }
        #[cfg(not(target_family = "wasm"))]
        {
            chrono::DateTime::from_timestamp_millis(self.time)
                .map(|d| {
                    d.with_timezone(&chrono::Local)
                        .format("%m/%d %H:%M:%S")
                        .to_string()
                })
                .unwrap_or_default()
        }
    }
}
impl Timeline {
    fn new(text: &str, reason: &str) -> Self {
        Self {
            current: Some(text.into()),
            stamp: Stamp {
                time: now(),
                reason: reason.into(),
                line: 1,
                hint: String::new(),
            },
            past: VecDeque::new(),
        }
    }
    pub fn len(&self) -> usize {
        1 + self.past.len()
    }
    pub fn revision(&self, index: usize) -> Option<&Stamp> {
        if index == 0 {
            Some(&self.stamp)
        } else {
            self.past.get(index - 1).map(|c| &c.stamp)
        }
    }
    pub fn text(&self, index: usize) -> Option<String> {
        if index >= self.len() {
            return None;
        }
        let mut text = self.current.clone().unwrap_or_default();
        let mut absent = self.current.is_none();
        for patch in self.past.iter().take(index) {
            let end = patch.offset.checked_add(patch.remove)?;
            text.get(patch.offset..end)?;
            text.replace_range(patch.offset..end, &patch.insert);
            absent = patch.absent;
        }
        (!absent).then_some(text)
    }
    fn push(&mut self, next: Option<&str>, reason: &str) -> usize {
        let old = self.current.as_deref().unwrap_or("");
        let new = next.unwrap_or("");
        let mut start = old
            .bytes()
            .zip(new.bytes())
            .take_while(|(l, r)| l == r)
            .count();
        while !new.is_char_boundary(start) {
            start -= 1;
        }
        let mut tail = old[start..]
            .bytes()
            .rev()
            .zip(new[start..].bytes().rev())
            .take_while(|(l, r)| l == r)
            .count();
        while !old.is_char_boundary(old.len() - tail) {
            tail -= 1;
        }
        let line = 1 + new[..start].bytes().filter(|&b| b == b'\n').count();
        let first = new[..start].rfind('\n').map_or(0, |i| i + 1);
        let hint = new[first..]
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .chars()
            .take(70)
            .collect();
        let reason = if next.is_none() {
            "Deleted"
        } else if self.current.is_none() && reason == "Edit" {
            "Created"
        } else {
            reason
        };
        let stamp = Stamp {
            time: now(),
            reason: reason.into(),
            line,
            hint,
        };
        let patch = Change {
            stamp: std::mem::replace(&mut self.stamp, stamp),
            offset: start,
            remove: new.len() - tail - start,
            insert: old[start..old.len() - tail].into(),
            absent: self.current.is_none(),
        };
        let cost = patch.cost();
        self.past.push_front(patch);
        self.current = next.map(String::from);
        cost
    }
}

impl History {
    pub fn visible(&self) -> bool {
        self.browser.is_some()
    }
    pub fn close(&mut self) {
        self.browser = None;
    }

    pub fn rename(&mut self, old: &str, new: &str) {
        let old = old.trim_end_matches('/');
        let new = new.trim_end_matches('/');
        if old == new {
            return;
        }
        let prefix = format!("{old}/");
        let moved: Vec<_> = self
            .files
            .keys()
            .filter(|p| *p == old || p.starts_with(&prefix))
            .cloned()
            .collect();
        for path in moved {
            let target = format!("{new}{}", &path[old.len()..]);
            if let Some(mut t) = self.files.remove(&path) {
                if let Some(prior) = self.files.remove(&target) {
                    // Keep earlier lives of a reused destination path.
                    let first = t.text(t.len() - 1).unwrap_or_default();
                    t.past.push_back(Change {
                        stamp: prior.stamp,
                        offset: 0,
                        remove: first.len(),
                        insert: prior.current.clone().unwrap_or_default(),
                        absent: prior.current.is_none(),
                    });
                    t.past.extend(prior.past);
                }
                self.files.insert(target, t);
                self.renamed = true;
            }
        }
        if self.renamed {
            self.recount();
        }
    }

    pub fn record(&mut self, files: &Files, reason: &str) -> bool {
        let mut changed = std::mem::take(&mut self.renamed);
        for (path, t) in &mut self.files {
            let next = files.get(path).map(String::as_str);
            if t.current.as_deref() != next {
                self.bytes += t.push(next, reason);
                self.count += 1;
                changed = true;
            }
        }
        for (path, text) in files {
            if !self.files.contains_key(path) {
                let label = if !self.seeded {
                    "Initial"
                } else if reason == "Edit" {
                    "Created"
                } else {
                    reason
                };
                self.files.insert(path.clone(), Timeline::new(text, label));
            }
        }
        self.seeded = true;
        if changed {
            self.trim();
        }
        changed
    }
    fn recount(&mut self) {
        self.count = self.files.values().map(|t| t.past.len()).sum();
        self.bytes = self
            .files
            .values()
            .flat_map(|t| &t.past)
            .map(Change::cost)
            .sum();
    }
    fn trim(&mut self) {
        if self.count <= MAX_EDITS && self.bytes <= BUDGET {
            return;
        }
        // Prune in batches. A reverse chain remains usable after dropping its tail.
        let mut oldest: Vec<_> = self
            .files
            .iter()
            .flat_map(|(path, t)| t.past.iter().map(move |p| (p.stamp.time, path.clone())))
            .collect();
        oldest.sort_unstable();
        for (_, path) in oldest {
            if self.count <= MAX_EDITS * 9 / 10 && self.bytes <= BUDGET * 9 / 10 {
                break;
            }
            if let Some(p) = self.files.get_mut(&path).and_then(|t| t.past.pop_back()) {
                self.count -= 1;
                self.bytes -= p.cost();
            }
        }
        self.files
            .retain(|_, t| t.current.is_some() || !t.past.is_empty());
    }
    #[cfg(target_family = "wasm")]
    pub fn small(&self) -> bool {
        self.bytes
            + self
                .files
                .values()
                .filter(|t| !t.past.is_empty())
                .filter_map(|t| t.current.as_ref())
                .map(String::len)
                .sum::<usize>()
            < 96 * 1024
    }
    pub fn encode(&self) -> String {
        let saved: BTreeMap<_, _> = self
            .files
            .iter()
            .filter(|(_, t)| !t.past.is_empty())
            .collect();
        serde_json::to_string(&saved).unwrap_or_default()
    }
    pub fn decode(json: &str) -> Self {
        let mut result = Self::default();
        if let Ok(files) = serde_json::from_str::<BTreeMap<String, Timeline>>(json) {
            result.files = files;
            result
                .files
                .retain(|p, t| project::valid(p) && !t.past.is_empty());
            result.recount();
            result.trim();
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_edit_survives_undo_reload_rename_and_restore() {
        let mut history = History::default();
        let mut files = Files::from([("src/a.mbr".to_string(), "".to_string())]);
        let versions = ["", "a", "a🍐", "a🍏", "a🍏\r\n東京", "a🍏", "z", "a"];
        for (i, text) in versions.iter().enumerate() {
            files.insert("src/a.mbr".into(), text.to_string());
            assert_eq!(history.record(&files, "Edit"), i != 0);
            assert!(!history.record(&files, "Edit"));
        }
        let mut h = History::decode(&history.encode());
        h.rename("src", "moved");
        let file = "moved/a.mbr";
        files = Files::from([(file.to_string(), "a".to_string())]);
        assert!(h.record(&files, "Edit"));
        let t = &h.files[file];
        for (i, text) in versions.iter().rev().enumerate() {
            assert_eq!(t.text(i).as_deref(), Some(*text));
        }
        files.clear();
        h.record(&files, "Edit");
        assert_eq!(h.files[file].text(0), None);
        files.insert(file.into(), h.files[file].text(4).unwrap());
        h.record(&files, "Restore");
        assert_eq!(h.files[file].text(0).as_deref(), Some(versions[4]));
        assert_eq!(h.files[file].text(2).as_deref(), Some("a"));
        assert_eq!(h.files[file].stamp.reason, "Restore");
    }
    #[test]
    fn small_edits_only_store_one_full_copy_and_survive_trimming() {
        let mut h = History::default();
        let mut text = "warm\n".repeat(20_000);
        for _ in 0..20 {
            h.record(&Files::from([("main.mbr".into(), text.clone())]), "Edit");
            text.push('x');
        }
        assert!(h.encode().len() < 150_000);
        h.bytes = BUDGET + 1;
        h.trim();
        assert_eq!(h.files["main.mbr"].text(0).unwrap().len(), text.len() - 1);
        assert!(History::decode("not JSON").files.is_empty());
    }
}
