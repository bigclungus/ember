//! Editor colors and layout are separate from project data, including shared workspaces.
#[cfg(not(target_family = "wasm"))]
use super::*;
#[cfg(not(target_family = "wasm"))]
use crate::ui::{ACTIVE, BASE, MONO, MUTED, ORANGE, RED, TEXT, col, glyph, row, tool};
use crate::ui::{BG, EDGE};
use gpui::{App, rgb};
use gpui_component::{Theme, highlighter::ThemeStyle};
use std::sync::Arc;
#[cfg(not(target_family = "wasm"))]
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

struct Scheme {
    name: &'static str,
    background: u32,
    active: u32,
    selection: u32,
    cursor: u32,
    foreground: u32,
    comment: u32,
    doc: u32,
    keyword: u32,
    ty: u32,
    call: u32,
    number: u32,
    string: u32,
    operator: u32,
    register: u32,
    directive: u32,
    label: u32,
    instruction: u32,
    brackets: [u32; 3],
}

// The browser and desktop use this same palette.
const SCHEMES: &[Scheme] = &[
    Scheme {
        name: "Ember Coal",
        brackets: [0xffd700, 0xda70d6, 0x179fff],
        background: 0x13161d,
        active: 0x1d222d,
        selection: 0x374562,
        cursor: 0xff9366,
        foreground: 0xdbdfe9,
        comment: 0x8691a6,
        doc: 0x84c4ac,
        keyword: 0xf192ac,
        ty: 0xe9c383,
        call: 0x80c6ff,
        number: 0xc6a1ff,
        string: 0x9ddbb3,
        operator: 0x89d8d0,
        register: 0xf9bf89,
        directive: 0xd0a6f6,
        label: 0x82d9bf,
        instruction: 0x88c7ff,
    },
    Scheme {
        name: "Dusk",
        brackets: [0xffbe79, 0xc492ff, 0x66dfce],
        background: 0x1e1927,
        active: 0x2a2437,
        selection: 0x514065,
        cursor: 0xf5b6d2,
        foreground: 0xe8deef,
        comment: 0xa091b6,
        doc: 0x8fcebe,
        keyword: 0xc8a4ff,
        ty: 0xffb88c,
        call: 0xff99c0,
        number: 0xedcb86,
        string: 0xa4e1cf,
        operator: 0xb2b0fa,
        register: 0xf6cc9b,
        directive: 0xbcadfe,
        label: 0x89dcc8,
        instruction: 0xff9bbc,
    },
    Scheme {
        name: "Glacier",
        brackets: [0x95bdf6, 0xf8ba95, 0x8ce3c7],
        background: 0x0d1c25,
        active: 0x172d39,
        selection: 0x304f63,
        cursor: 0x8adbe5,
        foreground: 0xd1e1ec,
        comment: 0x849dab,
        doc: 0xb2ceab,
        keyword: 0x87d6e7,
        ty: 0x95bdf6,
        call: 0x8ce3c7,
        number: 0xf8ba95,
        string: 0xe3cc8e,
        operator: 0xb6b7f3,
        register: 0x9bbcff,
        directive: 0xffb6c8,
        label: 0xd2d99a,
        instruction: 0x76dad0,
    },
    Scheme {
        name: "High Contrast",
        brackets: [0xffe66e, 0xff8fd7, 0x68dcff],
        background: 0x08090c,
        active: 0x20232a,
        selection: 0x324e80,
        cursor: 0xffffff,
        foreground: 0xffffff,
        comment: 0xb8c4d5,
        doc: 0xadf5a2,
        keyword: 0xff8fd7,
        ty: 0xffe66e,
        call: 0x68dcff,
        number: 0xd6b4ff,
        string: 0x90ffad,
        operator: 0xf6f8ff,
        register: 0xffbb83,
        directive: 0xe9a6ff,
        label: 0x7fffdc,
        instruction: 0x8ec5ff,
    },
];

fn syntax(color: u32) -> Option<ThemeStyle> {
    // ThemeStyle exposes its serde representation, but no public constructor.
    Some(
        serde_json::from_value(serde_json::json!({"color": gpui::Hsla::from(rgb(color))}))
            .expect("valid highlight color"),
    )
}

