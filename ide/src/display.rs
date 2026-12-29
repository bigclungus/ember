//! GPUI paints each virtual screen as one element. No widget per cell,
//! intermediate bitmap for text displays, or image codec on the frame path.
use crate::hardware::Picture;
use gpui::{
    Bounds, Div, RenderImage, Rgba, SharedString, TextAlign, TextRun, canvas, div, fill, font,
    point, prelude::*, px, rgb, size,
};
use serde_json::Value;
use std::sync::Arc;

pub fn image(mut picture: Picture) -> Option<Arc<RenderImage>> {
    for pixel in picture.rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let pixels = image::RgbaImage::from_raw(picture.width, picture.height, picture.rgba)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
}

fn color(css: &str) -> Option<Rgba> {
    let css = css.trim();
    if css.starts_with('#') {
        return Rgba::try_from(css).ok();
    }
    if let Some(tuple) = css
        .strip_prefix("rgb(")
        .or_else(|| css.strip_prefix("rgba("))
    {
        let mut parts = tuple.strip_suffix(')')?.split(',').map(str::trim);
        let channel = |s: &str| s.parse::<u8>().ok().map(|v| v as f32 / 255.);
        return Some(Rgba {
            r: channel(parts.next()?)?,
            g: channel(parts.next()?)?,
            b: channel(parts.next()?)?,
            a: parts
                .next()
                .unwrap_or("1")
                .parse::<f32>()
                .ok()?
                .clamp(0., 1.),
        });
    }
    Some(match css {
        "white" => rgb(0xffffff),
        "black" => rgb(0),
        "red" => rgb(0xff0000),
        "blue" => rgb(0x0000ff),
        "green" => rgb(0x008000),
        "yellow" => rgb(0xffff00),
        "cyan" => rgb(0x00ffff),
        "magenta" => rgb(0xff00ff),
        "transparent" => gpui::rgba(0),
        _ => return None,
    })
}

enum Paint {
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        ink: Rgba,
    },
    Text {
        x: f32,
        y: f32,
        text: SharedString,
        ink: Rgba,
        em: f32,
        align: f32,
        baseline: Option<f32>,
    },
}

fn paint(command: &Value, scale: f32) -> Option<Paint> {
    let ink = color(command[1].as_str()?)?;
    let coord =
        |n: usize| (command[n].as_f64().unwrap_or_default() as f32 * scale).clamp(-65536., 65536.);
    match command[0].as_str()? {
        "rect" => {
            let (x, y, w, h) = (coord(2), coord(3), coord(4), coord(5));
            Some(Paint::Rect {
                x: x.min(x + w),
                y: y.min(y + h),
                w: w.abs(),
                h: h.abs(),
                ink,
            })
        }
        "text" => {
            let text = command[2].as_str()?;
            if text.is_empty() || text.len() > 16 * 1024 {
                return None;
            }
            let em = command[5]
                .as_str()?
                .split_whitespace()
                .find_map(|item| {
                    item.strip_suffix("px")?
                        .parse::<f32>()
                        .ok()
                        .filter(|v| v.is_finite())
                })
                .unwrap_or(10.);
            let align = match command[6].as_str() {
                Some("center") => 0.5,
                Some("right" | "end") => 1.,
                _ => 0.,
            };
            let baseline = match command[7].as_str() {
                Some("middle") => Some(0.5),
                Some("bottom" | "ideographic") => Some(1.),
                Some("top" | "hanging") => Some(0.),
                _ => None,
            };
            Some(Paint::Text {
                x: coord(3),
                y: coord(4),
                text: text.replace(['\r', '\n'], " ").into(),
                ink,
                em: (em * scale).clamp(1., 256.),
                align,
                baseline,
            })
        }
        _ => None,
    }
}

pub fn view(device: &Value, picture: Option<Arc<RenderImage>>, width: f32) -> Div {
    let dimension = |key: &str| device["canvas"][key].as_u64().unwrap_or(1).clamp(1, 4096) as f32;
    let scale = width / dimension("width");
    let height = dimension("height") * scale;
    let paints: Vec<_> = device["commands"]
        .as_array()
        .into_iter()
        .flatten()
        .take(40_000)
        .filter_map(|cmd| paint(cmd, scale))
        .collect();
    div()
        .flex_none()
        .w(px(width))
        .h(px(height))
        .bg(rgb(0))
        .overflow_hidden()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, cx| {
                    if let Some(image) = picture {
                        let _ =
                            window.paint_image(bounds, bounds, Default::default(), image, 0, false);
                    }
                    let face = font(crate::ui::MONO);
                    let pos = |x, y| bounds.origin + point(px(x), px(y));
                    for command in paints {
                        match command {
                            Paint::Rect { x, y, w, h, ink } => {
                                window.paint_quad(fill(
                                    Bounds::new(pos(x, y), size(px(w), px(h))),
                                    ink,
                                ));
                            }
                            Paint::Text {
                                x,
                                y,
                                text,
                                ink,
                                em,
                                align,
                                baseline,
                            } => {
                                let run = TextRun {
                                    len: text.len(),
                                    font: face.clone(),
                                    color: ink.into(),
                                    ..Default::default()
                                };
                                let line =
                                    window.text_system().shape_line(text, px(em), &[run], None);
                                let height = line.ascent + line.descent;
                                let origin = pos(x, y)
                                    - point(
                                        line.width() * align,
                                        baseline.map_or(line.ascent, |v| height * v),
                                    );
                                let _ =
                                    line.paint(origin, height, TextAlign::Left, None, window, cx);
                            }
                        }
                    }
                },
            )
            .size_full(),
        )
}

