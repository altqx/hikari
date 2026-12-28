use std::cell::RefCell;
use std::rc::Rc;

use hikari_subtitle::{Document, SharedLine};

use crate::codec::{matroska_codec, matroska_document, matroska_line};
use crate::port::{
    MatroskaFailure, MatroskaPort, OfferedTrack, matroska_subtitle_path, offered_tracks,
};

/// Result of a completed Matroska subtitle load, staged before applying to a tab.
#[derive(Clone)]
pub struct MatroskaLoaded {
    pub mkv_path: String,
    pub track: i32,
    pub label: Vec<u8>,
    pub subtitle_path: String,
    pub document: Document<SharedLine>,
}

/// Lifecycle state of [`MatroskaSubtitleLoad`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatroskaLoadState {
    Idle,
    Listing,
    Choosing,
    Reading,
}

pub type CannotOpenHook = Box<dyn FnMut(&str)>;
pub type ChooseTrackHook = Box<dyn FnMut(&[Vec<u8>])>;

/// Event callbacks invoked by [`MatroskaSubtitleLoad`] during a load.
#[derive(Default)]
pub struct MatroskaLoadHooks {
    pub cannot_open: Option<CannotOpenHook>,
    pub no_tracks: Option<Box<dyn FnMut()>>,
    pub choose_track: Option<ChooseTrackHook>,
    pub reading: Option<Box<dyn FnMut()>>,
    pub progress: Option<Box<dyn FnMut(i32)>>,
    pub loaded: Option<Box<dyn FnMut(MatroskaLoaded)>>,
    pub ended: Option<Box<dyn FnMut(MatroskaFailure)>>,
}

struct Inner<P: MatroskaPort + 'static> {
    port: Rc<P>,
    hooks: Rc<RefCell<MatroskaLoadHooks>>,
    state: MatroskaLoadState,
    path: String,
    offered: Vec<OfferedTrack>,
    run: u64,
}

/// Drives listing, track choice, cancellation, and conversion of subtitles from a [`MatroskaPort`].
pub struct MatroskaSubtitleLoad<P: MatroskaPort + 'static> {
    inner: Rc<RefCell<Inner<P>>>,
}

impl<P: MatroskaPort + 'static> Clone for MatroskaSubtitleLoad<P> {
    fn clone(&self) -> Self {
        Self {
            inner: Rc::clone(&self.inner),
        }
    }
}

