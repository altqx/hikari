use hikari_helper_messages::Reader;

/// An audio track Probe lists, as the host reads it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AudioTrack {
    pub index: i32,
    pub has_name: bool,
    pub has_language: bool,
    pub name: String,
    pub language: String,
    pub codec: String,
}

/// Probe's Ok terminal, as the host reads it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MediaProbe {
    pub has_video: bool,
    pub audio: Vec<AudioTrack>,
}

impl MediaProbe {
    pub fn decode(payload: &[u8]) -> Option<Self> {
        let mut fields = Reader::new(payload);
        let has_video = fields.u8() != 0;
        let count = fields.i32();
        let mut audio = Vec::new();
        for _ in 0..count {
            let index = fields.i32();
            let has_name = fields.u8() != 0;
            let name = String::from_utf8_lossy(fields.str()).into_owned();
            let has_language = fields.u8() != 0;
            let language = String::from_utf8_lossy(fields.str()).into_owned();
            let codec = String::from_utf8_lossy(fields.str()).into_owned();
            if !fields.ok() {
                return None;
            }
            audio.push(AudioTrack {
                index,
                has_name,
                has_language,
                name,
                language,
                codec,
            });
        }
        fields.ok().then_some(Self { has_video, audio })
    }
}
