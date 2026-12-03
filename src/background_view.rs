//! Background extraction in the picture inspector and its shared download control in Settings.
use crate::ui::Studio;
use crate::ui_theme::{pal, ty};
use crate::ui_widgets::{Kind, button};
use peelwell::{ImageSource, LayerKind, background};
use rune::{El, Tx, col, text};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU8, Ordering},
    mpsc,
};

#[derive(Clone, Copy)]
enum Work {
    Download,
    Extract {
        generation: u64,
        revision: u64,
        layer: usize,
    },
}
struct Job {
    work: Work,
    cancel: Arc<AtomicBool>,
    progress: Arc<AtomicU8>,
    seen: u8,
    result: mpsc::Receiver<Result<Vec<u8>, background::BackgroundError>>,
}

pub struct Background {
    installed: bool,
    needs_download: bool,
    job: Option<Job>,
    message: Option<(String, bool)>,
}

impl Default for Background {
    fn default() -> Self {
        Self {
            needs_download: false,
            installed: background::path().is_ok_and(|p| p.is_file()),
            job: None,
            message: None,
        }
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        if let Some(job) = &self.job {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }
}

fn start(s: &mut Studio, work: Work, picture: Option<ImageSource>) {
    if s.background.job.is_some() {
        return;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let progress = Arc::new(AtomicU8::new(0));
    let (sender, result) = mpsc::channel();
    let stop = cancel.clone();
    let amount = progress.clone();
    let worker = std::thread::Builder::new()
        .name("picture-background".into())
        .spawn(move || {
            let progress = |value| amount.store(value, Ordering::Relaxed);
            let result = match picture {
                None => background::download(&stop, progress).map(|()| vec![]),
                Some(source) => background::foreground(&source, &stop, progress),
            };
            let _ = sender.send(result);
        });
    match worker {
        Ok(_) => {
            s.background.message = None;
            s.background.job = Some(Job {
                work,
                cancel,
                progress,
                seen: 0,
                result,
            });
        }
        Err(e) => s.background.message = Some((t!("background.error.start", error = e), true)),
    }
}

pub fn poll(s: &mut Studio, clock: f64, tx: &mut Tx) -> bool {
    let Some(job) = s.background.job.as_mut() else {
        return false;
    };
    let result = match job.result.try_recv() {
        Ok(result) => result.map_err(|error| match error {
            background::BackgroundError::Checksum => {
                s.background.needs_download = true;
                t!("background.error.checksum").into()
            }
            background::BackgroundError::Other(error) => error,
        }),
        Err(mpsc::TryRecvError::Disconnected) => Err(t!("background.error.stopped").into()),
        Err(mpsc::TryRecvError::Empty) => {
            tx.wake_at(clock + 0.08);
            let amount = job.progress.load(Ordering::Relaxed);
            return std::mem::replace(&mut job.seen, amount) != amount;
        }
    };
    let job = s.background.job.take().expect("running job");
    s.background.installed = background::path().is_ok_and(|p| p.is_file());
    if job.cancel.load(Ordering::Relaxed) {
        s.background.message = Some((t!("background.cancelled").into(), false));
        return true;
    }
    s.background.message = Some(match (result, job.work) {
        (Err(e), _) => (e, true),
        (Ok(_), Work::Download) => {
            s.background.needs_download = false;
            (t!("background.ready").into(), false)
        }
        (
            Ok(mask),
            Work::Extract {
                generation,
                revision,
                layer,
            },
        ) if (s.generation, s.rev, s.layer_index()) == (generation, revision, Some(layer)) => {
            crate::layer_view::apply_foreground(s, mask);
            if let Some(error) = &s.properties.input_error {
                (error.clone(), true)
            } else {
                s.background.message = None;
                return true;
            }
        }
        (Ok(_), _) => (t!("background.error.picture_changed").into(), true),
    });
    true
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Panel {
    Settings,
    Inspector,
}

pub fn controls(s: &Studio, panel: Panel) -> El {
    let p = pal();
    let mut area = if panel == Panel::Inspector {
        col().w_full()
    } else {
        col().w(320.)
    }
    .gap(8.);
    if let Some(job) = &s.background.job {
        let percent = crate::i18n::count(job.seen);
        let label = match job.work {
            Work::Download => t!("background.progress.downloading", percent = percent),
            Work::Extract { .. } => t!("background.progress.extracting", percent = percent),
        };
        let stopping = job.cancel.load(Ordering::Relaxed);
        return area
            .child(text(label).font(ty::META).color(p.ink2))
            .child(button(
                p,
                "background-cancel",
                if stopping {
                    t!("background.cancelling")
                } else {
                    t!("common.cancel")
                },
                Kind::Secondary,
                !stopping,
                |s, _| {
                    if let Some(job) = &s.background.job {
                        job.cancel.store(true, Ordering::Relaxed);
                    }
                },
            ));
    }
    if let Some((message, error)) = &s.background.message {
        area = area.child(
            text(message.clone())
                .role(if *error { "alert" } else { "status" })
                .font(ty::META)
                .color(if *error { p.bad } else { p.ink2 })
                .wrap(),
        );
    }
    if s.background.installed {
        if panel == Panel::Inspector {
            area = area.child(button(
                p,
                "extract-foreground",
                t!("background.remove"),
                Kind::Secondary,
                true,
                |s, _| {
                    let Some(layer) = s.layer_index() else { return };
                    let LayerKind::Image {
                        source: Some(source),
                        ..
                    } = &s.project.master.layers[layer].kind
                    else {
                        return;
                    };
                    start(
                        s,
                        Work::Extract {
                            generation: s.generation,
                            revision: s.rev,
                            layer,
                        },
                        Some(source.clone()),
                    );
                },
            ));
        } else {
            area = area.child(button(
                p,
                "background-uninstall",
                t!("background.uninstall"),
                Kind::Secondary,
                true,
                |s, _| match background::path().and_then(|p| match std::fs::remove_file(p) {
                    Ok(()) => Ok(()),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(e) => Err(e.to_string()),
                }) {
                    Ok(()) => {
                        s.background.installed = false;
                        s.background.message = None;
                    }
                    Err(e) => s.background.message = Some((e, true)),
                },
            ));
        }
    }
    if !s.background.installed || s.background.needs_download {
        area = area.child(button(
            p,
            "background-download",
            t!("background.download"),
            Kind::Secondary,
            true,
            |s, _| start(s, Work::Download, None),
        ));
    }
    area
}
