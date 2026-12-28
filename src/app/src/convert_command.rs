//! `hikarisub convert`, which converts an `.ass` file to `.hss` without a window or a display.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf, absolute};
use std::process::ExitCode;

use hikari_ass::{MAX_SUBTITLE_INPUT_BYTES, SubtitleLoadError};
use hikari_document::document_files::relative_file_path;
use hikari_document::{SaveTarget, atomic_write};
use hikari_hss_session::{
    ConvertError, HSS_EXTENSION, HeadlessConversion, HeadlessConvertError, HeadlessConvertOptions,
    HssSaveRefusal, NameOnDisk, NotCarried, convert_ass_bytes_headless_with_disk,
};
use hikari_workspace::nearest_project_root;
use serde_json::{Value, json};

const MAX_SYMLINK_HOPS: usize = 16;

const USAGE: &str = "\
hikarisub convert <in.ass> [-o <out.hss>] [--strip-fx] [--no-karaoke-blocks]
                  [--extract-styles <styles.hss>] [--force] [--json]

  -o, --output <out.hss>         Output .hss file. Defaults to <in>.hss beside <in.ass>.
  --strip-fx                     Strip generated karaoke lines with effect \"fx\" (case-insensitive).
  --no-karaoke-blocks            Keep karaoke and template lines as regular lines instead of blocks.
  --extract-styles <styles.hss>  Move [style] blocks into <styles.hss> and add an include: directive.
                                 Writes <styles.hss> if missing (or with --force); otherwise keeps
                                 the existing file and still adds the include: to <out.hss>.
  --force                        Overwrite an existing output file (and <styles.hss> if extracted).
                                 Never overwrites <in.ass>.
  --json                         Emit machine-readable JSON on stdout.

Exit codes: 0 done, 1 done with not-carried warnings, 2 failed.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
    Done = 0,
    WithWarnings = 1,
    Failed = 2,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CommandOutput {
    exit: Ended,
    stdout: Option<String>,
    stderr: Option<String>,
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let out = execute(args);
    if let Some(stderr) = out.stderr {
        eprintln!("{stderr}");
    }
    if let Some(stdout) = out.stdout {
        println!("{stdout}");
    }
    ExitCode::from(out.exit as u8)
}

fn execute(args: &[String]) -> CommandOutput {
    let wants_json = args
        .iter()
        .take_while(|arg| arg.as_str() != "--")
        .any(|arg| arg == "--json");
    let wanted = match Wanted::parse(args) {
        Ok(Some(wanted)) => wanted,
        Ok(None) => {
            return CommandOutput {
                exit: Ended::Done,
                stdout: Some(USAGE.to_owned()),
                stderr: None,
            };
        }
        Err(why) => {
            if wants_json {
                return json_error("bad_arguments", &why.message());
            }
            return CommandOutput {
                exit: Ended::Failed,
                stdout: None,
                stderr: Some(format!("{}\n\n{USAGE}", why.message())),
            };
        }
    };

    match wanted.run() {
        Ok(conversion) => {
            let exit = if conversion.not_carried.is_empty() {
                Ended::Done
            } else {
                Ended::WithWarnings
            };
            if wanted.json {
                let added_files: Vec<&str> = conversion
                    .added_files
                    .iter()
                    .map(|file| file.path.as_str())
                    .collect();
                let payload = json!({
                    "ok": true,
                    "input": wanted.input.display().to_string(),
                    "output": wanted.output.display().to_string(),
                    "stylesOutput": wanted.extract_styles.as_ref().map(|p| p.display().to_string()),
                    "addedFiles": added_files,
                    "notes": conversion.notes,
                    "groups": conversion.groups,
                    "undrawnReadings": conversion.undrawn_readings,
                    "strippedFxLines": conversion.stripped_fx_lines,
                    "notCarried": conversion.not_carried.iter().map(not_carried_json).collect::<Vec<_>>(),
                    "scripts": conversion.scripts,
                });
                CommandOutput {
                    exit,
                    stdout: Some(payload.to_string()),
                    stderr: None,
                }
            } else {
                let stderr = (!conversion.not_carried.is_empty()).then(|| {
                    conversion
                        .not_carried
                        .iter()
                        .map(|item| format!("warning: {}", not_carried_text(item)))
                        .collect::<Vec<_>>()
                        .join("\n")
                });
                CommandOutput {
                    exit,
                    stdout: Some(wanted.output.display().to_string()),
                    stderr,
                }
            }
        }
        Err(err) => {
            if wanted.json {
                json_error(err.code, &err.message)
            } else {
                CommandOutput {
                    exit: Ended::Failed,
                    stdout: None,
                    stderr: Some(err.message),
                }
            }
        }
    }
}

