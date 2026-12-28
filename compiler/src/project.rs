//! Project metadata is provided explicitly by the host. Compiling a snippet
//! never probes the filesystem or the network for configuration.
use super::*;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Project<'a> {
    pub manifest: Option<&'a str>,
    pub workspace: Option<&'a Workspace>,
    /// Git keys already resolved by the host for this build.
    pub pins: Option<&'a Lock>,
    pub library: bool,
    pub target: Target,
    pub io_base: Option<u32>,
}

impl Project<'_> {
    pub fn compile(
        &self,
        source: &str,
        mut read: impl FnMut(&str) -> Option<String>,
        expression: Option<&str>,
    ) -> Build {
        let mut build = build_mode(
            source,
            &mut read,
            expression,
            self,
            Build {
                library: self.library,
                target: self.target,
                io_base: self.io_base,
                ..Default::default()
            },
        );
        // Keep the public library analysis free of test-only symbols. Check
        // local tests separately so their specializations get checked too.
        if self.library
            && expression.is_none()
            && build.has_local_tests
            && build.missing.is_none()
            && !build.full()
        {
            let tests = testing::compile_tests(self, source, read);
            build.missing = tests.missing;
            for error in tests.diagnostics {
                build.report(error);
            }
            build.error = build.diagnostics.first().cloned();
        }
        build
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

// Only the host can opt a project into a workspace. Never discover a
// workspace by reading manifests from dependencies, especially Git trees.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkspaceFile {
    workspace: Members,
    #[serde(default, rename = "dependency-overrides")]
    overrides: Vec<Override>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Members {
    members: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Override {
    git: String,
    rev: Option<String>,
    path: String,
}

#[derive(Default, Debug)]
pub struct Workspace {
    pub members: Vec<String>,
    exact: Map<String, String>,
    all: Map<String, String>,
}

fn directory(path: &str) -> Option<&str> {
    let dir = path
        .strip_prefix("./")
        .unwrap_or(path)
        .trim_end_matches('/');
    valid_path(&format!("/{dir}")).then_some(dir)
}

fn git_url(git: &str) -> Option<String> {
    source::repository(git)
        .filter(|key| git.starts_with("https://") && key.starts_with("https://github.com/"))
}

impl Workspace {
    pub fn parse(text: &str) -> Result<Self> {
        let error = |line, reason| Diagnostic {
            at: Span {
                line,
                col: 1,
                ..Default::default()
            },
            reason,
            file: Some("workspace:/ember.workspace.toml".into()),
        };
        let file: WorkspaceFile = parse_toml(text, error)?;
        let mut out = Self::default();
        let mut members = Set::new();
        for name in file.workspace.members {
            let dir = directory(&name).ok_or_else(|| {
                error(
                    1,
                    format!(
                        "Invalid workspace member {name:?}. Use a directory inside the workspace"
                    ),
                )
            })?;
            if !members.insert(dir.to_string()) {
                return Err(error(1, format!("Duplicate workspace member {dir}")));
            }
        }
        if members.is_empty() {
            return Err(error(
                1,
                "List at least one directory in workspace.members".into(),
            ));
        }
        let mut seen = Set::new();
        for rule in file.overrides {
            let git = git_url(&rule.git).ok_or_else(|| {
                error(
                    1,
                    "Expected https://github.com/owner/repo for dependency-overrides.git".into(),
                )
            })?;
            let dir = directory(&rule.path)
                .filter(|d| members.contains(*d))
                .ok_or_else(|| {
                    error(
                        1,
                        format!("Override path {:?} must be a workspace member", rule.path),
                    )
                })?;
            let key = source::revision(git.clone(), rule.rev.as_deref())
                .ok_or_else(|| error(1, "Invalid override revision".into()))?;
            let wildcard = rule.rev.is_none();
            if out.all.contains_key(&git)
                || out.exact.contains_key(&key)
                || wildcard && seen.contains(&git)
            {
                return Err(error(
                    1,
                    format!("Ambiguous dependency overrides for {git}"),
                ));
            }
            seen.insert(git);
            let table = if wildcard {
                &mut out.all
            } else {
                &mut out.exact
            };
            table.insert(key, format!("path:workspace:/{dir}"));
        }
        out.members = members.into_iter().collect();
        Ok(out)
    }
}

fn parse_toml<T: serde::de::DeserializeOwned>(
    text: &str,
    error: impl Fn(usize, String) -> Diagnostic,
) -> Result<T> {
    let text = text.trim_start_matches('\u{feff}');
    toml::from_str(text).map_err(|e| {
        let line = e.span().map_or(1, |s| {
            1 + text.as_bytes()[..s.start.min(text.len())]
                .iter()
                .filter(|c| **c == b'\n')
                .count()
        });
        error(line, e.message().to_string())
    })
}

// Keep one actual source-provider key per resolved (repository, commit).
// The host retains every requested selector for lockfile updates. Local
// overrides match the original selector before commit coalescing.
#[derive(Default)]
pub(crate) struct Resolver {
    exact: Map<String, String>,
    all: Map<String, String>,
}

impl Resolver {
    pub fn new(project: &Project) -> Self {
        let mut out = Self::default();
        if let Some(ws) = project.workspace {
            out.exact = ws.exact.clone();
            out.all = ws.all.clone();
        }
        if let Some(pins) = project.pins {
            let mut sources = Map::new();
            for (key, sha) in &pins.commits {
                let git = repository_part(key);
                if out.all.contains_key(git) || out.exact.contains_key(key) {
                    continue;
                }
                let first = sources.entry((git, sha)).or_insert(key);
                if *first != key {
                    out.exact.insert(key.clone(), (*first).clone());
                }
            }
        }
        out
    }

    pub fn resolve(&self, key: String) -> String {
        self.exact
            .get(&key)
            .or_else(|| self.all.get(repository_part(&key)))
            .cloned()
            .unwrap_or(key)
    }
}

fn repository_part(key: &str) -> &str {
    key.split_once('@').map_or(key, |(git, _)| git)
}

pub(crate) fn aliases(text: &str, root: &str, resolver: &Resolver) -> Result<Map<String, String>> {
    let error = |line, reason| Diagnostic {
        at: Span {
            line,
            col: 1,
            ..Default::default()
        },
        reason,
        file: Some(format!("{root}/ember.toml")),
    };
    let manifest: Manifest = parse_toml(text, error)?;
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
                let dir = directory(&path)
                    .ok_or_else(|| bad("use a relative directory inside the project"))?;
                // Keep a path inside a Git dependency on that same pinned tree.
                // A remote manifest can never name a file in the user's folder.
                if root.ends_with('#') {
                    format!("{root}/{dir}")
                } else {
                    format!("path:{root}/{dir}")
                }
            }
            (Some(git), None, rev) => {
                let url =
                    git_url(&git).ok_or_else(|| bad("expected https://github.com/owner/repo"))?;
                source::revision(url, rev.as_deref()).ok_or_else(|| bad("invalid revision"))?
            }
            _ => return Err(bad("provide either path or git with an optional rev")),
        };
        aliases.insert(name, resolver.resolve(key));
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
