//! Native equivalent of web/github.ts. Fetch only public GitHub objects,
//! without a checkout, credentials, redirects or repository-supplied URLs.
use base64::{Engine, engine::general_purpose::STANDARD};
use ember_compiler::Lock;
use serde::Deserialize;
use std::{collections::BTreeMap, process::Command};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize)]
struct Object {
    sha: String,
}
#[derive(Deserialize)]
struct Info {
    tree: Object,
}
#[derive(Deserialize)]
struct Head {
    sha: String,
    commit: Info,
}
#[derive(Deserialize)]
struct Tree {
    sha: String,
    truncated: bool,
    tree: Vec<Item>,
}
#[derive(Deserialize)]
struct Item {
    path: String,
    sha: String,
    mode: String,
    r#type: String,
    size: Option<usize>,
}
#[derive(Deserialize)]
struct Blob {
    sha: String,
    encoding: String,
    content: String,
}

fn request<T: serde::de::DeserializeOwned>(repo: &str, path: &str) -> Result<T> {
    let response = Command::new("curl")
        .args([
            "-q",
            "-fsS",
            "--max-time",
            "25",
            "--max-filesize",
            "12000000",
            "--globoff",
            "--proto",
            "=https",
            &format!("https://api.github.com/repos/{repo}/{path}"),
        ])
        .output()
        .map_err(|e| format!("GitHub dependencies need curl: {e}"))?;
    if !response.status.success() {
        return Err(format!(
            "Could not fetch {repo}: {}",
            String::from_utf8_lossy(&response.stderr).trim()
        )
        .into());
    }
    Ok(serde_json::from_slice(&response.stdout)?)
}
fn sha(id: &str) -> bool {
    id.len() == 40 && id.bytes().all(|c| c.is_ascii_hexdigit())
}

#[derive(Default)]
pub struct Libraries {
    pub files: BTreeMap<String, String>,
    trees: BTreeMap<String, BTreeMap<String, Item>>,
    pub pins: Lock,
}

impl Libraries {
    pub fn load(&mut self, key: &str, locked: &Lock, strict: bool) -> Result<()> {
        if self.files.len() >= 1024 || self.files.contains_key(key) {
            return Err("Dependency resolution limit reached".into());
        }
        let (url, path) = key.split_once("#/").ok_or("Invalid dependency path")?;
        let (git, selector) = url.split_once('@').unwrap_or((url, "master"));
        let repo = git
            .strip_prefix("https://github.com/")
            .and_then(|v| v.strip_suffix(".git"))
            .filter(|r| {
                r.split('/').count() == 2
                    && r.split('/').all(|p| {
                        !p.is_empty()
                            && !p.starts_with('.')
                            && p.bytes()
                                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                    })
            })
            .ok_or("Only public GitHub dependencies are supported")?;
        if !self.trees.contains_key(url) {
            let old = locked.commits.get(url);
            if strict && old.is_none() {
                return Err(format!("Missing pin for {url} in ember.lock").into());
            }
            let rev = old
                .cloned()
                .unwrap_or_else(|| selector.replace("%23", "#").replace("%25", "%"));
            let escaped = rev
                .bytes()
                .map(|b| {
                    if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                        (b as char).to_string()
                    } else {
                        format!("%{b:02X}")
                    }
                })
                .collect::<String>();
            let head: Head = request(repo, &format!("commits/{escaped}"))?;
            let tree = head.commit.tree.sha;
            if !sha(&head.sha) || !sha(&tree) || (sha(&rev) && !head.sha.eq_ignore_ascii_case(&rev))
            {
                return Err(format!("Invalid commit for {url}").into());
            }
            let data: Tree = request(repo, &format!("git/trees/{tree}?recursive=1"))?;
            if data.truncated || data.sha != tree {
                return Err(format!("Incomplete tree for {url}").into());
            }
            self.pins
                .commits
                .insert(url.into(), head.sha.to_ascii_lowercase());
            self.trees.insert(
                url.into(),
                data.tree
                    .into_iter()
                    .map(|item| (item.path.clone(), item))
                    .collect(),
            );
        }
        let entries = &self.trees[url];
        let root = key.ends_with("#/lib.mbr");
        let name = path.replace('#', "");
        let path = name.as_str();
        let stem = path.strip_suffix(".mbr");
        let mut stems = vec![stem.unwrap_or(path).to_string()];
        if !root {
            stems.push(if let Some(s) = stem {
                format!("{s}/mod")
            } else {
                format!("{path}/index")
            });
        }
        let mut found = stems
            .iter()
            .flat_map(|s| [format!("{s}.mbr"), format!("{s}.ember")])
            .filter_map(|s| entries.get(&s));
        let item = found.next().ok_or_else(|| format!("Missing file: {key}"))?;
        if found.next().is_some() {
            return Err(format!("Ambiguous path: {key}").into());
        }
        if root && let Some(config) = entries.get(&format!("{}ember.toml", &path[..path.len() - 7]))
        {
            self.files.insert(
                format!("{}ember.toml", &key[..key.len() - 7]),
                source(repo, config)?,
            );
        }
        self.files.insert(key.into(), source(repo, item)?);
        Ok(())
    }
}

fn source(repo: &str, item: &Item) -> Result<String> {
    let key = &item.path;
    if item.r#type != "blob"
        || !matches!(item.mode.as_str(), "100644" | "100755")
        || !sha(&item.sha)
        || !matches!(item.size, Some(0..=1_000_000))
    {
        return Err(format!("Invalid library file: {key}").into());
    }
    let blob: Blob = request(repo, &format!("git/blobs/{}", item.sha))?;
    if blob.sha != item.sha || blob.encoding != "base64" {
        return Err(format!("Invalid blob: {key}").into());
    }
    let bytes = STANDARD.decode(blob.content.replace(['\r', '\n'], ""))?;
    if Some(bytes.len()) != item.size {
        return Err(format!("Incomplete file: {key}").into());
    }
    Ok(String::from_utf8(bytes)?)
}
