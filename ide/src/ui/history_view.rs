//! A frozen preview, independent of the live buffer and its undo stack.
use super::*;
use crate::history::Timeline;
use gpui::{ScrollStrategy, UniformListScrollHandle};
use similar::{ChangeTag, TextDiff};

struct Line {
    number: usize,
    kind: ChangeTag,
    text: String,
}
pub(crate) struct Browser {
    path: String,
    snapshot: Timeline,
    selected: usize,
    text: Option<String>,
    compare: bool,
    lines: Vec<Line>,
    widest: usize,
    added: usize,
    removed: usize,
    paths: Vec<String>,
    picking: bool,
    list: UniformListScrollHandle,
    preview: UniformListScrollHandle,
}

impl Browser {
    fn select(&mut self, index: usize) {
        self.selected = index.min(self.snapshot.len() - 1);
        self.text = self.snapshot.text(self.selected);
        self.list
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        self.refresh();
    }
    fn refresh(&mut self) {
        self.lines.clear();
        self.added = 0;
        self.removed = 0;
        self.widest = 0;
        let text = self.text.as_deref().unwrap_or("");
        let current = self.snapshot.current.as_deref().unwrap_or("");
        if self.compare && self.text.is_some() && current != text {
            let diff = TextDiff::configure()
                .timeout(std::time::Duration::from_millis(45))
                .diff_lines(current, text);
            for change in diff.iter_all_changes() {
                match change.tag() {
                    ChangeTag::Delete => self.removed += 1,
                    ChangeTag::Insert => self.added += 1,
                    _ => (),
                }
                self.lines.push(Line {
                    number: change.new_index().or(change.old_index()).unwrap_or(0) + 1,
                    kind: change.tag(),
                    text: change
                        .value()
                        .trim_end_matches(['\n', '\r'])
                        .replace('\t', "    "),
                });
            }
        } else {
            self.lines
                .extend(text.lines().enumerate().map(|(i, s)| Line {
                    number: i + 1,
                    kind: ChangeTag::Equal,
                    text: s.replace('\t', "    "),
                }));
        }
        self.widest = self
            .lines
            .iter()
            .enumerate()
            .max_by_key(|(_, l)| l.text.len())
            .map_or(0, |(i, _)| i);
        self.preview = Default::default();
        if let Some(i) = self.lines.iter().position(|l| l.kind != ChangeTag::Equal) {
            self.preview.scroll_to_item(i, ScrollStrategy::Center);
        }
    }
}

