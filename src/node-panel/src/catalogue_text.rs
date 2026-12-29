use hikari_i18n::I18n;
use hikari_node_effects::{
    FieldSpec, NodeSpec, field_spec, node_catalogue, node_spec, plugin_node, plugin_nodes,
};

struct CategoryTextEntry {
    category: &'static str,
    source_key: &'static str,
}

struct OperationNoteEntry {
    op: &'static str,
    note: &'static str,
}

const NODE_TITLES: &[(&str, &str)] = &[
    ("units.for_each", "For each"),
    ("units.repeat", "Repeat"),
    ("units.frames", "Frames"),
    ("units.clip_gradient", "Clip gradient"),
    ("units.array", "Array"),
    ("units.particles", "Particles"),
    ("units.highlights", "Highlights"),
    ("units.inline_fx", "Inline-fx"),
    ("units.info", "Unit info"),
    ("units.source_tags", "Source tags"),
    ("values.number", "Number"),
    ("values.text", "Text"),
    ("values.colour", "Colour"),
    ("values.point", "Point"),
    ("values.choose", "Choose"),
    ("math.calculate", "Calculate"),
    ("math.compare", "Compare"),
    ("math.progress", "Progress"),
    ("math.random", "Random"),
    ("time.retime", "Retime"),
    ("time.stagger", "Stagger"),
    ("tags.tag", "Tag"),
    ("tags.tags", "Several tags"),
    ("tags.move", "Move"),
    ("tags.fade", "Fade"),
    ("tags.transform", "Transform"),
    ("colours.gradient", "Gradient"),
    ("audio.peaks", "Audio peaks"),
    ("drawings.shape", "Shape"),
    ("drawings.text", "Text to drawing"),
    ("drawings.combine", "Combine drawings"),
    ("text.join", "Join"),
    ("output.build", "Build"),
    ("output.emit", "Emit"),
    ("groups.group", "Group"),
    ("groups.input", "Group input"),
    ("groups.output", "Group output"),
    ("lua.code", "Lua"),
    ("units.texture_levels", "Texture levels"),
    ("drawings.trace", "Trace"),
    ("textures.noise", "Noise"),
    ("textures.pattern", "Pattern"),
    ("textures.sample", "Sample"),
    ("textures.cells", "Cells"),
    ("textures.mix", "Mix"),
    ("textures.adjust", "Adjust"),
    ("textures.image", "Image"),
];

const CATEGORIES_TEXT: &[CategoryTextEntry] = &[
    CategoryTextEntry {
        category: "units",
        source_key: "Units",
    },
    CategoryTextEntry {
        category: "values",
        source_key: "Values",
    },
    CategoryTextEntry {
        category: "math",
        source_key: "Math",
    },
    CategoryTextEntry {
        category: "time",
        source_key: "Time",
    },
    CategoryTextEntry {
        category: "tags",
        source_key: "Tags",
    },
    CategoryTextEntry {
        category: "colours",
        source_key: "Colours",
    },
    CategoryTextEntry {
        category: "audio",
        source_key: "Audio",
    },
    CategoryTextEntry {
        category: "drawings",
        source_key: "Drawings",
    },
    CategoryTextEntry {
        category: "textures",
        source_key: "Textures",
    },
    CategoryTextEntry {
        category: "text",
        source_key: "Text",
    },
    CategoryTextEntry {
        category: "output",
        source_key: "Output",
    },
    CategoryTextEntry {
        category: "groups",
        source_key: "Groups",
    },
    CategoryTextEntry {
        category: "lua",
        source_key: "Lua",
    },
];

