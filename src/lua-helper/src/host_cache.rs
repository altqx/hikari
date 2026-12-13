use hikari_automation::extents_cache::{ExtentsCache, ExtentsCacheResult, TextMeasurePort};
use hikari_automation::frame_times::{AegisubFrameTimes, Timecodes};
use hikari_helper_framing::Outcome;
use hikari_lua_protocol::{HostService, HostServiceReply, HostServiceRequest};
use hikari_seams::TextExtents;

pub(crate) type AskHost<'a> =
    &'a mut dyn FnMut(HostServiceRequest) -> Result<Option<HostServiceReply>, Outcome>;
pub(crate) type AskExtents<'a> =
    &'a mut dyn FnMut(&[String], &str) -> Result<Option<TextExtents>, Outcome>;

fn measure_request(
    service: HostService,
    texts: Vec<String>,
    style: &[String],
) -> HostServiceRequest {
    HostServiceRequest {
        service,
        strings: texts,
        style: style.to_vec(),
        ..HostServiceRequest::default()
    }
}

fn extents_at(numbers: &[f64], index: usize) -> TextExtents {
    TextExtents {
        width: numbers[index * 4],
        height: numbers[index * 4 + 1],
        descent: numbers[index * 4 + 2],
        ext_lead: numbers[index * 4 + 3],
    }
}

pub(crate) struct HostTextMeasure<'a> {
    ask: AskHost<'a>,
    batch_unavailable: bool,
    pub(crate) failure: Option<Outcome>,
}

impl<'a> HostTextMeasure<'a> {
    pub(crate) fn new(ask: AskHost<'a>) -> Self {
        Self {
            ask,
            batch_unavailable: false,
            failure: None,
        }
    }
}

impl TextMeasurePort for HostTextMeasure<'_> {
    fn measure(&mut self, style: &[String], text: &str) -> Option<TextExtents> {
        if text.is_empty() {
            return Some(TextExtents::default());
        }
        match (self.ask)(measure_request(
            HostService::TextExtents,
            vec![text.to_owned()],
            style,
        )) {
            Ok(Some(reply)) if reply.numbers.len() == 4 => Some(extents_at(&reply.numbers, 0)),
            Ok(_) => None,
            Err(outcome) => {
                self.failure = Some(outcome);
                None
            }
        }
    }

    fn measure_many(&mut self, style: &[String], texts: &[String]) -> Vec<Option<TextExtents>> {
        let asked: Vec<String> = texts.iter().filter(|t| !t.is_empty()).cloned().collect();
        if self.batch_unavailable || asked.is_empty() {
            return texts.iter().map(|t| self.measure(style, t)).collect();
        }
        let reply = match (self.ask)(measure_request(
            HostService::TextExtentsMany,
            asked.clone(),
            style,
        )) {
            Ok(Some(reply)) => reply,
            Ok(None) => {
                self.batch_unavailable = true;
                return texts.iter().map(|t| self.measure(style, t)).collect();
            }
            Err(outcome) => {
                self.failure = Some(outcome);
                return vec![None; texts.len()];
            }
        };
        if reply.integers.len() != asked.len() || reply.numbers.len() != asked.len() * 4 {
            self.failure = Some(Outcome::InvalidInput);
            return vec![None; texts.len()];
        }
        let mut out = Vec::with_capacity(texts.len());
        let mut next = 0;
        for text in texts {
            if text.is_empty() {
                out.push(Some(TextExtents::default()));
                continue;
            }
            let item = if reply.integers[next] != 0 {
                Some(extents_at(&reply.numbers, next))
            } else {
                None
            };
            out.push(item);
            next += 1;
        }
        out
    }
}

#[derive(Default)]
pub(crate) struct RunCacheState {
    frame_times: Option<Option<AegisubFrameTimes>>,
    extents_map:
        std::collections::HashMap<String, std::collections::HashMap<String, Option<TextExtents>>>,
    batch_unavailable: bool,
    style_key_scratch: String,
    last_style_key: String,
    style_fields_scratch: Vec<String>,
}

impl RunCacheState {
    pub(crate) fn clear(&mut self) {
        self.frame_times = None;
        self.extents_map.clear();
        self.batch_unavailable = false;
        self.last_style_key.clear();
        self.style_fields_scratch.clear();
    }

    pub(crate) fn frame_times(
        &mut self,
        ask: AskHost<'_>,
    ) -> Result<&Option<AegisubFrameTimes>, Outcome> {
        if self.frame_times.is_none() {
            let reply = ask(HostServiceRequest {
                service: HostService::FrameTimes,
                ..HostServiceRequest::default()
            })?;
            let parsed = match reply {
                None => None,
                Some(reply) => {
                    if reply.integers.len() < 3 || reply.integers[0] <= 0 {
                        return Err(Outcome::InvalidInput);
                    }
                    let tc = Timecodes {
                        numerator: reply.integers[0],
                        last: reply.integers[1],
                        starts_ms: reply.integers[2..].to_vec(),
                    };
                    Some(AegisubFrameTimes::from_timecodes(tc))
                }
            };
            self.frame_times = Some(parsed);
        }
        Ok(self.frame_times.as_ref().expect("populated above"))
    }