impl Ide {
    pub(crate) fn show_history(&mut self, path: &str, w: &mut Window, cx: &mut Cx) {
        #[cfg(target_family = "wasm")]
        if self.chat_open {
            self.close_chat(w, cx);
        }
        self.prompt = None;
        let mut paths: Vec<_> = self.history.files.keys().cloned().collect();
        paths.sort_by_key(|p| {
            std::cmp::Reverse((
                self.history.files[p].len() > 1,
                self.history.files[p].stamp.time,
            ))
        });
        let Some(first) = paths.first() else {
            self.status = "No local history yet".into();
            cx.notify();
            return;
        };
        let picking = !self.history.files.contains_key(path);
        let path = if picking {
            first.clone()
        } else {
            path.to_owned()
        };
        let snapshot = self.history.files[&path].clone();
        let mut view = Browser {
            path,
            snapshot,
            paths,
            picking,
            selected: 0,
            text: None,
            compare: true,
            lines: vec![],
            widest: 0,
            added: 0,
            removed: 0,
            list: Default::default(),
            preview: Default::default(),
        };
        view.select(1);
        self.history.browser = Some(view);
        self.focus.focus(w, cx);
        cx.notify();
    }
    fn close_history(&mut self, w: &mut Window, cx: &mut Cx) {
        self.history.close();
        self.dismiss(w, cx);
    }
    pub(super) fn history_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Cx) {
        let Some(b) = self.history.browser.as_mut() else {
            return;
        };
        match event.keystroke.key.as_str() {
            "escape" if b.picking => b.picking = false,
            "escape" => self.close_history(w, cx),
            "up" | "right" if !b.picking => b.select(b.selected.saturating_sub(1)),
            "down" | "left" if !b.picking => b.select(b.selected + 1),
            "home" if !b.picking => b.select(0),
            "end" if !b.picking => b.select(b.snapshot.len() - 1),
            _ => (),
        }
        cx.stop_propagation();
        w.prevent_default();
        cx.notify();
    }

    fn restore_selected(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(view) = self.history.browser.as_ref() else {
            return;
        };
        let path = view.path.clone();
        if self.project.files.get(&path) != view.snapshot.current.as_ref() {
            self.show_history(&path, w, cx);
            return;
        }
        if let Some(text) = view.text.clone() {
            if view.snapshot.current.as_ref() != Some(&text) {
                self.restore_revision(&path, text, w, cx);
            }
        }
    }

    fn version_row(&self, i: usize, cx: &mut Cx) -> Div {
        let Some(view) = self.history.browser.as_ref() else {
            return div();
        };
        let Some(stamp) = view.snapshot.revision(i) else {
            return div();
        };
        let selected = i == view.selected;
        let label = if i == 0 && view.snapshot.current.is_some() {
            "Current"
        } else {
            &stamp.reason
        };
        let detail = if view.snapshot.len() == 1 {
            "No earlier edits".into()
        } else if stamp.hint.is_empty() {
            format!("Revision {}", view.snapshot.len() - i)
        } else {
            format!(
                "#{}   L{}   {}",
                view.snapshot.len() - i,
                stamp.line,
                stamp.hint
            )
        };
        div().h(px(48.)).w_full().child(
            hit(format!("revision-{i}"), cx, move |s, _, _| {
                if let Some(view) = &mut s.history.browser {
                    view.select(i)
                }
            })
            .w_full()
            .h_full()
            .px_3()
            .gap_2()
            .border_l_2()
            .border_color(rgb(if selected { ORANGE } else { SIDE }))
            .when(selected, |b| b.bg(rgb(ACTIVE)))
            .when(!selected, |b| b.hover(|b| b.bg(rgb(HOVER))))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .child(
                        row()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .text_color(rgb(if i == 0 { GREEN } else { TEXT }))
                                    .child(label.to_owned()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(MUTED))
                                    .child(stamp.when()),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .truncate()
                            .child(detail),
                    ),
            ),
        )
    }
    fn history_line(&self, i: usize) -> Div {
        let Some(line) = self.history.browser.as_ref().and_then(|v| v.lines.get(i)) else {
            return div();
        };
        let (sign, color, bg) = match line.kind {
            ChangeTag::Delete => ("−", RED, 0x372128),
            ChangeTag::Insert => ("+", GREEN, 0x17332e),
            _ => (" ", TEXT, BG),
        };
        row()
            .h(px(21.))
            .gap_2()
            .bg(rgb(bg))
            .font_family(MONO)
            .text_size(px(12.))
            .whitespace_nowrap()
            .child(
                div()
                    .w(px(43.))
                    .flex_none()
                    .text_right()
                    .text_color(rgb(FAINT))
                    .child(line.number.to_string()),
            )
            .child(div().flex_none().text_color(rgb(color)).child(sign))
            .child(
                div()
                    .flex_none()
                    .pr_4()
                    .text_color(rgb(color))
                    .child(line.text.clone()),
            )
    }
    fn history_files(&self, view: &Browser, cx: &mut Cx) -> Div {
        col().flex_1().min_h_0().child(
            gpui::uniform_list(
                "history-files",
                view.paths.len(),
                cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|i| {
                            let path = s.history.browser.as_ref()?.paths.get(i)?.clone();
                            let t = s.history.files.get(&path)?;
                            let target = path.clone();
                            Some(
                                hit(format!("history-file-{i}"), cx, move |s, w, cx| {
                                    s.show_history(&target, w, cx)
                                })
                                .h(px(40.))
                                .w_full()
                                .px_3()
                                .gap_2()
                                .hover(|b| b.bg(rgb(ACTIVE)))
                                .child(file_mark(&path))
                                .child(div().flex_1().truncate().child(path))
                                .when(t.current.is_none(), |b| {
                                    b.child(div().text_color(rgb(RED)).child("Deleted"))
                                })
                                .child(div().text_color(rgb(MUTED)).child(t.len().to_string())),
                            )
                        })
                        .collect()
                }),
            )
            .flex_1()
            .min_h_0(),
        )
    }

    pub(super) fn history_browser(&self, w: &Window, cx: &mut Cx) -> Div {
        let Some(v) = self.history.browser.as_ref() else {
            return div();
        };
        let (width, height) = content_size(w);
        let phone = width < 660.;
        let gap = if phone { 0. } else { 24. };
        let fullscreen = phone && cfg!(target_family = "wasm");
        let stale = self.project.files.get(&v.path) != v.snapshot.current.as_ref();
        let can_restore = v.text.is_some() && v.text != v.snapshot.current;
        let head = row()
            .h(px(44.))
            .w_full()
            .px_2()
            .flex_none()
            .gap_2()
            .when(!fullscreen, |b| b.bg(rgb(BASE)))
            .border_b_1()
            .border_color(rgb(EDGE))
            .child(glyph("history", 17., ORANGE))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Local history"),
            )
            .child(rule())
            .child(
                hit("history-choose-file", cx, |s, _, _| {
                    if let Some(b) = &mut s.history.browser {
                        b.picking = !b.picking
                    }
                })
                .h_full()
                .px_1()
                .flex_1()
                .min_w_0()
                .gap_1()
                .hover(|b| b.bg(rgb(HOVER)))
                .child(div().min_w_0().truncate().child(if v.picking {
                    "Choose file".to_owned()
                } else {
                    v.path.clone()
                }))
                .child(glyph("chevron-down", 14., MUTED)),
            )
            .child(
                tool(
                    "history-close",
                    "close",
                    "Close local history",
                    cx,
                    |s, w, cx| s.close_history(w, cx),
                )
                .size(px(36.)),
            );
        let mut body = col()
            .w(px((width - gap * 2.).min(1040.).max(1.)))
            .h(px(if phone {
                height
            } else {
                (height - gap * 2.).clamp(1., 740.)
            }))
            .bg(rgb(if fullscreen { BAR } else { BG }))
            .occlude()
            .overflow_hidden()
            .when(!phone, |b| {
                b.rounded(px(8.)).border_1().border_color(rgb(EDGE))
            })
            .child(head);
        if v.picking {
            body = body.child(self.history_files(v, cx));
        } else {
            let list = gpui::uniform_list(
                "revisions",
                v.snapshot.len(),
                cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                    range.map(|i| s.version_row(i, cx)).collect()
                }),
            )
            .track_scroll(&v.list)
            .min_h_0()
            .flex_1();
            let timeline = col()
                .flex_none()
                .min_h_0()
                .bg(rgb(SIDE))
                .border_color(rgb(EDGE))
                .when(phone, |b| {
                    b.w_full()
                        .h(px((height * 0.26)
                            .clamp(48., 168.)
                            .min(v.snapshot.len() as f32 * 48.)))
                        .border_b_1()
                })
                .when(!phone, |b| b.w(px(262.)).h_full().border_r_1())
                .child(list);
            let mut options = row()
                .h(px(40.))
                .px_2()
                .gap_1()
                .flex_none()
                .border_b_1()
                .border_color(rgb(EDGE));
            for (compare, title) in [(true, "Changes"), (false, "File")] {
                options = options.child(
                    hit(title, cx, move |s, _, _| {
                        if let Some(b) = &mut s.history.browser {
                            b.compare = compare;
                            b.refresh();
                        }
                    })
                    .h_full()
                    .px_2()
                    .text_size(px(12.))
                    .when(v.compare == compare, |b| {
                        b.border_b_2().border_color(rgb(ORANGE))
                    })
                    .when(v.compare != compare, |b| {
                        b.text_color(rgb(MUTED)).hover(|b| b.bg(rgb(HOVER)))
                    })
                    .child(title),
                );
            }
            options = options.child(div().flex_1()).when(v.compare, |b| {
                b.child(div().text_color(rgb(GREEN)).child(format!("+{}", v.added)))
                    .child(div().text_color(rgb(RED)).child(format!("−{}", v.removed)))
            });
            let code = col()
                .min_h_0()
                .min_w_0()
                .flex_1()
                .overflow_hidden()
                .child(options)
                .when(v.lines.is_empty(), |b| {
                    b.child(
                        div()
                            .p_3()
                            .text_color(rgb(MUTED))
                            .child(if v.text.is_some() {
                                "Empty file"
                            } else {
                                "File absent at this revision"
                            }),
                    )
                })
                .when(!v.lines.is_empty(), |b| {
                    b.child(
                        gpui::uniform_list(
                            "revision-preview",
                            v.lines.len(),
                            cx.processor(|s, range: std::ops::Range<usize>, _, _| {
                                range.map(|i| s.history_line(i)).collect()
                            }),
                        )
                        .track_scroll(&v.preview)
                        .with_horizontal_sizing_behavior(
                            gpui::ListHorizontalSizingBehavior::Unconstrained,
                        )
                        .with_width_from_item(Some(v.widest))
                        .min_h_0()
                        .flex_1(),
                    )
                });
            let area = div()
                .flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .when(phone, |b| b.flex_col())
                .child(timeline)
                .child(code);
            let footer = row()
                .gap_1()
                .flex_none()
                .h(px(48.))
                .when(!fullscreen, |b| b.bg(rgb(BASE)))
                .px_2()
                .border_t_1()
                .border_color(rgb(EDGE))
                .child(
                    tool(
                        "history-older",
                        "chevron-left",
                        "Older revision",
                        cx,
                        |s, _, _| {
                            if let Some(b) = &mut s.history.browser {
                                b.select(b.selected + 1)
                            }
                        },
                    )
                    .size(px(36.))
                    .when(v.selected + 1 == v.snapshot.len(), |b| b.opacity(0.35)),
                )
                .child(
                    div()
                        .text_color(rgb(MUTED))
                        .text_size(px(12.))
                        .child(format!(
                            "{} / {}",
                            v.snapshot.len() - v.selected,
                            v.snapshot.len()
                        )),
                )
                .child(
                    tool(
                        "history-newer",
                        "chevron-right",
                        "Newer revision",
                        cx,
                        |s, _, _| {
                            if let Some(b) = &mut s.history.browser {
                                b.select(b.selected.saturating_sub(1))
                            }
                        },
                    )
                    .size(px(36.))
                    .when(v.selected == 0, |b| b.opacity(0.35)),
                )
                .child(div().flex_1())
                .when(!phone, |b| {
                    b.child(div().truncate().text_color(rgb(MUTED)).child(if stale {
                        "File changed since opening"
                    } else if v.compare {
                        "Current → selected"
                    } else {
                        "Read-only preview"
                    }))
                })
                .child(
                    hit("restore-revision", cx, |s, w, cx| s.restore_selected(w, cx))
                        .h(px(38.))
                        .px_3()
                        .gap_1()
                        .rounded(px(4.))
                        .bg(rgb(0x20433d))
                        .text_color(rgb(GREEN))
                        .when(!can_restore && !stale, |b| b.opacity(0.45))
                        .when(can_restore || stale, |b| b.hover(|b| b.bg(rgb(0x29554e))))
                        .child(glyph(if stale { "refresh" } else { "history" }, 15., GREEN))
                        .child(if stale {
                            "Reload history"
                        } else if v.snapshot.current.is_none() {
                            "Restore file"
                        } else {
                            "Restore"
                        }),
                );
            body = body.child(area).child(footer);
        }
        if !self.history.warning.is_empty() {
            body = body.child(
                div()
                    .px_2()
                    .py_1()
                    .text_color(rgb(ORANGE))
                    .child(self.history.warning.clone()),
            );
        }
        col()
            .absolute()
            .inset_0()
            .occlude()
            .bg(backdrop(0xb0))
            .items_center()
            .justify_center()
            .child(body)
    }
}
