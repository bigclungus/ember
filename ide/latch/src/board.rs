use gpui::{AssetSource, Image, ImageFormat, SharedString};
use std::{borrow::Cow, sync::Arc};
pub struct Assets;
impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        let shape = match path {
            "latch" => "M2 16H7V7H15V16H22",
            "chip" => {
                "M5 5H19V19H5ZM9 9H15V15H9ZM9 2V5M15 2V5M9 19V22M15 19V22M2 9H5M2 15H5M19 9H22M19 15H22"
            }
            "board" => {
                "M4 4H20Q22 4 22 6V18Q22 20 20 20H4Q2 20 2 18V6Q2 4 4 4ZM6 8H11V13H6ZM16 8H18M16 12H18M6 16H12M16 16H18"
            }
            "memory" => "M3 4H21V18H3ZM3 11H21M9 4V18M15 4V18M5 18V21M10 18V21M15 18V21M20 18V21",
            "box" => "M12 2L21 7V17L12 22L3 17V7ZM3 7L12 12L21 7M12 12V22",
            "play" => "M6 4Q6 2 8 3L21 11Q22 12 21 13L8 21Q6 22 6 20Z",
            "pause" => "M6 4H10V20H6ZM14 4H18V20H14Z",
            "prev" => "M5 5V19M19 5L9 12L19 19Z",
            "next" => "M19 5V19M5 5L15 12L5 19Z",
            "loop" => "M17 2L21 6L17 10M21 6H8Q3 6 3 11M7 22L3 18L7 14M3 18H16Q21 18 21 13",
            "test" => "M8 3H16M10 3V10L4 19Q3.5 21 6 21H18Q20.5 21 20 19L14 10V3M8 14H16",
            "target" => {
                "M12 4a8 8 0 1 0 .01 0M12 9a3 3 0 1 0 .01 0M12 1V5M12 19V23M1 12H5M19 12H23"
            }
            "reset" => "M4 4V10H10M4 10A8.5 8.5 0 1 1 5 17",
            "wave" => "M1 12H6L10 3L14 21L18 12H23",
            "clock" => "M12 3a9 9 0 1 0 .01 0M12 7V12L15 14",
            "zoom-in" => "M10 3a7 7 0 1 0 .01 0M15 15L21 21M7 10H13M10 7V13",
            "zoom-out" => "M10 3a7 7 0 1 0 .01 0M15 15L21 21M7 10H13",
            "fit" => "M3 5V19M21 5V19M6 12H18M9 9L6 12L9 15M15 9L18 12L15 15",
            "terminal" => "M4 5L10 11L4 17M12 18H20",
            "hammer" => "M3 20L12 11M8 6L13 2L22 11L18 15L8 6ZM8 6L4 8",
            "pin" => "M8 3H16M9 3V10L5 15H19L15 10V3M12 15V21",
            "download" => "M12 3V15M7 10L12 15L17 10M4 16V20H20V16",
            _ => return gpui_kit::assets::Assets.load(path),
        };
        let fill = if matches!(path, "play" | "pause") {
            "black"
        } else {
            "none"
        };
        let stroke = if path == "latch" { 2.8 } else { 1.7 };
        Ok(Some(Cow::Owned(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path d="{shape}" stroke="black" stroke-linecap="round" stroke-width="{stroke}" stroke-linejoin="round" fill="{fill}"/></svg>"#).into_bytes())))
    }
    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}

pub fn display(bits: &str) -> Arc<Image> {
    use std::sync::OnceLock;
    static IMAGES: [OnceLock<Arc<Image>>; 17] = [const { OnceLock::new() }; 17];
    let val = usize::from_str_radix(&bits[bits.len().saturating_sub(4)..], 2).unwrap_or(16);
    IMAGES[val].get_or_init(||{
        let mut leds=String::new();
        for i in 0..4{
            let x=112-28*i;
            leds.push_str(&format!(r##"<g transform="translate({x} 54)"><rect x="-10" y="-11" width="20" height="22" rx="4" fill="#0b1b25" stroke="#54717b"/><circle r="7.2" fill="#203c46" stroke="#38535d"/>"##));
            if val&(1<<i)!=0{leds.push_str(r##"<circle r="21" fill="url(#ltglow)"/><circle r="6.7" fill="url(#ltled)"/>"##)}
            leds.push_str(&format!(r##"<text y="28" text-anchor="middle" fill="#d1e4eb" font-size="10" font-family="Menlo">{i}</text></g>"##));
        }
        let mask=[63,6,91,79,102,109,125,7,127,111,119,124,57,94,121,113,64][val];
        let paths=["-10,-20 10,-20 7,-16 -7,-16","11,-19 11,-2 9,0 7,-3 7,-15","11,2 11,19 7,15 7,3 9,1","-10,20 -7,16 7,16 10,20","-11,2 -9,1 -7,3 -7,15 -11,19","-11,-19 -7,-15 -7,-3 -9,0 -11,-2","-9,0 -6,-2 6,-2 9,0 6,2 -6,2"];
        let mut hex=String::new();
        for (i,p) in paths.iter().enumerate(){
            let color=if mask&(1<<i)!=0{"#66ffd2"}else{"#1b333d"};
            hex.push_str(&format!(r#"<polygon points="{p}" fill="{color}"/>"#));
        }
        let mut bytes=include_str!("../assets/board.svg").replace("LEDS_HERE",&leds).replace("HEX_HERE",&hex).into_bytes();
        // GPUI 0.2.2 uploads SVG pixmaps to the BGRA texture atlas without
        // the red/blue swap applied to PNGs.
        for i in 0..bytes.len()-7{
            if bytes[i]==b'#'&&bytes[i+1..=i+6].iter().all(u8::is_ascii_hexdigit){
                bytes.swap(i+1,i+5);bytes.swap(i+2,i+6);
            }
        }
        Arc::new(Image::from_bytes(ImageFormat::Svg,bytes))
    }).clone()
}
