use std::cell::RefCell;
use std::sync::Arc;

use hikari_api::{AlignHost, AlignRequest, AlignResult, KaraokeHost};
use hikari_audio_core::{
    DisplayAudio, Hyphenation, KaraokeCharClass, ReadingAnalyzer, ReadingWord,
};
use hikari_automation::SharedLuaTrust;
use hikari_seams::MorphAnalyzer;

use super::slow::{Done, SlowWork, Wanted};

type Readings = Box<dyn Fn(&[u16]) -> Vec<ReadingWord>>;

pub(super) struct KaraokePort<'a> {
    readings: Option<Readings>,
    audio: Option<Arc<DisplayAudio>>,
    lua_trust: SharedLuaTrust,
    slow: &'a RefCell<SlowWork>,
}

impl<'a> KaraokePort<'a> {
    pub(super) fn new(
        analyzer: Option<Arc<dyn MorphAnalyzer>>,
        audio: Option<Arc<DisplayAudio>>,
        lua_trust: SharedLuaTrust,
        slow: &'a RefCell<SlowWork>,
    ) -> Self {
        Self {
            readings: analyzer.map(|analyzer| {
                Box::new(move |text: &[u16]| words(analyzer.as_ref(), text)) as Readings
            }),
            audio,
            lua_trust,
            slow,
        }
    }
}

fn words(analyzer: &dyn MorphAnalyzer, text: &[u16]) -> Vec<ReadingWord> {
    let mut tokens = Vec::new();
    analyzer.tokenize(&String::from_utf16_lossy(text), &mut tokens);
    tokens
        .into_iter()
        .map(|token| ReadingWord {
            surface: token.surface.encode_utf16().collect(),
            reading: token.reading.encode_utf16().collect(),
        })
        .collect()
}

impl KaraokeHost for KaraokePort<'_> {
    fn classes(&self) -> KaraokeCharClass {
        KaraokeCharClass::unicode()
    }

    fn hyphenation(&self) -> Option<&Hyphenation> {
        Some(Hyphenation::english())
    }

    fn readings(&self) -> Option<ReadingAnalyzer<'_>> {
        self.readings
            .as_ref()
            .map(|readings| readings.as_ref() as ReadingAnalyzer<'_>)
    }

    fn onsets(&mut self) -> Option<Vec<i32>> {
        let audio = self
            .audio
            .clone()
            .filter(|audio| audio.finished() && audio.sample_rate() > 0)?;
        match self.slow.borrow_mut().ask(Wanted::Onsets(audio))? {
            Done::Onsets(onsets) => onsets,
            _ => None,
        }
    }

    fn lua_trust(&self) -> SharedLuaTrust {
        self.lua_trust.clone()
    }

    fn align(&mut self, request: &AlignRequest) -> AlignResult {
        let wanted = Wanted::Align {
            request: request.clone(),
            audio: self.audio.clone(),
        };
        match self.slow.borrow_mut().ask(wanted) {
            Some(Done::Align(result)) => result,
            _ => AlignResult::default(),
        }
    }
}

pub(super) struct AlignPort<'a> {
    audio: Option<Arc<DisplayAudio>>,
    slow: &'a RefCell<SlowWork>,
}

impl<'a> AlignPort<'a> {
    pub(super) fn new(audio: Option<Arc<DisplayAudio>>, slow: &'a RefCell<SlowWork>) -> Self {
        Self { audio, slow }
    }
}

impl AlignHost for AlignPort<'_> {
    fn available_programs(&self) -> Vec<String> {
        let mut found = Vec::new();
        for name in ["whisperx", "mfa"] {
            if hikari_agent_catalog::program_on_path(name).is_some() {
                found.push(name.to_owned());
            }
        }
        found
    }

    fn align(&mut self, request: &AlignRequest) -> AlignResult {
        let wanted = Wanted::Align {
            request: request.clone(),
            audio: self.audio.clone(),
        };
        match self.slow.borrow_mut().ask(wanted) {
            Some(Done::Align(result)) => result,
            _ => AlignResult::default(),
        }
    }
}
