use crate::model::HssBlock;
use crate::writer::encode_block;
use hikari_subtitle::DocumentTime;

/// One item of a block as `docs/formats/hss.md` names it, comments left out.
///
/// `>`, `~`, `+` and `/` are the keys of a text line, a syllable, a highlight and a word break.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockField {
    pub key: String,
    /// A body's lines are joined with `\n`. `None` for a flag.
    pub value: Option<String>,
}

impl HssBlock {
    /// The word for the block's kind in the file, `line` for a Line. `None` for a kind this version doesn't know and for a comment.
    pub fn kind_name(&self) -> Option<&'static str> {
        Some(match self {
            Self::Style(_) => "style",
            Self::Group(_) => "group",
            Self::Line(_) => "line",
            Self::Karaoke(_) => "karaoke",
            Self::Note(_) => "note",
            Self::Edition(_) => "edition",
            Self::Chapter(_) => "chapter",
            Self::Template(_) => "template",
            Self::Graph(_) => "graph",
            Self::Effect(_) => "effect",
            Self::Motion(_) => "motion",
            Self::Change(_) => "change",
            Self::Mux(_) => "mux",
            Self::MuxTrack(_) => "mux-track",
            Self::MuxAttachment(_) => "mux-attachment",
            Self::Plugin(_) => "plugin",
            Self::Ass(_) => "ass",
            Self::Unknown(_) | Self::Comment(_) => return None,
        })
    }

    /// What the block's head says besides its kind, id and times: a name, a track's key, a plugin's id or an effect's kind.
    pub fn head_name(&self) -> Option<&str> {
        let name = match self {
            Self::Style(b) => &b.name,
            Self::Group(b) => &b.name,
            Self::Graph(b) => &b.name,
            Self::Effect(b) => b.kind.as_str(),
            Self::MuxTrack(b) => &b.key,
            Self::MuxAttachment(b) => &b.name,
            Self::Plugin(b) => &b.plugin_id,
            _ => return None,
        };
        (!name.is_empty()).then_some(name)
    }

    /// The start and the end in the block's head.
    pub fn head_times(&self) -> (Option<DocumentTime>, Option<DocumentTime>) {
        match self {
            Self::Line(b) => (Some(b.start), Some(b.end)),
            Self::Karaoke(b) => (Some(b.start), Some(b.end)),
            Self::Note(b) => (b.time, None),
            Self::Chapter(b) => (Some(b.start), None),
            _ => (None, None),
        }
    }

    /// The block's items after its head, in the order the file has them. A field at its default is left out.
    pub fn fields(&self) -> Vec<BlockField> {
        let encoded = encode_block(self);
        let text = String::from_utf8_lossy(&encoded);
        let is_comment = |line: &&str| line.starts_with('#');
        let lines = text.split_terminator('\n').skip_while(is_comment).skip(1);
        let mut rest = lines.peekable();
        let mut fields = Vec::new();
        while let Some(line) = rest.next() {
            if is_comment(&line) {
                continue;
            }
            let item = line.strip_prefix("  ").unwrap_or(line);
            let is_nested = item.len() < line.len();
            let (key, value) = match item.split_once(' ') {
                Some((mark @ (">" | "~" | "+"), value)) => (mark, Some(value.to_owned())),
                _ if item == ">" => (item, Some(String::new())),
                _ => match (item.split_once(": "), item.strip_suffix(':')) {
                    (Some((key, value)), _) => (key, Some(value.to_owned())),
                    (None, Some(key)) if is_nested => (key, Some(String::new())),
                    (None, Some(key)) => {
                        let mut body = Vec::new();
                        while let Some(line) =
                            rest.next_if(|line| line.is_empty() || line.starts_with("  "))
                        {
                            body.push(line.strip_prefix("  ").unwrap_or(line));
                        }
                        (key, Some(body.join("\n")))
                    }
                    (None, None) => (item, None),
                },
            };
            fields.push(BlockField {
                key: key.to_owned(),
                value,
            });
        }
        fields
    }
}
