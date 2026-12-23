use crate::{Inputs, Made, generated_line, source_document};
use hikari_hss::{
    EffectBlock, ExtraItem, GeneratorContext, GeneratorFailure, HssBlock, MadePlace,
    format_hss_number,
};
use hikari_visual_tools::gradient_geometry::{MaskFrame, Point};
use hikari_visual_tools::tag_lerp::{self, Blend, Kind, Value};
use hikari_visual_tools::transform::Context;
use hikari_visual_tools::{
    GradientChange, GradientMaskShape as Shape, GradientMode as Mode, GradientProblem,
    GradientSource, GradientSpec, GradientTagStops, gradient_change, gradient_changes,
    gradient_is_between_lines, gradient_problem_id, gradient_shares_a_block, gradient_tags,
    start_ms,
};
use std::ops::RangeInclusive;

const MODES: [(&str, Mode); 7] = [
    ("rect", Mode::Rect),
    ("rotated", Mode::Rotated),
    ("skew", Mode::Skew),
    ("clip-edge", Mode::ClipEdge),
    ("wedge", Mode::Wedge),
    ("by-char", Mode::ByChar),
    ("by-line", Mode::ByLine),
];

const SHAPES: [(&str, Shape); 5] = [
    ("wedge", Shape::Wedge),
    ("box", Shape::Box),
    ("ring", Shape::Ring),
    ("star", Shape::Star),
    ("vignette", Shape::Vignette),
];

const BLENDS: [(&str, Blend); 2] = [("rgb", Blend::Rgb), ("hsl", Blend::Hsl)];

type Field = fn(&mut GradientSpec) -> &mut f64;

/// The settings that are one number, with what the tool allows.
const NUMBERS: [(&str, Field, RangeInclusive<f64>); 8] = [
    ("skew", |spec| &mut spec.skew, -85.0..=85.0),
    ("strip", |spec| &mut spec.strip, 0.5..=4096.0),
    ("overlap", |spec| &mut spec.overlap, 0.0..=4096.0),
    ("accel", |spec| &mut spec.accel, 0.01..=100.0),
    ("spacing", |spec| &mut spec.spacing, 1.0..=4096.0),
    ("thickness", |spec| &mut spec.thickness, 0.0..=1.0),
    ("centre", |spec| &mut spec.centre, 0.0..=1.0),
    ("hole", |spec| &mut spec.hole, 0.0..=1.0),
];

fn bad(key: &str) -> GeneratorFailure {
    GeneratorFailure::Field(key.to_owned())
}

fn numbers<const N: usize>(text: &str) -> Option<[f64; N]> {
    let numbers: Option<Vec<f64>> = text
        .split(' ')
        .map(|number| {
            number
                .parse()
                .ok()
                .filter(|number: &f64| number.is_finite())
        })
        .collect();
    numbers?.try_into().ok()
}

fn named<T: Copy>(names: &[(&str, T)], name: &str) -> Option<T> {
    let found = names.iter().find(|(known, _)| *known == name);
    found.map(|(_, value)| *value)
}

