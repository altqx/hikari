use crate::colour::Colour;
use crate::tokens::{
    AccentChoice, AudioColours, BuiltinTheme, ContentColours, GRID_LABEL_NAMES, GridColours,
    PORT_KIND_COUNT, PORT_KIND_NAMES, PortKind, ROLE_COUNT, ROLE_NAMES, ResolvedTheme, Roles,
    SYNTAX_ROLE_COUNT, SYNTAX_ROLE_NAMES, ThemeFile, ThemePicks, ThemeProblem, ThemeRole,
    ThemeType, VisualToolColours,
};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

const DARK_JSON: &str = include_str!("../../../assets/themes/dark.json");
const LIGHT_JSON: &str = include_str!("../../../assets/themes/light.json");
const HIGH_CONTRAST_WHITE_JSON: &str =
    include_str!("../../../assets/themes/highContrastWhite.json");
const HIGH_CONTRAST_BLACK_JSON: &str =
    include_str!("../../../assets/themes/highContrastBlack.json");

fn problem(path: impl Into<String>, message: impl Into<String>) -> ThemeProblem {
    ThemeProblem {
        path: path.into(),
        message: message.into(),
    }
}

fn check_allowed_keys(
    obj: &Map<String, Value>,
    path: &str,
    allowed: &[&str],
) -> Result<(), ThemeProblem> {
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(problem(format!("{path}/{key}"), "unknown key"));
        }
    }
    Ok(())
}

fn require_object<'a>(
    obj: &'a Map<String, Value>,
    parent: &str,
    key: &str,
) -> Result<&'a Map<String, Value>, ThemeProblem> {
    let path = format!("{parent}/{key}");
    match obj.get(key) {
        Some(Value::Object(map)) => Ok(map),
        Some(_) => Err(problem(path, "must be an object")),
        None => Err(problem(path, "missing required key")),
    }
}

fn parse_colour_value(
    val: &Value,
    path: String,
    allow_alpha: bool,
) -> Result<Colour, ThemeProblem> {
    let Some(text) = val.as_str() else {
        return Err(problem(path, "must be a colour string"));
    };
    Colour::from_hex(text, allow_alpha).ok_or_else(|| {
        problem(
            path,
            if allow_alpha {
                "must be #RRGGBB or #RRGGBBAA"
            } else {
                "must be #RRGGBB"
            },
        )
    })
}

fn require_colour(
    obj: &Map<String, Value>,
    parent: &str,
    key: &str,
    allow_alpha: bool,
) -> Result<Colour, ThemeProblem> {
    let path = format!("{parent}/{key}");
    let Some(val) = obj.get(key) else {
        return Err(problem(path, "missing required key"));
    };
    parse_colour_value(val, path, allow_alpha)
}

fn optional_colour(
    obj: &Map<String, Value>,
    parent: &str,
    key: &str,
    allow_alpha: bool,
) -> Result<Option<Colour>, ThemeProblem> {
    let Some(val) = obj.get(key) else {
        return Ok(None);
    };
    parse_colour_value(val, format!("{parent}/{key}"), allow_alpha).map(Some)
}

fn is_valid_accent_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 32 || id.starts_with('-') || id.ends_with('-') {
        return false;
    }
    let mut prev_dash = false;
    for b in id.bytes() {
        if b == b'-' {
            if prev_dash {
                return false;
            }
            prev_dash = true;
        } else if b.is_ascii_lowercase() || b.is_ascii_digit() {
            prev_dash = false;
        } else {
            return false;
        }
    }
    true
}

fn hover_alpha(theme_type: ThemeType) -> u8 {
    match theme_type {
        ThemeType::Light => 13,
        ThemeType::Dark => 15,
        ThemeType::HighContrastLight => 20,
        ThemeType::HighContrastDark => 31,
    }
}

fn ratio_text(ratio: f64) -> String {
    format!("{:.2}", (ratio * 100.0).floor() / 100.0)
}

