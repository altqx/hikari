/// Minimum custom font size accepted for `textEditor.fontSize`.
pub const MIN_TEXT_EDITOR_FONT_SIZE: i32 = 6;

/// Maximum custom font size accepted for `textEditor.fontSize`.
pub const MAX_TEXT_EDITOR_FONT_SIZE: i32 = 72;

/// Normalizes a raw `textEditor.fontSize` setting value (`<= 0` means follow the UI font size).
pub fn normalize_text_editor_font_size(raw: i64) -> Option<i32> {
    if raw <= 0 {
        return None;
    }
    let clamped = raw.clamp(
        i64::from(MIN_TEXT_EDITOR_FONT_SIZE),
        i64::from(MAX_TEXT_EDITOR_FONT_SIZE),
    ) as i32;
    Some(clamped)
}

/// Steps the Line editor font size by `delta` points, starting from `fallback_points` when unset.
pub fn step_text_editor_font_size(current: Option<i32>, fallback_points: f32, delta: i32) -> i32 {
    let base = match current {
        Some(points) => points,
        None if fallback_points.is_finite() => fallback_points.round() as i32,
        None => MIN_TEXT_EDITOR_FONT_SIZE,
    }
    .clamp(MIN_TEXT_EDITOR_FONT_SIZE, MAX_TEXT_EDITOR_FONT_SIZE);
    base.saturating_add(delta)
        .clamp(MIN_TEXT_EDITOR_FONT_SIZE, MAX_TEXT_EDITOR_FONT_SIZE)
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_TEXT_EDITOR_FONT_SIZE, MIN_TEXT_EDITOR_FONT_SIZE, normalize_text_editor_font_size,
        step_text_editor_font_size,
    };

    #[test]
    fn font_sizes_stay_between_the_smallest_and_the_largest() {
        assert_eq!(normalize_text_editor_font_size(0), None);
        assert_eq!(normalize_text_editor_font_size(-5), None);
        assert_eq!(
            normalize_text_editor_font_size(3),
            Some(MIN_TEXT_EDITOR_FONT_SIZE)
        );
        assert_eq!(
            normalize_text_editor_font_size(99),
            Some(MAX_TEXT_EDITOR_FONT_SIZE)
        );
        assert_eq!(step_text_editor_font_size(None, 10.0, 1), 11);
        assert_eq!(step_text_editor_font_size(None, 10.0, -1), 9);
        assert_eq!(step_text_editor_font_size(None, 10.4, 1), 11);
        assert_eq!(
            step_text_editor_font_size(Some(MIN_TEXT_EDITOR_FONT_SIZE), 10.0, -1),
            MIN_TEXT_EDITOR_FONT_SIZE
        );
        assert_eq!(
            step_text_editor_font_size(Some(MAX_TEXT_EDITOR_FONT_SIZE), 10.0, 1),
            MAX_TEXT_EDITOR_FONT_SIZE
        );
        assert_eq!(
            step_text_editor_font_size(Some(MAX_TEXT_EDITOR_FONT_SIZE), 10.0, i32::MAX),
            MAX_TEXT_EDITOR_FONT_SIZE
        );
        assert_eq!(
            step_text_editor_font_size(None, f32::NAN, 0),
            MIN_TEXT_EDITOR_FONT_SIZE
        );
    }
}