const CALCULATE_NOTES: &[OperationNoteEntry] = &[
    OperationNoteEntry {
        op: "add",
        note: "A plus B.",
    },
    OperationNoteEntry {
        op: "subtract",
        note: "A minus B.",
    },
    OperationNoteEntry {
        op: "multiply",
        note: "A times B.",
    },
    OperationNoteEntry {
        op: "divide",
        note: "A divided by B.",
    },
    OperationNoteEntry {
        op: "modulo",
        note: "What is left of A after taking away whole multiples of B.",
    },
    OperationNoteEntry {
        op: "power",
        note: "A to the power of B.",
    },
    OperationNoteEntry {
        op: "minimum",
        note: "The smaller of A and B.",
    },
    OperationNoteEntry {
        op: "maximum",
        note: "The larger of A and B.",
    },
    OperationNoteEntry {
        op: "floor",
        note: "Rounds A down to a whole number.",
    },
    OperationNoteEntry {
        op: "ceil",
        note: "Rounds A up to a whole number.",
    },
    OperationNoteEntry {
        op: "round",
        note: "Rounds A to the nearest whole number; halves go up.",
    },
    OperationNoteEntry {
        op: "absolute",
        note: "A without its sign.",
    },
    OperationNoteEntry {
        op: "negate",
        note: "A with its sign flipped.",
    },
    OperationNoteEntry {
        op: "sine",
        note: "The sine of A degrees, rounded to millionths.",
    },
    OperationNoteEntry {
        op: "cosine",
        note: "The cosine of A degrees, rounded to millionths.",
    },
    OperationNoteEntry {
        op: "clamp",
        note: "Keeps Value between Low and High.",
    },
    OperationNoteEntry {
        op: "lerp",
        note: "The point T of the way from A to B: 0 gives A, 1 gives B.",
    },
    OperationNoteEntry {
        op: "map_range",
        note: "Moves Value from one range to the same place in another.",
    },
    OperationNoteEntry {
        op: "snap",
        note: "Rounds Value to the nearest multiple of Step.",
    },
    OperationNoteEntry {
        op: "sign",
        note: "1 when A is above 0, -1 when it is below, 0 when it is 0.",
    },
    OperationNoteEntry {
        op: "fraction",
        note: "The part of A after the decimal point.",
    },
    OperationNoteEntry {
        op: "square_root",
        note: "The square root of A. A below 0 gives 0 and a problem.",
    },
    OperationNoteEntry {
        op: "log",
        note: "The natural log of A, rounded to millionths. A of 0 or less gives 0 and a problem.",
    },
    OperationNoteEntry {
        op: "exp",
        note: "Raises e to the power of A, rounded to millionths.",
    },
    OperationNoteEntry {
        op: "tangent",
        note: "The tangent of A degrees, rounded to millionths.",
    },
    OperationNoteEntry {
        op: "atan2",
        note: "The angle of the point (X, Y) in degrees, counter-clockwise from the right, rounded to millionths.",
    },
    OperationNoteEntry {
        op: "distance",
        note: "How far it is from From to To.",
    },
    OperationNoteEntry {
        op: "angle",
        note: "The direction from From to To in degrees, as \\frz turns: up and right is 45.",
    },
    OperationNoteEntry {
        op: "wave_sine",
        note: "Rises smoothly from Low to High and back as Phase goes from 0 to 1, then repeats.",
    },
    OperationNoteEntry {
        op: "wave_triangle",
        note: "Rises straight from Low to High and back as Phase goes from 0 to 1, then repeats.",
    },
    OperationNoteEntry {
        op: "wave_square",
        note: "Low for the first half as Phase goes from 0 to 1, High for the second, then repeats.",
    },
    OperationNoteEntry {
        op: "wave_saw",
        note: "Rises straight from Low to High as Phase goes from 0 to 1, then jumps back to Low.",
    },
    OperationNoteEntry {
        op: "ease",
        note: "Keeps T between 0 and 1, then eases it by the curve.",
    },
];

pub(crate) fn plain_without_backticks(summary: &str) -> String {
    let mut out = String::with_capacity(summary.len());
    let mut rest = summary;
    while let Some((before, after)) = rest.split_once('`') {
        let Some((code, tail)) = after.split_once('`') else {
            break;
        };
        out.push_str(before);
        out.push_str(code);
        rest = tail;
    }
    out.push_str(rest);
    out
}

fn lookup_nodes_ftl<'a>(catalog: &'a I18n, source: &str) -> Option<std::borrow::Cow<'a, str>> {
    let base = format!(
        "{}-{}",
        hikari_i18n::id::context_slug("HikariSub.Nodes"),
        hikari_i18n::id::source_slug(source)
    );
    if let Some(found) = catalog.try_get(&base) {
        return Some(found);
    }
    let hashed = format!(
        "{base}-{}",
        hikari_i18n::id::sha256_hex8("HikariSub.Nodes", source, "")
    );
    catalog.try_get(&hashed)
}