/// Validates and parses a theme JSON document without running contrast checks.
pub fn parse(json: &str) -> Result<ThemeFile, ThemeProblem> {
    let parsed: Value = serde_json::from_str(json).map_err(|err| problem("", err.to_string()))?;
    let Value::Object(root) = parsed else {
        return Err(problem("", "root must be an object"));
    };
    check_allowed_keys(
        &root,
        "",
        &[
            "$schema",
            "type",
            "roles",
            "accents",
            "userColours",
            "content",
        ],
    )?;
    if let Some(schema_val) = root.get("$schema")
        && !schema_val.is_string()
    {
        return Err(problem("/$schema", "must be a string"));
    }

    let theme_type = match root.get("type").and_then(Value::as_str) {
        Some(name) => ThemeType::from_name(name)
            .ok_or_else(|| problem("/type", format!("unknown theme type {name}")))?,
        None => return Err(problem("/type", "missing or invalid theme type")),
    };

    let roles_obj = require_object(&root, "", "roles")?;
    check_allowed_keys(roles_obj, "/roles", &ROLE_NAMES)?;
    let mut roles = [None; ROLE_COUNT];
    for role in ThemeRole::ALL {
        roles[role.index()] =
            optional_colour(roles_obj, "/roles", role.name(), role.allows_alpha())?;
    }
    let required_roles = [
        ThemeRole::Background,
        ThemeRole::Panel,
        ThemeRole::Raised,
        ThemeRole::Field,
        ThemeRole::Text,
        ThemeRole::Muted,
        ThemeRole::Line,
        ThemeRole::Disabled,
        ThemeRole::Accent,
        ThemeRole::Select,
        ThemeRole::Danger,
        ThemeRole::Warning,
        ThemeRole::Success,
    ];
    for role in required_roles {
        if roles[role.index()].is_none() {
            return Err(problem(
                format!("/roles/{}", role.name()),
                "missing required role",
            ));
        }
    }
    if !theme_type.is_high_contrast() && roles[ThemeRole::Control.index()].is_none() {
        return Err(problem(
            "/roles/control",
            "control is required in light and dark themes",
        ));
    }

    let mut accents = Vec::new();
    if let Some(accents_val) = root.get("accents") {
        let Some(arr) = accents_val.as_array() else {
            return Err(problem("/accents", "must be an array"));
        };
        if arr.len() < 2 || arr.len() > 16 {
            return Err(problem("/accents", "must hold between 2 and 16 choices"));
        }
        let mut seen = BTreeSet::new();
        for (i, item) in arr.iter().enumerate() {
            let item_path = format!("/accents/{i}");
            let Some(obj) = item.as_object() else {
                return Err(problem(item_path, "must be an object"));
            };
            check_allowed_keys(
                obj,
                &item_path,
                &["id", "title", "accent", "onAccent", "select"],
            )?;
            let id = obj
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| is_valid_accent_id(s))
                .ok_or_else(|| problem(format!("{item_path}/id"), "invalid accent id"))?;
            if !seen.insert(id.to_owned()) {
                return Err(problem(format!("{item_path}/id"), "repeats an earlier id"));
            }
            let title = obj
                .get("title")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty() && s.chars().count() <= 64)
                .ok_or_else(|| problem(format!("{item_path}/title"), "invalid accent title"))?;
            let accent = require_colour(obj, &item_path, "accent", false)?;
            let on_accent = optional_colour(obj, &item_path, "onAccent", false)?;
            let select = require_colour(obj, &item_path, "select", false)?;
            accents.push(AccentChoice {
                id: id.to_owned(),
                title: title.to_owned(),
                accent,
                on_accent,
                select,
            });
        }
    }

    let mut user_colours = Vec::new();
    if let Some(user_val) = root.get("userColours") {
        let Some(arr) = user_val.as_array() else {
            return Err(problem("/userColours", "must be an array"));
        };
        if arr.is_empty() || arr.len() > 6 {
            return Err(problem("/userColours", "must hold between 1 and 6 roles"));
        }
        for (i, item) in arr.iter().enumerate() {
            let item_path = format!("/userColours/{i}");
            let role = item
                .as_str()
                .and_then(ThemeRole::from_name)
                .filter(|r| r.is_user_colour_allowed())
                .ok_or_else(|| problem(item_path.clone(), "invalid user colour role"))?;
            if user_colours.contains(&role) {
                return Err(problem(item_path, "repeats an earlier role"));
            }
            user_colours.push(role);
        }
    }

    let content_obj = require_object(&root, "", "content")?;
    check_allowed_keys(
        content_obj,
        "/content",
        &[
            "spellcheck",
            "grammar",
            "grid",
            "syntax",
            "ports",
            "audio",
            "visualTools",
        ],
    )?;
    let spellcheck = require_colour(content_obj, "/content", "spellcheck", false)?;
    let grammar = require_colour(content_obj, "/content", "grammar", false)?;

    let grid_obj = require_object(content_obj, "/content", "grid")?;
    check_allowed_keys(
        grid_obj,
        "/content/grid",
        &[
            "alternate",
            "warning",
            "comment",
            "comparison",
            "comparisonSelection",
            "labels",
        ],
    )?;
    let comparison_arr = grid_obj
        .get("comparison")
        .and_then(Value::as_array)
        .filter(|a| a.len() == 5)
        .ok_or_else(|| problem("/content/grid/comparison", "must hold 5 colours"))?;
    let mut comparison = [Colour::default(); 5];
    for (i, v) in comparison_arr.iter().enumerate() {
        comparison[i] = parse_colour_value(v, format!("/content/grid/comparison/{i}"), true)?;
    }
    let labels_obj = require_object(grid_obj, "/content/grid", "labels")?;
    check_allowed_keys(labels_obj, "/content/grid/labels", &GRID_LABEL_NAMES)?;
    let mut labels = [Colour::default(); 4];
    for (i, name) in GRID_LABEL_NAMES.iter().enumerate() {
        labels[i] = require_colour(labels_obj, "/content/grid/labels", name, true)?;
    }
    let grid = GridColours {
        alternate: require_colour(grid_obj, "/content/grid", "alternate", true)?,
        warning: require_colour(grid_obj, "/content/grid", "warning", true)?,
        comment: require_colour(grid_obj, "/content/grid", "comment", true)?,
        comparison,
        comparison_selection: optional_colour(
            grid_obj,
            "/content/grid",
            "comparisonSelection",
            true,
        )?,
        labels,
    };

    let syntax_obj = require_object(content_obj, "/content", "syntax")?;
    check_allowed_keys(syntax_obj, "/content/syntax", &SYNTAX_ROLE_NAMES)?;
    let mut syntax = [None; SYNTAX_ROLE_COUNT];
    syntax[0] = optional_colour(syntax_obj, "/content/syntax", SYNTAX_ROLE_NAMES[0], true)?;
    for i in 1..SYNTAX_ROLE_COUNT {
        syntax[i] = Some(require_colour(
            syntax_obj,
            "/content/syntax",
            SYNTAX_ROLE_NAMES[i],
            true,
        )?);
    }

    let ports_obj = require_object(content_obj, "/content", "ports")?;
    check_allowed_keys(ports_obj, "/content/ports", &PORT_KIND_NAMES)?;
    let mut ports = [Colour::default(); PORT_KIND_COUNT];
    for (i, name) in PORT_KIND_NAMES.iter().enumerate() {
        ports[i] = if i == PortKind::Texture as usize {
            let own = optional_colour(ports_obj, "/content/ports", name, true)?;
            own.unwrap_or(ports[PortKind::Drawing as usize])
        } else {
            require_colour(ports_obj, "/content/ports", name, true)?
        };
    }

    let audio_obj = require_object(content_obj, "/content", "audio")?;
    check_allowed_keys(
        audio_obj,
        "/content/audio",
        &[
            "background",
            "lineStart",
            "lineEnd",
            "inactiveBoundary",
            "cursor",
            "secondBoundaries",
            "keyframe",
            "selectionBackground",
            "selectionModified",
            "inactiveBackground",
            "waveform",
            "waveformInactive",
            "waveformModified",
            "waveformSelected",
            "timescaleBackground",
            "timescaleText",
            "spectrumBackground",
            "spectrumEcho",
            "spectrumInner",
            "lineBoundaryMark",
            "syllableBoundaries",
            "syllableText",
        ],
    )?;
    let audio = AudioColours {
        background: require_colour(audio_obj, "/content/audio", "background", true)?,
        line_start: require_colour(audio_obj, "/content/audio", "lineStart", true)?,
        line_end: require_colour(audio_obj, "/content/audio", "lineEnd", true)?,
        inactive_boundary: require_colour(audio_obj, "/content/audio", "inactiveBoundary", true)?,
        cursor: require_colour(audio_obj, "/content/audio", "cursor", true)?,
        second_boundaries: require_colour(audio_obj, "/content/audio", "secondBoundaries", true)?,
        keyframe: require_colour(audio_obj, "/content/audio", "keyframe", true)?,
        selection_background: optional_colour(
            audio_obj,
            "/content/audio",
            "selectionBackground",
            true,
        )?,
        selection_modified: optional_colour(
            audio_obj,
            "/content/audio",
            "selectionModified",
            true,
        )?,
        inactive_background: require_colour(
            audio_obj,
            "/content/audio",
            "inactiveBackground",
            true,
        )?,
        waveform: require_colour(audio_obj, "/content/audio", "waveform", true)?,
        waveform_inactive: require_colour(audio_obj, "/content/audio", "waveformInactive", true)?,
        waveform_modified: require_colour(audio_obj, "/content/audio", "waveformModified", true)?,
        waveform_selected: optional_colour(audio_obj, "/content/audio", "waveformSelected", true)?,
        timescale_background: require_colour(
            audio_obj,
            "/content/audio",
            "timescaleBackground",
            true,
        )?,
        timescale_text: require_colour(audio_obj, "/content/audio", "timescaleText", true)?,
        spectrum_background: require_colour(
            audio_obj,
            "/content/audio",
            "spectrumBackground",
            true,
        )?,
        spectrum_echo: require_colour(audio_obj, "/content/audio", "spectrumEcho", true)?,
        spectrum_inner: require_colour(audio_obj, "/content/audio", "spectrumInner", true)?,
        line_boundary_mark: require_colour(audio_obj, "/content/audio", "lineBoundaryMark", true)?,
        syllable_boundaries: require_colour(
            audio_obj,
            "/content/audio",
            "syllableBoundaries",
            true,
        )?,
        syllable_text: require_colour(audio_obj, "/content/audio", "syllableText", true)?,
    };

    let visual_obj = require_object(content_obj, "/content", "visualTools")?;
    check_allowed_keys(
        visual_obj,
        "/content/visualTools",
        &["handle", "handleSelected", "handleBorder"],
    )?;
    let visual_tools = VisualToolColours {
        handle: require_colour(visual_obj, "/content/visualTools", "handle", true)?,
        handle_selected: require_colour(
            visual_obj,
            "/content/visualTools",
            "handleSelected",
            true,
        )?,
        handle_border: require_colour(visual_obj, "/content/visualTools", "handleBorder", true)?,
    };

    let file = ThemeFile {
        theme_type,
        roles,
        accents,
        user_colours,
        content: ContentColours {
            spellcheck,
            grammar,
            grid,
            syntax,
            ports,
            audio,
            visual_tools,
        },
    };
    if !file.accents.is_empty() && default_accent(&file).is_none() {
        return Err(problem(
            "/accents",
            "no choice equals the roles' accent, onAccent and select",
        ));
    }
    Ok(file)
}