impl Scheme {
    fn apply(&self, cx: &mut App) {
        Theme::update(cx, |theme| {
            let highlighter = Arc::make_mut(&mut theme.highlight_theme);
            highlighter.name = self.name.into();
            let style = &mut highlighter.style;
            style.editor_background = Some(rgb(self.background).into());
            style.editor_gutter_background = style.editor_background;
            style.editor_foreground = Some(rgb(self.foreground).into());
            style.editor_active_line = Some(rgb(self.active).into());
            style.editor_line_number = Some(rgb(0x677389).into());
            style.editor_active_line_number = Some(rgb(0xe6eaf2).into());
            let s = &mut style.syntax;
            s.keyword = syntax(self.keyword);
            s.type_ = syntax(self.ty);
            s.function = syntax(self.call);
            s.variable = syntax(self.foreground);
            s.number = syntax(self.number);
            s.string = syntax(self.string);
            s.comment = syntax(self.comment);
            s.comment_doc = syntax(self.doc);
            s.operator = syntax(self.operator);
            s.variable_special = syntax(self.register);
            s.preproc = syntax(self.directive);
            s.label = syntax(self.label);
            s.embedded = syntax(self.instruction);

            let [outer, middle, inner] = self.brackets;
            s.punctuation_bracket = syntax(outer);
            s.punctuation_special = syntax(middle);
            s.punctuation_delimiter = syntax(inner);
            theme.colors.background = rgb(BG).into();
            theme.colors.foreground = rgb(self.foreground).into();
            theme.colors.caret = rgb(self.cursor).into();
            theme.colors.selection = rgb(self.selection).into();
            theme.colors.border = rgb(EDGE).into();
            theme.colors.title_bar = rgb(0x101319).into();
            theme.colors.title_bar_border = rgb(EDGE).into();
        });
    }

    #[cfg(not(target_family = "wasm"))]
    fn sample(&self) -> Div {
        let line = |n, words: &[(&'static str, u32)]| {
            row()
                .flex_none()
                .h(px(23.))
                .text_color(rgb(self.foreground))
                .when(n == 2, |b| b.bg(rgb(self.active)))
                .child(
                    div()
                        .w(px(34.))
                        .pl_3()
                        .text_color(rgb(if n == 2 { 0xe6eaf2 } else { 0x8290a6 }))
                        .child(format!("{n}")),
                )
                .children(words.iter().map(|&(word, color)| {
                    div().whitespace_nowrap().text_color(rgb(color)).child(word)
                }))
        };
        let fg = self.foreground;
        let [a, b, _] = self.brackets;
        col()
            .flex_1()
            .min_w_0()
            .py_3()
            .justify_center()
            .bg(rgb(self.background))
            .border_1()
            .border_color(rgb(EDGE))
            .rounded(px(7.))
            .font_family(MONO)
            .text_size(px(13.))
            .child(line(1, &[("/// Output a byte", self.doc)]))
            .child(line(
                2,
                &[
                    ("fn ", self.keyword),
                    ("send", self.call),
                    ("(", a),
                    ("n: ", fg),
                    ("Uint", self.ty),
                    (") {", a),
                ],
            ))
            .child(line(
                3,
                &[
                    ("  let ", self.keyword),
                    ("x ", fg),
                    ("= ", self.operator),
                    ("n ", fg),
                    ("& ", self.operator),
                    ("255", self.number),
                ],
            ))
            .child(line(
                4,
                &[
                    ("  log", self.call),
                    ("(", b),
                    ("\"ok\"", self.string),
                    (")", b),
                ],
            ))
            .child(line(5, &[("  asm ", self.keyword), ("{", b)]))
            .child(line(
                6,
                &[
                    ("    mov ", self.instruction),
                    ("a", self.register),
                    (", ", fg),
                    ("42", self.number),
                ],
            ))
            .child(line(7, &[("  }", b), ("  // done", self.comment)]))
            .child(line(8, &[("}", a)]))
    }
}

#[cfg(not(target_family = "wasm"))]
fn config_path() -> Result<PathBuf> {
    let dirs = directories::ProjectDirs::from("us", "Clungus", "Ember")
        .ok_or_else(|| anyhow!("No preferences directory"))?;
    Ok(dirs.config_dir().join("editor.json"))
}
fn index(name: &str) -> usize {
    SCHEMES
        .iter()
        .position(|s| s.name == name)
        .unwrap_or_default()
}

#[cfg(target_family = "wasm")]
pub fn names() -> impl ExactSizeIterator<Item = &'static str> {
    SCHEMES.iter().map(|s| s.name)
}

#[cfg(target_family = "wasm")]
pub fn apply(name: &str, cx: &mut App) {
    SCHEMES[index(name)].apply(cx);
}

