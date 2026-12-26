use std::path::{Path, PathBuf};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Window, div, px,
};
use hikari_ass::ass_time_text;
use hikari_ass::lyrics_import::{
    ImportedLyrics, LyricsFormat, LyricsOptions, LyricsProblem, LyricsProblemKind,
    MAX_LYRICS_FILE_SIZE, MAX_TTML_DEPTH, lyrics_encrypted, lyrics_format_of, read_lyrics,
};
use hikari_audio_core::lyrics_insert::add_lyrics_lines;
use hikari_document::SubtitleDocument;
use hikari_i18n::FluentValue;
use hikari_settings::{WindowId, ids};
use hikari_shell::controls::{SpinBox, SpinBoxEvent};
use hikari_shell::{
    DialogContent, FileDialogRole, LocaleDirectionExt as _, lyrics_filters, program_direction,
};
use hikari_text_encoding::{LyricsEncoding, detect_lyrics_encoding, lyrics_utf8};
use hikari_theme::UiFont;
use serde_json::{Map, Value, json};

use super::active_session;
use super::kit::{
    self, DialogBody, Palette, body_column, button, caption_cells, caption_grid, combo,
    field_error, label, menu_heading, mirrored_row, radio, spin_box, tr, tr_args,
};
use super::text_import::{
    ImportTarget, choose_file, could_not_read, import_target, open_as_new_file,
};
use super::{set_setting_text, setting_text};

const DIALOG_ID: &str = "lyricsImport";
const PREVIEW_ROWS: usize = 3;
const MAX_LENGTH_MS: i64 = 3_600_000;
const ENCODINGS: [(LyricsEncoding, &str); 7] = [
    (LyricsEncoding::Utf8, "UTF-8"),
    (LyricsEncoding::Utf16Le, "UTF-16 LE"),
    (LyricsEncoding::Utf16Be, "UTF-16 BE"),
    (LyricsEncoding::Gb18030, "GB18030"),
    (LyricsEncoding::Big5, "Big5"),
    (LyricsEncoding::ShiftJis, "Shift_JIS"),
    (LyricsEncoding::EucKr, "EUC-KR"),
];

pub(super) fn pick_and_open(shell: WindowId, cx: &mut App) {
    choose_file(
        "documents-import-lyrics",
        FileDialogRole::Custom("lyrics"),
        lyrics_filters(),
        shell,
        cx,
        open_path,
    );
}

pub(super) fn open_path(path: PathBuf, shell: WindowId, cx: &mut App) {
    let format = path
        .extension()
        .and_then(|e| lyrics_format_of(&e.to_string_lossy().to_lowercase()));
    let bytes = format.and_then(|_| read_capped(&path).ok());
    let (Some(format), Some(bytes)) = (format, bytes) else {
        could_not_read("documents-import-lyrics", &path, cx);
        return;
    };
    kit::close_dialog(DIALOG_ID, shell, cx);
    kit::open_dialog(DIALOG_ID, true, shell, cx, move |window, cx| {
        LyricsImportDialog::new(path, format, bytes, shell, window, cx)
    });
}

fn read_capped(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    let mut out = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_LYRICS_FILE_SIZE as u64 + 1)
        .read_to_end(&mut out)?;
    Ok(out)
}