/// The accent choice matching the file's default `accent`, `onAccent` and `select` roles.
pub fn default_accent(file: &ThemeFile) -> Option<&AccentChoice> {
    let plain = resolve(
        &ThemeFile {
            theme_type: file.theme_type,
            roles: file.roles,
            accents: Vec::new(),
            user_colours: Vec::new(),
            content: file.content,
        },
        &ThemePicks::default(),
    );
    file.accents.iter().find(|choice| {
        choice.accent == plain.roles.accent()
            && choice.select == plain.roles.select()
            && choice
                .on_accent
                .unwrap_or_else(|| Colour::readable_on(choice.accent))
                == plain.roles.on_accent()
    })
}

/// Resolves all omitted optional roles, accent choice, and allowed `userColours` overrides.
pub fn resolve(file: &ThemeFile, picks: &ThemePicks) -> ResolvedTheme {
    let mut given = file.roles;

    let chosen = if file.accents.is_empty() {
        None
    } else {
        file.accents
            .iter()
            .find(|a| a.id == picks.accent)
            .or_else(|| default_accent(file))
    };
    if let Some(choice) = chosen {
        given[ThemeRole::Accent.index()] = Some(choice.accent);
        given[ThemeRole::OnAccent.index()] = choice.on_accent;
        given[ThemeRole::Select.index()] = Some(choice.select);
    }

    for (&role, &colour) in &picks.colours {
        if file.user_colours.contains(&role) {
            given[role.index()] = Some(colour.opaque());
            if role == ThemeRole::Accent && !picks.colours.contains_key(&ThemeRole::OnAccent) {
                given[ThemeRole::OnAccent.index()] = file.roles[ThemeRole::OnAccent.index()];
            }
        }
    }

    let mut raw = [Colour::default(); ROLE_COUNT];
    for i in 0..ROLE_COUNT {
        raw[i] = given[i].unwrap_or_default();
    }
    let mut roles = Roles::from_array(raw);
    let text = roles.text();
    if given[ThemeRole::Focus.index()].is_none() {
        roles.set(ThemeRole::Focus, text);
    }
    if given[ThemeRole::Control.index()].is_none() {
        roles.set(ThemeRole::Control, roles.line());
    }
    if given[ThemeRole::OnAccent.index()].is_none() {
        roles.set(ThemeRole::OnAccent, Colour::readable_on(roles.accent()));
    }
    if given[ThemeRole::Hover.index()].is_none() {
        roles.set(
            ThemeRole::Hover,
            text.with_alpha(hover_alpha(file.theme_type)),
        );
    }
    if given[ThemeRole::Pressed.index()].is_none() {
        let double_alpha = (roles.hover().a() as u16 * 2).min(255) as u8;
        roles.set(ThemeRole::Pressed, text.with_alpha(double_alpha));
    }

    let accent = roles.accent();
    let mut content = file.content;
    if content.syntax[0].is_none() {
        content.syntax[0] = Some(text);
    }
    if content.grid.comparison_selection.is_none() {
        content.grid.comparison_selection = Some(accent.with_alpha(75));
    }
    if content.audio.selection_background.is_none() {
        content.audio.selection_background = Some(accent.with_alpha(0x37));
    }
    if content.audio.selection_modified.is_none() {
        content.audio.selection_modified = content.audio.selection_background;
    }
    if content.audio.waveform_selected.is_none() {
        content.audio.waveform_selected = Some(accent);
    }

    ResolvedTheme {
        theme_type: file.theme_type,
        roles,
        content,
    }
}

