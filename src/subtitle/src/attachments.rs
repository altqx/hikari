use crate::records::{Section, SectionKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentKind {
    Font,
    Graphic,
}

impl AttachmentKind {
    pub fn entry_prefix(self) -> &'static [u8] {
        match self {
            AttachmentKind::Font => b"fontname:",
            AttachmentKind::Graphic => b"filename:",
        }
    }

    pub fn of_section(kind: SectionKind) -> Option<Self> {
        match kind {
            SectionKind::Fonts => Some(AttachmentKind::Font),
            SectionKind::Graphics => Some(AttachmentKind::Graphic),
            _ => None,
        }
    }
}

impl<L: Clone> Section<L> {
    /// An unknown, bracketed header of characters 33..=96 continues the attachment data before it, as libass reads
    /// uuencoded lines that start with '['.
    pub fn continues_attachment(&self) -> bool {
        self.kind == SectionKind::Unknown
            && self.header.first() == Some(&b'[')
            && self.header.iter().all(|&c| (33..=96).contains(&c))
    }
}

/// The uuencoding of an ASS attachment, in lines of 80 characters.
pub fn encode_ass_attachment(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut lines: Vec<Vec<u8>> = vec![Vec::new()];
    let mut put = |v: u8| {
        if lines.last().is_some_and(|line| line.len() == 80) {
            lines.push(Vec::new());
        }
        if let Some(line) = lines.last_mut() {
            line.push((v & 63) + 33);
        }
    };
    for (pos, chunk) in bytes.chunks(3).enumerate().map(|(i, chunk)| (i * 3, chunk)) {
        let mut src = [0u8; 3];
        src[..chunk.len()].copy_from_slice(chunk);
        let dst = [
            src[0] >> 2,
            ((src[0] & 3) << 4) | (src[1] >> 4),
            ((src[1] & 15) << 2) | (src[2] >> 6),
            src[2] & 63,
        ];
        let chars = (bytes.len() - pos + 1).min(4);
        for &d in &dst[..chars] {
            put(d);
        }
    }
    if lines.last().is_some_and(Vec::is_empty) {
        lines.pop();
    }
    lines
}
