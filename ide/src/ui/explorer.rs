use super::*;

fn folder(id: String, depth: f32, name: String, collapsed: bool, cx: &mut Cx) -> Stateful<Div> {
    hit(format!("dir-{id}"), cx, move |s, _, _| {
        if !s.collapsed.remove(&id) {
            s.collapsed.insert(id.clone());
        }
    })
    .w_full()
    .h(px(26.))
    .pl(px(depth + 9.))
    .pr_2()
    .gap(px(5.))
    .hover(|b| b.bg(rgb(HOVER)))
    .child(glyph(
        if collapsed {
            "chevron-right"
        } else {
            "chevron-down"
        },
        13.,
        MUTED,
    ))
    .child(glyph(
        if collapsed { "folder" } else { "folder-opened" },
        16.,
        0xaebedb,
    ))
    .child(div().ml(px(2.)).flex_1().truncate().child(name))
}
#[derive(Clone, Copy)]
pub(crate) enum TreeAction {
    Open,
    Entry,
    New,
    NewFolder,
    Rename,
    History,
    Delete,
}

impl Ide {
    // Bind to the path under the pointer, independently of the current tab.
    // The root has an empty path and other folder paths end in a slash.
    fn tree_menu(
        &self,
        element: Stateful<Div>,
        path: &str,
        folder_key: Option<String>,
        cx: &mut Cx,
    ) -> gpui::AnyElement {
        use TreeAction::*;
        use gpui_component::menu::{ContextMenuExt, PopupMenuItem};
        let root = path.is_empty();
        let folder = folder_key.is_some();
        let workspace = if folder {
            !path.contains(":/")
        } else {
            self.project.files.contains_key(path)
        };
        let buildable = workspace && !folder && (ember(path) || asm(path));
        let closed = folder_key
            .as_ref()
            .is_some_and(|key| self.collapsed.contains(key));
        let guest = self.project.guest;
        let view = cx.weak_entity();
        let path = path.to_owned();
        element
            .context_menu(move |menu, _, _| {
                let item = |label: &'static str, op| {
                    let path = path.clone();
                    let view = view.clone();
                    PopupMenuItem::new(label).on_click(move |_, w, cx| {
                        let _ = view.update(cx, |s, cx| {
                            s.tree_action(op, &path, w, cx);
                            cx.notify();
                        });
                    })
                };
                let mut menu = menu.min_w(px(184.));
                if let Some(key) = folder_key.clone() {
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(if closed { "Expand" } else { "Collapse" }).on_click(
                            move |_, _, cx| {
                                let _ = view.update(cx, |s, cx| {
                                    if !s.collapsed.remove(&key) {
                                        s.collapsed.insert(key.clone());
                                    }
                                    cx.notify();
                                });
                            },
                        ),
                    );
                } else {
                    menu = menu.item(item("Open", Open));
                    if workspace {
                        menu = menu.item(item("Local history…", History));
                    }
                    if buildable {
                        menu = menu.item(item("Set as build entry", Entry));
                    }
                }
                if workspace {
                    menu = menu.separator().item(item("New file…", New));
                    if !guest {
                        menu = menu.item(item("New folder…", NewFolder));
                    }
                }
                if !root {
                    let copy = path.trim_end_matches('/').to_owned();
                    menu =
                        menu.separator()
                            .item(PopupMenuItem::new("Copy relative path").on_click(
                                move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                },
                            ));
                    if workspace && (!folder || !guest) {
                        menu = menu
                            .item(item("Rename…", Rename))
                            .separator()
                            .item(item("Delete…", Delete).danger());
                    }
                }
                menu
            })
            .occlude(true)
            .into_any_element()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Flat,
    Software,
    Rtl,
    Project,
    External,
}

impl Group {
    // Keep the actual path separate from collapse state. A physical directory
    // can appear under several headings, each independently expandable.
    fn key(self, path: &str) -> String {
        let group = match self {
            Self::Flat => return path.into(),
            Self::Software => "software",
            Self::Rtl => "rtl",
            Self::Project => "project",
            Self::External => "external",
        };
        format!("{path}:group:{group}")
    }

    fn for_path(path: &str) -> Self {
        if project::valid_rtl(path) {
            return Self::Rtl;
        }
        if ember(path) || asm(path) {
            Self::Software
        } else {
            Self::Project
        }
    }
}

enum TreeRow {
    Group(Group, usize),
    Folder(String, f32, String, Group),
    File(String, f32, Group),
}

