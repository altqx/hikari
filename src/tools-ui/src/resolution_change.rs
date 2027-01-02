use std::sync::Arc;

use gpui::{App, Entity};
use hikari_document::CommandRefusal;
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::{
    DocumentSessionEntity, LogNoticeRequest, LogSeverity, MediaSessionHandle,
    ServiceRegistryGlobal, post_notice,
};
use hikari_tools::resample::{ResampleOptions, TextMeasure, change_resolution};
use hikari_tools::script_resolution::Resolution;

use crate::with_app_i18n;

/// Changes the script's resolution in one undo step and posts what could not be fitted. The text
/// measurer and both warnings of `options` are set here.
pub fn change_resolution_with_notices(
    session: &Entity<DocumentSessionEntity>,
    from: Resolution,
    to: Resolution,
    resample: bool,
    options: ResampleOptions<'static>,
    cx: &mut App,
) -> Result<(), CommandRefusal> {
    let measure = cx
        .try_global::<ServiceRegistryGlobal>()
        .map(|services| Arc::clone(services.0.text_measure()))
        .filter(|port| !port.is_noop());
    let fonts = cx
        .try_global::<MediaSessionHandle>()
        .map(|media| media.0.read(cx).font_environment().clone())
        .unwrap_or_default();
    let leased = |name: &str| fonts.has_face_named(name);
    let falls_back = |font: &str, bold: bool, italic: bool, text: &str| {
        measure
            .as_deref()
            .is_some_and(|measure| fonts.may_fill_in(measure, font, bold, italic, text))
    };
    let mut unscaled: Vec<[String; 3]> = Vec::new();
    let mut unadjusted: Vec<String> = Vec::new();
    let mut note_unscaled = |row: i32, value: &str, tag: &str| {
        unscaled.push([row.to_string(), value.to_owned(), tag.to_owned()]);
    };
    let mut note_unadjusted = |row: i32| unadjusted.push(row.to_string());
    let changed = session.update(cx, |entity, cx| {
        entity.update_session(cx, |session| {
            let options = ResampleOptions {
                stretch: options.stretch,
                edges: options.edges,
                matrix: options.matrix,
                adjust_rotations: options.adjust_rotations,
                frame_height: options.frame_height,
                layout: options.layout,
                measure: TextMeasure {
                    port: measure.as_deref(),
                    leased: Some(&leased),
                    falls_back_to_leased: Some(&falls_back),
                },
                unscaled: Some(&mut note_unscaled),
                unadjusted: Some(&mut note_unadjusted),
            };
            change_resolution(session, from, to, resample, options)
        })
    });
    warn_about(
        "conversion-value-s-could-not-be",
        "conversion-in-line-value-cannot-be",
        &unscaled,
        cx,
    );
    let unadjusted: Vec<_> = unadjusted.into_iter().map(|row| [row]).collect();
    warn_about(
        "conversion-rotated-line-s-could-not",
        "conversion-line-was-only-scaled-it",
        &unadjusted,
        cx,
    );
    changed
}

fn warn_about<const N: usize>(summary: &str, each: &str, found: &[[String; N]], cx: &mut App) {
    if found.is_empty() {
        return;
    }
    let notice = with_app_i18n(cx, |i18n| {
        let mut count = FluentArgs::new();
        count.set("count", FluentValue::from(found.len() as i64));
        let details: Vec<_> = found
            .iter()
            .map(|values| {
                let mut args = FluentArgs::new();
                for (name, value) in ["arg1", "arg2", "arg3"].into_iter().zip(values) {
                    args.set(name, FluentValue::from(value.clone()));
                }
                i18n.format(each, &args).replace('\n', " ")
            })
            .collect();
        LogNoticeRequest::new(
            LogSeverity::Warning,
            i18n.get("conversion-resample-subtitles").into_owned(),
            i18n.format(summary, &count),
        )
        .details(details.join("\n"))
    });
    post_notice(cx, notice);
}