// A tone register update is one atomic store per voice. The realtime callback
// never touches GPUI, allocates, takes a lock or runs JavaScript.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod audio {
    use super::*;
    use cpal::{
        FromSample, SizedSample, Stream, StreamConfig,
        traits::{DeviceTrait, HostTrait, StreamTrait},
    };
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

    type Voices = Arc<[AtomicU32; 32]>;

    fn tone(device: &Value) -> u32 {
        let controls = &device["controls"]["tone"];
        let reg = |key: &str| {
            controls[key]
                .as_str()
                .and_then(|k| device["regs"][k].as_u64())
                .unwrap_or(0)
        };
        let hz = reg("frequency");
        if reg("enabled") == 0 || !(20..=20000).contains(&hz) {
            return 0;
        }
        let wave = match controls["wave"].as_str() {
            Some("square") => 1,
            Some("sawtooth") => 2,
            Some("triangle") => 3,
            _ => 0,
        };
        hz as u32 | wave << 16
    }

    fn output<T: SizedSample + FromSample<f32>>(
        device: &cpal::Device,
        config: StreamConfig,
        voices: Voices,
    ) -> anyhow::Result<Stream> {
        let mut phase = [0f32; 32];
        let channels = config.channels as usize;
        let rate = config.sample_rate.0 as f32;
        let stream = device.build_output_stream(
            &config,
            move |buffer: &mut [T], _| {
                let mut active = [(0usize, 0f32, 0u32); 32];
                let mut count = 0;
                for (slot, voice) in voices.iter().enumerate() {
                    let packed = voice.load(Relaxed);
                    let hz = (packed & 65535) as f32;
                    if hz > 0. && hz < rate / 2. {
                        active[count] = (slot, hz / rate, packed >> 16);
                        count += 1;
                    }
                }
                let gain = 0.035 / (count.max(1) as f32).sqrt();
                for frame in buffer.chunks_exact_mut(channels) {
                    let mut sum = 0.;
                    for &(slot, step, wave) in &active[..count] {
                        let p = phase[slot];
                        sum += match wave {
                            1 if p < 0.5 => 1.,
                            1 => -1.,
                            2 => p * 2. - 1.,
                            3 => 1. - 4. * (p - 0.5).abs(),
                            _ => (std::f32::consts::TAU * p).sin(),
                        };
                        phase[slot] = (p + step).fract();
                    }
                    frame.fill(T::from_sample(gain * sum));
                }
            },
            |err| eprintln!("Speaker output stopped: {err}"),
            None,
        )?;
        stream.play()?;
        Ok(stream)
    }

    fn open(voices: Voices) -> anyhow::Result<Stream> {
        let d = cpal::default_host()
            .default_output_device()
            .ok_or_else(|| anyhow::anyhow!("No output device available"))?;
        let config = d.default_output_config()?;
        match config.sample_format() {
            cpal::SampleFormat::F32 => output::<f32>(&d, config.into(), voices),
            cpal::SampleFormat::I16 => output::<i16>(&d, config.into(), voices),
            cpal::SampleFormat::U16 => output::<u16>(&d, config.into(), voices),
            cpal::SampleFormat::I32 => output::<i32>(&d, config.into(), voices),
            cpal::SampleFormat::F64 => output::<f64>(&d, config.into(), voices),
            _ => anyhow::bail!("Unsupported speaker sample format"),
        }
    }

    #[derive(Default)]
    pub struct Sound {
        voices: Voices,
        stream: Option<Stream>,
        failed: bool,
    }

    impl Sound {
        pub fn update(&mut self, devices: &[Value], muted: bool) {
            if muted || devices.is_empty() {
                self.stream = None;
                self.failed = false;
                return;
            }
            let mut playing = false;
            for (i, voice) in self.voices.iter().enumerate() {
                let v = devices.get(i).map(tone).unwrap_or(0);
                playing |= v != 0;
                voice.store(v, Relaxed);
            }
            if playing && self.stream.is_none() && !self.failed {
                match open(self.voices.clone()) {
                    Ok(stream) => self.stream = Some(stream),
                    Err(error) => {
                        self.failed = true;
                        eprintln!("Cannot start speaker output: {error}");
                    }
                }
            }
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub use audio::Sound;

#[cfg(not(any(
    target_family = "wasm",
    target_os = "macos",
    target_os = "windows",
    target_os = "linux"
)))]
#[derive(Default)]
pub struct Sound;
#[cfg(not(any(
    target_family = "wasm",
    target_os = "macos",
    target_os = "windows",
    target_os = "linux"
)))]
impl Sound {
    pub fn update(&mut self, _: &[Value], _: bool) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_swaps_red_and_blue_for_gpui() {
        let image = image(Picture {
            index: 0,
            width: 1,
            height: 1,
            rgba: vec![10, 20, 30, 40],
        })
        .unwrap();
        assert_eq!(image.as_bytes(0), Some(&[30, 20, 10, 40][..]));
    }

    #[test]
    fn sdk_draw_commands_are_scaled() {
        let cmd = serde_json::json!([
            "text",
            "rgb(255,0,85)",
            "E",
            10,
            19,
            "28px monospace",
            "center",
            "middle"
        ]);
        let Some(Paint::Text {
            x,
            y,
            em,
            align,
            ink,
            ..
        }) = paint(&cmd, 0.5)
        else {
            panic!()
        };
        assert_eq!((x, y, em, align), (5., 9.5, 14., 0.5));
        assert_eq!(ink, rgb(0xff0055));
    }
}
