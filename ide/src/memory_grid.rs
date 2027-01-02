//! Common GPUI memory table. Callers supply address units, values, and
//! selection behavior: a hardware index isn't necessarily a byte address.
use gpui::{prelude::*, *};

pub const PAGE: usize = 64;

pub fn ascii(byte: u8) -> char {
    match byte {
        b' ' => '␠',
        33..=126 => byte as char,
        _ => '·',
    }
}

pub struct Grid {
    pub address_width: f32,
    pub compact: bool,
    pub muted: Hsla,
    pub section: Hsla,
    pub mono: &'static str,
}

impl Grid {
    fn height(&self) -> f32 {
        if self.compact { 34. } else { 22. }
    }

    pub fn cell(&self) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .px(px(if self.compact { 4. } else { 8. }))
            .truncate()
    }

    pub fn value(&self, id: impl Into<ElementId>) -> Stateful<Div> {
        self.cell()
            .id(id)
            .h_full()
            .line_height(px(self.height()))
            .cursor_pointer()
    }

    fn address(&self) -> Div {
        div()
            .w(px(self.address_width))
            .flex_none()
            .pl(px(if self.compact { 8. } else { 12. }))
            .text_color(self.muted)
    }

    pub fn table(
        &self,
        title: &'static str,
        columns: impl Iterator<Item = String>,
        binary: bool,
    ) -> Div {
        let head = div()
            .flex()
            .items_center()
            .h(px(23.))
            .flex_none()
            .bg(self.section)
            .text_size(px(11.))
            .text_color(self.muted)
            .child(self.address().child(title))
            .children(columns.map(|name| self.cell().child(name)));
        div()
            .flex()
            .flex_col()
            .w_full()
            .text_size(px(if self.compact && !binary { 13. } else { 12. }))
            .font_family(self.mono)
            .child(head)
    }

    pub fn line(&self, address: String) -> Div {
        let section = self.section;
        div()
            .flex()
            .items_center()
            .h(px(self.height()))
            .flex_none()
            .hover(move |d| d.bg(section))
            .child(self.address().child(address))
    }

    pub fn scroll(&self, key: impl Into<ElementId>, table: Div, min_width: f32) -> Stateful<Div> {
        div()
            .id(key)
            .flex_1()
            .min_h_0()
            .overflow_scroll()
            .child(table.min_w(px(min_width)))
    }
}
