//! Project metadata is provided explicitly by the host. Compiling a snippet
//! never probes the filesystem or the network for configuration.
use super::*;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Project<'a> {
    pub manifest: Option<&'a str>,
    pub library: bool,
    pub target: Target,
    pub io_base: Option<u32>,
}

impl Project<'_> {
    pub fn compile(
        &self,
        source: &str,
        read: impl FnMut(&str) -> Option<String>,
        expression: Option<&str>,
    ) -> Build {
        build_mode(
            source,
            read,
            expression,
            self.manifest,
            Build {
                library: self.library,
                target: self.target,
                io_base: self.io_base,
                ..Default::default()
            },
        )
    }

    pub fn tests(&self, source: &str, read: impl FnMut(&str) -> Option<String>) -> TestReport {
        testing::project_tests(self, source, read)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    #[serde(default)]
    dependencies: BTreeMap<String, Dependency>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Dependency {
    path: Option<String>,
    git: Option<String>,
    rev: Option<String>,
}

pub(crate) fn aliases(text: &str, root: &str) -> Result<Map<String, String>> {
    let error = |line, reason| Diagnostic {
        at: Span {
            line,
            col: 1,
            ..Default::default()
        },
        reason,
        file: Some(format!("{root}/ember.toml")),
    };
    let manifest: Manifest = toml::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| {
        let line = e.span().map_or(1, |s| {
            1 + text.as_bytes()[..s.start.min(text.len())]
                .iter()
                .filter(|c| **c == b'\n')
                .count()
        });
        error(line, e.message().to_string())
    })?;
    let mut aliases = Map::new();
    for (name, dep) in manifest.dependencies {
        let bad = |why: &str| error(1, format!("Dependency {name}: {why}"));
        if name.is_empty()
            || !name
                .bytes()
                .enumerate()
                .all(|(i, c)| c.is_ascii_alphabetic() || c == b'_' || i > 0 && c.is_ascii_digit())
        {
            return Err(bad("expected an Ember identifier"));
        }
        let key = match (dep.git, dep.path, dep.rev) {
            (None, Some(path), None) => {
                let dir = path
                    .strip_prefix("./")
                    .unwrap_or(&path)
                    .trim_end_matches('/');
                if !valid_path(&format!("/{dir}")) {
                    return Err(bad("use a relative directory inside the project"));
                }
                // Keep a path inside a Git dependency on that same pinned tree.
                // A remote manifest can never name a file in the user's folder.
                if root.ends_with('#') {
                    format!("{root}/{dir}")
                } else {
                    format!("path:{root}/{dir}")
                }
            }
            (Some(git), None, rev) => {
                let url = source::repository(&git)
                    .filter(|key| {
                        git.starts_with("https://") && key.starts_with("https://github.com/")
                    })
                    .ok_or_else(|| bad("expected https://github.com/owner/repo"))?;
                source::revision(url, rev.as_deref()).ok_or_else(|| bad("invalid revision"))?
            }
            _ => return Err(bad("provide either path or git with an optional rev")),
        };
        aliases.insert(name, key);
    }
    Ok(aliases)
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Lock {
    version: u32,
    pub commits: BTreeMap<String, String>,
}

impl Default for Lock {
    fn default() -> Self {
        Self {
            version: 1,
            commits: BTreeMap::new(),
        }
    }
}

impl Lock {
    pub fn parse(text: &str) -> std::result::Result<Self, String> {
        let lock: Self =
            toml::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
        if lock.version != 1 {
            return Err("Expected lock version 1".into());
        }
        for (key, sha) in &lock.commits {
            if sha.len() != 40
                || !sha
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            {
                return Err(format!("Expected a full lowercase commit SHA for {key}"));
            }
            if let Some((_, rev)) = key.split_once('@')
                && rev.len() == 40
                && rev.bytes().all(|c| c.is_ascii_hexdigit())
                && !rev.eq_ignore_ascii_case(sha)
            {
                return Err(format!("Commit mismatch for {key}"));
            }
        }
        Ok(lock)
    }
}

// The virtual owner keeps imports, include guards and tests scoped to the
// dependency. Give the editor and CLI the concrete workspace filename.
pub(crate) fn local_name(key: &str) -> String {
    if let Some((base, path)) = key.strip_prefix("path:").and_then(|s| s.split_once('#')) {
        format!("{base}{path}")
    } else {
        key.into()
    }
}