/// Why the lyrics file `name` could not be read, in the program language.
pub fn lyrics_problem_text(name: &str, problem: &LyricsProblem, cx: &App) -> String {
    let mut excerpt = String::from_utf8_lossy(&problem.excerpt).into_owned();
    if excerpt.chars().count() > 60 {
        excerpt = excerpt.chars().take(59).collect::<String>() + "\u{2026}";
    }
    let arg = |v: String| FluentValue::from(v);
    let what = match problem.kind {
        LyricsProblemKind::NotUtf8 => tr(cx, "documents-the-text-is-not-utf").to_string(),
        LyricsProblemKind::UnreadableTime => {
            tr_args(cx, "documents-is-not-a-time", &[("arg1", arg(excerpt))])
        }
        LyricsProblemKind::TimeGoesBack => tr_args(
            cx,
            "documents-the-word-at-starts-before",
            &[("arg1", arg(excerpt))],
        ),
        LyricsProblemKind::EndBeforeBegin => tr_args(
            cx,
            "documents-the-end-is-earlier-than",
            &[("arg1", arg(excerpt))],
        ),
        LyricsProblemKind::OutsideParent => tr_args(
            cx,
            "documents-the-time-is-outside-the",
            &[("arg1", arg(excerpt))],
        ),
        LyricsProblemKind::MissingTime => {
            tr_args(cx, "documents-has-no-time", &[("arg1", arg(excerpt))])
        }
        LyricsProblemKind::RepeatedWordLine => {
            tr(cx, "documents-a-line-with-word-times").to_string()
        }
        LyricsProblemKind::NotWellFormed => tr_args(
            cx,
            "documents-the-xml-is-broken-at",
            &[("arg1", arg(excerpt))],
        ),
        LyricsProblemKind::NotTtml => tr_args(
            cx,
            "documents-is-not-a-ttml-document",
            &[("arg1", arg(excerpt))],
        ),
        LyricsProblemKind::TooDeep => tr_args(
            cx,
            "documents-the-elements-are-nested-more",
            &[
                ("arg1", arg(MAX_TTML_DEPTH.to_string())),
                ("arg2", arg(excerpt)),
            ],
        ),
        LyricsProblemKind::TooLarge => tr(cx, "documents-it-is-too-large-for").to_string(),
        LyricsProblemKind::NoLyrics => tr(cx, "documents-it-has-no-timed-lyrics").to_string(),
        LyricsProblemKind::Encrypted => tr(cx, "documents-it-is-encrypted-decode-it").to_string(),
    };
    if problem.line > 0 {
        tr_args(
            cx,
            "documents-could-not-import-line-nothing",
            &[
                ("arg1", arg(name.to_owned())),
                ("arg2", arg(problem.line.to_string())),
                ("arg3", arg(what)),
            ],
        )
    } else {
        tr_args(
            cx,
            "documents-could-not-import-nothing-was",
            &[("arg1", arg(name.to_owned())), ("arg2", arg(what))],
        )
    }
}

fn seconds_box(name: &str, ms: i64, window: &mut Window, cx: &mut App) -> Entity<SpinBox> {
    let name = tr(cx, name);
    cx.new(|cx| {
        let mut spin = SpinBox::new(ms / 10, 0, MAX_LENGTH_MS / 10, window, cx);
        spin.set_aria_label(name, cx);
        spin.set_step(10);
        spin.set_decimals(2, window, cx);
        spin
    })
}

struct LyricsImportDialog {
    shell: WindowId,
    focus: FocusHandle,
    default_button: FocusHandle,
    file_name: SharedString,
    format: LyricsFormat,
    bytes: Vec<u8>,
    encrypted: bool,
    detected: LyricsEncoding,
    encoding: LyricsEncoding,
    gap_on: bool,
    gap_ms: i64,
    last_line_ms: i64,
    gap: Entity<SpinBox>,
    last_line: Entity<SpinBox>,
    lyrics: Option<ImportedLyrics>,
    preview: Vec<(String, String, String)>,
    problem: Option<SharedString>,
    target: ImportTarget,
    into_open_file: bool,
    _subs: Vec<Subscription>,
}

impl LyricsImportDialog {
    fn new(
        path: PathBuf,
        format: LyricsFormat,
        bytes: Vec<u8>,
        shell: WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let saved: Map<String, Value> =
            serde_json::from_str(&setting_text(ids::LYRICS_IMPORT_OPTIONS, shell, cx))
                .unwrap_or_default();
        let gap_ms = saved
            .get("gap")
            .and_then(Value::as_i64)
            .unwrap_or(200)
            .clamp(0, MAX_LENGTH_MS);
        let gap_on = saved.get("gapOn").and_then(Value::as_bool).unwrap_or(false);
        let last_line_ms = saved
            .get("lastLine")
            .and_then(Value::as_i64)
            .unwrap_or(5000)
            .clamp(0, MAX_LENGTH_MS);
        let gap = seconds_box("documents-gap-s", gap_ms, window, cx);
        gap.update(cx, |spin, cx| spin.set_disabled(!gap_on, cx));
        let last_line = seconds_box("documents-last-line-lasts-s", last_line_ms, window, cx);
        let subs = vec![
            cx.subscribe(&gap, |this, _, _: &SpinBoxEvent, cx| this.take_seconds(cx)),
            cx.subscribe(&last_line, |this, _, _: &SpinBoxEvent, cx| {
                this.take_seconds(cx)
            }),
        ];
        let encrypted = lyrics_encrypted(&bytes, format);
        let detected = detect_lyrics_encoding(&bytes);
        let target = import_target(shell, cx);
        let mut this = Self {
            shell,
            focus: cx.focus_handle(),
            default_button: cx.focus_handle().tab_stop(true),
            file_name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
                .into(),
            format,
            bytes,
            encrypted,
            detected,
            encoding: detected,
            gap_on,
            gap_ms,
            last_line_ms,
            gap,
            last_line,
            lyrics: None,
            preview: Vec::new(),
            problem: None,
            into_open_file: target.open_file_available,
            target,
            _subs: subs,
        };
        this.reread(cx);
        this
    }