struct ContrastCheck<'a> {
    theme: &'a ResolvedTheme,
    accent_note: String,
    problem: Option<ThemeProblem>,
}

impl<'a> ContrastCheck<'a> {
    fn need(&mut self, fore: Colour, fore_path: &str, back: Colour, back_name: &str, floor: f64) {
        if self.problem.is_some() {
            return;
        }
        let under = back.composite(self.theme.roles.panel());
        let ratio = fore.composite(under).contrast_ratio(under);
        if ratio + 1e-9 < floor {
            self.problem = Some(ThemeProblem {
                path: fore_path.to_owned(),
                message: format!(
                    "{fore_path} {} on {back_name} {}{} measures {}:1, below {}:1",
                    fore.to_rgb_hex(),
                    back.to_rgb_hex(),
                    self.accent_note,
                    ratio_text(ratio),
                    ratio_text(floor),
                ),
            });
        }
    }

    fn on_surfaces(&mut self, role: ThemeRole, floor: f64) {
        let fore = self.theme.roles.get(role);
        let fore_path = format!("/roles/{}", role.name());
        for surface in [
            ThemeRole::Background,
            ThemeRole::Panel,
            ThemeRole::Raised,
            ThemeRole::Field,
        ] {
            self.need(
                fore,
                &fore_path,
                self.theme.roles.get(surface),
                surface.name(),
                floor,
            );
        }
    }
}