fn translate_nodes_source(i18n: Option<&I18n>, source: &str) -> String {
    if let Some(catalog) = i18n
        && let Some(found) = lookup_nodes_ftl(catalog, source)
    {
        return found.into_owned();
    }
    source.to_owned()
}

pub fn node_title(node_type: &str, i18n: Option<&I18n>) -> String {
    if let Some(plugin) = plugin_node(node_type) {
        return plugin.title.clone();
    }
    if let Some((_, title)) = NODE_TITLES.iter().find(|(id, _)| *id == node_type) {
        return translate_nodes_source(i18n, title);
    }
    node_type.to_owned()
}

fn built_in_node(node_type: &str) -> Option<&'static NodeSpec> {
    node_catalogue().iter().find(|spec| spec.id == node_type)
}

pub fn node_summary(node_type: &str, i18n: Option<&I18n>) -> String {
    if let Some(plugin) = plugin_node(node_type) {
        return plugin.spec.summary.clone();
    }
    built_in_node(node_type)
        .map(|spec| translate_nodes_source(i18n, &interface_copy(&spec.summary)))
        .unwrap_or_default()
}

pub fn node_field_summary(node_type: &str, field: &str, i18n: Option<&I18n>) -> String {
    if let Some(plugin) = plugin_node(node_type) {
        return field_spec(&plugin.spec, field)
            .map(|f| f.summary.clone())
            .unwrap_or_default();
    }
    built_in_node(node_type)
        .and_then(|spec| field_spec(spec, field))
        .map(|f| translate_nodes_source(i18n, &interface_copy(&f.summary)))
        .unwrap_or_default()
}

pub fn node_category_title(category: &str, i18n: Option<&I18n>) -> String {
    for plugin in plugin_nodes() {
        if plugin.spec.category == category {
            return plugin.plugin_name;
        }
    }
    if let Some(entry) = CATEGORIES_TEXT.iter().find(|c| c.category == category) {
        return translate_nodes_source(i18n, entry.source_key);
    }
    category.to_owned()
}

pub fn calculate_note(op: &str, i18n: Option<&I18n>) -> String {
    if let Some(entry) = CALCULATE_NOTES.iter().find(|n| n.op == op) {
        return translate_nodes_source(i18n, entry.note);
    }
    String::new()
}

fn try_text(i18n: Option<&I18n>, key: &str) -> Option<String> {
    let text = |catalog: &I18n| catalog.try_get(key).map(|s| s.into_owned());
    match i18n {
        Some(catalog) => text(catalog),
        None => hikari_i18n::with_bundled(text),
    }
}

pub fn choice_title(node_type: &str, field: &str, value: &str, i18n: Option<&I18n>) -> String {
    if let Some(spec) = node_spec(node_type)
        && let Some(f) = field_spec(&spec, field)
        && let Some(opt) = f.choices_meta.iter().find(|c| c.id == value)
    {
        return try_text(i18n, &opt.label_key).unwrap_or_default();
    }
    String::new()
}

pub fn choice_group_title(
    node_type: &str,
    field: &str,
    value: &str,
    i18n: Option<&I18n>,
) -> Option<String> {
    let spec = node_spec(node_type)?;
    let f = field_spec(&spec, field)?;
    let opt = f.choices_meta.iter().find(|c| c.id == value)?;
    try_text(i18n, opt.group_key.as_deref()?)
}

pub fn field_display_name(field_name: &str, i18n: Option<&I18n>) -> String {
    let key = format!("nodes-field-{}", field_name.replace('_', "-"));
    try_text(i18n, &key).unwrap_or_else(|| spaced_label(field_name))
}

pub(crate) fn spaced_label(name: &str) -> String {
    let spaced = name.replace('_', " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => {
            let mut out = first.to_uppercase().to_string();
            out.push_str(chars.as_str());
            out
        }
        None => String::new(),
    }
}

