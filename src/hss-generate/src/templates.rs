use crate::lua_code::lines_to_run;
use crate::scratch::on_one_line;
use crate::{
    DEFAULT_LUA_TIMEOUT, Inputs, LuaHelper, MAX_LUA_TIMEOUT, MIN_LUA_TIMEOUT, generated_line,
    source_document, templates_code,
};
use hikari_automation::karaoke_templates::{
    LUA_TIMEOUT_MS_KEY, MODE_KARAOK, MODE_KEY, format_timeout_seconds, is_lua_failure,
    too_many_lines_template,
};
use hikari_automation::{
    BUILTIN_KARAOKE_TEMPLATER, KaraokePreviewRunner, RunOutcome, ServiceHandler, ServiceReply,
    TemplaterRun, line_of_macro, macro_line_of, macro_snapshot_of, measure_service_handler,
    read_karaoke_report,
};
use hikari_document::Selection;
use hikari_hss::{
    CompileError, GeneratedAssLine, GeneratorContext, GeneratorFailure, HssBlock, HssId,
    KaraokeBlock, KaraokeBlockSubtitleExt, MadePlace, TemplateBlock, TemplaterKind,
};
use hikari_lua_protocol::{
    HostService, HostServiceReply, HostServiceRequest, MacroInfoLine, MacroResult, MacroSnapshot,
    MacroStyleLine, MadeAt,
};
use hikari_subtitle::{LineId, StyleRecord};
use std::collections::BTreeMap;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const STOP_CHECK: Duration = Duration::from_millis(50);
const TIMEOUT_KILL_GRACE: Duration = Duration::from_millis(500);

type Failed = (HssId, GeneratorFailure);
type TemplateLines = BTreeMap<HssId, Vec<GeneratedAssLine>>;

#[derive(Default)]
struct OneRun(OnceLock<Result<Option<TemplateLines>, CompileError>>);

struct Run<'a> {
    templates: &'a [&'a TemplateBlock],
    karaoke: &'a [&'a KaraokeBlock],
    snapshot: MacroSnapshot,
    template_of_line: Vec<usize>,
    karaoke_of_line: Vec<(usize, Option<&'static str>)>,
}

/// The templates' lines of one karaoke block. They run once, over all the file's karaoke. `None`
/// when this version lacks a templater that the file asks for.
pub(crate) fn lines(
    templates: &[&TemplateBlock],
    karaoke: &KaraokeBlock,
    ctx: &GeneratorContext<'_>,
    inputs: &Inputs,
) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
    let run = ctx.run.shared::<OneRun>();
    let made = run.0.get_or_init(|| {
        let sung = ctx.blocks.iter().filter_map(|block| match block {
            HssBlock::Karaoke(karaoke) if !karaoke.comment => Some(karaoke),
            _ => None,
        });
        run_all(templates, &sung.collect::<Vec<_>>(), ctx, inputs)
    });
    let of_block = |made: &TemplateLines| made.get(&karaoke.id).cloned().unwrap_or_default();
    match made {
        Ok(made) => Ok(made.as_ref().map(of_block)),
        Err(error) => Err(error.clone()),
    }
}

/// Runs the templates over all the karaoke, in one Lua state for each templater.
fn run_all(
    templates: &[&TemplateBlock],
    karaoke: &[&KaraokeBlock],
    ctx: &GeneratorContext<'_>,
    inputs: &Inputs,
) -> Result<Option<TemplateLines>, CompileError> {
    let Some(helper) = &inputs.services.templater else {
        return Ok(None);
    };
    let is_missing = |t: &&TemplateBlock| t.templater == TemplaterKind::Ox539;
    if templates.iter().any(is_missing) {
        return Ok(None);
    }
    let failed = |(block, failure)| CompileError::Generator {
        block,
        source: karaoke[0].id.clone(),
        failure,
    };
    may_run(templates, karaoke, inputs).map_err(failed)?;

    let empty = |k: &&KaraokeBlock| (k.id.clone(), Vec::new());
    let mut out: TemplateLines = karaoke.iter().map(empty).collect();
    let mut left = templates.to_vec();
    let timeout = inputs
        .lua_timeout
        .unwrap_or(DEFAULT_LUA_TIMEOUT)
        .clamp(MIN_LUA_TIMEOUT, MAX_LUA_TIMEOUT);
    while let Some(templater) = left.first().map(|t| t.templater) {
        let own: Vec<&TemplateBlock> = left.extract_if(.., |t| t.templater == templater).collect();
        let run = Run::new(&own, karaoke, templater, timeout, ctx)?;
        let result = run.result(helper, inputs, timeout).map_err(failed)?;
        run.take(&result, ctx, &mut out);
    }
    Ok(Some(out))
}