    fn options(&self) -> LyricsOptions {
        LyricsOptions {
            gap: self.gap_on.then_some(self.gap_ms),
            last_line: self.last_line_ms,
        }
    }

    fn take_seconds(&mut self, cx: &mut Context<Self>) {
        let gap_ms = self.gap.read(cx).value() * 10;
        let last_line_ms = self.last_line.read(cx).value() * 10;
        if (gap_ms, last_line_ms) != (self.gap_ms, self.last_line_ms) {
            self.gap_ms = gap_ms;
            self.last_line_ms = last_line_ms;
            self.options_changed(cx);
        }
    }

    fn options_changed(&mut self, cx: &mut Context<Self>) {
        set_setting_text(
            ids::LYRICS_IMPORT_OPTIONS,
            json!({ "gapOn": self.gap_on, "gap": self.gap_ms, "lastLine": self.last_line_ms })
                .to_string(),
            cx,
        );
        self.reread(cx);
    }

    fn reread(&mut self, cx: &mut Context<Self>) {
        self.lyrics = None;
        self.preview.clear();
        self.problem = None;
        if !self.encrypted {
            match lyrics_utf8(&self.bytes, self.encoding) {
                None => self.problem = Some(tr(cx, "documents-the-file-is-not-text-57197c18")),
                Some(text) => match read_lyrics(&text, self.format, self.options()) {
                    Ok(read) => {
                        self.preview = SubtitleDocument::new(read.load.document.clone())
                            .lines()
                            .take(PREVIEW_ROWS)
                            .map(|line| {
                                (
                                    ass_time_text(line.start.value.microseconds() / 1000),
                                    ass_time_text(line.end.value.microseconds() / 1000),
                                    String::from_utf8_lossy(&line.text).into_owned(),
                                )
                            })
                            .collect();
                        self.lyrics = Some(read);
                    }
                    Err(problem) => {
                        self.problem =
                            Some(lyrics_problem_text(&self.file_name, &problem, cx).into())
                    }
                },
            }
        }
        cx.notify();
    }

    fn set_gap_on(&mut self, on: bool, cx: &mut Context<Self>) {
        self.gap_on = on;
        self.gap.update(cx, |spin, cx| spin.set_disabled(!on, cx));
        self.options_changed(cx);
    }

    fn format_text(&self, cx: &App) -> String {
        let Some(lyrics) = &self.lyrics else {
            return String::new();
        };
        let format = match self.format {
            LyricsFormat::Lrc => tr(cx, "documents-lrc"),
            LyricsFormat::Ttml => tr(cx, "documents-ttml"),
            LyricsFormat::Krc => tr(cx, "documents-kugou-krc-decoded"),
            LyricsFormat::Qrc => tr(cx, "documents-qq-music-qrc-decoded"),
        };
        let timing = if lyrics.facts.word_timed {
            tr(cx, "documents-word-timed")
        } else {
            tr(cx, "documents-line-timed")
        };
        let lines = tr_args(
            cx,
            "documents-lines",
            &[("count", FluentValue::from(lyrics.facts.lines))],
        );
        [format.to_string(), timing.to_string(), lines].join(" · ")
    }

