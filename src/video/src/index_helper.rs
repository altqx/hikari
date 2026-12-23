use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;
use std::{env, fs, io, process, thread};

use hikari_helper_framing::{Outcome, kind};
use hikari_helper_host::{Event, HelperHost, HostError, HostEvent, Limits};
use hikari_helper_messages::Reader;
use hikari_media_protocol::{PROTOCOL_VERSION, Request};
use hikari_seams::MediaIndex;

use crate::frame::{VideoDecodeError, VideoOpenStage};

const CANCEL_CHECK: Duration = Duration::from_millis(50);
const NO_AUDIO: i32 = -1;

/// Reads a video in the media helper, one process per video, so that a file that brings its
/// reader down never does so to the app.
pub struct IndexHelper {
    program: PathBuf,
}

impl IndexHelper {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
        }
    }

    /// The index of `video` and its first audio track: the kept one if `is_current` accepts it,
    /// else a new one. `kept_at` names the file for a track, or -1 for a video without sound.
    /// `progress` gets the bytes done and in total and returns false to cancel. Unless this
    /// succeeds, no new index is left.
    pub fn index(
        &self,
        video: &Path,
        kept_at: &dyn Fn(i32) -> Option<PathBuf>,
        is_current: &mut dyn FnMut(&Path) -> bool,
        progress: &mut dyn FnMut(i64, i64) -> bool,
    ) -> Result<MediaIndex, VideoDecodeError> {
        let helper = Helper::start(&self.program)?;
        let path = video.as_os_str().as_encoded_bytes();
        let audio_track = first_audio_track(&helper.ask(&Request::Probe { path }, progress)?)?;
        let kept = kept_at(audio_track.unwrap_or(NO_AUDIO));
        if let Some(file) = kept.as_ref().filter(|file| is_current(file)) {
            helper.stop_in_background();
            return Ok(MediaIndex::saved(file.clone(), audio_track));
        }

        let folder = new_private_folder()
            .map_err(|err| VideoDecodeError::Open(VideoOpenStage::Indexing, err.to_string()))?;
        let temporary = MediaIndex::temporary(folder.join("video.ffindex"), audio_track);
        let fallback = temporary.file().as_os_str().as_encoded_bytes();
        let (index_file, handoff_file) = match &kept {
            Some(kept) => (kept.as_os_str().as_encoded_bytes(), fallback),
            None => (fallback, &b""[..]),
        };
        let indexed = helper.ask(
            &Request::Index {
                path,
                audio_track: audio_track.unwrap_or(NO_AUDIO),
                index_file,
                handoff_file,
            },
            progress,
        );
        if let Err(error) = indexed {
            drop(helper);
            if let Some(kept) = kept {
                let _ = fs::remove_file(kept);
            }
            return Err(error);
        }
        helper.stop_in_background();
        Ok(match kept {
            Some(kept) if !temporary.file().exists() => MediaIndex::saved(kept, audio_track),
            _ => temporary,
        })
    }
}

enum Answer {
    Host(HostEvent),
    Request(Result<Event, HostError>),
}

struct Helper {
    host: HelperHost,
    answers: Receiver<Answer>,
    sender: Sender<Answer>,
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.host.stop();
    }
}

impl Helper {
    fn start(program: &Path) -> Result<Self, VideoDecodeError> {
        let (sender, answers) = channel();
        let events = sender.clone();
        let no_arguments: [&str; 0] = [];
        let host = HelperHost::new(program, no_arguments, PROTOCOL_VERSION, Limits::default())
            .with_lifecycle(move |event| {
                let _ = events.send(Answer::Host(event));
            });
        host.start();
        let helper = Self {
            host,
            answers,
            sender,
        };
        match helper.answers.recv() {
            Ok(Answer::Host(HostEvent::Ready)) => Ok(helper),
            _ => Err(VideoDecodeError::Open(
                VideoOpenStage::HelperMissing,
                format!("cannot start {}", program.display()),
            )),
        }
    }

    /// Lets the caller go on while the finished process ends.
    fn stop_in_background(self) {
        thread::spawn(move || drop(self));
    }

    fn ask(
        &self,
        request: &Request<'_>,
        progress: &mut dyn FnMut(i64, i64) -> bool,
    ) -> Result<Vec<u8>, VideoDecodeError> {
        let ended = || {
            VideoDecodeError::Open(
                VideoOpenStage::HelperEnded,
                "the media helper ended".to_owned(),
            )
        };
        let events = self.sender.clone();
        self.host
            .request(1, &request.encode(), move |event| {
                let _ = events.send(Answer::Request(event));
            })
            .map_err(|_| ended())?;
        let (mut done, mut total) = (0, 0);
        loop {
            match self.answers.recv_timeout(CANCEL_CHECK) {
                Ok(Answer::Request(Ok(event))) if event.kind == kind::TERMINAL => {
                    return match event.outcome {
                        Outcome::Ok => Ok(event.payload),
                        _ => Err(failure(&event.payload)),
                    };
                }
                Ok(Answer::Request(Ok(event))) if event.kind == kind::PROGRESS => {
                    let mut fields = Reader::new(&event.payload);
                    (done, total) = (fields.i64(), fields.i64());
                }
                Ok(Answer::Request(Err(_)) | Answer::Host(_)) => return Err(ended()),
                Ok(Answer::Request(Ok(_))) | Err(_) => {}
            }
            if !progress(done, total) {
                return Err(VideoDecodeError::Open(
                    VideoOpenStage::Indexing,
                    "cancelled".to_owned(),
                ));
            }
        }
    }
}

fn first_audio_track(probed: &[u8]) -> Result<Option<i32>, VideoDecodeError> {
    let mut fields = Reader::new(probed);
    let has_video = fields.u8() != 0;
    let first = (fields.i32() > 0).then(|| fields.i32());
    if has_video && fields.ok() {
        return Ok(first);
    }
    Err(VideoDecodeError::Open(
        VideoOpenStage::NoVideoTrack,
        "no video track".to_owned(),
    ))
}

fn failure(payload: &[u8]) -> VideoDecodeError {
    let mut fields = Reader::new(payload);
    let (stage, text) = (fields.u8(), fields.str());
    let stage = match stage {
        0 => VideoOpenStage::Read,
        1 => VideoOpenStage::Indexing,
        3 => VideoOpenStage::Convert,
        5 => VideoOpenStage::NoVideoTrack,
        _ => VideoOpenStage::Source,
    };
    VideoDecodeError::Open(stage, String::from_utf8_lossy(text).into_owned())
}

fn new_private_folder() -> io::Result<PathBuf> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    loop {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let folder = env::temp_dir().join(format!("hikari-index-{}-{number}", process::id()));
        match builder.create(&folder) {
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            created => return created.map(|()| folder),
        }
    }
}