fn check_one(theme: &ResolvedTheme, accent_note: String) -> Option<ThemeProblem> {
    let hc = theme.theme_type.is_high_contrast();
    let text_floor = if hc { 7.0 } else { 4.5 };
    let mut f = ContrastCheck {
        theme,
        accent_note,
        problem: None,
    };
    for role in [
        ThemeRole::Text,
        ThemeRole::Muted,
        ThemeRole::Danger,
        ThemeRole::Warning,
        ThemeRole::Accent,
    ] {
        f.on_surfaces(role, text_floor);
    }
    if theme.theme_type != ThemeType::Light {
        f.on_surfaces(ThemeRole::Success, text_floor);
    }
    if hc {
        f.on_surfaces(ThemeRole::Line, 7.0);
    }
    for role in [ThemeRole::Focus, ThemeRole::Disabled, ThemeRole::Control] {
        f.on_surfaces(role, 3.0);
    }
    let r = &theme.roles;
    f.need(
        r.on_accent(),
        "/roles/onAccent",
        r.accent(),
        "accent",
        text_floor,
    );
    f.need(r.text(), "/roles/text", r.select(), "select", text_floor);
    f.need(r.disabled(), "/roles/disabled", r.text(), "text", 2.0);

    let c = &theme.content;
    f.need(c.spellcheck, "/content/spellcheck", r.field(), "field", 3.0);
    f.need(c.spellcheck, "/content/spellcheck", r.panel(), "panel", 3.0);
    f.need(
        c.spellcheck,
        "/content/spellcheck",
        c.grid.alternate.composite(r.field()),
        "grid alternate",
        3.0,
    );
    f.need(c.grammar, "/content/grammar", r.field(), "field", 3.0);
    if theme.theme_type != ThemeType::Dark {
        f.need(
            c.audio.waveform,
            "/content/audio/waveform",
            c.audio.background,
            "audio background",
            if hc { 4.5 } else { 3.0 },
        );
        f.need(
            c.audio.cursor,
            "/content/audio/cursor",
            c.audio.background,
            "audio background",
            3.0,
        );
        f.need(
            c.audio.timescale_text,
            "/content/audio/timescaleText",
            c.audio.timescale_background,
            "timescale background",
            4.5,
        );
    }
    f.problem
}