fn may_run(
    templates: &[&TemplateBlock],
    karaoke: &[&KaraokeBlock],
    inputs: &Inputs,
) -> Result<(), Failed> {
    for native in templates {
        if native.templater == TemplaterKind::Hikari && templates_code(&[native], karaoke).is_some()
        {
            let message = GeneratorFailure::Script(
                "templater: hikari is Lua-free and does not allow !expressions! or code blocks; use $variables only or switch to templater: karaok or aegisub"
                    .to_owned(),
            );
            return Err((native.id.clone(), message));
        }
    }
    match templates_code(templates, karaoke) {
        Some(code) if !inputs.lua.allows(&code) => {
            let asking = templates
                .iter()
                .find(|t| templates_code(&[t], karaoke).is_some())
                .unwrap_or(&templates[0]);
            Err((asking.id.clone(), GeneratorFailure::LuaNotAllowed))
        }
        _ => Ok(()),
    }
}

impl<'a> Run<'a> {
    fn new(
        templates: &'a [&'a TemplateBlock],
        karaoke: &'a [&'a KaraokeBlock],
        templater: TemplaterKind,
        timeout: Duration,
        ctx: &GeneratorContext<'_>,
    ) -> Result<Self, CompileError> {
        let file = source_document([], ctx)?;
        let mut snapshot = macro_snapshot_of(&file, &Selection::default());
        snapshot.info.push(MacroInfoLine {
            key: LUA_TIMEOUT_MS_KEY.to_owned(),
            value: timeout.as_millis().max(1).to_string(),
        });
        if templater != TemplaterKind::Aegisub {
            snapshot.info.push(MacroInfoLine {
                key: MODE_KEY.to_owned(),
                value: MODE_KARAOK.to_owned(),
            });
        }
        let mut lines = Vec::new();
        let mut template_of_line = Vec::new();
        for (at, template) in templates.iter().enumerate() {
            let seed = ctx.block_seed(template.seed.as_ref());
            for line in lines_to_run(template) {
                lines.push(line);
                template_of_line.push(at);
                snapshot
                    .random_seeds
                    .push(format!("{seed}\0{}", template.id));
            }
        }
        let mut karaoke_of_line = Vec::new();
        for (at, block) in karaoke.iter().enumerate() {
            let kanji = (!block.kanji.is_empty()).then_some("kanji");
            let parts = [None].into_iter().chain(kanji.map(Some));
            let parts = parts.chain([Some("translation")]);
            for (line, part) in block.template_subtitle_sources().into_iter().zip(parts) {
                lines.push(line);
                karaoke_of_line.push((at, part));
                snapshot.random_seeds.push(block.id.to_string());
            }
        }
        for (at, line) in lines.iter_mut().enumerate() {
            line.id = LineId(at as u64 + 1);
        }
        snapshot.dialogues = lines.iter().map(macro_line_of).collect();
        Ok(Self {
            templates,
            karaoke,
            snapshot,
            template_of_line,
            karaoke_of_line,
        })
    }

    fn result(
        &self,
        helper: &LuaHelper,
        inputs: &Inputs,
        timeout: Duration,
    ) -> Result<MacroResult, Failed> {
        let fail = |failure| (self.templates[0].id.clone(), failure);
        let run = self.run(helper, inputs, timeout).map_err(fail)?;
        let result = match (run.outcome, run.result) {
            (RunOutcome::Ok, Some(result)) => result,
            (RunOutcome::Cancelled | RunOutcome::ForceStopped, _) => {
                return Err(fail(GeneratorFailure::Stopped));
            }
            _ => {
                return Err(match too_many_lines_template(&run.message) {
                    Some(line) => {
                        let too_many = GeneratorFailure::Tool("hss-failure-too-many-lines");
                        (self.template_at(line).id.clone(), too_many)
                    }
                    None => fail(GeneratorFailure::Script(run.message)),
                });
            }
        };
        let report = read_karaoke_report(&result.report).unwrap_or_default();
        for issue in report.issues {
            if is_lua_failure(&issue.message) {
                let script = GeneratorFailure::Script(issue.message);
                return Err((self.template_at(issue.line).id.clone(), script));
            }
        }
        Ok(result)
    }

    fn template_at(&self, line: i32) -> &TemplateBlock {
        let line = usize::try_from(line - 1).unwrap_or_default();
        let at = self.template_of_line.get(line).copied().unwrap_or_default();
        self.templates[at]
    }

    fn run(
        &self,
        helper: &LuaHelper,
        inputs: &Inputs,
        timeout: Duration,
    ) -> Result<TemplaterRun, GeneratorFailure> {
        let runner = KaraokePreviewRunner::new(&helper.path, &helper.include);
        runner.set_service_handler(services(inputs));
        let (done, finished) = channel();
        let snapshot = self.snapshot.clone();
        runner.apply(
            false,
            snapshot,
            Box::new(move |run| {
                let _ = done.send(run);
            }),
        );
        runner.set_script(BUILTIN_KARAOKE_TEMPLATER);
        let hard_deadline = Instant::now()
            .checked_add(timeout)
            .and_then(|t| t.checked_add(TIMEOUT_KILL_GRACE));
        loop {
            let wait = match hard_deadline {
                Some(deadline) => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        drop(runner);
                        return Err(GeneratorFailure::Script(format!(
                            "Lua template execution timed out after {}",
                            format_timeout_seconds(timeout)
                        )));
                    }
                    STOP_CHECK.min(remaining)
                }
                None => STOP_CHECK,
            };
            match finished.recv_timeout(wait) {
                Ok(run) => return Ok(run),
                Err(RecvTimeoutError::Timeout) if !inputs.stop.is_stopped() => {}
                Err(_) => return Err(GeneratorFailure::Stopped),
            }
        }
    }

    fn place(&self, made_at: &MadeAt, part: Option<&str>) -> Option<MadePlace> {
        let line = usize::try_from(made_at.template - 1).ok()?;
        let template = self.templates[*self.template_of_line.get(line)?];
        let mut place = MadePlace::new(template.id.clone());
        if let Some(part) = part {
            place = place.word(part);
        }
        for (word, number) in &made_at.parts {
            place = place.number(word, usize::try_from(*number).unwrap_or_default());
        }
        Some(match &made_at.unit {
            Some(unit) => place.unit(unit.clone()),
            None => place,
        })
    }

    fn take(&self, result: &MacroResult, ctx: &GeneratorContext<'_>, out: &mut TemplateLines) {
        let mut source = (0, None);
        let mut made: Vec<GeneratedAssLine> = Vec::new();
        for line in result.dialogues.iter().filter(|line| line.id == 0) {
            let from = line.generated_from as usize;
            if let Some(&at) = from
                .checked_sub(1 + self.template_of_line.len())
                .and_then(|at| self.karaoke_of_line.get(at))
            {
                source = at;
            }
            let place = line.made_at.as_ref();
            let line = GeneratedAssLine {
                place: place.and_then(|made_at| self.place(made_at, source.1)),
                ..generated_line(&line_of_macro(line))
            };
            made.push(line.clone());
            let lines = out.entry(self.karaoke[source.0].id.clone());
            lines.or_default().push(line);
        }
        let is_new = |style: &&MacroStyleLine| !self.snapshot.styles.contains(style);
        for style in result.styles.iter().filter(is_new) {
            let Some(name) = style.fields.first() else {
                continue;
            };
            let name = on_one_line(name, " ");
            let used = made
                .iter()
                .any(|line| line.style == name || line.text.contains(&format!("\\r{name}")));
            if used {
                ctx.run.add_style(StyleRecord {
                    name: name.into_bytes(),
                    fields: style
                        .fields
                        .iter()
                        .map(|field| on_one_line(field, " ").into_bytes())
                        .collect(),
                    edited: true,
                    inserted: true,
                    ..StyleRecord::default()
                });
            }
        }
    }
}