#[cfg(not(target_family = "wasm"))]
fn settings(path: &Path) -> serde_json::Map<String, serde_json::Value> {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}
#[cfg(not(target_family = "wasm"))]
fn activity_bar_at(path: &Path) -> bool {
    settings(path)
        .get("activity_bar")
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}
#[cfg(not(target_family = "wasm"))]
pub fn activity_bar() -> bool {
    config_path()
        .map(|path| activity_bar_at(&path))
        .unwrap_or(true)
}
#[cfg(not(target_family = "wasm"))]
pub fn save_activity_bar(visible: bool) -> Result<()> {
    update(&config_path()?, "activity_bar", visible.into())
}
#[cfg(not(target_family = "wasm"))]
fn read(path: &Path) -> Option<usize> {
    let value = settings(path);
    Some(index(value.get("color_scheme")?.as_str()?))
}
#[cfg(not(target_family = "wasm"))]
fn write(path: &Path, selected: usize) -> Result<()> {
    update(path, "color_scheme", SCHEMES[selected].name.into())
}
#[cfg(not(target_family = "wasm"))]
fn update(path: &Path, key: &str, value: serde_json::Value) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("Missing preferences folder"))?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    let mut data = settings(path);
    data.insert(key.into(), value);
    let data = serde_json::Value::Object(data);
    writeln!(file, "{data:#}")?;
    file.persist(path)?;
    Ok(())
}
#[cfg(not(target_family = "wasm"))]
pub fn initialize(cx: &mut App) {
    let saved = config_path()
        .ok()
        .and_then(|p| read(&p))
        .unwrap_or_default();
    SCHEMES[saved].apply(cx);
}