/// Checks WCAG contrast floors on `file` with each of its accent choices.
pub fn check_contrast(file: &ThemeFile) -> Option<ThemeProblem> {
    if file.accents.is_empty() {
        return check_one(&resolve(file, &ThemePicks::default()), String::new());
    }
    for choice in &file.accents {
        let picks = ThemePicks {
            accent: choice.id.clone(),
            colours: BTreeMap::new(),
        };
        if let Some(problem) = check_one(
            &resolve(file, &picks),
            format!(" with the accent {}", choice.id),
        ) {
            return Some(problem);
        }
    }
    None
}

/// Parses `json` and verifies its contrast floors.
pub fn load(json: &str) -> Result<ThemeFile, ThemeProblem> {
    let file = parse(json)?;
    if let Some(problem) = check_contrast(&file) {
        return Err(problem);
    }
    Ok(file)
}

/// Raw JSON text of a built-in theme from `assets/themes/*.json`.
pub fn builtin_json(theme: BuiltinTheme) -> &'static str {
    match theme {
        BuiltinTheme::Light => LIGHT_JSON,
        BuiltinTheme::Dark => DARK_JSON,
        BuiltinTheme::HighContrastWhite => HIGH_CONTRAST_WHITE_JSON,
        BuiltinTheme::HighContrastBlack => HIGH_CONTRAST_BLACK_JSON,
    }
}

/// Parses and validates a built-in theme from `assets/themes/*.json`.
pub fn builtin_file(theme: BuiltinTheme) -> ThemeFile {
    static FILES: [OnceLock<ThemeFile>; BuiltinTheme::ALL.len()] =
        [const { OnceLock::new() }; BuiltinTheme::ALL.len()];
    FILES[theme as usize]
        .get_or_init(|| {
            load(builtin_json(theme)).expect("built-in theme asset must pass schema and contrast")
        })
        .clone()
}

/// Resolves a built-in theme with optional `picks`.
pub fn builtin_resolved(theme: BuiltinTheme, picks: &ThemePicks) -> ResolvedTheme {
    resolve(&builtin_file(theme), picks)
}

/// Extracts the accent id for `theme_id` from `appearance.accents` (`"<theme_id>=<accent>"` rows).
pub fn accent_from_setting_list(list: &[String], theme_id: &str) -> Option<String> {
    let mut found = None;
    for item in list {
        if let Some((k, v)) = item.split_once('=')
            && k == theme_id
            && !v.is_empty()
        {
            found = Some(v.to_owned());
        }
    }
    found
}

/// Extracts `userColours` overrides for `theme_id` from `appearance.colours`
/// (`"<theme_id>/<role>=#RRGGBB"` rows).
pub fn user_colours_from_setting_list(
    list: &[String],
    theme_id: &str,
) -> BTreeMap<ThemeRole, Colour> {
    let prefix = format!("{theme_id}/");
    let mut out = BTreeMap::new();
    for item in list {
        if let Some((key, val)) = item.split_once('=')
            && let Some(role_name) = key.strip_prefix(&prefix)
            && let Some(role) = ThemeRole::from_name(role_name)
            && let Some(colour) = Colour::from_hex(val, false)
        {
            out.insert(role, colour);
        }
    }
    out
}

/// `list` with its `key=…` rows replaced by one `key=value` row, or only removed for an empty `value`.
pub fn with_setting_entry(list: &[String], key: &str, value: &str) -> Vec<String> {
    let mut out: Vec<String> = list
        .iter()
        .filter(|item| item.split('=').next() != Some(key))
        .cloned()
        .collect();
    if !value.is_empty() {
        out.push(format!("{key}={value}"));
    }
    out
}

/// `appearance.colours` without any colour picked for `theme_id`.
pub fn without_user_colours(list: &[String], theme_id: &str) -> Vec<String> {
    let prefix = format!("{theme_id}/");
    list.iter()
        .filter(|item| !item.starts_with(&prefix))
        .cloned()
        .collect()
}

/// Builds [`ThemePicks`] for `theme_id` from the `appearance.accents` and `appearance.colours`
/// setting lists.
pub fn picks_from_settings(theme_id: &str, accents: &[String], colours: &[String]) -> ThemePicks {
    ThemePicks {
        accent: accent_from_setting_list(accents, theme_id).unwrap_or_default(),
        colours: user_colours_from_setting_list(colours, theme_id),
    }
}

