use crate::draft::Draft;
use crate::info::InfoPair;
use crate::media::Media;
use crate::reconcile::text;
use hikari_document::document_files::relative_file_path;
use hikari_hss::{HssBlock, path_from, script_path_fits_ass};
use std::fs;
use std::path::Path;

const HONYA: &[u8] = b"Honya Project";
const AUTOMATION_FOLDER: char = '$';

/// A save into another folder than the one the file was opened from: its paths start somewhere else.
pub(crate) struct Moved {
    /// The opened folder as seen from the new one; `None` when no relative path leads there, as between two drives.
    from: Option<String>,
    unreachable: Vec<String>,
}

impl Moved {
    pub(crate) fn between(opened: &Path, target: &Path) -> Option<Self> {
        if opened == target {
            return None;
        }
        let from = match (fs::canonicalize(opened), fs::canonicalize(target)) {
            (Ok(opened), Ok(target)) => relative_file_path(&target, &opened),
            _ => relative_file_path(target, opened),
        };
        (from.as_deref() != Some("")).then_some(Self {
            from,
            unreachable: Vec::new(),
        })
    }

    pub(crate) fn unreachable(self) -> Vec<String> {
        self.unreachable
    }

    fn fix(&mut self, path: &mut String) {
        if path.starts_with(AUTOMATION_FOLDER) {
            return;
        }
        match &self.from {
            Some(from) => *path = path_from(from, path),
            None => self.unreachable.push(path.clone()),
        }
    }

    /// The media paths that still read as they did in the opened file, but for the `placed` keys.
    pub(crate) fn fix_media(&mut self, media: &mut Media, shown: &Media, placed: &[Vec<u8>]) {
        for path in media.paths_kept_from(shown, placed) {
            self.fix(path);
        }
    }

    pub(crate) fn fix_info(&mut self, info: &mut [InfoPair], shown: &[InfoPair]) {
        for pair in info {
            if pair.0 == HONYA && shown.contains(pair) {
                let mut path = text(&pair.1);
                self.fix(&mut path);
                pair.1 = path.into_bytes();
            }
        }
    }

    /// The paths no Document shows. `loaded` says which fonts and graphics it does hold.
    pub(crate) fn fix_file(&mut self, hss: &mut Draft, loaded: impl Fn(&str) -> bool) {
        let mut header = hss.header.clone();
        for include in &mut header.includes {
            self.fix(&mut include.path);
        }
        for file in header
            .font_files
            .iter_mut()
            .chain(&mut header.graphic_files)
        {
            if !loaded(&file.path) {
                self.fix(&mut file.path);
            }
        }
        for path in &mut header.automation {
            if !script_path_fits_ass(path) {
                self.fix(path);
            }
        }
        if header != hss.header {
            header.meta.edited = true;
            hss.header = header;
        }
        for slot in &mut hss.blocks {
            if !is_mux(slot) {
                continue;
            }
            let mut block = HssBlock::clone(slot);
            self.fix_mux(&mut block);
            if block != **slot {
                match &mut block {
                    HssBlock::Mux(mux) => mux.meta.edited = true,
                    HssBlock::MuxTrack(track) => track.meta.edited = true,
                    HssBlock::MuxAttachment(attachment) => attachment.meta.edited = true,
                    _ => {}
                }
                *slot = block.into();
            }
        }
    }

    fn fix_mux(&mut self, block: &mut HssBlock) {
        let paths = match block {
            HssBlock::Mux(mux) => [
                mux.source.as_mut(),
                mux.global_tags.as_mut(),
                mux.segment_info.as_mut(),
            ],
            HssBlock::MuxTrack(track) => {
                let names_file = track.key != "this" && !track.key.starts_with("source ");
                [
                    names_file.then_some(&mut track.key),
                    track.timestamps.as_mut(),
                    track.tags.as_mut(),
                ]
            }
            HssBlock::MuxAttachment(attachment) => [
                attachment.file.as_mut().map(|file| &mut file.path),
                None,
                None,
            ],
            _ => return,
        };
        for path in paths.into_iter().flatten() {
            self.fix(path);
        }
    }
}

fn is_mux(block: &HssBlock) -> bool {
    matches!(
        block,
        HssBlock::Mux(_) | HssBlock::MuxTrack(_) | HssBlock::MuxAttachment(_)
    )
}