impl<P: MatroskaPort + 'static> MatroskaSubtitleLoad<P> {
    pub fn new(port: Rc<P>, hooks: MatroskaLoadHooks) -> Self {
        Self {
            inner: Rc::new(RefCell::new(Inner {
                port,
                hooks: Rc::new(RefCell::new(hooks)),
                state: MatroskaLoadState::Idle,
                path: String::new(),
                offered: Vec::new(),
                run: 0,
            })),
        }
    }

    pub fn state(&self) -> MatroskaLoadState {
        self.inner.borrow().state
    }

    pub fn start(&self, mkv_path: impl Into<String>) {
        let mkv_path = mkv_path.into();
        let (run, port) = {
            let mut inner = self.inner.borrow_mut();
            inner.run += 1;
            inner.path = mkv_path.clone();
            inner.offered.clear();
            inner.state = MatroskaLoadState::Listing;
            (inner.run, Rc::clone(&inner.port))
        };

        let me = self.clone();
        port.subtitle_tracks(
            &mkv_path,
            Box::new(move |tracks| {
                enum Next {
                    Ignore,
                    CannotOpen {
                        text: String,
                        failure: MatroskaFailure,
                    },
                    Failure(MatroskaFailure),
                    NoTracks,
                    ReadSingle {
                        track: i32,
                        label: Vec<u8>,
                    },
                    Choose(Vec<Vec<u8>>),
                }

                let next = {
                    let mut inner = me.inner.borrow_mut();
                    if run != inner.run || inner.state != MatroskaLoadState::Listing {
                        Next::Ignore
                    } else {
                        match tracks {
                            Err(err) => {
                                inner.state = MatroskaLoadState::Idle;
                                if err.failure == MatroskaFailure::CannotOpen {
                                    Next::CannotOpen {
                                        text: err.text,
                                        failure: err.failure,
                                    }
                                } else {
                                    Next::Failure(err.failure)
                                }
                            }
                            Ok(list) => {
                                inner.offered = offered_tracks(&list);
                                if inner.offered.is_empty() {
                                    inner.state = MatroskaLoadState::Idle;
                                    Next::NoTracks
                                } else if inner.offered.len() == 1 {
                                    let first = inner.offered[0].clone();
                                    Next::ReadSingle {
                                        track: first.track,
                                        label: first.label,
                                    }
                                } else {
                                    inner.state = MatroskaLoadState::Choosing;
                                    let labels =
                                        inner.offered.iter().map(|o| o.label.clone()).collect();
                                    Next::Choose(labels)
                                }
                            }
                        }
                    }
                };

                let hooks = Rc::clone(&me.inner.borrow().hooks);
                match next {
                    Next::Ignore => {}
                    Next::CannotOpen { text, failure } => {
                        if let Some(cb) = hooks.borrow_mut().cannot_open.as_mut() {
                            cb(&text);
                        }
                        if let Some(cb) = hooks.borrow_mut().ended.as_mut() {
                            cb(failure);
                        }
                    }
                    Next::Failure(failure) => {
                        if let Some(cb) = hooks.borrow_mut().ended.as_mut() {
                            cb(failure);
                        }
                    }
                    Next::NoTracks => {
                        if let Some(cb) = hooks.borrow_mut().no_tracks.as_mut() {
                            cb();
                        }
                        if let Some(cb) = hooks.borrow_mut().ended.as_mut() {
                            cb(MatroskaFailure::Failed);
                        }
                    }
                    Next::ReadSingle { track, label } => me.read(track, label),
                    Next::Choose(labels) => {
                        let cb = hooks.borrow_mut().choose_track.take();
                        if let Some(mut cb) = cb {
                            cb(&labels);
                            let mut h = hooks.borrow_mut();
                            if h.choose_track.is_none() {
                                h.choose_track = Some(cb);
                            }
                        }
                    }
                }
            }),
        );
    }

    pub fn choose(&self, row: isize) {
        let target = {
            let inner = self.inner.borrow();
            if inner.state != MatroskaLoadState::Choosing || inner.offered.is_empty() {
                return;
            }
            let clamped = row.clamp(0, (inner.offered.len() - 1) as isize) as usize;
            let chosen = &inner.offered[clamped];
            (chosen.track, chosen.label.clone())
        };
        self.read(target.0, target.1);
    }

    pub fn cancel(&self) {
        let (was_running, port, hooks) = {
            let mut inner = self.inner.borrow_mut();
            if inner.state == MatroskaLoadState::Idle {
                return;
            }
            let running = inner.state != MatroskaLoadState::Choosing;
            inner.run += 1;
            inner.state = MatroskaLoadState::Idle;
            (running, Rc::clone(&inner.port), Rc::clone(&inner.hooks))
        };
        if was_running {
            port.cancel();
        }
        let cb = hooks.borrow_mut().ended.take();
        if let Some(mut cb) = cb {
            cb(MatroskaFailure::Cancelled);
            let mut h = hooks.borrow_mut();
            if h.ended.is_none() {
                h.ended = Some(cb);
            }
        }
    }

    fn read(&self, track: i32, label: Vec<u8>) {
        let (run, path, codec, port, hooks) = {
            let mut inner = self.inner.borrow_mut();
            let run = inner.run;
            inner.state = MatroskaLoadState::Reading;
            let codec_name = inner
                .offered
                .iter()
                .find(|o| o.track == track)
                .map(|o| o.codec.as_slice())
                .unwrap_or(b"");
            let codec = matroska_codec(codec_name);
            (
                run,
                inner.path.clone(),
                codec,
                Rc::clone(&inner.port),
                Rc::clone(&inner.hooks),
            )
        };

        {
            let cb = hooks.borrow_mut().reading.take();
            if let Some(mut cb) = cb {
                cb();
                let mut h = hooks.borrow_mut();
                if h.reading.is_none() {
                    h.reading = Some(cb);
                }
            }
        }

        let me_prog = self.clone();
        let me_done = self.clone();
        port.subtitles(
            &path,
            track,
            Box::new(move |start, total| {
                let (active, hooks) = {
                    let inner = me_prog.inner.borrow();
                    (run == inner.run, Rc::clone(&inner.hooks))
                };
                if !active {
                    return;
                }
                let p = (start as f64 / total as f64) * 100.0;
                let pct = if p.is_finite() {
                    p.clamp(0.0, 100.0) as i32
                } else {
                    0
                };
                let cb = hooks.borrow_mut().progress.take();
                if let Some(mut cb) = cb {
                    cb(pct);
                    let mut h = hooks.borrow_mut();
                    if h.progress.is_none() {
                        h.progress = Some(cb);
                    }
                }
            }),
            Box::new(move |result| {
                let (active, mkv_path, hooks) = {
                    let mut inner = me_done.inner.borrow_mut();
                    if run != inner.run || inner.state != MatroskaLoadState::Reading {
                        return;
                    }
                    inner.state = MatroskaLoadState::Idle;
                    (true, inner.path.clone(), Rc::clone(&inner.hooks))
                };
                if !active {
                    return;
                }
                match result {
                    Err(err) => {
                        if err.failure != MatroskaFailure::Cancelled && !err.text.is_empty() {
                            let cb = hooks.borrow_mut().cannot_open.take();
                            if let Some(mut cb) = cb {
                                cb(&err.text);
                                let mut h = hooks.borrow_mut();
                                if h.cannot_open.is_none() {
                                    h.cannot_open = Some(cb);
                                }
                            }
                        }
                        if let Some(cb) = hooks.borrow_mut().ended.as_mut() {
                            cb(err.failure);
                        }
                    }
                    Ok(read) => {
                        let lines: Vec<Vec<u8>> = read
                            .packets
                            .iter()
                            .map(|p| matroska_line(p.start, p.duration, &p.line, codec))
                            .collect();
                        let document = matroska_document(&read.codec_private, &lines, codec);
                        let subtitle_path =
                            matroska_subtitle_path(&mkv_path, document.parts().format);
                        let loaded = MatroskaLoaded {
                            mkv_path,
                            track,
                            label,
                            subtitle_path,
                            document,
                        };
                        if let Some(cb) = hooks.borrow_mut().loaded.as_mut() {
                            cb(loaded);
                        }
                    }
                }
            }),
        );
    }
}