/// Fills every omitted key in `file` that does not depend on an accent choice or user colour.
pub fn complete(file: &ThemeFile) -> ThemeFile {
    let user_picks = |role: ThemeRole| file.user_colours.contains(&role);
    let worked_out_from = |role: ThemeRole| match role {
        ThemeRole::Focus | ThemeRole::Hover | ThemeRole::Pressed => Some(ThemeRole::Text),
        ThemeRole::Control => Some(ThemeRole::Line),
        ThemeRole::OnAccent => Some(ThemeRole::Accent),
        _ => None,
    };
    let resolved = resolve(file, &ThemePicks::default());
    let mut out = file.clone();
    for role in ThemeRole::ALL {
        let source = worked_out_from(role);
        if out.roles[role.index()].is_none() && !source.is_some_and(user_picks) {
            out.roles[role.index()] = Some(resolved.roles.get(role));
        }
    }
    for choice in &mut out.accents {
        let picks = ThemePicks {
            accent: choice.id.clone(),
            colours: BTreeMap::new(),
        };
        choice.on_accent = Some(resolve(file, &picks).roles.on_accent());
    }
    if !user_picks(ThemeRole::Text) {
        out.content.syntax[0] = resolved.content.syntax[0];
    }
    if file.accents.is_empty() && !user_picks(ThemeRole::Accent) {
        out.content.grid.comparison_selection = resolved.content.grid.comparison_selection;
        out.content.audio.selection_background = resolved.content.audio.selection_background;
        out.content.audio.selection_modified = resolved.content.audio.selection_modified;
        out.content.audio.waveform_selected = resolved.content.audio.waveform_selected;
    }
    out
}

fn put_colour(map: &mut Map<String, Value>, key: &str, colour: Colour) {
    map.insert(key.to_owned(), Value::String(colour.to_hex()));
}

fn put_opt_colour(map: &mut Map<String, Value>, key: &str, colour: Option<Colour>) {
    if let Some(c) = colour {
        put_colour(map, key, c);
    }
}

fn content_json(c: &ContentColours) -> Value {
    let mut content = Map::new();
    put_colour(&mut content, "spellcheck", c.spellcheck);
    put_colour(&mut content, "grammar", c.grammar);

    let mut grid = Map::new();
    put_colour(&mut grid, "alternate", c.grid.alternate);
    put_colour(&mut grid, "warning", c.grid.warning);
    put_colour(&mut grid, "comment", c.grid.comment);
    grid.insert(
        "comparison".to_owned(),
        Value::Array(
            c.grid
                .comparison
                .iter()
                .map(|colour| Value::String(colour.to_hex()))
                .collect(),
        ),
    );
    put_opt_colour(
        &mut grid,
        "comparisonSelection",
        c.grid.comparison_selection,
    );
    let mut labels = Map::new();
    for (name, &colour) in GRID_LABEL_NAMES.iter().zip(&c.grid.labels) {
        put_colour(&mut labels, name, colour);
    }
    grid.insert("labels".to_owned(), Value::Object(labels));
    content.insert("grid".to_owned(), Value::Object(grid));

    let mut syntax = Map::new();
    for (name, &colour) in SYNTAX_ROLE_NAMES.iter().zip(&c.syntax) {
        put_opt_colour(&mut syntax, name, colour);
    }
    content.insert("syntax".to_owned(), Value::Object(syntax));

    let mut ports = Map::new();
    for (name, &colour) in PORT_KIND_NAMES.iter().zip(&c.ports) {
        put_colour(&mut ports, name, colour);
    }
    if c.port(PortKind::Texture) == c.port(PortKind::Drawing) {
        ports.remove(PORT_KIND_NAMES[PortKind::Texture as usize]);
    }
    content.insert("ports".to_owned(), Value::Object(ports));

    let a = &c.audio;
    let mut audio = Map::new();
    put_colour(&mut audio, "background", a.background);
    put_colour(&mut audio, "lineStart", a.line_start);
    put_colour(&mut audio, "lineEnd", a.line_end);
    put_colour(&mut audio, "inactiveBoundary", a.inactive_boundary);
    put_colour(&mut audio, "cursor", a.cursor);
    put_colour(&mut audio, "secondBoundaries", a.second_boundaries);
    put_colour(&mut audio, "keyframe", a.keyframe);
    put_opt_colour(&mut audio, "selectionBackground", a.selection_background);
    put_opt_colour(&mut audio, "selectionModified", a.selection_modified);
    put_colour(&mut audio, "inactiveBackground", a.inactive_background);
    put_colour(&mut audio, "waveform", a.waveform);
    put_colour(&mut audio, "waveformInactive", a.waveform_inactive);
    put_colour(&mut audio, "waveformModified", a.waveform_modified);
    put_opt_colour(&mut audio, "waveformSelected", a.waveform_selected);
    put_colour(&mut audio, "timescaleBackground", a.timescale_background);
    put_colour(&mut audio, "timescaleText", a.timescale_text);
    put_colour(&mut audio, "spectrumBackground", a.spectrum_background);
    put_colour(&mut audio, "spectrumEcho", a.spectrum_echo);
    put_colour(&mut audio, "spectrumInner", a.spectrum_inner);
    put_colour(&mut audio, "lineBoundaryMark", a.line_boundary_mark);
    put_colour(&mut audio, "syllableBoundaries", a.syllable_boundaries);
    put_colour(&mut audio, "syllableText", a.syllable_text);
    content.insert("audio".to_owned(), Value::Object(audio));

    let mut tools = Map::new();
    put_colour(&mut tools, "handle", c.visual_tools.handle);
    put_colour(&mut tools, "handleSelected", c.visual_tools.handle_selected);
    put_colour(&mut tools, "handleBorder", c.visual_tools.handle_border);
    content.insert("visualTools".to_owned(), Value::Object(tools));

    Value::Object(content)
}

