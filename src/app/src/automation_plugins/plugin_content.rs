use hikari_automation::read_karaoke_preset;
use hikari_dock::{DEFAULT_MAX_PANELS, RestoreOutcome, WorkspaceEnvelope};
use hikari_node_effects::parse_graph;
use hikari_plugin_runtime::package::{
    ContentFileCheck, ContentFileChecks, ThemeCheckError, ThemeSummary,
};
use hikari_spelling::{dictionary_aff_problem, dictionary_dic_problem};
use hikari_theme::{IconManifest, ThemeProblem};
use hikari_tools::style_manager::read_catalog;

const NOT_TEXT: &str = "isn\u{2019}t text";

pub(crate) fn content_file_checks() -> ContentFileChecks {
    ContentFileChecks {
        style_catalogue: check(style_catalogue_problem),
        karaoke_preset: check(karaoke_preset_problem),
        dictionary_aff: check(dictionary_aff_problem),
        dictionary_dic: check(dictionary_dic_problem),
        graph: check(graph_problem),
        layout: check(layout_problem),
        theme: Some(Box::new(theme_summary)),
        icon_roles: IconManifest::global().roles().to_vec(),
    }
}

fn check(problem: fn(&[u8]) -> Option<String>) -> Option<ContentFileCheck> {
    Some(Box::new(problem))
}

fn style_catalogue_problem(bytes: &[u8]) -> Option<String> {
    read_catalog(bytes)
        .is_empty()
        .then(|| "holds no Style: lines".to_owned())
}

fn karaoke_preset_problem(bytes: &[u8]) -> Option<String> {
    read_karaoke_preset(bytes).is_none().then(|| {
        "isn\u{2019}t a karaoke preset: it needs a Title, a Description and only template or code lines"
            .to_owned()
    })
}

fn graph_problem(bytes: &[u8]) -> Option<String> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Some(NOT_TEXT.to_owned());
    };
    let problem = parse_graph(text).err()?;
    let place = match (problem.node.as_str(), problem.port.as_str()) {
        ("", "") => String::new(),
        (node, "") => format!("{node} "),
        (node, port) => format!("{node}.{port} "),
    };
    Some(format!(
        "isn\u{2019}t a node-effect graph: {place}{}",
        problem.message
    ))
}

fn layout_problem(bytes: &[u8]) -> Option<String> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Some(NOT_TEXT.to_owned());
    };
    match WorkspaceEnvelope::parse_and_validate(text, DEFAULT_MAX_PANELS) {
        RestoreOutcome::Restored(_) => None,
        RestoreOutcome::Rejected { reason, .. } => Some(format!(
            "isn\u{2019}t a layout HikariSub can apply: {reason}"
        )),
    }
}

fn theme_summary(bytes: &[u8]) -> Result<ThemeSummary, ThemeCheckError> {
    let refused = |ThemeProblem { path, message }| ThemeCheckError { path, message };
    let text = std::str::from_utf8(bytes).map_err(|_| ThemeCheckError {
        path: String::new(),
        message: NOT_TEXT.to_owned(),
    })?;
    let theme = hikari_theme::load(text).map_err(refused)?;
    Ok(ThemeSummary {
        theme_type: theme.theme_type.name().to_owned(),
        accent_titles: theme.accents.into_iter().map(|a| a.title).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::content_file_checks;
    use hikari_theme::{BuiltinTheme, builtin_json};

    #[test]
    fn a_package_is_refused_for_content_the_app_couldnt_load() {
        let checks = content_file_checks();
        let theme = checks.theme.unwrap();
        let black = builtin_json(BuiltinTheme::HighContrastBlack);
        assert_eq!(
            theme(black.as_bytes()).unwrap().theme_type,
            "highContrastDark"
        );
        let unknown_role = black.replacen("\"background\"", "\"backdrop\"", 1);
        assert_eq!(
            theme(unknown_role.as_bytes()).unwrap_err().path,
            "/roles/backdrop"
        );

        let graph = checks.graph.unwrap();
        assert_eq!(graph(br#"{"format": 1, "nodes": []}"#), None);
        assert!(graph(br#"{"format": 1, "nodes": 1}"#).is_some());

        let preset = checks.karaoke_preset.unwrap();
        let ass = "[Script Info]\nTitle: Fade\nDescription: Fades in\n\n[Events]\n\
            Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
            Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,{\\fad(100,0)}\n";
        assert_eq!(preset(ass.as_bytes()), None);
        let shown = ass.replace("Comment:", "Dialogue:");
        assert!(preset(shown.as_bytes()).is_some());

        let layout = checks.layout.unwrap();
        assert!(layout(br#"{"schema": 1, "preset": "editing"}"#).is_some());
        assert!(checks.style_catalogue.unwrap()(b"[V4+ Styles]\n").is_some());
    }
}
