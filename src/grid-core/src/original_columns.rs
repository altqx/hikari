use hikari_document::SubtitleDocument;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OriginalColumns {
    seen: bool,
    tl_mode: Option<Vec<u8>>,
    shown: bool,
}

impl OriginalColumns {
    pub fn new() -> Self {
        Self::default()
    }

    fn see(&mut self, document: &SubtitleDocument) {
        self.seen = true;
        self.tl_mode = document.script_info(b"TLMode").map(|b| b.to_vec());
    }

    pub fn observe(&mut self, document: &SubtitleDocument, show_original_setting: bool) -> bool {
        let tl_mode = document.script_info(b"TLMode").map(|b| b.to_vec());
        let show_tl = document.script_info(b"TLMode Showtl") == Some(b"Yes");
        let on = tl_mode.as_deref() == Some(b"Yes");
        if !self.seen {
            self.shown = on && (show_tl || show_original_setting);
        } else if tl_mode != self.tl_mode {
            self.shown = show_tl || (on && show_original_setting);
        }
        self.see(document);
        self.shown
    }

    pub fn turned_on(&mut self, after: &SubtitleDocument, show_original_setting: bool) {
        if show_original_setting {
            self.shown = true;
        }
        self.see(after);
    }

    pub fn turned_off(&mut self, after: &SubtitleDocument) {
        self.shown = false;
        self.see(after);
    }

    pub fn setting_changed(&mut self, document: &SubtitleDocument, show_original_setting: bool) {
        if document.script_info(b"TLMode") != Some(b"Yes") {
            return;
        }
        self.shown =
            show_original_setting || document.script_info(b"TLMode Showtl") == Some(b"Yes");
        self.see(document);
    }

    pub fn pasted(&mut self, after: &SubtitleDocument) {
        self.shown = true;
        self.see(after);
    }

    pub fn shown(&self) -> bool {
        self.shown
    }
}