    fn song_text(&self, cx: &App) -> String {
        let Some(lyrics) = &self.lyrics else {
            return String::new();
        };
        let mut parts: Vec<String> = [&lyrics.facts.title, &lyrics.facts.artist]
            .into_iter()
            .filter(|p| !p.is_empty())
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect();
        if lyrics.facts.offset != 0 {
            let sign = if lyrics.facts.offset > 0 { "+" } else { "" };
            parts.push(tr_args(
                cx,
                "documents-offset-s-applied",
                &[(
                    "arg1",
                    FluentValue::from(format!("{sign}{:.3}", lyrics.facts.offset as f64 / 1000.0)),
                )],
            ));
        }
        parts.join(" · ")
    }

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for spin in [&self.gap, &self.last_line] {
            spin.update(cx, |spin, cx| spin.commit(window, cx));
        }
        self.take_seconds(cx);
        let Some(lyrics) = &self.lyrics else {
            return;
        };
        if self.into_open_file {
            let style = self
                .target
                .styles
                .get(self.target.style)
                .cloned()
                .unwrap_or_else(|| "Default".into());
            let document = SubtitleDocument::new(lyrics.load.document.clone());
            let Some((_, entity)) = active_session(self.shell, cx) else {
                return;
            };
            let added = entity.update(cx, |s, cx| {
                s.update_session(cx, |session| {
                    add_lyrics_lines(session, &document, style.as_bytes()).is_ok()
                })
            });
            if !added {
                return;
            }
        } else {
            open_as_new_file(
                SubtitleDocument::new(lyrics.load.document.clone()),
                self.shell,
                cx,
            );
        }
        kit::finish(DIALOG_ID, self.shell, true, cx);
    }
}

impl Focusable for LyricsImportDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DialogBody for LyricsImportDialog {
    fn title(&self, cx: &App) -> SharedString {
        tr(cx, "documents-import-lyrics")
    }

    fn natural_width(&self) -> f32 {
        648.0
    }

    fn default_button(&self, _cx: &App) -> Option<FocusHandle> {
        (self.lyrics.is_some()).then(|| self.default_button.clone())
    }

    fn press_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.import(window, cx);
    }
}

impl DialogContent for LyricsImportDialog {
    fn leading_actions(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shell = self.shell;
        vec![
            button(
                "lyricsImportChooseAnother",
                tr(cx, "documents-choose-another-file"),
                false,
                true,
                move |_, _, cx| {
                    kit::finish(DIALOG_ID, shell, false, cx);
                    pick_and_open(shell, cx);
                },
            )
            .into_any_element(),
        ]
    }

    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shell = self.shell;
        vec![
            button(
                "lyricsImportImport",
                tr(cx, "documents-import"),
                true,
                self.lyrics.is_some(),
                cx.listener(|this, _, window, cx| this.import(window, cx)),
            )
            .track_focus(&self.default_button)
            .into_any_element(),
            button(
                "lyricsImportCancel",
                tr(cx, "documents-cancel"),
                false,
                true,
                move |_, _, cx| kit::finish(DIALOG_ID, shell, false, cx),
            )
            .into_any_element(),
        ]
    }
}

