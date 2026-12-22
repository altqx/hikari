use std::collections::HashMap;
use std::path::Path;

use gpui::App;
use hikari_document::SubtitleDocument;
use hikari_grid_core::{JumpTargetKind, parse_jump_target};
use hikari_panel_explorer::{file_kind_icon, tab_of_file, to_native_path};
use hikari_panel_video::active_video_panel;
use hikari_shell::{
    CommandAvailability, CommandRegistry, LAYOUT_PRESETS, active_project, panel_statuses,
};
use hikari_subtitle::{SharedLine, decode_styles};
use hikari_workspace::explorer_model::ScannedFile;
use hikari_workspace::quick_pick::QuickPickItem;
use serde_json::{Value, json};

use super::{Listing, PREFIXES, Target, active_session, selected_count, tr, tr_count, tr_with};
use crate::lifecycle::recent::present_recent_subtitles;
use crate::panels::commands::VIEW_LAYOUT_APPLY_SAVED;
use crate::panels::saved_layout_rows;

const RECENT_FILES: usize = 20;
const NO_MATCHES: &str = "quick-pick-no-matches";

const PANEL_ORDER: [&str; 22] = [
    "Video",
    "Audio",
    "Original",
    "Editor",
    "Grid",
    "Reference",
    "Timing",
    "Postprocessor",
    "History",
    "Search",
    "Automation",
    "Spellchecker",
    "Log",
    "Styles",
    "Template",
    "QcNotes",
    "Review",
    "Agent",
    "NodeGraph",
    "NodeInspector",
    "NodeSources",
    "Explorer",
];

fn time_text(ms: i64) -> String {
    let cs = ms.max(0) / 10;
    let (hours, minutes) = (cs / 360_000, cs / 6000 % 60);
    format!("{hours}:{minutes:02}:{:02}.{:02}", cs / 100 % 60, cs % 100)
}

fn home_short(folder: &Path) -> String {
    let home = std::env::home_dir().filter(|home| home.components().count() > 1);
    match home.and_then(|home| folder.strip_prefix(home).ok()) {
        Some(inside) if inside.as_os_str().is_empty() => "~".to_owned(),
        Some(inside) => to_native_path(&Path::new("~").join(inside)),
        None => to_native_path(folder),
    }
}

fn open_tag(path: &Path, cx: &App) -> String {
    tab_of_file(path, cx).map_or(String::new(), |_| tr("quick-pick-open", cx))
}

pub(super) fn files(project_files: &[ScannedFile], cx: &App) -> Listing {
    let recent = present_recent_subtitles(RECENT_FILES, cx);
    let mut entries = Vec::new();
    for (rank, file) in recent.iter().enumerate() {
        let path = Path::new(file);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let mut item = QuickPickItem::new(format!("recent:{file}"), name);
        item.description = path.parent().map(home_short).unwrap_or_default();
        item.icon = "file-subtitles".to_owned();
        item.trailing = open_tag(path, cx);
        item.rank = i32::try_from(rank).ok();
        item.group = Some(tr("quick-pick-recently-opened", cx));
        entries.push((item, Target::RecentFile(path.to_owned())));
    }
    for file in project_files {
        if recent.iter().any(|path| Path::new(path) == file.path) {
            continue;
        }
        let id = format!("file:{}", file.path.display());
        let mut item = QuickPickItem::new(id, &file.name);
        let folder = file.relative.rsplit_once('/').map(|(folder, _)| folder);
        item.description = folder.unwrap_or_default().to_owned();
        item.icon = file_kind_icon(file.kind).to_owned();
        item.trailing = open_tag(&file.path, cx);
        item.group = Some(tr("quick-pick-project-files", cx));
        entries.push((item, Target::ProjectFile(file.path.clone(), file.kind)));
    }
    let foot = match active_project(cx) {
        Some(_) => String::new(),
        None => tr("quick-pick-open-a-folder-as-a", cx),
    };
    Listing {
        entries,
        foot,
        empty: tr("quick-pick-no-matching-files", cx),
        checking: false,
    }
}

fn start_ms(line: &SharedLine) -> i64 {
    line.start.value.microseconds() / 1000
}

pub(super) fn lines(query: &str, cx: &App) -> Listing {
    let Some(session) = active_session(cx) else {
        return Listing {
            empty: tr(NO_MATCHES, cx),
            ..Listing::default()
        };
    };
    let document = session.read(cx).document();
    let total = document.lines().count();
    if query.is_empty() {
        let total = total.to_string();
        return Listing {
            foot: tr_with("quick-pick-type-a-line-number-1", &[&total], None, cx),
            ..Listing::default()
        };
    }
    let digits = query.bytes().all(|b| b.is_ascii_digit());
    let number = query.parse::<usize>().ok().filter(|_| digits);
    let line = number
        .and_then(|number| number.checked_sub(1))
        .and_then(|row| document.lines().nth(row));
    let (Some(number), Some(line)) = (number, line) else {
        let message = "quick-pick-not-a-line-this-document";
        return Listing {
            empty: tr_with(message, &[query], Some(total), cx),
            ..Listing::default()
        };
    };
    let mut item = QuickPickItem::new(format!("line:{number}"), number.to_string());
    let text = String::from_utf8_lossy(&line.text);
    let words: Vec<&str> = text.split_whitespace().collect();
    item.description = format!("{}   {}", time_text(start_ms(line)), words.join(" "));
    Listing {
        entries: vec![(item, Target::Line(line.id))],
        ..Listing::default()
    }
}

