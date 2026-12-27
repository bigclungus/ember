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
enum TreeRow {
    Folder(String, f32, String),
    File(String, f32),
    Dependencies,
}

// Simulator ticks and cursor moves should not rebuild or sort the explorer.
// Keep only paths here. File contents and dirty state stay on Project.
#[derive(Default)]
pub(crate) struct FileTree {
    workspace: Vec<String>,
    references: Vec<String>,
    collapsed: BTreeSet<String>,
    rows: Vec<TreeRow>,
    target: Option<String>,
    scroll: gpui::UniformListScrollHandle,
}
impl FileTree {
    pub(crate) fn reveal(&mut self, path: &str, collapsed: &mut BTreeSet<String>) {
        if path.starts_with("docs:") {
            return;
        }
        if !path.contains(":/") {
            collapsed.remove("workspace");
        }
        let mut prefix = String::new();
        for part in path
            .rsplit_once('/')
            .map_or("", |p| p.0)
            .split('/')
            .filter(|p| !p.is_empty())
        {
            prefix.push_str(part);
            prefix.push('/');
            collapsed.remove(&prefix);
        }
        self.target = Some(path.to_owned());
    }
    fn update(&mut self, files: &Files, refs: &Files, collapsed: &BTreeSet<String>) {
        if self.collapsed != *collapsed
            || !self.workspace.iter().eq(files.keys())
            || !self.references.iter().eq(refs.keys())
        {
            self.workspace = files.keys().cloned().collect();
            self.references = refs.keys().cloned().collect();
            self.collapsed.clone_from(collapsed);
            self.rows.clear();
            if !collapsed.contains("workspace") {
                Self::append(&mut self.rows, files, collapsed);
            }
            if refs.keys().any(|p| !p.starts_with("docs:")) {
                self.rows.push(TreeRow::Dependencies);
                Self::append(&mut self.rows, refs, collapsed);
            }
        }
        if let Some(path) = self.target.take()
            && let Some(i) = self
                .rows
                .iter()
                .position(|row| matches!(row,TreeRow::File(p,_) if path==*p))
        {
            self.scroll.scroll_to_item(i, gpui::ScrollStrategy::Nearest);
        }
    }
    fn append(rows: &mut Vec<TreeRow>, files: &Files, collapsed: &BTreeSet<String>) {
        let mut paths = files
            .keys()
            .filter(|p| !p.starts_with("docs:"))
            .collect::<Vec<_>>();
        paths.sort_by_cached_key(|p| {
            let mut parts = p.split('/').collect::<Vec<_>>();
            let file = parts.pop().unwrap_or_default();
            let mut key: Vec<_> = parts
                .into_iter()
                .map(|s| (false, s.to_lowercase(), s.to_owned()))
                .collect();
            key.push((true, file.to_lowercase(), file.to_owned()));
            key
        });
        let mut dirs = BTreeSet::new();
        for p in paths {
            let mut depth = 0.;
            let mut prefix = String::new();
            let mut parts = p.split('/').filter(|s| !s.is_empty()).peekable();
            while let Some(part) = parts.next() {
                if parts.peek().is_some() {
                    prefix.push_str(part);
                    prefix.push('/');
                    let closed = collapsed.contains(&prefix);
                    if dirs.insert(prefix.clone()) {
                        let label = match part {
                            "std:" => "ember-std",
                            "https:" => "GitHub",
                            _ => part,
                        };
                        rows.push(TreeRow::Folder(prefix.clone(), depth, label.into()));
                    }
                    if closed {
                        break;
                    }
                    depth += 15.;
                } else {
                    rows.push(TreeRow::File(p.clone(), depth));
                }
            }
        }
    }
}
impl Ide {
    fn tree_row(&self, item: &TreeRow, cx: &mut Cx) -> gpui::AnyElement {
        match item {
            TreeRow::Dependencies => title("DEPENDENCIES")
                .w_full()
                .h(px(26.))
                .border_t_1()
                .border_color(rgb(EDGE))
                .into_any_element(),
            TreeRow::Folder(prefix, depth, label) => {
                let closed = self.collapsed.contains(prefix);
                let mut item = folder(prefix.clone(), *depth, label.clone(), closed, cx);
                if prefix == "std:/" && !project::REV.is_empty() {
                    item = item.child(
                        div()
                            .font_family(MONO)
                            .text_size(px(10.))
                            .text_color(rgb(FAINT))
                            .child(project::REV.get(..7).unwrap_or("").to_owned()),
                    );
                }
                item.into_any_element()
            }
            TreeRow::File(p, depth) => {
                let depth = *depth;
                let part = p.rsplit('/').next().unwrap_or(p);
                let path = p.clone();
                let active = self.project.active == *p;
                let entry = self.project.entry == *p;
                hit(format!("file-{p}"), cx, move |s, w, cx| {
                    s.act(Action::Open(path.clone()), w, cx)
                })
                .relative()
                .w_full()
                .h(px(26.))
                .pl(px(depth + 27.))
                .pr(px(10.))
                .gap(px(8.))
                .text_color(rgb(if active { 0xf4f6fa } else { 0xc6cfdf }))
                .tooltip(tip(p.clone()))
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
                .when(self.project.dirty(p), |b| {
                    b.child(div().rounded_full().size(px(6.)).bg(rgb(ORANGE)))
                })
                .when(entry, |b| b.child(glyph("play", 12., GREEN)))
                .into_any_element()
            }
        }
    }
    pub(super) fn explorer(&mut self, cx: &mut Cx) -> Div {
        self.file_tree
            .update(&self.project.files, &self.references, &self.collapsed);
        let root_closed = self.collapsed.contains("workspace");
        let mut tree = col().flex_1().min_h_0().pt_1().child(
            hit("workspace-root", cx, |s, _, _| {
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
            ),
        );
        if !root_closed && self.project.files.is_empty() {
            tree = tree.child(
                col()
                    .gap_1()
                    .py_2()
                    .px_3()
                    .child(action("New file", Action::Ask(Prompt::New), cx).bg(rgb(ACTIVE)))
                    .child(action("Open folder", Action::Folder, cx).bg(rgb(ACTIVE))),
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
        tree = tree.child(list);
        col()
            .w(px(self.explorer_width))
            .h_full()
            .bg(rgb(SIDE))
            .flex_none()
            .overflow_hidden()
            .child(
                row()
                    .flex_none()
                    .h(px(36.))
                    .pr(px(6.))
                    .border_b_1()
                    .border_color(rgb(EDGE))
                    .child(title("EXPLORER"))
                    .child(div().flex_1())
                    .child(shortcut(
                        "file-new",
                        "new-file",
                        "New file",
                        Action::Ask(Prompt::New),
                        cx,
                    ))
                    .child(shortcut(
                        "file-folder",
                        "folder-opened",
                        "Open local folder",
                        Action::Folder,
                        cx,
                    ))
                    .child(shortcut(
                        "file-more",
                        "ellipsis",
                        "File and workspace actions",
                        Action::Ask(Prompt::Files),
                        cx,
                    )),
            )
            .child(tree)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_sorts_folders_first_and_reveals_nested_files() {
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
        tree.update(&files, &refs, &closed);
        assert_eq!(tree.rows.len(), 4);
        assert!(matches!(&tree.rows[0],TreeRow::Folder(p,_,_) if p=="z/"));
        tree.reveal("z/sub/first.mbr", &mut closed);
        tree.update(&files, &refs, &closed);
        assert!(matches!(&tree.rows[2],TreeRow::File(p,_) if p=="z/sub/first.mbr"));
        assert_eq!(closed.len(), 1);
        files.remove("z/last.mbr");
        files.insert("b.mbr".into(), String::new());
        tree.update(&files, &refs, &closed);
        assert!(matches!(&tree.rows[4],TreeRow::File(p,_) if p=="b.mbr"));
    }
}
