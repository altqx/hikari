use crate::draft::Draft;
use crate::info::InfoPair;
use crate::media::{Media, is_absolute, is_dummy};
use crate::reconcile::text;
use hikari_document::document_files::relative_file_path;
use hikari_hss::{HssBlock, rewrite_graph_image_paths, script_path_fits_ass};
use std::fs;
use std::path::{Path, PathBuf};

const HONYA: &[u8] = b"Honya Project";
const AUTOMATION_FOLDER: char = '$';

/// A save into another folder than the one the file was opened from: its paths start somewhere else.
pub(crate) struct Moved {
    opened: PathBuf,
    target: PathBuf,
    /// The paths no relative path leads to, as between two drives.
    unreachable: Vec<String>,
}

impl Moved {
    pub(crate) fn between(opened: &Path, target: &Path) -> Option<Self> {
        if opened == target {
            return None;
        }
        let real = fs::canonicalize(opened)
            .ok()
            .zip(fs::canonicalize(target).ok());
        let (opened, target) = real.unwrap_or_else(|| (opened.into(), target.into()));
        let same = relative_file_path(&target, &opened).is_some_and(|path| path.is_empty());
        (!same).then_some(Self {
            opened,
            target,
            unreachable: Vec::new(),
        })
    }

    pub(crate) fn unreachable(self) -> Vec<String> {
        self.unreachable
    }

    fn fix(&mut self, path: &mut String) {
        if path.starts_with(AUTOMATION_FOLDER) || is_dummy(path) || is_absolute(path) {
            return;
        }
        let file = self.opened.join(path.replace('\\', "/"));
        match relative_file_path(&self.target, &file) {
            Some(moved) if moved.is_empty() => ".".clone_into(path),
            Some(moved) => *path = moved,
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
            if let HssBlock::Graph(graph) = &**slot {
                if let Some(updated) = rewrite_graph_image_paths(&graph.body, |path| self.fix(path))
                {
                    let mut graph = graph.clone();
                    graph.body = updated;
                    graph.meta.edited = true;
                    *slot = HssBlock::Graph(graph).into();
                }
                continue;
            }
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
        if let HssBlock::Mux(mux) = block {
            let named = mux.append.iter_mut().filter(|file| !file.is_empty());
            named.for_each(|file| self.fix(file));
        }
        let paths = match block {
            HssBlock::Mux(mux) => [
                mux.source.as_mut(),
                mux.global_tags.as_mut(),
                mux.segment_info.as_mut(),
            ],
            HssBlock::MuxTrack(track) => {
                let names_file = track.names_a_file();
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

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_hss::parse_hss;

    #[test]
    fn save_as_rewrites_graph_image_relative_paths_preserving_sha256() {
        let sha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let hss = format!(
            "\
HikariSub Source 1
seed: a2b3c4d5

[graph h3m6k2qa] Logo
body:
  {{
    \"format\": 1,
    \"nodes\": [
      {{\"id\": \"img\", \"type\": \"textures.image\", \"fields\": {{\"file\": \"art/logo.png {sha}\"}}}}
    ],
    \"wires\": []
  }}
"
        );
        let parsed = parse_hss(hss.as_bytes()).document;
        let mut draft = Draft::of(&parsed);
        let mut moved = Moved::between(Path::new("/proj/ep"), Path::new("/proj/ep/sub")).unwrap();
        moved.fix_file(&mut draft, |_| false);
        let graph = draft
            .blocks
            .iter()
            .find_map(|b| match &**b {
                HssBlock::Graph(g) => Some(g),
                _ => None,
            })
            .expect("graph block");
        let joined = graph.body.join("\n");
        assert!(
            joined.contains(&format!("../art/logo.png {sha}")),
            "expected rewritten path with hash, got:\n{joined}"
        );
    }
}