fn interface_copy(summary: &str) -> String {
    let mut out = String::with_capacity(summary.len());
    let chars: Vec<char> = summary.chars().collect();
    let mut i = 0;
    let mut opening_quote = true;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '"' {
            out.push(if opening_quote { '“' } else { '”' });
            opening_quote = !opening_quote;
            i += 1;
            continue;
        }
        if ch == '\'' {
            let prev_word = i > 0 && (chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
            let next_word =
                i + 1 < chars.len() && (chars[i + 1].is_alphanumeric() || chars[i + 1] == '_');
            if prev_word || next_word {
                out.push('’');
                i += 1;
                continue;
            }
        }
        let prev_word = i > 0 && (chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
        if !prev_word {
            let word = ["Line", "Document"]
                .into_iter()
                .find(|w| w.chars().eq(chars[i..].iter().copied().take(w.len())));
            if let Some(w) = word {
                let after = i + w.len();
                let next_ok = after >= chars.len()
                    || (!chars[after].is_alphanumeric() && chars[after] != '_');
                if next_ok {
                    let trimmed = out.trim_end();
                    let lower = trimmed
                        .chars()
                        .last()
                        .is_some_and(|c| !matches!(c, '.' | '!' | '?' | ':'));
                    if lower {
                        out.push(w.chars().next().unwrap().to_ascii_lowercase());
                        out.push_str(&w[1..]);
                    } else {
                        out.push_str(w);
                    }
                    i += w.len();
                    continue;
                }
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

pub fn untranslated_catalogue_text(catalogue: &[NodeSpec], i18n: Option<&I18n>) -> Vec<String> {
    let mut missing = Vec::new();
    for spec in catalogue {
        if !NODE_TITLES.iter().any(|(id, _)| *id == spec.id) {
            missing.push(spec.id.clone());
        }
        if !CATEGORIES_TEXT.iter().any(|c| c.category == spec.category) {
            missing.push(spec.category.clone());
        }
        for field in &spec.fields {
            check_field_text(spec, field, i18n, &mut missing);
        }
        if spec.id == "math.calculate"
            && let Some(op_field) = field_spec(spec, "op")
        {
            for op in &op_field.choices {
                if calculate_note(op, i18n).is_empty() {
                    missing.push(format!("{}.op.{op}", spec.id));
                }
            }
        }
    }
    missing
}

fn check_field_text(
    spec: &NodeSpec,
    field: &FieldSpec,
    i18n: Option<&I18n>,
    missing: &mut Vec<String>,
) {
    let any_title = field
        .choices
        .iter()
        .any(|c| !choice_title(&spec.id, &field.name, c, i18n).is_empty());
    if any_title {
        for c in &field.choices {
            if choice_title(&spec.id, &field.name, c, i18n).is_empty() {
                missing.push(format!("{}.{}.{c}", spec.id, field.name));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_node_and_field_in_the_catalogue_has_text() {
        let missing = untranslated_catalogue_text(node_catalogue(), Some(&I18n::bundled()));
        assert_eq!(missing, Vec::<String>::new());
    }

    #[test]
    fn every_catalogue_text_entry_resolves_in_nodes_ftl() {
        let i18n = I18n::bundled();
        for (node_type, title) in NODE_TITLES {
            assert!(
                lookup_nodes_ftl(&i18n, title).is_some(),
                "missing nodes.ftl key for node title {node_type} ({title:?})"
            );
        }
        for spec in node_catalogue() {
            let summary = interface_copy(&spec.summary);
            assert!(
                lookup_nodes_ftl(&i18n, &summary).is_some(),
                "missing nodes.ftl key for node summary {} ({summary:?})",
                spec.id
            );
            for field in &spec.fields {
                let summary = interface_copy(&field.summary);
                assert!(
                    lookup_nodes_ftl(&i18n, &summary).is_some(),
                    "missing nodes.ftl key for field summary {}.{} ({summary:?})",
                    spec.id,
                    field.name
                );
            }
        }
        for entry in CATEGORIES_TEXT {
            assert!(
                lookup_nodes_ftl(&i18n, entry.source_key).is_some(),
                "missing nodes.ftl key for category {} ({:?})",
                entry.category,
                entry.source_key
            );
        }
        for entry in CALCULATE_NOTES {
            assert!(
                lookup_nodes_ftl(&i18n, entry.note).is_some(),
                "missing nodes.ftl key for calculate op {} ({:?})",
                entry.op,
                entry.note
            );
        }
    }
}
