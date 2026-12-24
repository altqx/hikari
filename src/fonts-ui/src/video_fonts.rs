use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{Context, EventEmitter, Task};
use hikari_document::DocumentId;
use hikari_fonts::{FontAttachment, is_mkv_extension, memory_fonts, usable_matroska_fonts};
use hikari_matroska::{AttachmentReadLimits, EbmlAttachmentReader};
use hikari_seams::{MemoryFont, MemoryFontSource};

/// Emitted when a document has other fonts from its video than before.
#[derive(Clone, Copy, Debug)]
pub(crate) struct VideoFontsChanged;

/// The video of each open document and the fonts attached to it, if it is an MKV. They are read when the
/// document is first shown and kept until no document has that video.
#[derive(Default)]
pub(crate) struct VideoFontsEntity {
    videos: HashMap<DocumentId, PathBuf>,
    fonts: HashMap<PathBuf, Arc<[MemoryFont]>>,
    reading: HashMap<PathBuf, Task<()>>,
}

impl EventEmitter<VideoFontsChanged> for VideoFontsEntity {}

impl VideoFontsEntity {
    pub(crate) fn for_document(&self, document: DocumentId) -> Arc<[MemoryFont]> {
        self.videos
            .get(&document)
            .and_then(|video| self.fonts.get(video))
            .map(Arc::clone)
            .unwrap_or_default()
    }

    pub(crate) fn video(&self, document: DocumentId) -> Option<&PathBuf> {
        self.videos.get(&document)
    }

    pub(crate) fn set_videos(
        &mut self,
        videos: HashMap<DocumentId, PathBuf>,
        shown: Option<DocumentId>,
        cx: &mut Context<Self>,
    ) {
        if self.videos != videos {
            let before = std::mem::replace(&mut self.videos, videos);
            let used: HashSet<&PathBuf> = self.videos.values().collect();
            self.reading.retain(|video, _| used.contains(video));
            self.fonts.retain(|video, _| used.contains(video));
            let has_fonts =
                |video: &PathBuf| self.fonts.get(video).is_some_and(|fonts| !fonts.is_empty());
            let mut now = self.videos.iter();
            if now.any(|(id, video)| before.get(id) != Some(video) && has_fonts(video)) {
                cx.emit(VideoFontsChanged);
            }
        }
        if let Some(video) = shown.and_then(|document| self.videos.get(&document))
            && is_mkv_extension(&video.to_string_lossy())
            && !self.fonts.contains_key(video)
            && !self.reading.contains_key(video)
        {
            let video = video.clone();
            self.read(video, cx);
        }
    }

    /// Reads the fonts again of every video whose fonts were read before.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        let videos: Vec<PathBuf> = self.fonts.keys().cloned().collect();
        for video in videos {
            self.read(video, cx);
        }
    }

    fn read(&mut self, video: PathBuf, cx: &mut Context<Self>) {
        let path = video.clone();
        let reading = cx.spawn(async move |this, cx| {
            let read = path.clone();
            let fonts = cx
                .background_executor()
                .spawn(async move {
                    let limits = AttachmentReadLimits::default();
                    let fonts = usable_matroska_fonts(&EbmlAttachmentReader, &read, limits);
                    let fonts = fonts.into_iter().map(|font| FontAttachment {
                        name: font.name,
                        bytes: font.data,
                    });
                    memory_fonts(fonts, MemoryFontSource::MkvAttachment)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.reading.remove(&path);
                let known = this.fonts.get(&path).map_or(&[][..], |known| &known[..]);
                let same = known
                    .iter()
                    .map(|font| (&font.name, font.sha256))
                    .eq(fonts.iter().map(|font| (&font.name, font.sha256)));
                if same {
                    this.fonts.entry(path).or_default();
                    return;
                }
                this.fonts.insert(path, fonts.into());
                cx.emit(VideoFontsChanged);
            });
        });
        self.reading.insert(video, reading);
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use gpui::{AppContext as _, TestAppContext};

    use super::*;

    #[gpui::test]
    fn a_videos_fonts_stay_with_the_documents_that_have_it(cx: &mut TestAppContext) {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
        let with_fonts = fixtures.join("matroska-muxed/multi.mkv");
        let without = fixtures.join("associations/ep01.mkv");
        let [first, second, third] = [1, 2, 3].map(DocumentId);
        let fonts = cx.new(|_| VideoFontsEntity::default());
        let show = |videos: &[(DocumentId, &Path)], shown, cx: &mut TestAppContext| {
            let videos = videos.iter().map(|&(id, video)| (id, video.to_path_buf()));
            fonts.update(cx, |f, cx| f.set_videos(videos.collect(), Some(shown), cx));
            cx.run_until_parked();
            fonts.read_with(cx, |f, _| {
                [first, second, third].map(|document| f.for_document(document))
            })
        };

        let tabs = [(first, &*with_fonts), (second, &*without)];
        assert!(show(&tabs, second, cx).iter().all(|f| f.is_empty()));

        let [held, none, _] = show(&tabs, first, cx);
        assert_eq!(held[0].name, "a.ttf");
        assert_eq!(held[0].source, MemoryFontSource::MkvAttachment);
        assert!(none.is_empty());

        let tabs = [(first, &*with_fonts), (third, &*with_fonts)];
        let [_, _, shared] = show(&tabs, third, cx);
        assert!(Arc::ptr_eq(&held, &shared));

        let [first, _, third] = show(&tabs[1..], third, cx);
        assert!(first.is_empty());
        assert!(Arc::ptr_eq(&held, &third));
        show(&[], second, cx);
        assert!(fonts.read_with(cx, |f, _| f.fonts.is_empty()));
    }
}
