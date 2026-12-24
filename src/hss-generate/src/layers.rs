use crate::fields::{field, flag, has_flag, read, source_alone, values};
use crate::{Inputs, Made, generated_line};
use hikari_hss::{
    EffectBlock, ExtraItem, GeneratorContext, GeneratorFailure, HssBlock, MadePlace,
    format_hss_number, is_valid_ass_colour, parse_hss_number,
};
use hikari_visual_tools::{
    Colour, GlowLayer, LayerOptions, LayerPart, LayerProblem, MAX_GLOWS, MAX_SHADOW_STEPS,
    UnderBorder, apply_layer_plan, decode_colour, plan_layers,
};

/// Stands for the Line's own colour.
const OWN_COLOUR: &str = "-";

fn colour_text(colour: Option<Colour>) -> String {
    let byte = |part: i64| part.clamp(0, 255);
    colour.map_or_else(
        || OWN_COLOUR.to_owned(),
        |c| format!("&H00{:02X}{:02X}{:02X}", byte(c.b), byte(c.g), byte(c.r)),
    )
}

fn alpha_text(alpha: i32) -> String {
    format!("&H{:02X}", alpha.clamp(0, 255))
}

fn read_colour(text: &str) -> Option<Option<Colour>> {
    if text == OWN_COLOUR {
        return Some(None);
    }
    is_valid_ass_colour(text).then(|| {
        Some(Colour {
            a: 0,
            ..decode_colour(text.as_bytes())
        })
    })
}

fn read_alpha(text: &str) -> Option<i32> {
    let digits = text
        .strip_prefix("&H")
        .or_else(|| text.strip_prefix("&h"))?;
    u8::from_str_radix(digits, 16).ok().map(i32::from)
}

fn read_length(text: &str) -> Option<f64> {
    parse_hss_number(text).filter(|value| *value >= 0.0)
}

fn parts<const N: usize>(text: &str) -> Option<[&str; N]> {
    text.split_ascii_whitespace()
        .collect::<Vec<_>>()
        .try_into()
        .ok()
}

fn read_glow(text: &str) -> Option<GlowLayer> {
    let [blur, border, colour, alpha] = parts(text)?;
    Some(GlowLayer {
        blur: read_length(blur)?,
        border: parse_hss_number(border)?,
        colour: read_colour(colour)?,
        alpha: read_alpha(alpha)?,
    })
}

/// The fields of a `layers` block that makes what `options` make, without its source.
pub fn layer_items(options: &LayerOptions) -> Vec<ExtraItem> {
    let defaults = LayerOptions::default();
    let mut items = Vec::new();
    let mut add = |key: &str, value: String| items.push(field(key, value));
    if options.glow {
        for glow in &options.glows {
            let blur = format_hss_number(glow.blur);
            let border = format_hss_number(glow.border);
            let colour = colour_text(glow.colour);
            let alpha = alpha_text(glow.alpha);
            add("glow", format!("{blur} {border} {colour} {alpha}"));
        }
    }
    if options.border {
        items.push(flag("border"));
    }
    let mut add = |key: &str, value: String| items.push(field(key, value));
    if options.under == UnderBorder::Transparent {
        add("under", "transparent".to_owned());
    }
    if let Some(blur) = options.border_blur {
        add("border-blur", format_hss_number(blur));
    }
    if !options.fade_fix {
        add("fade-fix", "off".to_owned());
    } else if options.fade_ms != defaults.fade_ms {
        add("fade-fix", options.fade_ms.to_string());
    }
    if options.second_border {
        let width = format_hss_number(options.second_width);
        let colour = colour_text(options.second_colour);
        add("second-border", format!("{width} {colour}"));
    }
    if options.shadow {
        items.push(flag("shadow"));
    }
    let mut add = |key: &str, value: String| items.push(field(key, value));
    if let Some(steps) = options.steps {
        add("steps", steps.to_string());
    }
    if (options.near_colour, options.near_alpha) != (None, defaults.near_alpha) {
        let colour = colour_text(options.near_colour);
        add(
            "near",
            format!("{colour} {}", alpha_text(options.near_alpha)),
        );
    }
    if (options.far_colour, options.far_alpha) != (None, defaults.far_alpha) {
        let colour = colour_text(options.far_colour);
        add("far", format!("{colour} {}", alpha_text(options.far_alpha)));
    }
    if options.default_blur != defaults.default_blur {
        add("default-blur", format_hss_number(options.default_blur));
    }
    items
}