#[cfg(not(target_family = "wasm"))]
#[derive(Default)]
pub struct Preferences {
    pub visible: bool,
    previous: usize,
    selected: usize,
    focus: Option<FocusHandle>,
    error: bool,
}
#[cfg(not(target_family = "wasm"))]
impl Ide {
    pub(crate) fn open_preferences(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.prefs.visible {
            return;
        }
        let selected = index(&Theme::global(cx).highlight_theme.name);
        self.prefs = Preferences {
            visible: true,
            previous: selected,
            selected,
            focus: w.focused(cx),
            error: false,
        };
        self.focus.focus(w, cx);
        cx.notify();
    }
    fn preview_scheme(&mut self, i: usize, cx: &mut Cx) {
        self.prefs.selected = i;
        self.prefs.error = false;
        SCHEMES[i].apply(cx);
        cx.notify();
    }
    fn finish_preferences(&mut self, save: bool, w: &mut Window, cx: &mut Cx) {
        if save {
            if config_path()
                .and_then(|p| write(&p, self.prefs.selected))
                .is_err()
            {
                self.prefs.error = true;
                cx.notify();
                return;
            }
        } else {
            SCHEMES[self.prefs.previous].apply(cx);
        }
        self.prefs.visible = false;
        if let Some(focus) = self.prefs.focus.take() {
            focus.focus(w, cx);
        } else {
            self.focus_editor(w, cx);
        }
        cx.notify();
    }
    pub(crate) fn preference_key(&mut self, key: &str, w: &mut Window, cx: &mut Cx) {
        let i = self.prefs.selected;
        match key {
            "up" | "left" => self.preview_scheme((i + SCHEMES.len() - 1) % SCHEMES.len(), cx),
            "down" | "right" => self.preview_scheme((i + 1) % SCHEMES.len(), cx),
            "enter" => self.finish_preferences(true, w, cx),
            "escape" => self.finish_preferences(false, w, cx),
            _ => {}
        }
    }
    pub(crate) fn preferences(&self, cx: &mut Cx) -> Div {
        let selected = self.prefs.selected;
        let mut options = col().flex_none().w(px(194.)).gap_1();
        for (i, scheme) in SCHEMES.iter().enumerate() {
            let chosen = selected == i;
            let colors = row().gap(px(4.)).children(
                [
                    scheme.keyword,
                    scheme.call,
                    scheme.string,
                    scheme.number,
                    scheme.ty,
                    scheme.operator,
                ]
                .into_iter()
                .map(|c| div().h(px(5.)).w(px(15.)).bg(rgb(c)).rounded(px(2.))),
            );
            options = options.child(
                row()
                    .id(("scheme", i))
                    .px_3()
                    .w_full()
                    .h(px(50.))
                    .cursor_pointer()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(if chosen { ORANGE } else { EDGE }))
                    .bg(rgb(if chosen { ACTIVE } else { BG }))
                    .hover(|b| b.bg(rgb(ACTIVE)))
                    .child(col().flex_1().gap(px(6.)).child(scheme.name).child(colors))
                    .when(chosen, |b| b.child(glyph("check", 16., ORANGE)))
                    .on_click(cx.listener(move |s, _, _, cx| s.preview_scheme(i, cx))),
            );
        }
        let content = col()
            .w(px(558.))
            .bg(rgb(BASE))
            .border_1()
            .border_color(rgb(0x394251))
            .shadow_lg()
            .rounded(px(10.))
            .occlude()
            .overflow_hidden()
            .on_mouse_down_out(cx.listener(|s, _, w, cx| s.finish_preferences(false, w, cx)))
            .child(
                row()
                    .h(px(45.))
                    .px_3()
                    .gap_2()
                    .border_b_1()
                    .border_color(rgb(EDGE))
                    .child(glyph("settings-gear", 16., MUTED))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Preferences"),
                    )
                    .child(tool("prefs-close", "close", "Cancel", cx, |s, w, cx| {
                        s.finish_preferences(false, w, cx)
                    })),
            )
            .child(
                col()
                    .p_4()
                    .gap_3()
                    .child(
                        row()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Color Scheme"),
                            )
                            .child(
                                div()
                                    .text_color(rgb(MUTED))
                                    .text_size(px(12.))
                                    .child("Source editor and Live ASM"),
                            ),
                    )
                    .child(
                        row()
                            .gap_3()
                            .items_stretch()
                            .child(options)
                            .child(SCHEMES[selected].sample()),
                    ),
            )
            .child(
                row()
                    .px_4()
                    .h(px(55.))
                    .gap_2()
                    .border_t_1()
                    .border_color(rgb(EDGE))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.))
                            .text_color(rgb(if self.prefs.error { RED } else { MUTED }))
                            .child(if self.prefs.error {
                                "Could not save preferences."
                            } else {
                                "↑ ↓ to preview   ·   Esc to cancel"
                            }),
                    )
                    .child(ui::button("prefs-cancel", "Cancel", cx, |s, w, cx| {
                        s.finish_preferences(false, w, cx)
                    }))
                    .child(
                        row()
                            .id("prefs-save")
                            .cursor_pointer()
                            .rounded(px(5.))
                            .child("Save")
                            .on_click(cx.listener(|s, _, w, cx| s.finish_preferences(true, w, cx)))
                            .h(px(29.))
                            .px_4()
                            .font_weight(FontWeight::SEMIBOLD)
                            .bg(rgb(ORANGE))
                            .text_color(rgb(0x241710))
                            .hover(|b| b.bg(rgb(0xffab87)).text_color(rgb(0x241710))),
                    ),
            );
        col()
            .absolute()
            .inset_0()
            .occlude()
            .items_center()
            .justify_center()
            .bg(rgba(0x05080d77))
            .text_color(rgb(TEXT))
            .child(content)
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    #[test]
    fn default_palette_preserves_ember_coal_colors() {
        let coal = &SCHEMES[0];
        assert_eq!(coal.name, "Ember Coal");
        for (color, expected) in [
            (coal.keyword, 0xf192ac),
            (coal.ty, 0xe9c383),
            (coal.call, 0x80c6ff),
            (coal.foreground, 0xdbdfe9),
            (coal.number, 0xc6a1ff),
            (coal.string, 0x9ddbb3),
            (coal.comment, 0x8691a6),
            (coal.doc, 0x84c4ac),
            (coal.operator, 0x89d8d0),
            (coal.register, 0xf9bf89),
            (coal.directive, 0xd0a6f6),
            (coal.label, 0x82d9bf),
            (coal.instruction, 0x88c7ff),
            (coal.background, 0x13161d),
            (coal.active, 0x1d222d),
            (coal.cursor, 0xff9366),
            (coal.selection, 0x374562),
        ] {
            let style: gpui::HighlightStyle = syntax(color).unwrap().into();
            assert_eq!(style.color, Some(rgb(expected).into()));
        }
    }
    #[test]
    fn activity_bar_and_colors_are_saved_independently() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("editor.json");
        write(&path, 1).unwrap();
        assert!(activity_bar_at(&path));
        update(&path, "activity_bar", false.into()).unwrap();
        assert_eq!(read(&path), Some(1));
        write(&path, 2).unwrap();
        assert!(!activity_bar_at(&path));
        update(&path, "activity_bar", true.into()).unwrap();
        assert!(activity_bar_at(&path));
        assert_eq!(read(&path), Some(2));
    }
    #[test]
    fn settings_survive_restarts_and_bad_input_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config/editor.json");
        for i in 0..SCHEMES.len() {
            write(&path, i).unwrap();
            assert_eq!(read(&path), Some(i));
        }
        fs::write(&path, r#"{"color_scheme":"obsolete"}"#).unwrap();
        assert_eq!(read(&path), Some(0));
        fs::write(&path, "{").unwrap();
        assert_eq!(read(&path), None);
    }
}