impl Render for LyricsImportDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let readable = !self.encrypted;
        let can_import = self.lyrics.is_some();
        let song = self.song_text(cx);
        let encodings: Vec<SharedString> = ENCODINGS
            .iter()
            .map(|(e, name)| {
                if *e == self.detected {
                    tr_args(
                        cx,
                        "documents-detected-dd2e45fc",
                        &[("arg1", FluentValue::from(*name))],
                    )
                    .into()
                } else {
                    SharedString::new_static(name)
                }
            })
            .collect();
        let current = ENCODINGS.iter().position(|(e, _)| *e == self.encoding);
        let grid = caption_grid(cx)
            .items_center()
            .gap_x(px(12.0))
            .gap_y(px(4.0))
            .children(form_cells(
                tr(cx, "documents-file"),
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_align_by(&self.file_name)
                    .child(self.file_name.clone()),
                cx,
            ))
            .when(can_import, |d| {
                d.children(form_cells(
                    tr(cx, "documents-format"),
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(p.muted)
                        .child(self.format_text(cx)),
                    cx,
                ))
            })
            .when(!song.is_empty(), |d| {
                d.children(form_cells(
                    tr(cx, "documents-song"),
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(p.muted)
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_align_by(&song)
                        .child(song),
                    cx,
                ))
            })
            .when(readable, |d| {
                d.children(form_cells(
                    tr(cx, "documents-encoding"),
                    combo(
                        "lyricsImportEncoding",
                        tr(cx, "documents-encoding"),
                        &encodings,
                        current,
                        Some(260.0),
                        cx.listener(|this, i: &usize, _, cx| {
                            this.encoding = ENCODINGS[*i].0;
                            this.reread(cx);
                        }),
                    ),
                    cx,
                ))
            });
        let encrypted = self.encrypted.then(|| {
            let headline = if self.format == LyricsFormat::Krc {
                tr(cx, "documents-this-kugou-lyrics-file-is")
            } else {
                tr(cx, "documents-this-qq-music-lyrics-file")
            };
            div()
                .bg(p.raised)
                .border_1()
                .border_color(p.line)
                .p(px(9.0))
                .flex()
                .flex_row_for(program_direction(cx))
                .gap(px(10.0))
                .child(kit::icon(
                    "notice-warning",
                    16.0,
                    p.roles.warning(),
                    window,
                    cx,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(headline)
                        .child(
                            div()
                                .text_color(p.muted)
                                .child(tr(cx, "documents-decode-it-to-text-with")),
                        ),
                )
        });
        let preview = self.lyrics.as_ref().map(|lyrics| {
            let rows: Vec<_> = self
                .preview
                .iter()
                .map(|(start, end, text)| {
                    mirrored_row(cx)
                        .gap(px(12.0))
                        .child(
                            div()
                                .font_family(UiFont::mono_family(cx))
                                .child(start.clone()),
                        )
                        .child(
                            div()
                                .font_family(UiFont::mono_family(cx))
                                .child(end.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_align_by(text)
                                .child(text.clone()),
                        )
                })
                .collect();
            let more = lyrics.facts.lines.saturating_sub(rows.len());
            (rows, more)
        });
        let styles = self.target.styles.clone();
        let mut body = body_column(cx)
            .child(grid)
            .children(encrypted)
            .when_some(self.problem.clone(), |d, problem| {
                d.child(field_error(problem))
            });
        if let Some((rows, more)) = preview {
            body = body
                .child(menu_heading(tr(cx, "documents-preview"), false, cx))
                .children(rows)
                .when(more > 0, |d| {
                    d.child(div().text_color(p.muted).child(tr_args(
                        cx,
                        "documents-and-more-lines",
                        &[("count", FluentValue::from(more))],
                    )))
                });
        }
        if readable {
            body = body
                .child(menu_heading(
                    tr(cx, "documents-add-the-lines-to"),
                    false,
                    cx,
                ))
                .child(radio(
                    "lyricsImportIntoOpen",
                    tr(cx, "documents-after-the-last-line-of"),
                    self.into_open_file,
                    self.target.open_file_available,
                    cx.listener(|this, _, _, cx| {
                        this.into_open_file = this.target.open_file_available;
                        cx.notify();
                    }),
                ))
                .child(radio(
                    "lyricsImportIntoNew",
                    tr(cx, "documents-a-new-file"),
                    !self.into_open_file,
                    true,
                    cx.listener(|this, _, _, cx| {
                        this.into_open_file = false;
                        cx.notify();
                    }),
                ))
                .when(self.into_open_file, |d| {
                    d.child(
                        mirrored_row(cx)
                            .items_center()
                            .gap(px(8.0))
                            .ms_for(program_direction(cx), px(24.0))
                            .child(label(tr(cx, "documents-style")))
                            .child(combo(
                                "lyricsImportStyle",
                                tr(cx, "documents-style"),
                                &styles,
                                Some(self.target.style),
                                Some(220.0),
                                cx.listener(|this, i: &usize, _, cx| {
                                    this.target.style = *i;
                                    cx.notify();
                                }),
                            )),
                    )
                })
                .child(menu_heading(tr(cx, "documents-end-times"), false, cx))
                .child(radio(
                    "lyricsImportEndAtNext",
                    tr(cx, "documents-each-line-ends-when-the"),
                    !self.gap_on,
                    true,
                    cx.listener(|this, _, _, cx| this.set_gap_on(false, cx)),
                ))
                .child(radio(
                    "lyricsImportEndWithGap",
                    tr(cx, "documents-leave-a-gap-before-the"),
                    self.gap_on,
                    true,
                    cx.listener(|this, _, _, cx| this.set_gap_on(true, cx)),
                ))
                .child(
                    caption_grid(cx)
                        .items_center()
                        .gap_x(px(8.0))
                        .gap_y(px(4.0))
                        .children(caption_cells(
                            label(tr(cx, "documents-gap-s"))
                                .ms_for(program_direction(cx), px(24.0)),
                            spin_box(&self.gap, 120.0),
                            cx,
                        ))
                        .children(caption_cells(
                            label(tr(cx, "documents-last-line-lasts-s")),
                            spin_box(&self.last_line, 120.0),
                            cx,
                        )),
                );
        }
        div()
            .track_focus(&self.focus)
            .w(px(self.body_width()))
            .flex()
            .flex_col()
            .child(body)
    }
}

fn form_cells(caption: SharedString, field: impl IntoElement, cx: &App) -> [AnyElement; 2] {
    caption_cells(label(caption), field, cx)
}
