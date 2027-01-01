//! The network reader keeps only the newest encoded frame. Decode off the
//! UI thread and invalidate just the image view, not the whole workspace.
use super::*;
use std::io::{BufReader, Read};

pub(super) struct Screen {
    pub(super) frame: Arc<RenderImage>,
}

fn render_frame(image: image::RgbaImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![image::Frame::new(image)]))
}

impl Render for Screen {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        img(self.frame.clone())
            .size_full()
            .object_fit(ObjectFit::Contain)
    }
}

enum Feed {
    Still(image::RgbaImage),
    Live(async_channel::Receiver<Vec<u8>>),
}

fn read_stream(input: impl Read, tx: async_channel::Sender<Vec<u8>>) {
    let mut input = BufReader::new(input);
    while !tx.is_closed() {
        let Ok(frame) = client::read_frame(&mut input) else {
            break;
        };
        if tx.force_send(frame).is_err() {
            break;
        }
    }
}

fn connect(client: &Client, try_stream: bool) -> anyhow::Result<Feed> {
    if try_stream && let Some(reader) = client.stream()? {
        let (tx, rx) = async_channel::bounded(1);
        std::thread::Builder::new()
            .name("ember-hdmi".into())
            .spawn(move || read_stream(reader, tx))?;
        Ok(Feed::Live(rx))
    } else {
        client.picture().map(Feed::Still)
    }
}

impl Latch {
    pub(crate) fn stop_hidden_video(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if (self.tab != DockTab::Lab
            || !self.dock
            || self.zoomed
            || self.suspended
            || self.share_open)
            && (self.lab.preview_task.is_some() || self.lab.preview.is_some())
        {
            self.lab.clear_preview(w, c);
        }
    }

    pub(super) fn fetch_preview(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if self.lab.preview_task.is_some() {
            return;
        }
        let Some(client) = self.lab.client.clone() else {
            return;
        };
        let try_stream = Instant::now() >= self.lab.retry_stream;
        self.play_preview(w, c, move || connect(&client, try_stream));
    }

    fn play_preview(
        &mut self,
        w: &mut Window,
        c: &mut Context<Self>,
        open: impl FnOnce() -> anyhow::Result<Feed> + Send + 'static,
    ) {
        let version = self.lab.version;
        self.lab.preview_task = Some(c.spawn_in(w, async move |view, c| {
            let result: anyhow::Result<image::RgbaImage> = async {
                let feed = c.background_executor().spawn(async move { open() }).await?;
                let rx = match feed {
                    Feed::Still(image) => return Ok(image),
                    Feed::Live(rx) => rx,
                };
                let mut screen: Option<Entity<Screen>> = None;
                loop {
                    let bytes = rx
                        .recv()
                        .await
                        .map_err(|_| anyhow::anyhow!("HDMI stream interrupted. Reconnecting…"))?;
                    let pixels = c
                        .background_executor()
                        .spawn(async move { client::decode_frame(bytes) })
                        .await?;
                    let frame = render_frame(pixels);
                    c.update(|w, c| -> anyhow::Result<()> {
                        if let Some(screen) = &screen {
                            screen.update(c, |s, c| {
                                let _ = w.drop_image(std::mem::replace(&mut s.frame, frame));
                                c.notify();
                            });
                        } else {
                            view.update(c, |s, c| {
                                let lab = &mut s.lab;
                                lab.drop_frame(w, c);
                                let next = c.new(|_| Screen { frame });
                                lab.preview = Some(next.clone());
                                lab.preview_error = None;
                                screen = Some(next);
                                c.notify();
                            })?;
                        }
                        Ok(())
                    })??;
                }
            }
            .await;
            let _ = c.update(|w, c| {
                view.update(c, |s, c| {
                    let lab = &mut s.lab;
                    if lab.version != version {
                        return;
                    }
                    lab.preview_task = None;
                    lab.drop_frame(w, c);
                    lab.preview_error = None;
                    match result {
                        Ok(image) => {
                            lab.retry_stream = Instant::now() + Duration::from_secs(15);
                            lab.next_preview = Instant::now() + Duration::from_millis(200);
                            lab.preview = Some(c.new(|_| Screen {
                                frame: render_frame(image),
                            }));
                        }
                        Err(e) if e.is::<client::Expired>() && !lab.pending => {
                            s.expire_lab(c);
                            return;
                        }
                        Err(e) => {
                            lab.retry_stream = Instant::now();
                            lab.next_preview = Instant::now() + Duration::from_millis(700);
                            lab.preview_error = Some(e.to_string());
                        }
                    }
                    c.notify();
                })
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hdmi_slow_viewer_skips_to_latest_frame() {
        let (tx, rx) = async_channel::bounded(1);
        let mut body = Vec::new();
        for id in 0..90 {
            body.extend_from_slice(
                b"--ember-frame\r\nContent-Type: image/jpeg\r\nContent-Length: 5\r\n\r\n",
            );
            body.extend_from_slice(&[255, 216, id, 255, 217, 13, 10]);
        }
        read_stream(body.as_slice(), tx);
        assert_eq!(rx.try_recv().unwrap()[2], 89);
        assert!(rx.try_recv().is_err());
    }
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn hdmi_stream_updates_independently_and_stops_when_hidden(cx: &mut gpui::TestAppContext) {
    // GPUI's deterministic test scheduler requires that all wakeups originate
    // on this thread. Drive the same receiver as the network reader.
    let (tx, rx) = async_channel::bounded(1);
    let dir = tempfile::tempdir().unwrap();
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|w, c| Latch::new(Some(dir.path().into()), w, c));
    cx.update(|w, c| {
        view.update(c, |s, c| {
            s.tab = DockTab::Lab;
            s.dock = true;
            s.lab.show_preview = true;
            s.play_preview(w, c, move || Ok(Feed::Live(rx)));
            c.notify();
        })
    });
    // No board polls or virtual timer advances between frames.
    for value in [32, 144, 220] {
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode(&[value; 3], 1, 1, image::ExtendedColorType::Rgb8)
            .unwrap();
        tx.force_send(jpeg).unwrap();
        cx.run_until_parked();
        cx.read(|c| {
            let lab = &view.read(c).lab;
            assert!(lab.preview_error.is_none(), "{:?}", lab.preview_error);
            let pixel = lab
                .preview
                .as_ref()
                .unwrap()
                .read(c)
                .frame
                .as_bytes(0)
                .unwrap()[0];
            assert!(pixel.abs_diff(value) < 3);
        });
    }
    cx.update(|w, c| view.update(c, |s, c| s.perform(Op::ShowConsole(true), w, c)));
    cx.update(|w, c| w.draw(c).clear(c));
    cx.run_until_parked();
    cx.read(|c| {
        let lab = &view.read(c).lab;
        assert!(lab.preview_task.is_none() && lab.preview.is_none());
    });
    assert!(tx.is_closed());
}
