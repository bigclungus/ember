//! Share the desktop editor, live symbol index, completion/hover providers,
//! diagnostics and syntax rules. Only compiler output arrives differently on
//! the web, as a worker message without the desktop simulator's program image.
#[path = "../../ide/src/language.rs"]
mod native;

pub use engine::Location;
use gpui_component::input::EditorState;
pub use native::*;
use serde::Deserialize;
use std::{collections::BTreeMap, sync::Arc};

pub mod engine {
    use super::{BTreeMap, Deserialize};
    pub use crate::frame::Variable;

    #[derive(Clone, Debug, Default, Deserialize)]
    pub struct Location {
        pub path: String,
        pub line: usize,
        pub col: usize,
    }

    #[derive(Default)]
    pub struct Output {
        pub diagnostics: Vec<(Location, String)>,
        pub definitions: BTreeMap<String, Location>,
        pub(super) aliases: BTreeMap<String, usize>,
        pub(super) groups: Vec<super::PackageAliases>,
    }

    impl Output {
        pub fn qualified(&self, path: &str, word: &str) -> Option<String> {
            let (alias, tail) = word.split_once("::")?;
            let group = &self.groups[*self.aliases.get(path)?];
            Some(format!("{}::{tail}", group.redirects.get(alias)?))
        }

        pub fn definition(&self, path: &str, word: &str) -> Option<&Location> {
            let qualified = self.qualified(path, word);
            self.definitions.get(qualified.as_deref().unwrap_or(word))
        }
    }
}

#[derive(Deserialize)]
struct PackageAliases {
    files: Vec<String>,
    redirects: BTreeMap<String, String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Resolution {
    definitions: BTreeMap<String, Location>,
    package_aliases: Vec<PackageAliases>,
}

impl Resolution {
    /// Keep the returned snapshot until the next compilation. Only the IDE
    /// owns the strong reference, so closing a workspace drops all redirects.
    pub fn install(self, index: &Shared) -> Arc<engine::Output> {
        let mut groups = self.package_aliases;
        let mut aliases = BTreeMap::new();
        for (id, group) in groups.iter_mut().enumerate() {
            for path in group.files.drain(..) {
                aliases.insert(path, id);
            }
        }
        let output = Arc::new(engine::Output {
            aliases,
            groups,
            definitions: self.definitions,
            ..Default::default()
        });
        index.borrow_mut().output = Arc::downgrade(&output);
        output
    }
}

pub fn set_diagnostics(ed: &mut EditorState, path: &str, messages: &[(Location, String)]) {
    let output = engine::Output {
        diagnostics: messages
            .iter()
            .filter(|(at, _)| at.path == path)
            .cloned()
            .collect(),
        ..Default::default()
    };
    native::diagnostics(ed, path, &output);
}