/// The Blur and glow layers settings a `layers` block holds.
pub fn layer_options(items: &[ExtraItem]) -> Result<LayerOptions, GeneratorFailure> {
    let mut options = LayerOptions {
        border: has_flag(items, "border"),
        shadow: has_flag(items, "shadow"),
        ..LayerOptions::default()
    };
    let glows: Option<Vec<GlowLayer>> = values(items, "glow").map(read_glow).collect();
    let glows = glows.filter(|glows| glows.len() <= MAX_GLOWS);
    let glows = glows.ok_or_else(|| GeneratorFailure::Field("glow".to_owned()))?;
    options.glow = !glows.is_empty();
    if options.glow {
        options.glows = glows;
    }
    let under = read(items, "under", |text| match text {
        "border" => Some(UnderBorder::BorderColour),
        "transparent" => Some(UnderBorder::Transparent),
        _ => None,
    })?;
    options.under = under.unwrap_or_default();
    options.border_blur = read(items, "border-blur", read_length)?;
    let fade = read(items, "fade-fix", |text| match text {
        "off" => Some(None),
        ms => ms.parse().ok().filter(|ms| *ms >= 0).map(Some),
    })?;
    if let Some(fade) = fade {
        options.fade_fix = fade.is_some();
        options.fade_ms = fade.unwrap_or(options.fade_ms);
    }
    let second = read(items, "second-border", |text| {
        let [width, colour] = parts(text)?;
        Some((read_length(width)?, read_colour(colour)?))
    })?;
    if let Some((width, colour)) = second {
        options.second_border = true;
        options.second_width = width;
        options.second_colour = colour;
    }
    options.steps = read(items, "steps", |text| {
        let steps = text.parse().ok()?;
        (1..=MAX_SHADOW_STEPS).contains(&steps).then_some(steps)
    })?;
    let end = |text: &str| {
        let [colour, alpha] = parts(text)?;
        Some((read_colour(colour)?, read_alpha(alpha)?))
    };
    if let Some(near) = read(items, "near", end)? {
        (options.near_colour, options.near_alpha) = near;
    }
    if let Some(far) = read(items, "far", end)? {
        (options.far_colour, options.far_alpha) = far;
    }
    if let Some(blur) = read(items, "default-blur", read_length)? {
        options.default_blur = blur;
    }
    Ok(options)
}

fn failure(problem: LayerProblem) -> GeneratorFailure {
    match problem {
        LayerProblem::NothingOn => GeneratorFailure::Tool("layers-turn-on-glow-border-or"),
        LayerProblem::TooManyGlows => GeneratorFailure::Field("glow".to_owned()),
        LayerProblem::TooManySteps => GeneratorFailure::Field("steps".to_owned()),
        LayerProblem::NoLines | LayerProblem::TooManyLines => {
            GeneratorFailure::Field("source".to_owned())
        }
    }
}

/// The Lines under the source, then the source as the tool leaves it, which takes its place.
pub(crate) fn lines(
    effect: &EffectBlock,
    source: &HssBlock,
    ctx: &GeneratorContext<'_>,
    _inputs: &Inputs,
) -> Made {
    let options = layer_options(&effect.items)?;
    let mut document = source_alone(source, ctx)?;
    let shown = document.lines().filter(|line| !line.comment);
    let shown = shown.map(|line| line.id).collect();
    let mut parts = Vec::new();
    match plan_layers(&document, &shown, &options, None) {
        Ok(plan) => {
            apply_layer_plan(&mut document, &plan);
            let built = plan.sources.into_iter();
            parts.extend(built.flat_map(|source| source.layers.parts));
        }
        Err(LayerProblem::NoLines) => {}
        Err(problem) => return Err(failure(problem)),
    }
    let place = MadePlace::new(effect.id.clone());
    let places = parts.into_iter().map(|part| match part {
        LayerPart::Glow(number) => place.clone().number("glow", number),
        LayerPart::Shadow(number) => place.clone().number("shadow", number),
        LayerPart::SecondBorder => place.clone().word("second-border"),
        LayerPart::Border => place.clone().word("border"),
    });
    let places = places.chain([place.clone().word("text")]);
    let made = document.lines().zip(places);
    let made = made.map(|(line, place)| generated_line(line).at(place));
    Ok(Some(made.collect()))
}