    pub(crate) fn measure_with_scratch(
        &mut self,
        build_key: impl FnOnce(&mut String),
        build_fields: impl FnOnce(&mut Vec<String>),
        text: &str,
        ask_single: AskExtents<'_>,
    ) -> Result<Option<TextExtents>, Outcome> {
        self.style_key_scratch.clear();
        build_key(&mut self.style_key_scratch);
        if let Some(entries) = self.extents_map.get(self.style_key_scratch.as_str())
            && let Some(&cached) = entries.get(text)
        {
            return Ok(cached);
        }
        let result = if text.is_empty() {
            Some(TextExtents::default())
        } else {
            if self.last_style_key != self.style_key_scratch || self.style_fields_scratch.is_empty()
            {
                self.style_fields_scratch.clear();
                build_fields(&mut self.style_fields_scratch);
                self.last_style_key.clear();
                self.last_style_key.push_str(&self.style_key_scratch);
            }
            ask_single(&self.style_fields_scratch, text)?
        };
        let entries =
            if let Some(existing) = self.extents_map.get_mut(self.style_key_scratch.as_str()) {
                existing
            } else {
                self.extents_map
                    .entry(self.style_key_scratch.clone())
                    .or_default()
            };
        entries.insert(text.to_owned(), result);
        Ok(result)
    }

    pub(crate) fn measure(
        &mut self,
        style: &[String],
        text: &str,
        ask: AskHost<'_>,
    ) -> Result<Option<TextExtents>, Outcome> {
        self.style_key_scratch.clear();
        for (i, field) in style.iter().enumerate() {
            if i > 0 {
                self.style_key_scratch.push('\x1f');
            }
            self.style_key_scratch.push_str(field);
        }
        if let Some(entries) = self.extents_map.get(self.style_key_scratch.as_str())
            && let Some(&cached) = entries.get(text)
        {
            return Ok(cached);
        }
        let mut port = HostTextMeasure::new(ask);
        port.batch_unavailable = self.batch_unavailable;
        let result = port.measure(style, text);
        self.batch_unavailable = port.batch_unavailable;
        if let Some(failure) = port.failure {
            return Err(failure);
        }
        let entries =
            if let Some(existing) = self.extents_map.get_mut(self.style_key_scratch.as_str()) {
                existing
            } else {
                self.extents_map
                    .entry(self.style_key_scratch.clone())
                    .or_default()
            };
        entries.insert(text.to_owned(), result);
        Ok(result)
    }

    pub(crate) fn measure_layout_cached(
        &mut self,
        style: &[String],
        text: &str,
        ask: AskHost<'_>,
    ) -> Result<ExtentsCacheResult, Outcome> {
        self.style_key_scratch.clear();
        for (i, field) in style.iter().enumerate() {
            if i > 0 {
                self.style_key_scratch.push('\x1f');
            }
            self.style_key_scratch.push_str(field);
        }
        if let Some(entries) = self.extents_map.get(self.style_key_scratch.as_str())
            && let Some(&cached) = entries.get(text)
        {
            return Ok(ExtentsCacheResult {
                extents: cached,
                measured_now: false,
            });
        }
        let mut port = HostTextMeasure::new(ask);
        port.batch_unavailable = self.batch_unavailable;
        let result = port.measure(style, text);
        self.batch_unavailable = port.batch_unavailable;
        if let Some(failure) = port.failure {
            return Err(failure);
        }
        let entries =
            if let Some(existing) = self.extents_map.get_mut(self.style_key_scratch.as_str()) {
                existing
            } else {
                self.extents_map
                    .entry(self.style_key_scratch.clone())
                    .or_default()
            };
        entries.insert(text.to_owned(), result);
        Ok(ExtentsCacheResult {
            extents: result,
            measured_now: true,
        })
    }

    pub(crate) fn measure_many(
        &mut self,
        style: &[String],
        texts: &[String],
        ask: AskHost<'_>,
    ) -> Result<Vec<Option<TextExtents>>, Outcome> {
        let mut port = HostTextMeasure::new(ask);
        port.batch_unavailable = self.batch_unavailable;
        let style_key = style.join("\x1f");
        let entries = self.extents_map.entry(style_key).or_default();
        let mut misses = Vec::new();
        let mut missed = std::collections::HashSet::<&str>::new();
        for text in texts {
            if !entries.contains_key(text.as_str()) && missed.insert(text.as_str()) {
                misses.push(text.clone());
            }
        }
        if !misses.is_empty() {
            let mut cache = ExtentsCache::new(&mut port);
            let measured = cache.measure_many(style, &misses);
            self.batch_unavailable = port.batch_unavailable;
            if let Some(failure) = port.failure {
                return Err(failure);
            }
            for (text, res) in misses.into_iter().zip(measured) {
                entries.insert(text, res.extents);
            }
        }
        Ok(texts
            .iter()
            .map(|t| entries.get(t.as_str()).copied().flatten())
            .collect())
    }
}
