use hikari_document::SubtitleDocument;
use hikari_editor_core::{
    MAX_TAG_TRANSFER_STYLES, MAX_TAG_TRANSFER_UNITS, decode_styles, has_unplaced_runs,
    read_original_tags,
};
use hikari_grid_core::UnplacedRunsFn;
use hikari_subtitle::{Line, StyleValues, style_count};

pub(crate) fn unplaced_runs_rule(document: &SubtitleDocument) -> Option<UnplacedRunsFn> {
    if style_count(document) > MAX_TAG_TRANSFER_STYLES {
        return None;
    }
    let styles = decode_styles(document);
    Some(Box::new(move |line| line_has_unplaced_runs(line, &styles)))
}

fn line_has_unplaced_runs(line: &Line, styles: &[StyleValues]) -> bool {
    let readable = |text: &[u8]| text.len() <= 3 * MAX_TAG_TRANSFER_UNITS;
    if line.comment
        || line.translation().is_empty()
        || !readable(&line.text)
        || !readable(line.translation())
    {
        return false;
    }
    let units =
        |text: &[u8]| -> Vec<u16> { String::from_utf8_lossy(text).encode_utf16().collect() };
    let name = String::from_utf8_lossy(&line.style);
    let base = styles
        .iter()
        .find(|style| String::from_utf8_lossy(&style.name) == name)
        .or_else(|| styles.first());
    let tags = read_original_tags(&units(&line.text), base, styles);
    has_unplaced_runs(&tags, &units(line.translation()))
}

#[cfg(test)]
mod tests {
    use hikari_grid_core::LineTableModel;

    use super::*;

    fn translated(styles: &str, events: &str) -> SubtitleDocument {
        let text = format!(
            "[Script Info]\nScriptType: v4.00+\nTLMode: Yes\nTLMode Style: O\n\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, \
         BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, \
         BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         {styles}\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         {events}"
        );
        SubtitleDocument::new(hikari_ass::load_ass(text.as_bytes()).document)
    }

    #[test]
    fn translations_that_leave_original_formatting_unplaced_are_marked() {
        const REGULAR: &str = "Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1";
        const BOLD: &str = "Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,-1,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1";

        let mut model = LineTableModel::new();
        model.set_document(
            &translated(
                &format!("Style: Default,{REGULAR}\nStyle: O,{REGULAR}\n"),
                "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,{\\i1}Wall {\\b1}high\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}Mur wysoki\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,O,,0,0,0,,{\\i1}Wall {\\b1}high\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\i1}Mur {\\b1}wysoki\n",
            ),
            None,
        );
        let marks =
            |model: &LineTableModel| [model.has_unplaced_runs(0), model.has_unplaced_runs(1)];
        assert_eq!(marks(&model), [false, false]);
        model.set_run_marks(Some(unplaced_runs_rule));
        assert_eq!(marks(&model), [true, false]);

        let mut draft = model.record_at(0).unwrap().clone();
        draft.set_translation(b"{\\i1}Mur {\\b1}wysoki".to_vec());
        model.set_draft(Some(draft));
        assert_eq!(marks(&model), [false, false]);
        model.set_draft(None);
        assert_eq!(marks(&model), [true, false]);
        model.set_run_marks(None);
        assert_eq!(marks(&model), [false, false]);

        let mut missing_style = LineTableModel::new();
        missing_style.set_run_marks(Some(unplaced_runs_rule));
        missing_style.set_document(
            &translated(
                &format!("Style: Heavy,{BOLD}\n"),
                "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,A {\\b0}B{\\b1} C\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Missing,,0,0,0,,X Y {\\b1}Z\n",
            ),
            None,
        );
        assert!(missing_style.has_unplaced_runs(0));
    }
}