fn name_of<T: PartialEq>(names: &[(&'static str, T)], value: &T) -> &'static str {
    let found = names.iter().find(|(_, known)| known == value);
    found.map_or("", |(name, _)| name)
}

fn point(text: &str) -> Option<Point> {
    numbers(text).map(|[x, y]| Point { x, y })
}

fn mask(text: &str) -> Option<MaskFrame> {
    let at = |x, y| Point { x, y };
    if let Some([x1, y1, x2, y2]) = numbers(text) {
        return Some(MaskFrame {
            p1: at(x1, y1),
            p2: at(x2, y2),
            p3: at(x2, y2),
        });
    }
    numbers(text).map(|[x1, y1, x2, y2, x3, y3]| MaskFrame {
        p1: at(x1, y1),
        p2: at(x2, y2),
        p3: at(x3, y3),
    })
}

fn tag_value(kind: Kind, text: &str) -> Option<Value> {
    let hex = |digits: usize| {
        let hex = text.strip_prefix("&H")?;
        let is_whole = hex.len() == digits && hex.bytes().all(|byte| byte.is_ascii_hexdigit());
        is_whole
            .then(|| u32::from_str_radix(hex, 16).ok())
            .flatten()
    };
    let byte = |value: u32| f64::from(value & 0xFF);
    match kind {
        Kind::Colour => hex(8).map(|v| Value::colour(byte(v >> 16), byte(v >> 8), byte(v))),
        Kind::Alpha => hex(2).map(|v| Value::scalar(byte(v))),
        _ => numbers(text).map(|[number]| Value::scalar(number)),
    }
}

fn tag_text(kind: Kind, value: Value) -> String {
    let byte = |value: f64| value.round().clamp(0.0, 255.0) as u8;
    let [first, second, third, _] = value.v;
    match kind {
        Kind::Colour => format!(
            "&H00{:02X}{:02X}{:02X}",
            byte(first),
            byte(second),
            byte(third)
        ),
        Kind::Alpha => format!("&H{:02X}", byte(first)),
        _ => number_text(first),
    }
}

fn kind_of(key: &str) -> Option<Kind> {
    let is_offered = gradient_tags().iter().any(|tag| tag.key == key);
    is_offered
        .then(|| tag_lerp::tag_spec(key))?
        .map(|tag| tag.kind)
}

fn tag_stops(text: &str) -> Option<GradientTagStops> {
    let mut parts = text.split(' ');
    let (key, from, to) = (parts.next()?, parts.next()?, parts.next()?);
    let kind = kind_of(key).filter(|_| parts.next().is_none())?;
    Some(GradientTagStops {
        key: key.to_owned(),
        from: tag_value(kind, from)?,
        to: tag_value(kind, to)?,
    })
}

/// The gradient tool's settings in an `[effect]` block.
pub fn gradient_spec(effect: &EffectBlock) -> Result<GradientSpec, GeneratorFailure> {
    read_items(&effect.items, effect.sources.len())
}

fn read_items(items: &[ExtraItem], sources: usize) -> Result<GradientSpec, GeneratorFailure> {
    let mut spec = GradientSpec {
        merge: false,
        measured: false,
        ..GradientSpec::default()
    };
    for item in items {
        let (key, text) = match item {
            ExtraItem::Field { key, value, .. } => (key, value.as_deref().unwrap_or_default()),
            ExtraItem::Flag { key, .. } => {
                match key.as_str() {
                    "merge" => spec.merge = true,
                    "measured" => spec.measured = true,
                    _ => {}
                }
                continue;
            }
        };
        let read = match key.as_str() {
            "mode" => named(&MODES, text).map(|mode| spec.mode = mode),
            "shape" => named(&SHAPES, text).map(|shape| spec.shape = shape),
            "blend" => named(&BLENDS, text).map(|blend| spec.blend = blend),
            "from" => point(text).map(|at| spec.start = at),
            "to" => point(text).map(|at| spec.end = at),
            "mask" => mask(text).map(|frame| spec.mask = frame),
            "tag" => tag_stops(text)
                .filter(|stops| spec.tags.iter().all(|known| known.key != stops.key))
                .map(|stops| spec.tags.push(stops)),
            "spikes" => text
                .parse()
                .ok()
                .filter(|spikes| (3..=360).contains(spikes))
                .map(|spikes| spec.spikes = spikes),
            key => match NUMBERS.iter().find(|(name, ..)| *name == key) {
                Some((_, field, allowed)) => numbers(text)
                    .filter(|[number]| allowed.contains(number))
                    .map(|[number]| *field(&mut spec) = number),
                None => Some(()),
            },
        };
        read.ok_or_else(|| bad(key))?;
    }
    spec.picked_lines = sources > 1;
    spec.picked_lines = gradient_is_between_lines(&spec);
    Ok(spec)
}

fn number_text(number: f64) -> String {
    format_hss_number((number * 1000.0).round() / 1000.0)
}

fn points_text(points: &[Point]) -> String {
    let numbers = points.iter().flat_map(|point| [point.x, point.y]);
    numbers.map(number_text).collect::<Vec<_>>().join(" ")
}

/// Whether the gradient's mode reads a setting.
fn reads(spec: &GradientSpec, key: &str) -> bool {
    let is_linear = matches!(spec.mode, Mode::Rect | Mode::Rotated | Mode::Skew);
    let is_strips = is_linear || spec.mode == Mode::ClipEdge;
    let is_mask = spec.mode == Mode::Wedge;
    match key {
        "tag" => !is_mask && !gradient_is_between_lines(spec),
        "from" | "to" | "overlap" => is_linear,
        "skew" => spec.mode == Mode::Skew,
        "strip" | "merge" => is_strips,
        "accel" | "blend" => !is_mask,
        "measured" => spec.mode == Mode::ByChar,
        "shape" | "mask" => is_mask,
        "spacing" => is_mask && spec.shape != Shape::Star,
        "thickness" => is_mask && spec.shape == Shape::Wedge,
        "centre" | "spikes" => is_mask && spec.shape == Shape::Star,
        "hole" => is_mask && spec.shape == Shape::Vignette,
        _ => true,
    }
}

/// The settings its mode reads, without those at their defaults, in the order the format lists them.
fn fields(spec: &GradientSpec) -> Vec<(&'static str, Option<String>)> {
    let mut now = spec.clone();
    let mut initial = GradientSpec::default();
    let mut number = |key: &'static str| {
        let (_, field, _) = NUMBERS.iter().find(|(name, ..)| *name == key)?;
        let value = *field(&mut now);
        (value != *field(&mut initial)).then(|| (key, Some(number_text(value))))
    };
    let mut fields = vec![("mode", Some(name_of(&MODES, &spec.mode).to_owned()))];
    fields.extend(spec.tags.iter().filter_map(|stops| {
        let kind = kind_of(&stops.key)?;
        let [from, to] = [stops.from, stops.to].map(|value| tag_text(kind, value));
        Some(("tag", Some(format!("{} {from} {to}", stops.key))))
    }));
    fields.push(("from", Some(points_text(&[spec.start]))));
    fields.push(("to", Some(points_text(&[spec.end]))));
    fields.extend(
        ["skew", "strip", "overlap", "accel"]
            .map(&mut number)
            .into_iter()
            .flatten(),
    );
    if spec.blend != Blend::Rgb {
        fields.push(("blend", Some(name_of(&BLENDS, &spec.blend).to_owned())));
    }
    fields.extend(spec.merge.then_some(("merge", None)));
    fields.push(("shape", Some(name_of(&SHAPES, &spec.shape).to_owned())));
    let MaskFrame { p1, p2, p3 } = spec.mask;
    let has_corner = matches!(spec.shape, Shape::Wedge | Shape::Box);
    let corners = if has_corner {
        &[p1, p2, p3][..]
    } else {
        &[p1, p2]
    };
    fields.push(("mask", Some(points_text(corners))));
    fields.extend(
        ["spacing", "thickness", "centre", "hole"]
            .map(&mut number)
            .into_iter()
            .flatten(),
    );
    if spec.spikes != GradientSpec::default().spikes {
        fields.push(("spikes", Some(spec.spikes.to_string())));
    }
    fields.extend(spec.measured.then_some(("measured", None)));
    fields.retain(|(key, _)| reads(spec, key));
    fields
}

/// Gives the block these settings. Its comments stay on the settings they were written for.
pub fn write_gradient(effect: &mut EffectBlock, spec: &GradientSpec) {
    write_items(&mut effect.items, spec);
}

fn write_items(items: &mut Vec<ExtraItem>, spec: &GradientSpec) {
    let mut before = std::mem::take(items);
    for (key, value) in fields(spec) {
        let known = before.iter().position(|item| item.key() == key);
        let comments = match known.map(|at| before.remove(at)) {
            Some(ExtraItem::Field { comments, .. } | ExtraItem::Flag { comments, .. }) => comments,
            None => Vec::new(),
        };
        let key = key.to_owned();
        items.push(match value {
            Some(value) => ExtraItem::Field {
                key,
                value: Some(value),
                body: Vec::new(),
                comments,
            },
            None => ExtraItem::Flag { key, comments },
        });
    }
}

/// `spec` as the block or blocks of that many Lines hold it: only what its mode reads, numbers with
/// three decimals, whole colour values.
pub fn settled_gradient(spec: &GradientSpec, lines: usize) -> GradientSpec {
    let sources = if gradient_shares_a_block(spec) {
        lines
    } else {
        1
    };
    let mut items = Vec::new();
    write_items(&mut items, spec);
    read_items(&items, sources).unwrap_or_else(|_| spec.clone())
}

fn failure(problem: GradientProblem, spec: &GradientSpec) -> GeneratorFailure {
    match problem {
        GradientProblem::NoLength if reads(spec, "from") => {
            GeneratorFailure::Tool("hss-failure-gradient-points")
        }
        GradientProblem::NoLength if reads(spec, "mask") => bad("mask"),
        problem => GeneratorFailure::Tool(gradient_problem_id(problem)),
    }
}

pub(crate) fn lines(
    effect: &EffectBlock,
    source: &HssBlock,
    ctx: &GeneratorContext<'_>,
    inputs: &Inputs,
) -> Made {
    let HssBlock::Line(line) = source else {
        return Err(bad("source"));
    };
    let spec = gradient_spec(effect)?;
    let count = effect.sources.len();
    let index = effect.sources.iter().position(|id| *id == line.id);
    let index = index.ok_or_else(|| bad("source"))?;
    let is_between = gradient_is_between_lines(&spec);
    if is_between && index + 1 < count {
        return Ok(Some(Vec::new()));
    }
    let blocks = if is_between {
        let stop = |id| ctx.blocks.iter().find(|block| block.id() == Some(id));
        let stops: Option<Vec<_>> = effect.sources.iter().map(|id| stop(id).cloned()).collect();
        stops.ok_or_else(|| bad("source"))?
    } else {
        vec![source.clone()]
    };
    let document = source_document(blocks, ctx).map_err(|_| bad("source"))?;
    let measure = inputs.services.text.as_deref();
    let sources: Vec<GradientSource> = document
        .lines()
        .map(|line| {
            let at = Context::of_document(&document, start_ms(line), measure);
            GradientSource::read(&at, (**line).clone())
        })
        .collect();
    let last = sources.last().ok_or_else(|| bad("source"))?;
    let change = if is_between {
        gradient_changes(&spec, &sources, measure).map(|mut changes| changes.pop())
    } else {
        gradient_change(&spec, last, (index, count), measure).map(Some)
    };
    let change = change.map_err(|problem| failure(problem, &spec))?;
    let place = MadePlace::new(effect.id.clone());
    let millionths = |part: f64| (part * 1_000_000.0).round() as i64;
    let made = change.map(|change| {
        let lines = change.lines(&last.record);
        let places = match change {
            GradientChange::Strips(strips) => strips
                .iter()
                .map(|strip| (millionths(strip.from), millionths(strip.to)))
                .map(|(from, to)| place.clone().stretch("along", from, to))
                .collect(),
            GradientChange::Text(_) => vec![place],
        };
        let lines = lines.iter().map(generated_line).zip(places);
        lines.map(|(line, place)| line.at(place)).collect()
    });
    Ok(Some(made.unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Generators;
    use hikari_ass::load_ass;
    use hikari_document::{CommandRefusal, DocumentSession, SubtitleDocument};
    use hikari_hss::{
        CompileError, CompileOptions, HssDocument, NoopGeneratorProvider, compile_to_ass,
        encode_hss, parse_hss,
    };
    use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
    use hikari_subtitle::{Line, LineId};
    use hikari_visual_tools::{
        Gesture, GradientTool, Pointer, PointerButton, PointerKind, SourceGeometry, ValueEdit,
        VideoView, VisualHost, VisualTool,
    };
    use std::sync::Arc;

    struct HalfEm;

    impl TextMeasurePort for HalfEm {
        fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
            let narrow = text.matches('i').count() as f64 * 0.3;
            Some(TextExtents {
                width: (text.chars().count() as f64 * 0.5 - narrow) * style.font_size,
                height: style.font_size,
                descent: style.font_size * 0.2,
                ext_lead: 0.0,
            })
        }
    }

    struct Host {
        view: VideoView,
        session: DocumentSession,
        lines: Vec<LineId>,
        gesture: Option<Gesture>,
    }

    impl VisualHost for Host {
        fn view(&self) -> &VideoView {
            &self.view
        }

        fn session(&self) -> Option<&DocumentSession> {
            Some(&self.session)
        }

        fn active_line(&self) -> Option<LineId> {
            self.lines.first().copied()
        }

        fn batch_targets(&self) -> Vec<LineId> {
            self.lines.clone()
        }

        fn begin_gesture(
            &mut self,
            targets: Vec<LineId>,
            history: String,
        ) -> Result<(), CommandRefusal> {
            self.gesture = Some(Gesture::begin(&self.session, targets, history)?);
            Ok(())
        }

        fn gesture(&self) -> Option<&Gesture> {
            self.gesture.as_ref()
        }

        fn gesture_mut(&mut self) -> Option<&mut Gesture> {
            self.gesture.as_mut()
        }

        fn commit_gesture(&mut self) -> Result<(), CommandRefusal> {
            let gesture = self.gesture.take().ok_or(CommandRefusal::Invalid)?;
            gesture.commit(&mut self.session)
        }

        fn cancel_gesture(&mut self) {
            self.gesture = None;
        }

        fn measure_label(&self, _text: &str) -> (i32, i32) {
            (0, 0)
        }

        fn tool_changed(&mut self) {}

        fn text_measure(&self) -> Option<&dyn TextMeasurePort> {
            Some(&HalfEm)
        }
    }

    const CLIPPED: &str = "{\\pos(320,180)\\clip(100,100,300,200)\\1c&H0000FF&}Sign";
    const RECOLOURED: &str = "{\\pos(320,180)\\clip(100,100,300,200)\\1c&HFF0000&}Sign";
    const OUTLINED: &str = "{\\clip(m 100 100 l 300 100 300 200 100 200)}Sign";

    fn file(texts: &[&str]) -> HssDocument {
        let mut hss = "HikariSub Source 1\nseed: a2b3c4d5\nplayres: 640 360\n\n[style Default]\nfont: 40 Arial\n\n".to_owned();
        for (text, id) in texts.iter().zip(["aaaaaaaa", "bbbbbbbb", "cccccccc"]) {
            hss += &format!("@{id} 1 5\nstyle: Default\nactor: Hana\n> {text}\n\n");
        }
        parse_hss(hss.as_bytes()).document
    }

    fn compiled_lines(
        file: &HssDocument,
        generators: &dyn hikari_hss::GeneratorProvider,
    ) -> Result<SubtitleDocument, CompileError> {
        let compiled = compile_to_ass(file, None, generators, &CompileOptions::default())?;
        assert_eq!(compiled.not_run, []);
        let ass = load_ass(&compiled.ass_bytes);
        Ok(SubtitleDocument::new(ass.document))
    }

    fn generators() -> Generators {
        let mut generators = Generators::default();
        generators.inputs.services.text = Some(Arc::new(HalfEm));
        generators
    }

    /// The tool's own way in: what it is told, then a drag across the text, then Apply.
    fn applied_on_ass(
        file: &HssDocument,
        options: &[(&str, i32)],
        values: &[(&str, &str)],
    ) -> (GradientTool, Vec<Line>) {
        let document = compiled_lines(file, &NoopGeneratorProvider).unwrap();
        let before: Vec<LineId> = document.lines().map(|line| line.id).collect();
        let mut view = VideoView::default();
        view.set_client(640, 360, 0);
        view.set_script(640, 360);
        view.open(SourceGeometry {
            width: 640,
            height: 360,
            sar_num: 1,
            sar_den: 1,
        });
        let mut host = Host {
            view,
            session: DocumentSession::new(document, false),
            lines: before.clone(),
            gesture: None,
        };
        let mut tool = GradientTool::new();
        tool.selected(&mut host);
        for (name, value) in options {
            assert!(tool.set_option(name, *value, &mut host), "{name}");
        }
        for (name, value) in values {
            assert!(
                tool.set_value(name, value, &mut host, ValueEdit::Commit),
                "{name}"
            );
        }
        for (kind, x, y) in [
            (PointerKind::Press, 110, 120),
            (PointerKind::Move, 280, 170),
            (PointerKind::Release, 280, 170),
        ] {
            let pointer = Pointer {
                kind,
                x,
                y,
                button: PointerButton::Left,
                left_down: kind != PointerKind::Release,
                ..Pointer::default()
            };
            tool.pointer(&pointer, &mut host);
        }
        let mut used = GradientTool::new();
        std::mem::swap(&mut used, &mut tool);
        assert!(used.apply(&mut host), "{:?}", used.problem());
        let is_result = |line: &Line| !line.comment || !before.contains(&line.id);
        let lines = host.session.document().lines();
        let made = lines.map(|line| (**line).clone()).filter(is_result);
        (used, made.collect())
    }

    fn with_gradient(file: &HssDocument, spec: &GradientSpec, sources: usize) -> HssDocument {
        let mut block = "[effect e2a3b4c5] gradient\n".to_owned();
        for id in ["aaaaaaaa", "bbbbbbbb", "cccccccc"].iter().take(sources) {
            block += &format!("source: {id}\n");
        }
        let text = [encode_hss(file), b"\n".to_vec(), block.into_bytes()].concat();
        let mut file = parse_hss(&text).document;
        for block in &mut file.blocks {
            if let HssBlock::Effect(effect) = block {
                write_gradient(effect, spec);
                effect.meta.edited = true;
            }
        }
        let read = parse_hss(&encode_hss(&file));
        assert_eq!(
            read.diagnostics,
            [],
            "every setting is one the format knows"
        );
        read.document
    }

    #[test]
    fn a_block_makes_the_lines_the_tool_makes_on_an_ass() {
        type Case<'a> = (
            &'a [&'a str],
            &'a [(&'a str, i32)],
            &'a [(&'a str, &'a str)],
        );
        let cases: [Case<'_>; 13] = [
            (
                &[CLIPPED],
                &[("mode0", 1)],
                &[("strip", "7.5"), ("overlap", "1")],
            ),
            (
                &["Sign with iii"],
                &[("mode0", 1), ("merge", 0)],
                &[("strip", "20")],
            ),
            (
                &[CLIPPED],
                &[("mode1", 1), ("blend", 1)],
                &[("accel", "1.7"), ("to0", "12")],
            ),
            (
                &[CLIPPED],
                &[("mode2", 1), ("tag", 6)],
                &[("skew", "30"), ("to0", "80")],
            ),
            (&[OUTLINED], &[("mode3", 1)], &[("strip", "4")]),
            (
                &[CLIPPED],
                &[("mode4", 1)],
                &[("spacing", "9"), ("thickness", "0.4")],
            ),
            (&[CLIPPED], &[("mode4", 1), ("shape", 1)], &[]),
            (
                &[CLIPPED],
                &[("mode4", 1), ("shape", 2)],
                &[("spacing", "12")],
            ),
            (
                &[CLIPPED],
                &[("mode4", 1), ("shape", 3)],
                &[("spikes", "7"), ("centre", "0.2")],
            ),
            (
                &[CLIPPED],
                &[("mode4", 1), ("shape", 4)],
                &[("hole", "0.6")],
            ),
            (&["mimi {\\i1}Sign"], &[("mode5", 1)], &[("accel", "0.5")]),
            (&["mimi", "Sign"], &[("mode5", 1), ("steps", 1)], &[]),
            (
                &["one", "two", "three"],
                &[("mode6", 1), ("tag", 15)],
                &[("to0", "9.5")],
            ),
        ];
        for (texts, options, values) in cases {
            let file = file(texts);
            let (tool, on_ass) = applied_on_ass(&file, options, values);
            let spec = settled_gradient(tool.spec(), texts.len());
            let in_hss = with_gradient(&file, &spec, texts.len());
            let made = compiled_lines(&in_hss, &generators()).unwrap();
            let made: Vec<_> = made.lines().map(|line| generated_line(line)).collect();
            let expected: Vec<_> = on_ass.iter().map(generated_line).collect();
            assert!(!made.is_empty());
            let texts = |lines: &[hikari_hss::GeneratedAssLine]| -> Vec<_> {
                let shown = lines.iter().map(|line| {
                    let line = line.clone();
                    (line.text, line.comment, line.start, line.style, line.actor)
                });
                shown.collect()
            };
            assert_eq!(texts(&made), texts(&expected), "{options:?} {values:?}");
        }
    }

    #[test]
    fn lines_blended_into_each_other_give_one_row_of_strips_at_the_last() {
        let file = file(&[CLIPPED, RECOLOURED]);
        let (tool, on_ass) = applied_on_ass(&file, &[("mode0", 1), ("stops", 1)], &[]);
        let in_hss = with_gradient(&file, tool.spec(), 2);
        let made = compiled_lines(&in_hss, &generators()).unwrap();
        let texts = |lines: Vec<Vec<u8>>| lines;
        assert!(on_ass.len() > 2);
        assert_eq!(
            texts(made.lines().map(|line| line.text.clone()).collect()),
            texts(on_ass.iter().map(|line| line.text.clone()).collect()),
        );
    }

    #[test]
    fn a_block_it_cant_use_says_which_setting() {
        let failure = |fields: &str| {
            let head = encode_hss(&file(&[CLIPPED]));
            let block = format!("\n[effect e2a3b4c5] gradient\nsource: aaaaaaaa\n{fields}\n");
            let file = parse_hss(&[head, block.into_bytes()].concat()).document;
            match compiled_lines(&file, &generators()) {
                Err(CompileError::Generator { failure, .. }) => failure,
                other => panic!("{fields}: {:?}", other.map(|made| made.lines().count())),
            }
        };
        for (fields, key) in [
            ("mode: round", "mode"),
            ("mode: rect\nstrip: 0", "strip"),
            ("mode: rect\nstrip: NaN", "strip"),
            ("mode: rect\ntag: 1c &H000000FF", "tag"),
            ("mode: rect\ntag: pos 1 2", "tag"),
            ("mode: wedge\nmask: 1 2 3", "mask"),
        ] {
            assert_eq!(failure(fields), bad(key), "{fields}");
        }
        assert_eq!(
            failure("mode: rect\ntag: 1c &H000000FF &H00FF0000"),
            GeneratorFailure::Tool("hss-failure-gradient-points")
        );
    }
}
