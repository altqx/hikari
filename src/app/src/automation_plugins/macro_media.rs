use std::rc::Rc;
use std::sync::Arc;

use gpui::App;
use hikari_audio_core::DisplayAudio;
use hikari_automation::{AudioPcmSource, PeakAudio, VideoFrame, VideoSetup};
use hikari_automation_ui::{FrameReply, MacroMediaHandle, MacroMediaSource, MediaPlace};
use hikari_panel_video::video_panel_in;
use hikari_shell::{WorkspaceHandle, window_value};

use crate::api_host::read_picture;
use crate::audio_wiring::AppAudioHandle;
use crate::tab_media::tab_media;
use crate::video_wiring::{LiveVideoHandle, shown_script};

pub(super) fn install(cx: &mut App) {
    cx.set_global(MacroMediaHandle(Rc::new(OpenMedia)));
}

struct OpenMedia;

struct Samples(Arc<DisplayAudio>);

impl AudioPcmSource for Samples {
    fn sample_rate(&self) -> i32 {
        self.0.sample_rate()
    }

    fn sample_count(&self) -> i64 {
        self.0.sample_count()
    }

    fn read(&self, start_sample: i64, out: &mut [i16]) {
        self.0.read(start_sample, out);
    }
}

fn script_on_video(place: MediaPlace, cx: &App) -> Option<Vec<u8>> {
    let document = place.document?;
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    Some(shown_script(document, workspace.session(document, cx)?, cx))
}

impl MacroMediaSource for OpenMedia {
    fn video_setup(&self, place: MediaPlace, cx: &App) -> VideoSetup {
        let files = place.document.and_then(|document| tab_media(document, cx));
        let view = video_panel_in(place.window, cx)
            .and_then(|panel| panel.read(cx).project_view_state(cx));
        VideoSetup {
            keyframes_file: files.map_or_else(String::new, |files| files.keyframes.clone()),
            timecodes_file: files.map_or_else(String::new, |files| files.timecodes.clone()),
            zoom: view.map_or(1.0, |view| view.display_scale),
        }
    }

    fn sound(&self, place: MediaPlace, cx: &App) -> PeakAudio {
        let Some(audio) = window_value::<AppAudioHandle>(place.window, cx) else {
            return PeakAudio::None;
        };
        match audio.loaded() {
            _ if audio.is_opening() => PeakAudio::Opening,
            Some(loaded) => PeakAudio::Ready(Arc::new(Samples(loaded))),
            None => PeakAudio::None,
        }
    }

    fn frame(
        &self,
        place: MediaPlace,
        number: i64,
        with_subtitles: bool,
        reply: FrameReply,
        cx: &mut App,
    ) {
        let live = window_value::<LiveVideoHandle>(place.window, cx).map(|v| Arc::clone(&v.0));
        let (Some(live), Ok(number)) = (live, u64::try_from(number)) else {
            return reply(None);
        };
        let script = with_subtitles.then(|| script_on_video(place, cx)).flatten();
        let picture = read_picture(&live, number, script, cx);
        cx.spawn(async move |_| {
            let picture = picture.await;
            reply(picture.and_then(|picture| {
                Some(VideoFrame {
                    width: picture.width.try_into().ok()?,
                    height: picture.height.try_into().ok()?,
                    bgra: picture.bgra,
                })
            }));
        })
        .detach();
    }
}