fn json_error(code: &'static str, message: &str) -> CommandOutput {
    CommandOutput {
        exit: Ended::Failed,
        stdout: Some(
            json!({
                "ok": false,
                "code": code,
                "error": message,
            })
            .to_string(),
        ),
        stderr: None,
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Wanted {
    input: PathBuf,
    output: PathBuf,
    strip_fx: bool,
    karaoke_blocks: bool,
    extract_styles: Option<PathBuf>,
    force: bool,
    json: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum BadArguments {
    Unknown(String),
    MissingAfter(String),
}

impl BadArguments {
    fn message(&self) -> String {
        match self {
            Self::Unknown(arg) => format!("unknown argument: {arg}"),
            Self::MissingAfter(after) => format!("missing argument after {after}"),
        }
    }
}

struct CliError {
    code: &'static str,
    message: String,
}

impl CliError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

struct ResolvedPath {
    path: PathBuf,
    dangling_symlink: bool,
}

impl Wanted {
    fn parse(args: &[String]) -> Result<Option<Self>, BadArguments> {
        let unknown = |arg: &str| BadArguments::Unknown(arg.to_owned());
        let missing = |after: &str| BadArguments::MissingAfter(after.to_owned());
        let mut input: Option<PathBuf> = None;
        let mut output: Option<PathBuf> = None;
        let mut strip_fx = false;
        let mut karaoke_blocks = true;
        let mut extract_styles: Option<PathBuf> = None;
        let mut force = false;
        let mut json = false;
        let mut after_double_dash = false;
        let mut iter = args.iter();

        while let Some(arg) = iter.next() {
            if after_double_dash {
                if input.is_some() {
                    return Err(unknown(arg));
                }
                input = Some(PathBuf::from(arg));
                continue;
            }
            match arg.as_str() {
                "--" => after_double_dash = true,
                "-h" | "--help" => return Ok(None),
                "-o" | "--output" => {
                    let val = iter.next().ok_or_else(|| missing(arg))?;
                    if val.is_empty() {
                        return Err(missing(arg));
                    }
                    output = Some(PathBuf::from(val));
                }
                other if other.starts_with("--output=") => {
                    let val = &other["--output=".len()..];
                    if val.is_empty() {
                        return Err(missing("--output"));
                    }
                    output = Some(PathBuf::from(val));
                }
                "--strip-fx" => strip_fx = true,
                "--no-karaoke-blocks" => karaoke_blocks = false,
                "--extract-styles" => {
                    let val = iter.next().ok_or_else(|| missing(arg))?;
                    if val.is_empty() {
                        return Err(missing(arg));
                    }
                    extract_styles = Some(PathBuf::from(val));
                }
                other if other.starts_with("--extract-styles=") => {
                    let val = &other["--extract-styles=".len()..];
                    if val.is_empty() {
                        return Err(missing("--extract-styles"));
                    }
                    extract_styles = Some(PathBuf::from(val));
                }
                "--force" => force = true,
                "--json" => json = true,
                other if other.starts_with('-') || input.is_some() => return Err(unknown(other)),
                file => input = Some(PathBuf::from(file)),
            }
        }

        let input = input.ok_or_else(|| missing("convert"))?;
        let output = output.unwrap_or_else(|| input.with_extension(HSS_EXTENSION));
        Ok(Some(Self {
            input,
            output,
            strip_fx,
            karaoke_blocks,
            extract_styles,
            force,
            json,
        }))
    }

    fn run(&self) -> Result<HeadlessConversion, CliError> {
        let resolved_input = normalize_and_resolve(&self.input, "io_error")?;
        let resolved_output = normalize_and_resolve(&self.output, "io_error")?;
        let input_target = SaveTarget::of(&resolved_input.path);
        let output_target = SaveTarget::of(&resolved_output.path);

        if output_target == input_target {
            return Err(CliError::new(
                "same_file",
                format!(
                    "{}: output path must not overwrite the input file",
                    self.output.display()
                ),
            ));
        }
        if fs::metadata(&resolved_output.path).is_ok_and(|meta| meta.is_dir()) {
            return Err(CliError::new(
                "io_error",
                format!("{}: output path is a directory", self.output.display()),
            ));
        }
        if !self.force
            && (resolved_output.dangling_symlink
                || fs::symlink_metadata(&resolved_output.path).is_ok())
        {
            return Err(CliError::new(
                "output_exists",
                format!(
                    "{}: output file already exists (pass --force to overwrite)",
                    self.output.display()
                ),
            ));
        }

        let out_dir = resolved_output.path.parent().ok_or_else(|| {
            CliError::new(
                "io_error",
                format!(
                    "{}: output path has no parent directory",
                    self.output.display()
                ),
            )
        })?;

        let (resolved_styles, extract_styles_include) = match &self.extract_styles {
            Some(styles_path) => {
                let resolved_styles = normalize_and_resolve(styles_path, "invalid_styles_path")?;
                let styles_target = SaveTarget::of(&resolved_styles.path);
                if styles_target == input_target {
                    return Err(CliError::new(
                        "same_file",
                        format!(
                            "{}: styles output path must not overwrite the input file",
                            styles_path.display()
                        ),
                    ));
                }
                if styles_target == output_target {
                    return Err(CliError::new(
                        "same_file",
                        format!(
                            "{}: styles output path must not match the main output file",
                            styles_path.display()
                        ),
                    ));
                }
                if fs::metadata(&resolved_styles.path).is_ok_and(|meta| meta.is_dir()) {
                    return Err(CliError::new(
                        "invalid_styles_path",
                        format!(
                            "{}: styles output path is a directory",
                            styles_path.display()
                        ),
                    ));
                }
                let rel = compute_styles_include(
                    &resolved_output.path,
                    out_dir,
                    &resolved_styles.path,
                    styles_path,
                )?;
                (Some(resolved_styles), Some(rel))
            }
            None => (None, None),
        };

        let bytes = read_input_bytes(&resolved_input.path, &self.input)?;
        let options = HeadlessConvertOptions {
            strip_fx: self.strip_fx,
            karaoke_blocks: self.karaoke_blocks,
            extract_styles_include,
        };
        let on_disk = |rel: &str, data: &[u8]| NameOnDisk::find(&out_dir.join(rel), data);
        let conversion = convert_ass_bytes_headless_with_disk(
            &bytes,
            &resolved_input.path,
            &resolved_output.path,
            &options,
            &on_disk,
        )
        .map_err(|err| map_convert_error(&self.input, err))?;

        let styles_target = resolved_styles.as_ref().map(|s| SaveTarget::of(&s.path));
        let mut attachment_writes = Vec::with_capacity(conversion.added_files.len());
        for added in &conversion.added_files {
            let dest = resolve_attachment_path(
                out_dir,
                &added.path,
                &input_target,
                &output_target,
                styles_target.as_ref(),
            )?;
            let same_bytes = fs::read(&dest.path)
                .ok()
                .is_some_and(|existing| existing == added.bytes);
            if !same_bytes {
                if !self.force
                    && (dest.dangling_symlink || fs::symlink_metadata(&dest.path).is_ok())
                {
                    return Err(CliError::new(
                        "output_exists",
                        format!(
                            "{}: attachment path already exists with different contents (pass --force to overwrite)",
                            added.path
                        ),
                    ));
                }
                attachment_writes.push((dest.path, added.bytes.as_slice()));
            }
        }

        for (dest, data) in attachment_writes {
            write_output_file(&dest, data)?;
        }

        if let (Some(styles_resolved), Some(styles_bytes)) =
            (&resolved_styles, &conversion.styles_hss_bytes)
        {
            let styles_exists = styles_resolved.dangling_symlink
                || fs::symlink_metadata(&styles_resolved.path).is_ok();
            if !styles_exists || self.force {
                write_output_file(&styles_resolved.path, styles_bytes)?;
            }
        }
        write_output_file(&resolved_output.path, &conversion.hss_bytes)?;

        Ok(conversion)
    }
}

fn read_input_bytes(resolved_path: &Path, display_path: &Path) -> Result<Vec<u8>, CliError> {
    let mut file = File::open(resolved_path).map_err(|err| {
        CliError::new(
            "io_error",
            format!("{}: cannot open input: {err}", display_path.display()),
        )
    })?;
    let meta = file.metadata().map_err(|err| {
        CliError::new(
            "io_error",
            format!("{}: cannot stat input: {err}", display_path.display()),
        )
    })?;
    if !meta.is_file() {
        return Err(CliError::new(
            "io_error",
            format!(
                "{}: input path is not a regular file",
                display_path.display()
            ),
        ));
    }
    if meta.len() > MAX_SUBTITLE_INPUT_BYTES as u64 {
        return Err(CliError::new(
            "input_too_large",
            format!(
                "{}: input is {} bytes, exceeding limit of {MAX_SUBTITLE_INPUT_BYTES} bytes",
                display_path.display(),
                meta.len()
            ),
        ));
    }
    let mut bytes = Vec::new();
    let limit = (MAX_SUBTITLE_INPUT_BYTES as u64).saturating_add(1);
    file.by_ref()
        .take(limit)
        .read_to_end(&mut bytes)
        .map_err(|err| {
            CliError::new(
                "io_error",
                format!("{}: failed reading input: {err}", display_path.display()),
            )
        })?;
    Ok(bytes)
}

fn write_output_file(path: &Path, bytes: &[u8]) -> Result<(), CliError> {
    atomic_write(path, bytes, None).map_err(|err| {
        CliError::new(
            "io_error",
            format!("{}: failed writing output: {err:?}", path.display()),
        )
    })?;
    Ok(())
}

fn normalize_and_resolve(path: &Path, error_code: &'static str) -> Result<ResolvedPath, CliError> {
    resolve_with_hops(path, error_code, 0)
}

fn resolve_with_hops(
    path: &Path,
    error_code: &'static str,
    hops: usize,
) -> Result<ResolvedPath, CliError> {
    if hops > MAX_SYMLINK_HOPS {
        return Err(CliError::new(
            error_code,
            format!("{}: too many symbolic link levels", path.display()),
        ));
    }
    let abs = absolute(path).map_err(|err| {
        CliError::new(
            error_code,
            format!("{}: invalid path: {err}", path.display()),
        )
    })?;
    let mut resolved = PathBuf::new();
    let mut dangling_symlink = false;
    let components: Vec<Component<'_>> = abs.components().collect();

    for (idx, comp) in components.iter().enumerate() {
        match comp {
            Component::Prefix(prefix) => resolved.push(prefix.as_os_str()),
            Component::RootDir => resolved.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if let Ok(canon) = fs::canonicalize(&resolved) {
                    resolved = canon;
                }
                resolved.pop();
            }
            Component::Normal(part) => {
                resolved.push(part);
                if let Ok(canon) = fs::canonicalize(&resolved) {
                    resolved = canon;
                } else if fs::symlink_metadata(&resolved)
                    .is_ok_and(|meta| meta.file_type().is_symlink())
                {
                    let target = fs::read_link(&resolved).map_err(|err| {
                        CliError::new(
                            error_code,
                            format!("{}: unreadable symbolic link: {err}", path.display()),
                        )
                    })?;
                    let mut next = if target.is_absolute() {
                        target
                    } else {
                        resolved.parent().unwrap_or(Path::new("")).join(target)
                    };
                    for rest in &components[idx + 1..] {
                        next.push(rest.as_os_str());
                    }
                    let mut followed = resolve_with_hops(&next, error_code, hops + 1)?;
                    if idx + 1 == components.len() {
                        followed.dangling_symlink = true;
                    }
                    return Ok(followed);
                }
                dangling_symlink = false;
            }
        }
    }

    Ok(ResolvedPath {
        path: resolved,
        dangling_symlink,
    })
}

fn compute_styles_include(
    out_resolved: &Path,
    out_dir: &Path,
    styles_resolved: &Path,
    styles_display: &Path,
) -> Result<String, CliError> {
    let project = nearest_project_root(out_resolved)
        .and_then(|root| normalize_and_resolve(&root, "invalid_styles_path").ok())
        .map(|resolved| resolved.path);
    let allowed_root = project.as_deref().unwrap_or(out_dir);
    if !styles_resolved.starts_with(allowed_root) {
        return Err(CliError::new(
            "invalid_styles_path",
            format!(
                "{}: extracted styles file must reside inside {}",
                styles_display.display(),
                allowed_root.display()
            ),
        ));
    }
    let rel = relative_file_path(out_dir, styles_resolved).ok_or_else(|| {
        CliError::new(
            "invalid_styles_path",
            format!(
                "{}: cannot compute relative include path from {}",
                styles_display.display(),
                out_dir.display()
            ),
        )
    })?;
    if rel.is_empty() || (project.is_none() && rel.starts_with("..")) {
        return Err(CliError::new(
            "invalid_styles_path",
            format!(
                "{}: extracted styles path escapes output folder",
                styles_display.display()
            ),
        ));
    }
    Ok(rel)
}

fn resolve_attachment_path(
    out_dir: &Path,
    rel_path: &str,
    input_target: &SaveTarget,
    output_target: &SaveTarget,
    styles_target: Option<&SaveTarget>,
) -> Result<ResolvedPath, CliError> {
    if rel_path.is_empty()
        || rel_path.contains(['\0', '\\'])
        || Path::new(rel_path)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(CliError::new(
            "io_error",
            format!("{rel_path}: invalid extracted attachment path"),
        ));
    }
    let dest = normalize_and_resolve(&out_dir.join(rel_path), "io_error")?;
    if !dest.path.starts_with(out_dir) {
        return Err(CliError::new(
            "io_error",
            format!("{rel_path}: extracted attachment path escapes output folder"),
        ));
    }
    let target = SaveTarget::of(&dest.path);
    if &target == input_target || &target == output_target || styles_target == Some(&target) {
        return Err(CliError::new(
            "same_file",
            format!("{rel_path}: extracted attachment path collides with subtitle file"),
        ));
    }
    Ok(dest)
}

fn map_convert_error(input: &Path, err: HeadlessConvertError) -> CliError {
    match err {
        HeadlessConvertError::Load(SubtitleLoadError::InputTooLarge { bytes, max_bytes }) => {
            CliError::new(
                "input_too_large",
                format!(
                    "{}: input is {bytes} bytes, exceeding limit of {max_bytes} bytes",
                    input.display()
                ),
            )
        }
        HeadlessConvertError::Load(SubtitleLoadError::AllocationFailed { .. }) => CliError::new(
            "convert_failed",
            format!("{}: failed allocating buffer for input", input.display()),
        ),
        HeadlessConvertError::UnsupportedEncoding => CliError::new(
            "unsupported_encoding",
            format!(
                "{}: input uses an unsupported text encoding (convert to UTF-8 first)",
                input.display()
            ),
        ),
        HeadlessConvertError::InvalidUtf8 => CliError::new(
            "invalid_utf8",
            format!(
                "{}: input contains invalid UTF-8 bytes (convert to UTF-8 first)",
                input.display()
            ),
        ),
        HeadlessConvertError::Convert(ConvertError::NotAss) => CliError::new(
            "not_ass",
            format!("{}: input is not a convertible .ass file", input.display()),
        ),
        HeadlessConvertError::Convert(ConvertError::IdGeneration(err)) => CliError::new(
            "convert_failed",
            format!("{}: failed generating block IDs: {err}", input.display()),
        ),
        HeadlessConvertError::Save(refusal) => CliError::new(
            "save_refused",
            format!("{}: {}", input.display(), refusal_summary(&refusal)),
        ),
        HeadlessConvertError::InvalidIncludePath(path) => CliError::new(
            "invalid_styles_path",
            format!("{path}: invalid include path"),
        ),
        HeadlessConvertError::InvalidOutput(diagnostics) => CliError::new(
            "invalid_output",
            format!(
                "{}: generated .hss failed validation ({} diagnostics)",
                input.display(),
                diagnostics.len()
            ),
        ),
    }
}

fn refusal_summary(refusal: &HssSaveRefusal) -> String {
    match refusal {
        HssSaveRefusal::ReadOnly(reasons) => {
            format!("cannot save read-only document ({} reasons)", reasons.len())
        }
        HssSaveRefusal::Unsupported(edits) => {
            format!("document contains {} unsupported elements", edits.len())
        }
        HssSaveRefusal::Unreadable(diagnostics) => {
            format!(
                "encoded .hss could not be read back ({} diagnostics)",
                diagnostics.len()
            )
        }
        HssSaveRefusal::IdGeneration(err) => format!("failed generating block IDs: {err}"),
    }
}

fn not_carried_text(item: &NotCarried) -> String {
    match item {
        NotCarried::HiddenStyle { name } => format!("hidden duplicate style dropped: {name}"),
        NotCarried::File { name } => format!("unreadable attached file dropped: {name}"),
        NotCarried::ProjectKey { key } => format!("unsupported project key dropped: {key}"),
        NotCarried::HikariSection => "unsupported [Hikari] section entries dropped".to_owned(),
        NotCarried::UnusedExtradata => "unused [Aegisub Extradata] entries dropped".to_owned(),
        NotCarried::Section { header } => format!("unpreserved section dropped: {header}"),
        NotCarried::Record { text } => format!("unpreserved record dropped: {text}"),
    }
}

fn not_carried_json(item: &NotCarried) -> Value {
    match item {
        NotCarried::HiddenStyle { name } => json!({ "kind": "hiddenStyle", "name": name }),
        NotCarried::File { name } => json!({ "kind": "file", "name": name }),
        NotCarried::ProjectKey { key } => json!({ "kind": "projectKey", "key": key }),
        NotCarried::HikariSection => json!({ "kind": "hikariSection" }),
        NotCarried::UnusedExtradata => json!({ "kind": "unusedExtradata" }),
        NotCarried::Section { header } => json!({ "kind": "section", "header": header }),
        NotCarried::Record { text } => json!({ "kind": "record", "text": text }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_hss::{
        FsIncludeResolver, HssBlock, IncludeLimits, ass_uu_encode, parse_hss, resolve_includes,
    };
    use std::sync::atomic::{AtomicU64, Ordering};

    const SAMPLE_ASS: &str = "[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080
YCbCr Matrix: TV.709

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,60,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,{\\an5}
Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,karaoke,{\\kf40}ka{\\kf60}ze
Dialogue: 0,0:00:01.00,0:00:01.40,Default,,0,0,0,fx,{\\an5}ka
Dialogue: 0,0:00:02.00,0:00:04.00,Default,,0,0,0,,Hello world
";

    const WARNED_ASS: &str = "; stray comment
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,60,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello
";

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(1);
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "hikarisub-convert-cmd-{label}-{}-{id}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self, rel: &str) -> PathBuf {
            self.0.join(rel)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn run_args(args: &[&str]) -> CommandOutput {
        let owned: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        execute(&owned)
    }

    #[test]
    fn parses_flags_defaults_and_rejects_bad_arguments() {
        let parsed = Wanted::parse(&[
            "ep01.ass".to_owned(),
            "--strip-fx".to_owned(),
            "--no-karaoke-blocks".to_owned(),
            "--extract-styles=styles.hss".to_owned(),
            "--force".to_owned(),
            "--json".to_owned(),
        ])
        .unwrap()
        .unwrap();
        assert_eq!(parsed.input, PathBuf::from("ep01.ass"));
        assert_eq!(parsed.output, PathBuf::from("ep01.hss"));
        assert!(parsed.strip_fx);
        assert!(!parsed.karaoke_blocks);
        assert_eq!(parsed.extract_styles, Some(PathBuf::from("styles.hss")));
        assert!(parsed.force);
        assert!(parsed.json);

        assert_eq!(Wanted::parse(&["--help".to_owned()]), Ok(None));
        assert_eq!(
            Wanted::parse(&[]),
            Err(BadArguments::MissingAfter("convert".to_owned()))
        );
        assert_eq!(
            Wanted::parse(&["ep01.ass".to_owned(), "--bogus".to_owned()]),
            Err(BadArguments::Unknown("--bogus".to_owned()))
        );
        assert_eq!(
            Wanted::parse(&["ep01.ass".to_owned(), "-o".to_owned()]),
            Err(BadArguments::MissingAfter("-o".to_owned()))
        );

        let after_dd = run_args(&["--", "--json", "extra"]);
        assert_eq!(after_dd.exit, Ended::Failed);
        assert!(after_dd.stdout.is_none());
        assert!(
            after_dd
                .stderr
                .as_deref()
                .unwrap()
                .contains("unknown argument: extra")
        );
    }

    #[test]
    fn json_output_reports_counts_warnings_and_errors_with_expected_exit_codes() {
        let dir = TempDir::new("json");
        let input = dir.path("ep01.ass");
        let output = dir.path("ep01.hss");
        fs::write(&input, SAMPLE_ASS).unwrap();

        let res = run_args(&[&input.display().to_string(), "--strip-fx", "--json"]);
        assert_eq!(res.exit, Ended::Done);
        assert!(res.stderr.is_none());
        let payload: Value = serde_json::from_str(res.stdout.as_deref().unwrap()).unwrap();
        assert_eq!(payload["ok"], true);
        assert_eq!(payload["output"], output.display().to_string());
        assert_eq!(payload["stylesOutput"], Value::Null);
        assert_eq!(payload["addedFiles"], json!([]));
        assert_eq!(payload["strippedFxLines"], 1);
        assert_eq!(payload["notCarried"], json!([]));
        assert!(output.is_file());

        let warned_in = dir.path("warned.ass");
        let warned_out = dir.path("warned.hss");
        fs::write(&warned_in, WARNED_ASS).unwrap();
        let warned = run_args(&[
            &warned_in.display().to_string(),
            "-o",
            &warned_out.display().to_string(),
            "--json",
        ]);
        assert_eq!(warned.exit, Ended::WithWarnings);
        let warned_json: Value = serde_json::from_str(warned.stdout.as_deref().unwrap()).unwrap();
        assert_eq!(warned_json["ok"], true);
        assert_eq!(
            warned_json["notCarried"],
            json!([{ "kind": "record", "text": "; stray comment" }])
        );

        let failed = run_args(&["--unknown", "--json"]);
        assert_eq!(failed.exit, Ended::Failed);
        let err_json: Value = serde_json::from_str(failed.stdout.as_deref().unwrap()).unwrap();
        assert_eq!(err_json["ok"], false);
        assert_eq!(err_json["code"], "bad_arguments");
    }

    #[test]
    fn refuses_overwriting_input_and_existing_output_including_unnormalized_dotdot() {
        let dir = TempDir::new("overwrite");
        let input = dir.path("ep01.ass");
        let output = dir.path("ep01.hss");
        fs::write(&input, SAMPLE_ASS).unwrap();

        let same = run_args(&[
            &input.display().to_string(),
            "-o",
            &input.display().to_string(),
            "--force",
            "--json",
        ]);
        assert_eq!(same.exit, Ended::Failed);
        let same_json: Value = serde_json::from_str(same.stdout.as_deref().unwrap()).unwrap();
        assert_eq!(same_json["code"], "same_file");
        assert_eq!(fs::read_to_string(&input).unwrap(), SAMPLE_ASS);

        let unnorm_same = dir.path("newdir/../ep01.ass");
        let dotdot_same = run_args(&[
            &input.display().to_string(),
            "-o",
            &unnorm_same.display().to_string(),
            "--force",
            "--json",
        ]);
        assert_eq!(dotdot_same.exit, Ended::Failed);
        let dotdot_json: Value =
            serde_json::from_str(dotdot_same.stdout.as_deref().unwrap()).unwrap();
        assert_eq!(dotdot_json["code"], "same_file");
        assert!(!dir.path("newdir").exists());
        assert_eq!(fs::read_to_string(&input).unwrap(), SAMPLE_ASS);

        fs::write(&output, "existing content").unwrap();
        let unnorm_existing = dir.path("newdir/../ep01.hss");
        for target in [&output, &unnorm_existing] {
            let refused = run_args(&[
                &input.display().to_string(),
                "-o",
                &target.display().to_string(),
                "--json",
            ]);
            assert_eq!(refused.exit, Ended::Failed);
            let refused_json: Value =
                serde_json::from_str(refused.stdout.as_deref().unwrap()).unwrap();
            assert_eq!(refused_json["code"], "output_exists");
            assert_eq!(fs::read_to_string(&output).unwrap(), "existing content");
        }
        assert!(!dir.path("newdir").exists());

        let forced = run_args(&[&input.display().to_string(), "--force"]);
        assert_eq!(forced.exit, Ended::Done);
        let written = fs::read(&output).unwrap();
        assert!(!parse_hss(&written).document.is_read_only());
    }

    #[test]
    fn multi_episode_extract_styles_reuses_existing_styles_and_rejects_escapes() {
        let dir = TempDir::new("styles");
        let ep1_in = dir.path("ep01.ass");
        let ep2_in = dir.path("ep02.ass");
        let ep1_out = dir.path("ep01.hss");
        let ep2_out = dir.path("ep02.hss");
        let styles = dir.path("styles.hss");
        fs::write(&ep1_in, SAMPLE_ASS).unwrap();
        fs::write(&ep2_in, SAMPLE_ASS.replace("Hello world", "Episode two")).unwrap();

        let first = run_args(&[
            &ep1_in.display().to_string(),
            "--extract-styles",
            &styles.display().to_string(),
            "--json",
        ]);
        assert_eq!(first.exit, Ended::Done);
        let first_json: Value = serde_json::from_str(first.stdout.as_deref().unwrap()).unwrap();
        assert_eq!(first_json["stylesOutput"], styles.display().to_string());
        assert!(styles.is_file());

        let custom_styles = format!("{}# shared marker\n", fs::read_to_string(&styles).unwrap());
        fs::write(&styles, &custom_styles).unwrap();

        let second = run_args(&[
            &ep2_in.display().to_string(),
            "--extract-styles",
            &styles.display().to_string(),
        ]);
        assert_eq!(second.exit, Ended::Done);
        assert_eq!(fs::read_to_string(&styles).unwrap(), custom_styles);

        for ep_out in [&ep1_out, &ep2_out] {
            let parsed = parse_hss(&fs::read(ep_out).unwrap());
            assert!(!parsed.document.is_read_only());
            assert!(
                !parsed
                    .document
                    .blocks
                    .iter()
                    .any(|b| matches!(b, HssBlock::Style(_)))
            );
            assert_eq!(parsed.document.header.includes.len(), 1);
            assert_eq!(parsed.document.header.includes[0].path, "styles.hss");

            let resolver = FsIncludeResolver::new(ep_out, None);
            let resolved = resolve_includes(
                &parsed.document,
                ep_out.file_name().unwrap().to_str().unwrap(),
                &resolver,
                IncludeLimits::default(),
            )
            .unwrap();
            assert!(
                resolved.diagnostics.is_empty(),
                "{:?}",
                resolved.diagnostics
            );
            assert_eq!(resolved.styles.len(), 1);
        }

        let sub = dir.path("nested");
        fs::create_dir_all(&sub).unwrap();
        let nested_out = sub.join("ep03.hss");
        let escaped = run_args(&[
            &ep1_in.display().to_string(),
            "-o",
            &nested_out.display().to_string(),
            "--extract-styles",
            &styles.display().to_string(),
            "--json",
        ]);
        assert_eq!(escaped.exit, Ended::Failed);
        let escaped_json: Value = serde_json::from_str(escaped.stdout.as_deref().unwrap()).unwrap();
        assert_eq!(escaped_json["code"], "invalid_styles_path");
        assert!(!nested_out.exists());

        let outside_via_newdir = dir.path("newdir/../../outside/styles.hss");
        let ep4_out = dir.path("ep04.hss");
        let dotdot_escape = run_args(&[
            &ep1_in.display().to_string(),
            "-o",
            &ep4_out.display().to_string(),
            "--extract-styles",
            &outside_via_newdir.display().to_string(),
            "--json",
        ]);
        assert_eq!(dotdot_escape.exit, Ended::Failed);
        let dotdot_json: Value =
            serde_json::from_str(dotdot_escape.stdout.as_deref().unwrap()).unwrap();
        assert_eq!(dotdot_json["code"], "invalid_styles_path");
        assert!(!dir.path("newdir").exists());
        assert!(!ep4_out.exists());

        #[cfg(unix)]
        {
            let outside = TempDir::new("outside-symlink");
            let link_dir = dir.path("escape_link");
            std::os::unix::fs::symlink(&outside.0, &link_dir).unwrap();
            let linked_styles = link_dir.join("styles.hss");
            let sym_escape = run_args(&[
                &ep1_in.display().to_string(),
                "-o",
                &ep4_out.display().to_string(),
                "--extract-styles",
                &linked_styles.display().to_string(),
                "--json",
            ]);
            assert_eq!(sym_escape.exit, Ended::Failed);
            let sym_json: Value =
                serde_json::from_str(sym_escape.stdout.as_deref().unwrap()).unwrap();
            assert_eq!(sym_json["code"], "invalid_styles_path");
            assert!(!outside.path("styles.hss").exists());
            assert!(!ep4_out.exists());
        }
    }

    #[test]
    fn extracts_embedded_fonts_beside_output_and_reports_them_in_json() {
        let dir = TempDir::new("fonts");
        let font_bytes = b"OTTO-test-font-payload-123456";
        let encoded_font = ass_uu_encode(font_bytes).join("\n");
        let ass = format!("{SAMPLE_ASS}\n[Fonts]\nfontname: TestFont.ttf\n{encoded_font}\n");
        let input = dir.path("ep01.ass");
        let output = dir.path("ep01.hss");
        fs::write(&input, ass).unwrap();

        let res = run_args(&[&input.display().to_string(), "--json"]);
        assert_eq!(res.exit, Ended::Done);
        let payload: Value = serde_json::from_str(res.stdout.as_deref().unwrap()).unwrap();
        assert_eq!(payload["ok"], true);
        assert_eq!(payload["addedFiles"], json!(["fonts/TestFont.ttf"]));

        let extracted = dir.path("fonts/TestFont.ttf");
        assert_eq!(fs::read(&extracted).unwrap(), font_bytes);
        let parsed = parse_hss(&fs::read(&output).unwrap()).document;
        assert_eq!(parsed.header.font_files.len(), 1);
        assert_eq!(parsed.header.font_files[0].path, "fonts/TestFont.ttf");
    }

    #[test]
    fn rebases_media_and_script_paths_when_converting_into_a_subfolder() {
        let dir = TempDir::new("rebase");
        let ass = "[Script Info]
ScriptType: v4.00+

[Aegisub Project Garbage]
Video File: ep01.mkv
Automation Scripts: ~fade.lua|lib/shake.lua

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,60,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello
";
        let input = dir.path("ep01.ass");
        let output = dir.path("sub/ep01.hss");
        fs::write(&input, ass).unwrap();

        let res = run_args(&[
            &input.display().to_string(),
            "-o",
            &output.display().to_string(),
        ]);
        assert_eq!(res.exit, Ended::Done);
        let header = parse_hss(&fs::read(&output).unwrap()).document.header;
        assert_eq!(header.video.as_deref(), Some("../ep01.mkv"));
        assert_eq!(header.automation, ["../fade.lua", "../lib/shake.lua"]);
    }
}
