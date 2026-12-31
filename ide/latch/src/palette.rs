use gpui::{App, Hsla, rgb};
use gpui_component::ActiveTheme;
#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Hsla,
    pub dim: Hsla,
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
        bg: c(0xffffff, 0x171b23),
        dim: c(0xf5f7fb, 0x1e232d),
        soft: c(0xe9edf5, 0x2a3140),
        ink: c(0x202936, 0xe4e8f2),
        sub: c(0x536177, 0xaeb9cb),
        faint: c(0x718096, 0x919fb4),
        rule: c(0xdde2ec, 0x343c4a),
        accent: c(0x315be3, 0x8daaff),
        select: c(0xe5ecff, 0x28385b),
        green: c(0x007e62, 0x51dbb2),
        amber: c(0xa75908, 0xffbf71),
        warm: c(0xfff6dc, 0x393123),
        red: c(0xd64750, 0xff8381),
        violet: c(0x8146bd, 0xc89aff),
        bus: c(0x008b78, 0x47d9bb),
    }
}
