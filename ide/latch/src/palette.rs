use gpui::{App, Hsla, rgb};
use gpui_component::ActiveTheme;

pub const MONO: &str = if cfg!(target_os = "windows") {
    "Consolas"
} else if cfg!(target_os = "linux") {
    "DejaVu Sans Mono"
} else {
    "Menlo"
};

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Hsla,
    pub dim: Hsla,
    pub panel: Hsla,
    pub status: Hsla,
    pub active: Hsla,
    pub soft: Hsla,
    pub ink: Hsla,
    pub sub: Hsla,
    pub faint: Hsla,
    pub rule: Hsla,
    pub accent: Hsla,
    pub select: Hsla,
    pub green: Hsla,
    pub amber: Hsla,
    pub warm: Hsla,
    pub red: Hsla,
    pub violet: Hsla,
    pub bus: Hsla,
}
pub fn theme(cx: &App) -> Palette {
    let dark = cx.theme().is_dark();
    let c = |a, b| rgb(if dark { b } else { a }).into();
    Palette {
        bg: c(0xffffff, 0x13161d),
        dim: c(0xf5f7fb, 0x12151d),
        panel: c(0xfafcff, 0x171b24),
        status: c(0xe9edf5, 0x101319),
        active: c(0xb6491d, 0xff9366),
        soft: c(0xe9edf5, 0x222936),
        ink: c(0x202936, 0xdce2ee),
        sub: c(0x536177, 0x9aa6bb),
        faint: c(0x718096, 0x79869e),
        rule: c(0xdde2ec, 0x2b303c),
        accent: c(0x315be3, 0x80c6ff),
        select: c(0xe5ecff, 0x2b3445),
        green: c(0x007e62, 0x76ddba),
        amber: c(0xa75908, 0xffbf71),
        warm: c(0xfff6dc, 0x393123),
        red: c(0xd64750, 0xff8088),
        violet: c(0x8146bd, 0xc89aff),
        bus: c(0x008b78, 0x47d9bb),
    }
}