// Simulator ticks and cursor moves should not rebuild or sort the explorer.
// Keep only paths here. File contents and dirty state stay on Project.
#[derive(Default)]
pub(crate) struct FileTree {
    workspace: Vec<String>,
    rtl: BTreeSet<String>,
    external: Vec<String>,
    rtl_changed: bool,
    directories: Vec<String>,
    references: Vec<String>,
    collapsed: BTreeSet<String>,
    rows: Vec<TreeRow>,
    dependency_rows: Vec<TreeRow>,
    target: Option<(String, bool)>,
    scroll: gpui::UniformListScrollHandle,
    dependency_scroll: gpui::UniformListScrollHandle,
    dependencies_open: bool,
    outline_open: bool,
}
impl FileTree {
    #[cfg(not(target_family = "wasm"))]
    fn set_rtl(&mut self, rtl: &BTreeSet<String>, external: Vec<String>) {
        if self.rtl != *rtl {
            self.rtl.clone_from(rtl);
            self.rtl_changed = true;
        }
        if self.external != external {
            self.external = external;
            self.rtl_changed = true;
        }
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn reveal_external(&mut self, path: &str, collapsed: &mut BTreeSet<String>) {
        Self::expand(Group::External, path, collapsed);
        self.target = Some((path.to_owned(), true));
    }

    pub(crate) fn reveal(&mut self, path: &str, collapsed: &mut BTreeSet<String>) {
        if path.starts_with("docs:") {
            return;
        }
        if path.contains(":/") {
            self.dependencies_open = true;
        } else {
            collapsed.remove("workspace");
            if path.ends_with('/') {
                for group in [Group::Software, Group::Rtl, Group::Project] {
                    Self::expand(group, path, collapsed);
                }
            } else {
                Self::expand(Group::for_path(path), path, collapsed);
            }
        }
        Self::expand(Group::Flat, path, collapsed);
        self.target = Some((path.to_owned(), false));
    }

    fn expand(group: Group, path: &str, collapsed: &mut BTreeSet<String>) {
        collapsed.remove(&group.key(""));
        let mut prefix = String::new();
        for part in path
            .rsplit_once('/')
            .map_or("", |p| p.0)
            .split('/')
            .filter(|p| !p.is_empty())
        {
            prefix.push_str(part);
            prefix.push('/');
            collapsed.remove(&group.key(&prefix));
        }
    }
    fn update(
        &mut self,
        files: &Files,
        dirs: &BTreeSet<String>,
        refs: &Files,
        collapsed: &BTreeSet<String>,
    ) {
        if std::mem::take(&mut self.rtl_changed)
            || self.collapsed != *collapsed
            || !self.workspace.iter().eq(files.keys())
            || !self.directories.iter().eq(dirs)
            || !self.references.iter().eq(refs.keys())
        {
            self.workspace = files.keys().cloned().collect();
            self.directories = dirs.iter().cloned().collect();
            self.references = refs.keys().cloned().collect();
            self.collapsed.clone_from(collapsed);
            self.rows.clear();
            if !collapsed.contains("workspace") {
                // Native HDL paths come from the RTL editor. Web keeps all
                // documents together. Classify the same namespace in both.
                let paths = self.workspace.iter().chain(&self.rtl);
                let (rtl, other): (Vec<_>, Vec<_>) = paths
                    .clone()
                    .partition(|p| Group::for_path(p) == Group::Rtl);
                if rtl.is_empty() || other.is_empty() {
                    Self::append(
                        &mut self.rows,
                        Group::Flat,
                        paths,
                        &self.directories,
                        collapsed,
                    );
                } else {
                    // Only empty directories need explicit rows. Every other
                    // directory is already implied by its files in each group.
                    let occupied = self
                        .workspace
                        .iter()
                        .chain(&self.rtl)
                        .flat_map(|p| p.match_indices('/').map(move |(i, _)| &p[..i]))
                        .collect::<BTreeSet<_>>();
                    let empty = self
                        .directories
                        .iter()
                        .filter(|p| !occupied.contains(p.as_str()))
                        .cloned()
                        .collect::<Vec<_>>();
                    let (software, config): (Vec<_>, Vec<_>) = other
                        .into_iter()
                        .partition(|p| Group::for_path(p) == Group::Software);
                    Self::append(&mut self.rows, Group::Software, software, &[], collapsed);
                    Self::append(&mut self.rows, Group::Rtl, rtl, &[], collapsed);
                    Self::append(&mut self.rows, Group::Project, config, &empty, collapsed);
                }
            }
            Self::append(
                &mut self.rows,
                Group::External,
                &self.external,
                &[],
                collapsed,
            );
            self.dependency_rows.clear();
            Self::append(
                &mut self.dependency_rows,
                Group::Flat,
                &self.references,
                &[],
                collapsed,
            );
        }
        if let Some((path, external)) = self.target.take() {
            let (rows, scroll) = if !external && refs.contains_key(&path) {
                (&self.dependency_rows, &self.dependency_scroll)
            } else {
                (&self.rows, &self.scroll)
            };
            if let Some(i) = rows.iter().position(|row| match row {
                TreeRow::Group(..) => false,
                TreeRow::File(p, _, group) | TreeRow::Folder(p, _, _, group) => {
                    *p == path && (*group == Group::External) == external
                }
            }) {
                scroll.scroll_to_item(i, gpui::ScrollStrategy::Nearest);
            }
        }
    }
    fn append<'a>(
        rows: &mut Vec<TreeRow>,
        group: Group,
        files: impl IntoIterator<Item = &'a String>,
        directories: &'a [String],
        collapsed: &BTreeSet<String>,
    ) {
        // Give an explicit folder the same sort key as the corresponding
        // parent of a file. This keeps empty and populated folders together.
        let mut paths = files
            .into_iter()
            .filter(|p| !p.starts_with("docs:"))
            .map(|p| (p, true))
            .chain(directories.iter().map(|p| (p, false)))
            .collect::<Vec<_>>();
        if group != Group::Flat && !paths.is_empty() {
            rows.push(TreeRow::Group(group, paths.len() - directories.len()));
            if collapsed.contains(&group.key("")) {
                return;
            }
        }
        paths.sort_by_cached_key(|(p, is_file)| {
            let mut parts = p.split('/').collect::<Vec<_>>();
            let name = parts.pop().unwrap_or_default();
            let mut key: Vec<_> = parts
                .into_iter()
                .map(|s| (false, s.to_lowercase(), s.to_owned()))
                .collect();
            key.push((*is_file, name.to_lowercase(), name.to_owned()));
            key
        });
        let mut dirs = BTreeSet::new();
        for (p, is_file) in paths {
            let mut depth = if group == Group::Flat { 0. } else { 15. };
            let mut prefix = String::new();
            let mut parts = p.split('/').filter(|s| !s.is_empty()).peekable();
            while let Some(part) = parts.next() {
                if !is_file || parts.peek().is_some() {
                    prefix.push_str(part);
                    prefix.push('/');
                    let closed = collapsed.contains(&group.key(&prefix));
                    if dirs.insert(prefix.clone()) {
                        let label = match part {
                            "std:" => "ember-std",
                            "https:" => "GitHub",
                            _ => part,
                        };
                        rows.push(TreeRow::Folder(prefix.clone(), depth, label.into(), group));
                    }
                    if closed {
                        break;
                    }
                    depth += 15.;
                } else {
                    rows.push(TreeRow::File(p.clone(), depth, group));
                }
            }
        }
    }
}
fn section_header(
    label: &'static str,
    open: bool,
    cx: &mut Cx,
    toggle: impl Fn(&mut Ide) + 'static,
) -> Stateful<Div> {
    hit(label, cx, move |s, _, _| toggle(s))
        .w_full()
        .h(px(29.))
        .pl(px(9.))
        .gap(px(5.))
        .border_t_1()
        .border_color(rgb(EDGE))
        .bg(rgb(BASE))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(MUTED))
        .hover(|b| b.bg(rgb(HOVER)).text_color(rgb(TEXT)))
        .child(glyph(
            if open {
                "chevron-down"
            } else {
                "chevron-right"
            },
            13.,
            MUTED,
        ))
        .child(label)
}