fn line_at(ms: i64, document: &SubtitleDocument) -> Option<&SharedLine> {
    let shows =
        |line: &&SharedLine| start_ms(line) <= ms && ms < line.end.value.microseconds() / 1000;
    let later = || document.lines().filter(|line| start_ms(line) > ms);
    let shown = document.lines().find(shows);
    shown.or_else(|| later().min_by_key(|line| start_ms(line)))
}

pub(super) fn time(query: &str, cx: &App) -> Listing {
    let message = |empty: String| Listing {
        empty,
        ..Listing::default()
    };
    if query.is_empty() {
        return Listing::default();
    }
    let Some(target) = parse_jump_target(query) else {
        return message(tr_with(
            "quick-pick-not-a-time-or-frame",
            &[query],
            None,
            cx,
        ));
    };
    let video = active_video_panel(cx);
    if let Some((frame, ms)) = video.and_then(|video| video.read(cx).resolve_jump(target, cx)) {
        let (at, number) = (time_text(ms), frame.to_string());
        let label = tr_with("quick-pick-go-to-frame", &[&at, &number], None, cx);
        return Listing {
            entries: vec![(QuickPickItem::new("frame", label), Target::Frame(frame))],
            ..Listing::default()
        };
    }
    if target.kind != JumpTargetKind::Time {
        return message(tr("quick-pick-frames-need-a-video", cx));
    }
    let at = time_text(target.value);
    let session = active_session(cx);
    let document = session.as_ref().map(|session| session.read(cx).document());
    let Some(line) = document.and_then(|document| line_at(target.value, document)) else {
        return message(tr_with("quick-pick-no-line-shows-at-or", &[&at], None, cx));
    };
    let label = tr_with("quick-pick-select-the-line-at", &[&at], None, cx);
    Listing {
        entries: vec![(QuickPickItem::new("line", label), Target::Line(line.id))],
        ..Listing::default()
    }
}

pub(super) fn styles(cx: &App) -> Listing {
    let mut entries = Vec::new();
    if let Some(session) = active_session(cx) {
        let document = session.read(cx).document();
        let mut counts: HashMap<&[u8], usize> = HashMap::new();
        for line in document.lines() {
            *counts.entry(&line.style).or_default() += 1;
        }
        let disabled = match selected_count(cx) {
            0 => tr("quick-pick-needs-a-selection", cx),
            _ => String::new(),
        };
        for style in decode_styles(document) {
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            let lines = counts.get(&style.name[..]).copied().unwrap_or(0);
            let name = text(&style.name);
            let mut item = QuickPickItem::new(&name, &name);
            item.description = format!("{} {}", text(&style.fontname), text(&style.fontsize));
            item.trailing = tr_count("quick-pick-lines", lines, cx);
            item.disabled = disabled.clone();
            entries.push((item, Target::Style { name, lines }));
        }
    }
    Listing {
        entries,
        empty: tr(NO_MATCHES, cx),
        ..Listing::default()
    }
}

fn why_disabled(command: &str, cx: &App) -> String {
    match cx.global::<CommandRegistry>().availability(command, cx) {
        CommandAvailability::Disabled(Some(reason)) => tr(reason, cx),
        _ => String::new(),
    }
}

pub(super) fn view(cx: &mut App) -> Listing {
    let mut panels = panel_statuses(cx);
    panels.sort_by_key(|status| {
        let place = PANEL_ORDER.iter().position(|name| *name == status.panel);
        place.unwrap_or(PANEL_ORDER.len())
    });
    let mut entries = Vec::new();
    for status in panels {
        let id = format!("panel:{}", status.panel);
        let mut item = QuickPickItem::new(id, status.title.to_string());
        item.group = Some(tr("quick-pick-panels", cx));
        entries.push((item, Target::Panel(status.panel)));
    }
    let presets = LAYOUT_PRESETS.map(|(name, command, label)| {
        (
            format!("preset:{name}"),
            tr(label, cx),
            command,
            Value::Null,
        )
    });
    let saved = saved_layout_rows(cx).0.into_iter().map(|row| {
        let args = json!({ "name": &row.name });
        let id = format!("saved:{}", row.name);
        (id, row.name, VIEW_LAYOUT_APPLY_SAVED, args)
    });
    for (id, label, command, args) in presets.into_iter().chain(saved) {
        let mut item = QuickPickItem::new(id, label);
        item.group = Some(tr("quick-pick-layouts", cx));
        item.disabled = why_disabled(command, cx);
        entries.push((item, Target::Layout { command, args }));
    }
    Listing {
        entries,
        empty: tr(NO_MATCHES, cx),
        ..Listing::default()
    }
}

pub(super) fn help(cx: &App) -> Listing {
    let entries = PREFIXES.map(|(prefix, _, text)| {
        let mut item = QuickPickItem::new(prefix, prefix.trim());
        item.description = tr(text, cx);
        (item, Target::Prefix(prefix))
    });
    Listing {
        entries: entries.into(),
        empty: tr(NO_MATCHES, cx),
        ..Listing::default()
    }
}