fn services(inputs: &Inputs) -> ServiceHandler {
    let own = &inputs.services;
    let measure = measure_service_handler(own.text.clone(), own.glyphs.clone());
    let times = inputs.frame_times.clone();
    let size = inputs.video_size;
    Arc::new(move |request: HostServiceRequest, reply: ServiceReply| {
        let asked = request.integers.first().copied().unwrap_or_default();
        let integers = match (request.service, &times, size) {
            (HostService::FrameFromMs, Some(times), _) => vec![times.frame_from_ms(asked)],
            (HostService::MsFromFrame, Some(times), _) => vec![times.ms_from_frame(asked)],
            (HostService::FrameTimes, Some(times), _) => times.as_numbers().collect(),
            (HostService::VideoSize, _, Some((width, height))) => {
                vec![width.into(), height.into(), width.into(), height.into()]
            }
            _ => return measure(request, reply),
        };
        reply(HostServiceReply {
            integers,
            ..HostServiceReply::ok()
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Generators, LuaPermission, Services, lua_codes};
    use hikari_hss::{CompileOptions, HssDocument, TemplateKind, compile_to_ass, parse_hss};

    fn file(actor: &str, templater: &str, body: &str) -> HssDocument {
        let text = format!(
            "HikariSub Source 1\nseed: a2b3c4d5\nplayres: 1280 720\n\n[style Romaji]\nfont: 40 Arial\n\n\
             [karaoke k7d4n2ce] 0:01 0:03\nstyle: Romaji\n{actor}~ 0 hi\n\n\
             [template t5k2m7qa]\ntemplater: {templater}\nclass: syl\nstyle: Romaji\nbody:\n  {body}\n"
        );
        parse_hss(text.as_bytes()).document
    }

    fn refused(file: &HssDocument, lua: LuaPermission) -> Option<GeneratorFailure> {
        let generators = Generators {
            inputs: Inputs {
                lua,
                services: Services {
                    templater: Some(LuaHelper {
                        path: "/nonexistent/hikari-lua-helper".into(),
                        include: String::new(),
                    }),
                    ..Services::default()
                },
                ..Inputs::default()
            },
        };
        match compile_to_ass(file, None, &generators, &CompileOptions::default()) {
            Err(CompileError::Generator { failure, .. }) => Some(failure),
            _ => None,
        }
    }

    #[test]
    fn the_helper_works_out_the_frame_times_the_host_has() {
        use hikari_automation::{AegisubFrameTimes, Timecodes};
        use hikari_motion_data::FrameTimes;

        let starts = (0..100).map(|frame| frame * 1001 / 24).collect();
        for host in [
            FrameTimes::from_fps(24.0),
            FrameTimes::from_frame_starts(starts),
        ] {
            let host = host.expect("frame times");
            let numbers: Vec<i64> = host.as_numbers().collect();
            let helper = AegisubFrameTimes::from_timecodes(Timecodes {
                numerator: numbers[0],
                last: numbers[1],
                starts_ms: numbers[2..].to_vec(),
            });
            for ms in [-90, 0, 1000, 60_000] {
                assert_eq!(helper.frame_from_ms(ms), host.frame_from_ms(ms), "{ms} ms");
            }
            for frame in [-2, 0, 50, 1500] {
                assert_eq!(
                    helper.ms_from_frame(frame),
                    host.ms_from_frame(frame),
                    "frame {frame}"
                );
            }
        }
    }

    #[test]
    fn only_the_lua_the_user_allowed_reaches_the_helper() {
        let approved = file("", "aegisub", "{\\frz!syl.i!}");
        let only = |file: &HssDocument| LuaPermission::Only(Arc::new(lua_codes(&file.blocks)));
        let started = |failure: Option<GeneratorFailure>| {
            matches!(failure, Some(GeneratorFailure::Script(_)))
        };
        let not_allowed = Some(GeneratorFailure::LuaNotAllowed);

        assert_eq!(refused(&approved, LuaPermission::Denied), not_allowed);
        assert!(started(refused(&approved, only(&approved))));

        let changed = file("", "aegisub", "{\\frz!syl.i + 1!}");
        assert_eq!(refused(&changed, only(&approved)), not_allowed);
        let filled_in = file("actor: !os.time()!\n", "aegisub", "{\\an5}$actor");
        assert_eq!(refused(&filled_in, LuaPermission::Denied), not_allowed);
        let plain = file("", "aegisub", "{\\an5}");
        assert!(started(refused(&plain, LuaPermission::Denied)));
        let named = |actor| file(actor, "aegisub", "{\\frz!fx(\"$Actor\")!}");
        let with_name = named("actor: Mai\n");
        assert!(started(refused(&with_name, only(&with_name))));
        let other_name = named("actor: Yui\n");
        assert_eq!(refused(&other_name, only(&with_name)), not_allowed);
        let code = |body| {
            let mut file = file("", "aegisub", "{\\an5}");
            let template = file.blocks.iter().find_map(|block| match block {
                HssBlock::Template(template) => Some(template.clone()),
                _ => None,
            });
            file.blocks.push(HssBlock::Template(TemplateBlock {
                id: HssId::parse("t5k2m7qb").unwrap(),
                kind: TemplateKind::Code,
                body,
                ..template.unwrap()
            }));
            file
        };
        let one_line = code(vec!["-- a = 1".to_owned()]);
        assert!(started(refused(&one_line, only(&one_line))));
        let two_lines = code(vec!["--".to_owned(), "a = 1".to_owned()]);
        assert_eq!(refused(&two_lines, only(&one_line)), not_allowed);
        let native = file("", "hikari", "{\\frz!syl.i!}");
        assert!(matches!(
            refused(&native, LuaPermission::Allowed),
            Some(GeneratorFailure::Script(msg)) if msg.contains("Lua-free")
        ));
    }
}