/// Serialises `file` as a formatted HikariSub theme JSON document with trailing newline.
pub fn write(file: &ThemeFile) -> String {
    let mut root = Map::new();
    root.insert(
        "$schema".to_owned(),
        Value::String("https://hikarisub.altqx.com/schemas/hikari-theme.schema.json".to_owned()),
    );
    root.insert(
        "type".to_owned(),
        Value::String(file.theme_type.name().to_owned()),
    );
    let mut roles = Map::new();
    for role in ThemeRole::ALL {
        put_opt_colour(&mut roles, role.name(), file.roles[role.index()]);
    }
    root.insert("roles".to_owned(), Value::Object(roles));
    if !file.accents.is_empty() {
        let accents = file
            .accents
            .iter()
            .map(|choice| {
                let mut obj = Map::new();
                obj.insert("id".to_owned(), Value::String(choice.id.clone()));
                obj.insert("title".to_owned(), Value::String(choice.title.clone()));
                put_colour(&mut obj, "accent", choice.accent);
                put_opt_colour(&mut obj, "onAccent", choice.on_accent);
                put_colour(&mut obj, "select", choice.select);
                Value::Object(obj)
            })
            .collect();
        root.insert("accents".to_owned(), Value::Array(accents));
    }
    if !file.user_colours.is_empty() {
        let user = file
            .user_colours
            .iter()
            .map(|role| Value::String(role.name().to_owned()))
            .collect();
        root.insert("userColours".to_owned(), Value::Array(user));
    }
    root.insert("content".to_owned(), content_json(&file.content));
    let mut text = serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_default();
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_theme_made_before_texture_ports_gives_them_drawings_colour_and_stays_as_it_was() {
        let mut older: Value =
            serde_json::from_str(builtin_json(BuiltinTheme::Dark)).expect("built-in theme");
        let ports = older["content"]["ports"].as_object_mut().expect("ports");
        assert!(ports.remove("texture").is_some());
        let file = load(&older.to_string()).expect("loads without a texture colour");
        let content = &file.content;
        assert_eq!(
            content.port(PortKind::Texture),
            content.port(PortKind::Drawing)
        );
        assert!(!write(&file).contains("\"texture\""));
    }

    #[test]
    fn an_accent_title_is_measured_in_characters() {
        let titled = |length| {
            let mut theme: Value =
                serde_json::from_str(builtin_json(BuiltinTheme::Dark)).expect("built-in theme");
            theme["accents"][0]["title"] = Value::String("ก".repeat(length));
            load(&theme.to_string())
        };
        assert!(titled(64).is_ok());
        assert_eq!(titled(65).unwrap_err().path, "/accents/0/title");
    }

    #[test]
    fn the_contrast_rule_agrees_with_the_vectors_shared_with_the_registry() {
        let shared: Value =
            serde_json::from_str(include_str!("../../../tests/themes/contrast-vectors.json"))
                .expect("vectors");
        let vectors = shared["vectors"].as_array().expect("a list");
        assert!(!vectors.is_empty());
        for vector in vectors {
            let name = &vector["name"];
            let parsed = parse(&vector["theme"].to_string());
            let expected = &vector["problem"];
            if expected["stage"] == "schema" {
                assert!(parsed.is_err(), "{name}");
                continue;
            }
            let found = check_contrast(&parsed.expect("a theme that fits the schema"));
            let found = found.map(|problem| (problem.path, problem.message));
            let expected = expected.as_object().map(|problem| {
                let text = |key: &str| problem[key].as_str().expect("text").to_owned();
                (text("path"), text("message"))
            });
            assert_eq!(found, expected, "{name}");
        }
    }
}
