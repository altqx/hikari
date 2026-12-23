use gpui::App;
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{
    DialogButton, DialogButtonRole, DialogSpec, LogNoticeRequest, LogSeverity, NoticeSeverity,
};
use hikari_tools::find_replace::{FindAnswer, FindQuestion, FindQuestionInfo, FindQuestionKind};

struct Choice {
    answer: FindAnswer,
    id: &'static str,
    label_ftl: &'static str,
    role: DialogButtonRole,
}

const DROP_MISSING: Choice = Choice {
    answer: FindAnswer::Ok,
    id: "dropMissing",
    label_ftl: "search-drop-the-missing-styles",
    role: DialogButtonRole::Primary,
};
const EVERY_STYLE: Choice = Choice {
    answer: FindAnswer::Yes,
    id: "everyStyle",
    label_ftl: "search-search-every-style",
    role: DialogButtonRole::Secondary,
};
const KEEP_STYLES: Choice = Choice {
    answer: FindAnswer::No,
    id: "keepStyles",
    label_ftl: "search-keep-them",
    role: DialogButtonRole::Secondary,
};
const REPLACE_IN_FILES: Choice = Choice {
    answer: FindAnswer::Yes,
    id: "replaceInFiles",
    label_ftl: "search-replace-in-the-files",
    role: DialogButtonRole::Danger,
};
const CANCEL: Choice = Choice {
    answer: FindAnswer::Cancel,
    id: "cancel",
    label_ftl: "search-cancel",
    role: DialogButtonRole::Cancel,
};

fn with_arg(i18n: &I18n, key: &str, arg: &[u8]) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", String::from_utf8_lossy(arg).into_owned());
    i18n.format(key, &args)
}

fn missing_styles(names: &[Vec<u8>], i18n: &I18n) -> String {
    let mut quoted: Vec<String> = names
        .iter()
        .map(|name| with_arg(i18n, "search-text-884364be", name))
        .collect();
    let last = quoted.pop().unwrap_or_default();
    if quoted.is_empty() {
        return last;
    }
    let mut args = FluentArgs::new();
    args.set("arg1", quoted.join(&i18n.get("search-text-5fce334e")));
    args.set("arg2", last);
    i18n.format("search-or", &args)
}

/// The question as qt-final asks it; `answered` runs once with the choice, Escape being Cancel.
pub(crate) fn question_dialog(
    question: &FindQuestion,
    i18n: &I18n,
    answered: impl FnOnce(FindAnswer, &mut App) + 'static,
) -> DialogSpec {
    let (title, text, detail, choices) = match question.kind {
        FindQuestionKind::Styles => {
            let mut args = FluentArgs::new();
            args.set(
                "arg1",
                String::from_utf8_lossy(&question.document).into_owned(),
            );
            args.set("arg2", missing_styles(&question.missing, i18n));
            (
                "search-find",
                i18n.format("search-has-no-style-named", &args),
                "search-the-other-chosen-styles-are",
                vec![DROP_MISSING, EVERY_STYLE, KEEP_STYLES, CANCEL],
            )
        }
        FindQuestionKind::NoStyles => (
            "search-find",
            with_arg(i18n, "search-has-none-of-the-chosen", &question.document),
            "search-searching-only-these-styles-would",
            vec![
                Choice {
                    role: DialogButtonRole::Primary,
                    ..EVERY_STYLE
                },
                CANCEL,
            ],
        ),
        FindQuestionKind::ConfirmFiles | FindQuestionKind::Message => (
            "search-replace-in-files-0680b145",
            with_arg(
                i18n,
                "search-replace-in-every-matching-file",
                &question.folder,
            ),
            "search-the-files-are-changed-on",
            vec![REPLACE_IN_FILES, CANCEL],
        ),
    };
    let buttons = choices
        .iter()
        .map(|choice| DialogButton {
            id: choice.id.into(),
            label_ftl: choice.label_ftl.into(),
            role: choice.role,
        })
        .collect();
    DialogSpec::new("findQuestionBox", title)
        .message(text)
        .detail(i18n.get(detail).into_owned())
        .severity(NoticeSeverity::Warning)
        .buttons(buttons)
        .on_close(move |button, cx| {
            let answer = choices
                .iter()
                .find(|choice| Some(choice.id) == button)
                .map_or(FindAnswer::Cancel, |choice| choice.answer);
            answered(answer, cx);
        })
}

pub(crate) fn message_notice(message: &FindQuestion, i18n: &I18n) -> LogNoticeRequest {
    let (severity, title, text) = match message.info {
        FindQuestionInfo::NotFound => (
            LogSeverity::Info,
            "search-find",
            with_arg(i18n, "search-could-not-find", &message.argument),
        ),
        FindQuestionInfo::Replaced => (
            LogSeverity::Info,
            "search-replace-all",
            with_arg(i18n, "search-replaced-times", &message.argument),
        ),
        FindQuestionInfo::InvalidPath => (
            LogSeverity::Warning,
            "search-find",
            with_arg(i18n, "search-the-search-folder-does-not", &message.folder),
        ),
        FindQuestionInfo::None => (
            LogSeverity::Info,
            "search-find",
            String::from_utf8_lossy(&message.text).into_owned(),
        ),
    };
    LogNoticeRequest::new(severity, i18n.get(title), text)
}