// Short sections fit their contents. Even with both lists at their maximum
// height, the workspace retains its own scrollable area above them.
fn section_body(rows: usize) -> Div {
    col()
        .flex_none()
        .w_full()
        .h(px(26. * rows.clamp(1, 9) as f32))
        .max_h(gpui::relative(0.28))
        .overflow_hidden()
}

impl Ide {
    fn dependencies(&self, cx: &mut Cx) -> Div {
        let manifest = self.project.entry.rsplit_once('/').map_or_else(
            || "ember.toml".to_owned(),
            |(dir, _)| format!("{dir}/ember.toml"),
        );
        let has_workspace = self.project.files.contains_key(project::WORKSPACE);
        let can_create = !has_workspace
            && self
                .project
                .files
                .keys()
                .any(|p| project::member_dir(p).is_some());
        let mut action =
            |id: &'static str, icon: &'static str, label: &'static str, path: Option<String>| {
                hit(id, cx, move |s, w, cx| match &path {
                    Some(p) if s.project.files.contains_key(p) => s.open(p, None, w, cx),
                    Some(p) => s.ask(Prompt::New, p, w, cx),
                    None => s.ask(Prompt::Entry, "", w, cx),
                })
                .w_full()
                .h(px(26.))
                .pl(px(27.))
                .gap(px(8.))
                .text_color(rgb(0xc6cfdf))
                .hover(|b| b.bg(rgb(HOVER)))
                .child(glyph(icon, 16., 0xe3c38c))
                .child(label)
            };
        let count = self.file_tree.dependency_rows.len();
        let mut body = section_body(
            count
                + 1
                + if has_workspace {
                    2
                } else {
                    usize::from(can_create)
                },
        );
        if has_workspace {
            body = body.child(action(
                "project-select",
                "folder-opened",
                "Select project",
                None,
            ));
        }
        if has_workspace || can_create {
            let label = if has_workspace {
                "Workspace settings"
            } else {
                "Create ember.workspace.toml"
            };
            body = body.child(action(
                "workspace-manifest",
                "settings-gear",
                label,
                Some(project::WORKSPACE.into()),
            ));
        }
        let label = if self.project.files.contains_key(&manifest) {
            "Open manifest"
        } else {
            "Create ember.toml"
        };
        body.child(action(
            "dependency-manifest",
            "settings-gear",
            label,
            Some(manifest),
        ))
        .when(count > 0, |body| {
            body.child(
                gpui::uniform_list(
                    "dependency-tree",
                    count,
                    cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|i| s.file_tree.dependency_rows.get(i))
                            .map(|row| s.tree_row(row, cx))
                            .collect()
                    }),
                )
                .track_scroll(&self.file_tree.dependency_scroll)
                .flex_1()
                .min_h_0(),
            )
        })
    }
    fn outline(&self, cx: &mut Cx) -> Div {
        let path = &self.project.active;
        let count = self.index.borrow().outline(path).len();
        if count == 0 {
            return section_body(1).child(
                row()
                    .h_full()
                    .pl(px(27.))
                    .text_size(px(12.))
                    .text_color(rgb(FAINT))
                    .child(if path.is_empty() {
                        "No file open"
                    } else {
                        "No symbols"
                    }),
            );
        }
        section_body(count).child(
            gpui::uniform_list(
                SharedString::from(format!("outline-{path}")),
                count,
                cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                    s.index
                        .borrow()
                        .outline(&s.project.active)
                        .enumerate()
                        .skip(range.start)
                        .take(range.len())
                        .map(|(i, symbol)| {
                            use language::SymbolKind::*;
                            let (icon, color) = match symbol.kind {
                                Function => ("symbol-method", 0xc5a3ff),
                                Type => ("symbol-class", 0xe3c38c),
                                Module => ("layers", GREEN),
                                Label => ("key", GREEN),
                                Static | Local => ("symbol-variable", 0x86c7ff),
                            };
                            let at = symbol.at.clone();
                            hit(format!("symbol-{i}"), cx, move |s, w, cx| {
                                s.open(&at.path, Some(&at), w, cx);
                                if let Some(editor) = s.current() {
                                    editor.focus_handle(cx).focus(w, cx);
                                }
                            })
                            .h(px(26.))
                            .w_full()
                            .pl(px(14.))
                            .pr(px(10.))
                            .gap(px(8.))
                            .tooltip(tip(symbol.detail.clone()))
                            .hover(|b| b.bg(rgb(HOVER)))
                            .when(symbol.at.line == s.source_line, |b| b.bg(rgb(ACTIVE)))
                            .child(glyph(icon, 15., color))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(symbol.name.clone()),
                            )
                            .child(
                                div()
                                    .text_color(rgb(MUTED))
                                    .text_size(px(11.))
                                    .child(symbol.at.line.to_string()),
                            )
                            .into_any_element()
                        })
                        .collect()
                }),
            )
            .size_full(),
        )
    }
    fn tree_row(&self, item: &TreeRow, cx: &mut Cx) -> gpui::AnyElement {
        match item {
            TreeRow::Group(group, count) => {
                let key = group.key("");
                let closed = self.collapsed.contains(&key);
                let (label, icon, color) = match group {
                    Group::Software => ("Software".to_owned(), "file-code", GREEN),
                    Group::Rtl => ("RTL".to_owned(), "chip", 0x78b7ff),
                    Group::Project => ("Project".to_owned(), "settings-gear", 0xe3c38c),
                    #[cfg(not(target_family = "wasm"))]
                    Group::External => {
                        let name = self
                            .rtl
                            .as_ref()
                            .and_then(|r| r.read(cx).root().file_name())
                            .and_then(|name| name.to_str())
                            .unwrap_or("External");
                        (format!("RTL · {name}"), "chip", 0x78b7ff)
                    }
                    _ => return div().into_any_element(),
                };
                hit(key.clone(), cx, move |s, _, _| {
                    if !s.collapsed.remove(&key) {
                        s.collapsed.insert(key.clone());
                    }
                })
                .w_full()
                .h(px(26.))
                .pl(px(9.))
                .pr(px(10.))
                .gap(px(5.))
                .hover(|b| b.bg(rgb(HOVER)))
                .child(glyph(
                    if closed {
                        "chevron-right"
                    } else {
                        "chevron-down"
                    },
                    13.,
                    MUTED,
                ))
                .child(glyph(icon, 16., color))
                .child(
                    div()
                        .ml(px(2.))
                        .flex_1()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label),
                )
                .when(*count > 0, |b| {
                    b.child(
                        div()
                            .text_color(rgb(MUTED))
                            .text_size(px(11.))
                            .child(count.to_string()),
                    )
                })
                .into_any_element()
            }
            TreeRow::Folder(prefix, depth, label, group) => {
                let key = group.key(prefix);
                let closed = self.collapsed.contains(&key);
                let mut item = folder(key.clone(), *depth, label.clone(), closed, cx);
                if *group == Group::External {
                    return item.into_any_element();
                }
                if prefix == "std:/" && !project::REV.is_empty() {
                    item = item.child(
                        div()
                            .font_family(MONO)
                            .text_size(px(10.))
                            .text_color(rgb(FAINT))
                            .child(project::REV.get(..7).unwrap_or("").to_owned()),
                    );
                }
                self.tree_menu(item, prefix, Some(key), cx)
            }
            TreeRow::File(p, depth, group) => {
                let depth = *depth;
                let part = p.rsplit('/').next().unwrap_or(p);
                let path = p.clone();
                let external = *group == Group::External;
                #[cfg(not(target_family = "wasm"))]
                let (active, dirty) = if (external || self.project.rtl_files.contains(p))
                    && let Some(view) = &self.rtl
                {
                    let r = view.read(cx);
                    let same = (!r.is_shared_guest()
                        && self.project.root.as_deref() != Some(r.root()))
                        == external;
                    (
                        same && self.rtl_active && r.tabs().any(|t| t.active && t.path == *p),
                        same && r.dirty_path(&r.root().join(p)),
                    )
                } else {
                    (!self.rtl_active && self.project.active == *p, false)
                };
                #[cfg(target_family = "wasm")]
                let (active, dirty) = (self.project.active == *p, false);
                let entry = !external && self.project.entry == *p;
                let conflict = !external && self.folders.conflicts.contains(p);
                let id = if external {
                    format!("rtl-file-{p}")
                } else {
                    format!("file-{p}")
                };
                let item = hit(id.clone(), cx, move |s, w, cx| {
                    #[cfg(not(target_family = "wasm"))]
                    if external {
                        return s.open_external_rtl(&path, w, cx);
                    }
                    s.act(Action::Open(path.clone()), w, cx)
                })
                .debug_selector(|| id)
                .relative()
                .w_full()
                .h(px(26.))
                .pl(px(depth + 27.))
                .pr(px(10.))
                .gap(px(8.))
                .text_color(rgb(if active { 0xf4f6fa } else { 0xc6cfdf }))
                .when(active, |b| b.bg(rgb(0x293142)))
                .when(!active, |b| b.hover(|b| b.bg(rgb(HOVER))))
                .when(depth > 0., |b| {
                    b.child(
                        div()
                            .absolute()
                            .left(px(depth))
                            .top_0()
                            .bottom_0()
                            .w(px(1.))
                            .bg(rgb(EDGE)),
                    )
                })
                .child(file_mark(p))
                .child(div().flex_1().truncate().child(part.to_owned()))
                .when(conflict, |b| b.child(glyph("warning", 15., ORANGE)))
                .when(
                    (dirty || (!external && self.project.dirty(p))) && !conflict,
                    |b| b.child(div().rounded_full().size(px(6.)).bg(rgb(ORANGE))),
                )
                .when(entry, |b| b.child(glyph("play", 12., GREEN)));
                if external {
                    item.into_any_element()
                } else {
                    self.tree_menu(item, p, None, cx)
                }
            }
        }
    }
    pub(super) fn explorer(&mut self, cx: &mut Cx) -> Div {
        #[cfg(not(target_family = "wasm"))]
        {
            let external = self
                .rtl
                .as_ref()
                .map(|r| r.read(cx))
                .filter(|r| {
                    self.rtl_active
                        && !r.is_shared_guest()
                        && self.project.root.as_deref() != Some(r.root())
                })
                .map(|r| r.documents().map(|tab| tab.path).collect())
                .unwrap_or_default();
            self.file_tree.set_rtl(&self.project.rtl_files, external);
        }
        self.file_tree.update(
            &self.project.files,
            &self.project.dirs,
            &self.references,
            &self.collapsed,
        );
        let root_closed = self.collapsed.contains("workspace");
        let root = hit("workspace-root", cx, |s, _, _| {
            if !s.collapsed.remove("workspace") {
                s.collapsed.insert("workspace".into());
            }
        })
        .w_full()
        .h(px(29.))
        .pl(px(9.))
        .pr_2()
        .gap(px(5.))
        .hover(|b| b.bg(rgb(HOVER)))
        .child(glyph(
            if root_closed {
                "chevron-right"
            } else {
                "chevron-down"
            },
            13.,
            MUTED,
        ))
        .child(
            div()
                .flex_1()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(self.project.name.clone()),
        )
        .child(
            shortcut(
                "workspaces",
                "chevron-down",
                "Switch workspace",
                Action::Ask(Prompt::Workspace),
                cx,
            )
            .size(px(21.)),
        );
        let mut tree = col().flex_1().min_h_0().pt_1().child(self.tree_menu(
            root,
            "",
            Some("workspace".into()),
            cx,
        ));
        if !root_closed && self.file_tree.rows.is_empty() {
            tree = tree.child(
                div()
                    .pl(px(27.))
                    .pt_1()
                    .text_size(px(12.))
                    .text_color(rgb(FAINT))
                    .child("No files yet"),
            );
        }
        let list = gpui::uniform_list(
            "file-tree",
            self.file_tree.rows.len(),
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| s.file_tree.rows.get(i))
                    .map(|row| s.tree_row(row, cx))
                    .collect()
            }),
        )
        .track_scroll(&self.file_tree.scroll)
        .flex_1()
        .min_h_0();
        if !self.file_tree.rows.is_empty() {
            tree = tree.child(list);
        }
        // Fit all five actions at the minimum Explorer width of 182px.
        #[cfg(target_family = "wasm")]
        let expanded = self.explorer_expanded;
        #[cfg(not(target_family = "wasm"))]
        let expanded = false;
        let mut icon = |id, name, help, action| {
            shortcut(id, name, help, action, cx).w(px(if expanded { 34. } else { 21. }))
        };
        #[cfg(not(target_family = "wasm"))]
        let show_outline = !self.rtl_active;
        #[cfg(target_family = "wasm")]
        let show_outline = true;
        col()
            .when(cfg!(target_family = "wasm"), |b| {
                b.w(px(self.explorer_width)).h_full().flex_none()
            })
            .when(!cfg!(target_family = "wasm"), |b| {
                b.w_full().flex_1().min_h_0()
            })
            .bg(rgb(SIDE))
            .overflow_hidden()
            .child(
                row()
                    .flex_none()
                    .h(px(36.))
                    .pr(px(4.))
                    .border_b_1()
                    .border_color(rgb(EDGE))
                    .child(title("EXPLORER").pl(px(9.)).pr(px(0.)))
                    .child(div().flex_1())
                    .child(icon(
                        "file-new",
                        "new-file",
                        "New file",
                        Action::Ask(Prompt::New),
                    ))
                    .when(!self.project.guest, |b| {
                        b.child(icon(
                            "folder-new",
                            "new-folder",
                            if cfg!(target_os = "macos") {
                                "New folder  ·  ⌘ Shift N"
                            } else {
                                "New folder  ·  Ctrl Shift N"
                            },
                            Action::Ask(Prompt::NewFolder),
                        ))
                    })
                    .when(self.project.root.is_some(), |b| {
                        b.child(icon(
                            "folder-refresh",
                            "refresh",
                            "Refresh folder from disk",
                            Action::RefreshFolder,
                        ))
                    })
                    .child(icon(
                        "file-folder",
                        "folder-opened",
                        "Open local folder",
                        Action::Folder,
                    ))
                    .child(icon(
                        "file-more",
                        "ellipsis",
                        "File and workspace actions",
                        Action::Ask(Prompt::Files),
                    ))
                    .when(expanded, |b| {
                        #[cfg(target_family = "wasm")]
                        let b = b.child(icon(
                            "explorer-close",
                            "close",
                            "Close Explorer",
                            Action::Explorer,
                        ));
                        b
                    }),
            )
            .child(tree)
            .child(section_header(
                "DEPENDENCIES",
                self.file_tree.dependencies_open,
                cx,
                |s| {
                    s.file_tree.dependencies_open = !s.file_tree.dependencies_open;
                },
            ))
            .when(self.file_tree.dependencies_open, |b| {
                b.child(self.dependencies(cx))
            })
            .when(show_outline, |b| {
                b.child(section_header(
                    "OUTLINE",
                    self.file_tree.outline_open,
                    cx,
                    |s| {
                        s.file_tree.outline_open = !s.file_tree.outline_open;
                        if s.file_tree.outline_open {
                            s.refresh_symbols();
                        }
                    },
                ))
            })
            .when(show_outline && self.file_tree.outline_open, |b| {
                b.child(self.outline(cx))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "ui-tests")]
    #[gpui::test]
    fn explorer_sections_resize_the_file_tree_and_jump_to_a_symbol(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_kit::init);
        let (ide, cx) = cx.add_window_view(|w, cx| {
            let files =
                Files::from([("main.mbr".into(), "fn first() {}\n\nfn second() {}".into())]);
            let mut p = Project::from_files("Outline", files);
            p.guest = true;
            Ide::with_project(p, "Ready".into(), w, cx)
        });
        let scroll = cx.read(|cx| ide.read(cx).file_tree.scroll.0.borrow().base_handle.clone());
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.update(|w, cx| {
                w.refresh();
                w.draw(cx).clear(cx);
            });
            scroll.bounds()
        };
        let initial = draw(cx);
        let x = initial.center().x;
        let click = |cx: &mut gpui::VisualTestContext, y| {
            cx.simulate_click(gpui::point(x, y), gpui::Modifiers::none());
            draw(cx)
        };
        // Two 29px headers sit immediately below the workspace list.
        let outline = click(cx, initial.bottom() + px(43.));
        assert_eq!(initial.bottom() - outline.bottom(), px(52.));
        // Click the second 26px row. The blank source line is skipped.
        click(cx, outline.bottom() + px(58. + 39.));
        cx.read(|cx| {
            let cursor = ide.read(cx).current().unwrap().read(cx).cursor_position();
            assert_eq!((cursor.line, cursor.character), (2, 3));
        });
        let both = click(cx, outline.bottom() + px(14.));
        assert!(both.bottom() < outline.bottom());
        assert_eq!(click(cx, both.bottom() + px(14.)), outline);
        assert_eq!(click(cx, outline.bottom() + px(43.)), initial);
    }

    #[test]
    fn explorer_sorts_folders_first_and_reveals_nested_files() {
        let dirs = BTreeSet::new();
        let mut files: Files = ["a.mbr", "z/last.mbr", "z/sub/first.mbr"]
            .into_iter()
            .map(|p| (p.into(), String::new()))
            .collect();
        let refs: Files = [
            ("docs://Ember".into(), String::new()),
            ("std:/lib.mbr".into(), String::new()),
        ]
        .into();
        let mut closed: BTreeSet<String> = ["z/".into(), "z/sub/".into(), "std:/".into()].into();
        let mut tree = FileTree::default();
        tree.update(&files, &dirs, &refs, &closed);
        assert_eq!(tree.rows.len(), 2);
        assert!(matches!(&tree.rows[0],TreeRow::Folder(p,..) if p=="z/"));
        tree.reveal("z/sub/first.mbr", &mut closed);
        tree.update(&files, &dirs, &refs, &closed);
        assert!(matches!(&tree.rows[2],TreeRow::File(p,..) if p=="z/sub/first.mbr"));
        assert_eq!(closed.len(), 1);
        files.remove("z/last.mbr");
        files.insert("b.mbr".into(), String::new());
        tree.update(&files, &dirs, &refs, &closed);
        assert!(matches!(&tree.rows[4],TreeRow::File(p,..) if p=="b.mbr"));
    }

    fn visible_paths(tree: &FileTree) -> Vec<&str> {
        tree.rows
            .iter()
            .filter_map(|row| match row {
                TreeRow::File(p, ..) | TreeRow::Folder(p, ..) => Some(p.as_str()),
                TreeRow::Group(..) => None,
            })
            .collect()
    }

    #[test]
    fn mixed_in_memory_workspace_groups_rtl_sources_and_memory_images() {
        let mut tree = FileTree::default();
        let files = ["main.mbr", "rtl/top.sv", "rtl/boot.hex", "board.toml"]
            .into_iter()
            .map(|p| (p.to_owned(), String::new()))
            .collect();
        tree.update(&files, &BTreeSet::new(), &Files::new(), &BTreeSet::new());
        assert!(matches!(tree.rows[0], TreeRow::Group(Group::Software, 1)));
        assert!(matches!(tree.rows[2], TreeRow::Group(Group::Rtl, 2)));
        assert!(matches!(tree.rows[6], TreeRow::Group(Group::Project, 1)));
        assert_eq!(
            visible_paths(&tree),
            [
                "main.mbr",
                "rtl/",
                "rtl/boot.hex",
                "rtl/top.sv",
                "board.toml"
            ]
        );
    }

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn mixed_tree_groups_real_paths_and_reveals_only_the_selected_branch() {
        let mut tree = FileTree::default();
        let files = ["src/main.mbr", "boot.asm", "board.toml", "counter.ts"]
            .into_iter()
            .map(|p| (p.to_owned(), String::new()))
            .collect();
        let rtl = BTreeSet::from(["src/top.sv".into(), "rom.mem".into()]);
        let dirs = BTreeSet::from(["src".into(), "empty".into()]);
        let mut closed = BTreeSet::new();
        tree.set_rtl(&rtl, vec![]);
        tree.update(&files, &dirs, &Files::new(), &closed);
        assert!(matches!(tree.rows[0], TreeRow::Group(Group::Software, 2)));
        assert!(matches!(tree.rows[4], TreeRow::Group(Group::Rtl, 2)));
        assert!(matches!(tree.rows[8], TreeRow::Group(Group::Project, 2)));
        assert_eq!(
            visible_paths(&tree),
            [
                "src/",
                "src/main.mbr",
                "boot.asm",
                "src/",
                "src/top.sv",
                "rom.mem",
                "empty/",
                "board.toml",
                "counter.ts"
            ]
        );

        closed.extend([
            Group::Software.key("src/"),
            Group::Rtl.key("src/"),
            Group::Rtl.key(""),
        ]);
        tree.update(&files, &dirs, &Files::new(), &closed);
        assert!(!visible_paths(&tree).contains(&"src/top.sv"));
        tree.reveal("src/top.sv", &mut closed);
        tree.update(&files, &dirs, &Files::new(), &closed);
        assert!(visible_paths(&tree).contains(&"src/top.sv"));
        assert!(!visible_paths(&tree).contains(&"src/main.mbr"));
        tree.set_rtl(&BTreeSet::new(), vec![]);
        tree.update(&files, &dirs, &Files::new(), &closed);
        assert_eq!(
            visible_paths(&tree),
            [
                "empty/",
                "src/",
                "src/main.mbr",
                "board.toml",
                "boot.asm",
                "counter.ts"
            ]
        );
    }

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn external_rtl_paths_stay_distinct_from_same_named_workspace_documents() {
        let mut tree = FileTree::default();
        let mut closed = BTreeSet::from(["workspace".into(), Group::External.key("")]);
        tree.set_rtl(&BTreeSet::from(["top.v".into()]), vec!["top.v".into()]);
        tree.reveal_external("top.v", &mut closed);
        tree.update(&Files::new(), &BTreeSet::new(), &Files::new(), &closed);
        assert!(closed.contains("workspace"));
        assert_eq!(visible_paths(&tree), ["top.v"]);
        assert!(matches!(tree.rows[1], TreeRow::File(_, _, Group::External)));
    }

    #[test]
    fn empty_folders_sort_with_implied_folders_and_refresh_independently_of_files() {
        let mut tree = FileTree::default();
        let files = Files::from([
            ("a.mbr".into(), String::new()),
            ("src/lib.mbr".into(), String::new()),
        ]);
        let mut dirs = BTreeSet::from(["src".into(), "src/tests".into(), "Zed".into()]);
        let closed = BTreeSet::new();
        tree.update(&files, &dirs, &Files::new(), &closed);
        assert_eq!(
            visible_paths(&tree),
            ["src/", "src/tests/", "src/lib.mbr", "Zed/", "a.mbr"]
        );
        dirs.remove("Zed");
        dirs.insert("docs".into());
        tree.update(&files, &dirs, &Files::new(), &closed);
        assert_eq!(
            visible_paths(&tree),
            ["docs/", "src/", "src/tests/", "src/lib.mbr", "a.mbr"]
        );
        dirs.clear();
        tree.update(&files, &dirs, &Files::new(), &closed);
        assert_eq!(visible_paths(&tree), ["src/", "src/lib.mbr", "a.mbr"]);
    }

    #[test]
    fn reveal_empty_folder_expands_the_workspace_and_its_ancestors() {
        let mut tree = FileTree::default();
        let files = Files::new();
        let dirs = BTreeSet::from(["foo/bar".into()]);
        let mut closed = BTreeSet::from(["foo/".into(), "foo/bar/".into()]);
        tree.update(&files, &dirs, &files, &closed);
        assert_eq!(visible_paths(&tree), ["foo/"]);
        closed.insert("workspace".into());
        tree.update(&files, &dirs, &files, &closed);
        assert!(tree.rows.is_empty());
        tree.reveal("foo/bar/", &mut closed);
        tree.update(&files, &dirs, &files, &closed);
        assert!(closed.is_empty());
        assert_eq!(visible_paths(&tree), ["foo/", "foo/bar/"]);
        assert!(
            matches!(&tree.rows[1], TreeRow::Folder(_, depth, name, _) if *depth == 15. && name == "bar")
        );
    }

    #[test]
    fn dependencies_reveal_without_opening_an_empty_workspace_or_outline() {
        let mut tree = FileTree::default();
        let refs = Files::from([
            ("docs://Ember".into(), String::new()),
            ("std://lib.mbr".into(), String::new()),
        ]);
        let mut closed = BTreeSet::from(["workspace".into(), "std:/".into()]);
        tree.update(&Files::new(), &BTreeSet::new(), &refs, &closed);
        assert!(!tree.outline_open && !tree.dependencies_open);
        assert_eq!(tree.dependency_rows.len(), 1);
        tree.reveal("std://lib.mbr", &mut closed);
        tree.update(&Files::new(), &BTreeSet::new(), &refs, &closed);
        assert!(tree.dependencies_open && !tree.outline_open);
        assert!(closed.contains("workspace"));
        assert!(tree.rows.is_empty());
        assert!(matches!(&tree.dependency_rows[1], TreeRow::File(p, ..) if p == "std://lib.mbr"));
    }
}
