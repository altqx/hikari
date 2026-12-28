use std::collections::{HashMap, HashSet};
use std::path::Path;

use hikari_document::{DocumentId, SubtitleDocument};
use hikari_hss::{
    CompileError, CompileOptions, GeneratorFailure, HssDocument, HssSeverity, IncludeError,
    IncludeResolver, MAX_INCLUDED_FILES, MAX_TOTAL_INCLUDED_BYTES, NoopGeneratorProvider,
    compile_to_ass, is_absolute_path, parse_hss,
};
use hikari_hss_session::{AddedFile, FsIncludeResolver, HssBinding, NameOnDisk, OpenBlock};
use hikari_subtitle::{DocumentTime, SavePlace};
use serde_json::{Value, json};

use crate::file_ops::{load_confined_subtitle_document, may_read};
use crate::host::ApiHost;
use crate::operations::target;
use crate::registry::{Api, ApiError, ApiResult, Caller, err_with, errors, fail_with};

const MAX_FIELD_BYTES: usize = 4 * 1024 * 1024;
const MAX_HSS_SOURCE_BYTES: usize = 4 * 1024 * 1024;

fn names<'a>(params: &'a Value, key: &str) -> Option<HashSet<&'a str>> {
    let list = params.get(key)?.as_array()?;
    Some(list.iter().filter_map(Value::as_str).collect())
}

fn id_of(open: &OpenBlock) -> Option<&str> {
    open.block.id().map(|id| id.as_str())
}

fn block_to_json(open: &OpenBlock) -> Value {
    let ms = |time: Option<DocumentTime>| time.map(|time| time.microseconds() / 1000);
    let (start, end) = open.block.head_times();
    json!({
        "id": id_of(open),
        "kind": open.block.kind_name(),
        "name": open.block.head_name(),
        "start": ms(start),
        "end": ms(end),
        "line": open.line.map(|line| line.0),
        "includedFrom": open.included_from,
    })
}

fn collect_blocks(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    id: Option<DocumentId>,
    document: &SubtitleDocument,
    folder: Option<&Path>,
    params: &Value,
) -> Result<(usize, Vec<Value>), Box<ApiError>> {
    let blocks = match HssBinding::of(document) {
        Some(binding) => binding.open_blocks(document).map_err(|_| {
            let mut data = json!({ "reason": "not_saveable" });
            if let Some(doc_id) = id {
                data["document"] = json!(doc_id.0);
            }
            err_with(
                errors::REFUSED,
                "The .hss can't hold a change in this Document. The user sees which one when they save.",
                data,
            )
        })?,
        None => Vec::new(),
    };
    let kinds = names(params, "kinds");
    let ids = names(params, "ids");
    let known: HashSet<&str> = blocks.iter().filter_map(id_of).collect();
    if let Some(missing) = ids.iter().flatten().find(|id| !known.contains(*id)) {
        return Err(err_with(
            errors::NOT_FOUND,
            format!("No block has id {missing}."),
            json!({ "block": missing }),
        ));
    }
    let is_wanted = |open: &&OpenBlock| {
        let Some(kind) = open.block.kind_name() else {
            return false;
        };
        kinds.as_ref().is_none_or(|kinds| kinds.contains(kind))
            && (ids.as_ref()).is_none_or(|ids| id_of(open).is_some_and(|id| ids.contains(id)))
    };
    let wanted: Vec<&OpenBlock> = blocks.iter().filter(is_wanted).collect();

    let mut readable: HashMap<&str, bool> = HashMap::new();
    let mut may_read_included = |file| {
        *readable.entry(file).or_insert_with(|| {
            folder.is_some_and(|folder| may_read(api, host, caller, &folder.join(file)))
        })
    };

    let number = |key, default| params.get(key).and_then(Value::as_u64).unwrap_or(default) as usize;
    let mut page = Vec::new();
    let mut bytes = 0;
    for open in wanted
        .iter()
        .skip(number("offset", 0))
        .take(number("limit", 1000))
    {
        let mut entry = block_to_json(open);
        if (open.included_from.as_deref()).is_none_or(&mut may_read_included) {
            let fields = open.block.fields();
            let sizes = fields
                .iter()
                .map(|field| field.key.len() + field.value.as_ref().map_or(0, String::len));
            let size: usize = sizes.sum();
            if size <= MAX_FIELD_BYTES {
                if bytes + size > MAX_FIELD_BYTES {
                    break;
                }
                bytes += size;
                let fields = fields.into_iter().map(|field| {
                    json!({ "key": field.key, "value": field.value.map_or(json!(true), Value::from) })
                });
                entry["fields"] = fields.collect();
            }
        }
        page.push(entry);
    }
    Ok((wanted.len(), page))
}

pub(crate) fn op_blocks_list(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let has_doc = params.get("document").is_some();
    let path_param = params.get("path").and_then(Value::as_str);
    let folder_param = params.get("folder").and_then(Value::as_str);
    if has_doc && path_param.is_some() {
        return fail_with(
            errors::INVALID_PARAMS,
            "Provide either document or path, not both.",
            json!({ "pointer": "" }),
        );
    }
    if folder_param.is_some() && path_param.is_none() {
        return fail_with(
            errors::INVALID_PARAMS,
            "Parameter /folder: folder is only used with path.",
            json!({ "pointer": "/folder" }),
        );
    }
    if let Some(raw_path) = path_param {
        let (doc, file) =
            load_confined_subtitle_document(api, host, caller, raw_path, folder_param, "/path")?;
        let (total, blocks) =
            collect_blocks(api, host, caller, None, &doc, file.real.parent(), params)?;
        return Ok(json!({
            "revision": 0,
            "path": file.display_path,
            "total": total,
            "blocks": blocks,
        }));
    }
    let (id, session) = target(host, caller, params)?;
    let doc_path = host.documents.as_deref().and_then(|docs| docs.path(id));
    let folder = doc_path.as_deref().and_then(|p| Path::new(p).parent());
    let (total, blocks) = collect_blocks(
        api,
        host,
        caller,
        Some(id),
        session.document(),
        folder,
        params,
    )?;
    Ok(json!({ "revision": session.revision(), "total": total, "blocks": blocks }))
}

fn resolve_include_relative(base_file: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = match base_file.rsplit_once(['/', '\\']) {
        Some((dir, _)) if !dir.is_empty() => dir.split(['/', '\\']).collect(),
        _ => Vec::new(),
    };
    for seg in rel.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|p| *p != "..") {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

struct ConfinedIncludeResolver {
    files: HashMap<String, Result<Vec<u8>, IncludeError>>,
}

impl ConfinedIncludeResolver {
    fn preload(
        api: &Api,
        host: &ApiHost<'_>,
        caller: &Caller,
        file: &Path,
        project: Option<&Path>,
        root_doc: &HssDocument,
        added: &[AddedFile],
    ) -> Self {
        let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();
        let root_name = file
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let disk = FsIncludeResolver::new(file, project);
        let mut files: HashMap<String, Result<Vec<u8>, IncludeError>> = HashMap::new();
        let mut pending: Vec<(String, String)> = root_doc
            .header
            .includes
            .iter()
            .map(|inc| (root_name.to_owned(), inc.path.clone()))
            .collect();
        let mut total_bytes = 0usize;

        while let Some((current, raw_path)) = pending.pop() {
            if raw_path.contains('\0') || is_absolute_path(&raw_path) {
                continue;
            }
            let target = resolve_include_relative(&current, &raw_path);
            if files.contains_key(&target) || files.len() >= MAX_INCLUDED_FILES {
                continue;
            }
            let loaded = if let Some(added_file) = added.iter().find(|f| f.path == target) {
                Ok(added_file.bytes.clone())
            } else {
                let candidate = folder.join(&target);
                if !may_read(api, host, caller, &candidate) {
                    Err(IncludeError::OutsideProject(target.clone()))
                } else {
                    disk.load(&target)
                }
            };
            if let Ok(bytes) = &loaded {
                total_bytes = total_bytes.saturating_add(bytes.len());
                if total_bytes <= MAX_TOTAL_INCLUDED_BYTES {
                    let parsed = parse_hss(bytes);
                    for inc in &parsed.document.header.includes {
                        pending.push((target.clone(), inc.path.clone()));
                    }
                }
            }
            files.insert(target, loaded);
        }

        Self { files }
    }
}

impl IncludeResolver for ConfinedIncludeResolver {
    fn load(&self, rel_path: &str) -> Result<Vec<u8>, IncludeError> {
        if let Some(entry) = self.files.get(rel_path) {
            return entry.clone();
        }
        if is_absolute_path(rel_path) {
            return Err(IncludeError::AbsolutePathNotAllowed(rel_path.to_owned()));
        }
        Err(IncludeError::OutsideProject(rel_path.to_owned()))
    }
}

fn severity_str(severity: HssSeverity) -> &'static str {
    match severity {
        HssSeverity::Error => "error",
        HssSeverity::Warning => "warning",
        HssSeverity::Info => "info",
    }
}

fn diag_entry(
    severity: &str,
    kind: &str,
    message: String,
    file: Option<&str>,
    line: Option<usize>,
    column: Option<usize>,
) -> Value {
    let mut obj = json!({
        "severity": severity,
        "kind": kind,
        "message": message,
    });
    if let Some(file) = file.filter(|f| !f.is_empty()) {
        obj["file"] = json!(file);
    }
    if let Some(line) = line.filter(|&l| l > 0) {
        obj["line"] = json!(line);
    }
    if let Some(column) = column.filter(|&c| c > 0) {
        obj["column"] = json!(column);
    }
    obj
}

fn push_unique(out: &mut Vec<Value>, seen: &mut HashSet<String>, entry: Value) {
    let key = format!(
        "{}|{}|{}|{}|{}",
        entry["severity"].as_str().unwrap_or(""),
        entry["kind"].as_str().unwrap_or(""),
        entry["line"].as_u64().unwrap_or(0),
        entry["column"].as_u64().unwrap_or(0),
        entry["message"].as_str().unwrap_or(""),
    );
    if seen.insert(key) {
        out.push(entry);
    }
}

fn validate_open_graph_blocks(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    id: DocumentId,
    open_blocks: &[OpenBlock],
    out: &mut Vec<Value>,
    seen: &mut HashSet<String>,
) {
    let path = host.documents.as_deref().and_then(|docs| docs.path(id));
    let folder = path.as_deref().and_then(|p| Path::new(p).parent());
    let mut readable: HashMap<&str, bool> = HashMap::new();
    let mut may_read_included = |file| {
        *readable.entry(file).or_insert_with(|| {
            folder.is_some_and(|folder| may_read(api, host, caller, &folder.join(file)))
        })
    };

    for open in open_blocks {
        if open.block.kind_name() != Some("graph") {
            continue;
        }
        if !open
            .included_from
            .as_deref()
            .is_none_or(&mut may_read_included)
        {
            continue;
        }
        let block_id = id_of(open).unwrap_or("");
        let fields = open.block.fields();
        let Some(body) = fields
            .iter()
            .find(|f| f.key == "body")
            .and_then(|f| f.value.as_deref())
        else {
            continue;
        };
        let parsed: Value = match serde_json::from_str(body) {
            Ok(v) => v,
            Err(err) => {
                push_unique(
                    out,
                    seen,
                    diag_entry(
                        "error",
                        "graph_problem",
                        format!("Graph [{block_id}] JSON parse error: {err}"),
                        None,
                        None,
                        None,
                    ),
                );
                continue;
            }
        };
        let problems = match hikari_node_effects::graph_from_json(&parsed) {
            Ok(graph) => hikari_node_effects::validate_graph(&graph),
            Err(problem) => vec![problem],
        };
        for problem in problems {
            let location = if problem.node.is_empty() {
                format!("Graph [{block_id}]")
            } else if problem.port.is_empty() {
                format!("Graph [{block_id}] node {}", problem.node)
            } else {
                format!("Graph [{block_id}] {}.{}", problem.node, problem.port)
            };
            push_unique(
                out,
                seen,
                diag_entry(
                    "error",
                    "graph_problem",
                    format!("{location}: {}", problem.message),
                    None,
                    None,
                    None,
                ),
            );
        }
    }
}

pub(crate) fn op_hss_inspect(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let (id, session) = target(host, caller, params)?;
    let Some(binding) = HssBinding::of(session.document()) else {
        return Ok(json!({
            "document": id.0,
            "revision": session.revision(),
            "isHss": false,
            "source": Value::Null,
            "blocks": [],
            "diagnostics": [],
        }));
    };

    let doc_path = host.documents.as_deref().and_then(|docs| docs.path(id));
    let project_root = host.project.and_then(|p| p.project_of(id)).map(|p| p.root);
    let place_path = doc_path.as_deref().map(Path::new).unwrap_or(Path::new(""));
    let place = SavePlace {
        file: place_path,
        ..SavePlace::default()
    };

    let mut diagnostics = Vec::new();
    let mut seen = HashSet::new();

    let encoded = binding.encode_at(session.document(), place, &|_, _| NameOnDisk::Free);
    let source = match &encoded {
        Ok(save) => {
            if save.bytes.len() <= MAX_HSS_SOURCE_BYTES {
                Value::String(String::from_utf8_lossy(&save.bytes).into_owned())
            } else {
                push_unique(
                    &mut diagnostics,
                    &mut seen,
                    diag_entry(
                        "warning",
                        "source_truncated",
                        format!(
                            "The serialized .hss exceeds {} bytes and was omitted from source.",
                            MAX_HSS_SOURCE_BYTES
                        ),
                        None,
                        None,
                        None,
                    ),
                );
                Value::Null
            }
        }
        Err(refusal) => {
            push_unique(
                &mut diagnostics,
                &mut seen,
                diag_entry(
                    "error",
                    "not_saveable",
                    format!("{refusal:?}"),
                    None,
                    None,
                    None,
                ),
            );
            Value::Null
        }
    };

    let blocks = collect_blocks(
        api,
        host,
        caller,
        Some(id),
        session.document(),
        doc_path.as_deref().and_then(|p| Path::new(p).parent()),
        &json!({}),
    )
    .map(|(_, list)| list)
    .unwrap_or_default();

    if let Ok(save) = &encoded {
        let parsed = parse_hss(&save.bytes);
        for diag in &parsed.diagnostics {
            push_unique(
                &mut diagnostics,
                &mut seen,
                diag_entry(
                    severity_str(diag.severity),
                    "source",
                    format!("{:?}", diag.kind),
                    None,
                    Some(diag.pos.line),
                    Some(diag.pos.column),
                ),
            );
        }

        let root_name = doc_path
            .as_deref()
            .and_then(|p| Path::new(p).file_name())
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let options = CompileOptions {
            app_version: env!("CARGO_PKG_VERSION"),
            root_path: root_name,
            ..CompileOptions::default()
        };

        let project = project_root
            .as_deref()
            .filter(|r| !r.is_empty())
            .map(Path::new);
        let resolver = doc_path.as_deref().map(|path_str| {
            ConfinedIncludeResolver::preload(
                api,
                host,
                caller,
                Path::new(path_str),
                project,
                &parsed.document,
                &save.added_files,
            )
        });
        let resolver_ref: Option<&dyn IncludeResolver> =
            resolver.as_ref().map(|r| r as &dyn IncludeResolver);

        match compile_to_ass(
            &parsed.document,
            resolver_ref,
            &NoopGeneratorProvider,
            &options,
        ) {
            Ok(compiled) => {
                for diag in &compiled.diagnostics {
                    push_unique(
                        &mut diagnostics,
                        &mut seen,
                        diag_entry(
                            severity_str(diag.severity),
                            "source",
                            format!("{:?}", diag.kind),
                            None,
                            Some(diag.pos.line),
                            Some(diag.pos.column),
                        ),
                    );
                }
            }
            Err(CompileError::CannotCompile(reasons)) => {
                for reason in reasons {
                    push_unique(
                        &mut diagnostics,
                        &mut seen,
                        diag_entry(
                            "error",
                            "read_only",
                            format!("{reason:?}"),
                            None,
                            None,
                            None,
                        ),
                    );
                }
            }
            Err(CompileError::Include(err)) => {
                push_unique(
                    &mut diagnostics,
                    &mut seen,
                    diag_entry("error", "include", format!("{err:?}"), None, None, None),
                );
            }
            Err(CompileError::IncludeResolverRequired) => {
                push_unique(
                    &mut diagnostics,
                    &mut seen,
                    diag_entry(
                        "warning",
                        "includes_not_loaded",
                        "Includes require a saved .hss path inside a readable folder.".to_owned(),
                        None,
                        None,
                        None,
                    ),
                );
            }
            Err(CompileError::Generator {
                failure: GeneratorFailure::NotSupported,
                ..
            }) => {}
            Err(CompileError::Generator { block, failure, .. }) => {
                push_unique(
                    &mut diagnostics,
                    &mut seen,
                    diag_entry(
                        "error",
                        "generator",
                        format!("[{block}] {failure:?}"),
                        None,
                        None,
                        None,
                    ),
                );
            }
        }
    }

    if let Ok(open_blocks) = binding.open_blocks(session.document()) {
        validate_open_graph_blocks(
            api,
            host,
            caller,
            id,
            &open_blocks,
            &mut diagnostics,
            &mut seen,
        );
    }

    Ok(json!({
        "document": id.0,
        "revision": session.revision(),
        "isHss": true,
        "source": source,
        "blocks": blocks,
        "diagnostics": diagnostics,
    }))
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use hikari_ass::load_ass;
    use hikari_document::{DocumentId, DocumentSession, Selection, SubtitleDocument};
    use hikari_hss_session::open_hss;

    use super::*;
    use crate::host::{DocumentHost, ProjectHost, ProjectState, WorkspaceDocument};
    use crate::kept_files::ProjectList;

    struct OneDoc {
        id: DocumentId,
        path: Option<String>,
        session: DocumentSession,
    }

    impl DocumentHost for OneDoc {
        fn documents(&self) -> Vec<WorkspaceDocument> {
            vec![WorkspaceDocument {
                id: self.id,
                title: "ep01.hss".to_owned(),
                path: self.path.clone(),
                plugin_format: None,
            }]
        }
        fn editing_target(&self) -> Option<DocumentId> {
            Some(self.id)
        }
        fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
            (document == self.id).then_some(&self.session)
        }
        fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
            (document == self.id).then_some(&mut self.session)
        }
        fn select(&mut self, _document: DocumentId, _selection: Selection) -> bool {
            true
        }
        fn committed(&mut self, _document: DocumentId) {}
    }

    struct StubProject {
        root: String,
    }

    impl ProjectHost for StubProject {
        fn project(&self) -> Option<ProjectState> {
            Some(ProjectState {
                name: "show".to_owned(),
                root: self.root.clone(),
                trusted: true,
            })
        }
        fn project_of(&self, _document: DocumentId) -> Option<ProjectState> {
            self.project()
        }
        fn kept_from_ai(&self, _folder: &Path) -> ProjectList {
            ProjectList::NoProject
        }
        fn unreadable_settings(&self, settings_file: &Path) -> String {
            format!("unreadable: {}", settings_file.display())
        }
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "hikari-hss-inspect-{label}-{}-{stamp}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn ai_caller() -> Caller {
        Caller {
            id: "ai:test".to_owned(),
            label: "AI".to_owned(),
            reviewed: true,
            ..Caller::default()
        }
    }

    #[test]
    fn hss_inspect_returns_source_blocks_and_live_compile_diagnostics() {
        let hss_text = concat!(
            "HikariSub Source 1\n",
            "seed: q4m7d2xa\n\n",
            "[style Default]\n",
            "font: 72 Gandhi Sans\n\n",
            "@k3m5x2qa 1 2\n",
            "style: Default\n",
            "group: zzzzzzzz\n",
            "> Hello\n\n",
            "[graph h3m6k2qa] Broken\n",
            "style: Default\n",
            "body:\n",
            "  {\"format\": 1, \"nodes\": [{\"id\": \"n1\", \"type\": \"no.such.node\"}], \"wires\": []}\n",
        );
        let doc = SubtitleDocument::new(open_hss(hss_text.as_bytes(), None).document);
        let mut docs = OneDoc {
            id: DocumentId(1),
            path: None,
            session: DocumentSession::new(doc, false),
        };
        let api = Api::new();
        let host = ApiHost {
            documents: Some(&mut docs),
            ..ApiHost::default()
        };
        let res = op_hss_inspect(&api, &host, &Caller::default(), &json!({})).expect("hss.inspect");
        assert_eq!(res["isHss"], true);
        assert!(
            res["source"]
                .as_str()
                .unwrap()
                .contains("HikariSub Source 1")
        );
        assert!(res["blocks"].as_array().unwrap().len() >= 3);
        let diags = res["diagnostics"].as_array().unwrap();
        assert!(diags.iter().any(|d| {
            d["kind"] == "source"
                && d["message"]
                    .as_str()
                    .unwrap_or("")
                    .contains("DanglingReference")
        }));
        assert!(diags.iter().any(|d| d["kind"] == "graph_problem"));

        let ass = SubtitleDocument::new(
            load_ass(b"[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hi\n").document,
        );
        let mut ass_docs = OneDoc {
            id: DocumentId(2),
            path: None,
            session: DocumentSession::new(ass, false),
        };
        let ass_host = ApiHost {
            documents: Some(&mut ass_docs),
            ..ApiHost::default()
        };
        let ass_res = op_hss_inspect(&api, &ass_host, &Caller::default(), &json!({})).expect("ass");
        assert_eq!(ass_res["isHss"], false);
        assert!(ass_res["source"].is_null());
        assert_eq!(ass_res["blocks"], json!([]));
        assert_eq!(ass_res["diagnostics"], json!([]));
    }

    #[test]
    fn hss_inspect_confines_includes_against_ai_exclude_traversal_and_single_file_grants() {
        let root = TempDir::new("confinement");
        let show = root.0.join("show");
        fs::create_dir_all(show.join(".hikari")).unwrap();
        fs::write(show.join(".env"), "API_SECRET=super-secret-value\n").unwrap();
        fs::write(
            show.join(".hikari/credentials.toml"),
            "token = \"never-leak\"\n",
        )
        .unwrap();
        fs::write(
            root.0.join("outside.hss"),
            "HikariSub Source 1\nseed: a2b3c4d5\n\n[style Outside]\nfont: 48 Arial\n",
        )
        .unwrap();
        fs::write(
            show.join("shared.hss"),
            "HikariSub Source 1\nseed: b2c3d4e5\n\n[style Shared]\nfont: 48 Arial\n",
        )
        .unwrap();
        let doc_path = show.join("ep01.hss");
        fs::write(&doc_path, "HikariSub Source 1\nseed: q4m7d2xa\n").unwrap();

        let inspect_with_include = |api: &Api, include_target: &str| -> Value {
            let text = format!(
                "HikariSub Source 1\nseed: q4m7d2xa\ninclude: {include_target}\n\n\
                 [style Default]\nfont: 48 Arial\n\n\
                 @k3m5x2qa 1 2\nstyle: Default\n> Hi\n"
            );
            let doc = SubtitleDocument::new(open_hss(text.as_bytes(), None).document);
            let mut docs = OneDoc {
                id: DocumentId(1),
                path: Some(doc_path.to_string_lossy().into_owned()),
                session: DocumentSession::new(doc, false),
            };
            let project = StubProject {
                root: show.to_string_lossy().into_owned(),
            };
            let host = ApiHost {
                documents: Some(&mut docs),
                project: Some(&project),
                ..ApiHost::default()
            };
            op_hss_inspect(api, &host, &ai_caller(), &json!({})).expect("hss.inspect")
        };

        let mut folder_api = Api::new();
        folder_api.grant_folder("ai:test", &show.to_string_lossy(), false);

        for blocked in [
            ".env",
            ".env.absent",
            ".hikari/credentials.toml",
            "../outside.hss",
        ] {
            let res = inspect_with_include(&folder_api, blocked);
            let diags = res["diagnostics"].as_array().unwrap();
            assert!(
                diags.iter().any(|d| d["kind"] == "include"
                    && d["message"]
                        .as_str()
                        .unwrap_or("")
                        .contains("OutsideProject")),
                "expected OutsideProject for {blocked}, got {diags:?}"
            );
            let serialized = serde_json::to_string(&diags).unwrap();
            assert!(!serialized.contains("super-secret-value"));
            assert!(!serialized.contains("never-leak"));
            assert!(!serialized.contains("UnreadableInclude"));
            assert!(!serialized.contains("NotFound"));
        }

        let allowed = inspect_with_include(&folder_api, "shared.hss");
        assert!(
            allowed["diagnostics"].as_array().unwrap().is_empty(),
            "allowed sibling should compile cleanly: {:?}",
            allowed["diagnostics"]
        );

        let mut single_file_api = Api::new();
        single_file_api.grant_file("ai:test", &doc_path.to_string_lossy(), false);
        let ungranted = inspect_with_include(&single_file_api, "shared.hss");
        let diags = ungranted["diagnostics"].as_array().unwrap();
        assert!(
            diags.iter().any(|d| d["kind"] == "include"
                && d["message"]
                    .as_str()
                    .unwrap_or("")
                    .contains("OutsideProject")),
            "single-file grant must not read ungranted sibling: {diags:?}"
        );
    }

    #[test]
    fn hss_inspect_validates_graph_blocks_past_1000_block_page_limit() {
        let alphabet = b"abcdefghijklmnopqrstuvwxyz234567";
        let mut hss_text = String::from(
            "HikariSub Source 1\nseed: q4m7d2xa\n\n[style Default]\nfont: 72 Gandhi Sans\n\n",
        );
        for i in 0..1050usize {
            let mut id = String::with_capacity(8);
            let mut v = i;
            for _ in 0..8 {
                id.push(alphabet[v & 31] as char);
                v >>= 5;
            }
            let _ = writeln!(
                hss_text,
                "@{id} {i} {}\nstyle: Default\n> Line {i}\n",
                i + 1
            );
        }
        hss_text.push_str(concat!(
            "[graph h3m6k2qa] TrailingBroken\n",
            "style: Default\n",
            "body:\n",
            "  {\"format\": 1, \"nodes\": [{\"id\": \"bad\", \"type\": \"no.such.node\"}], \"wires\": []}\n",
        ));

        let doc = SubtitleDocument::new(open_hss(hss_text.as_bytes(), None).document);
        let mut docs = OneDoc {
            id: DocumentId(1),
            path: None,
            session: DocumentSession::new(doc, false),
        };
        let api = Api::new();
        let host = ApiHost {
            documents: Some(&mut docs),
            ..ApiHost::default()
        };
        let res = op_hss_inspect(&api, &host, &Caller::default(), &json!({})).expect("hss.inspect");
        assert_eq!(res["blocks"].as_array().unwrap().len(), 1000);
        let diags = res["diagnostics"].as_array().unwrap();
        assert!(
            diags.iter().any(|d| d["kind"] == "graph_problem"
                && d["message"].as_str().unwrap_or("").contains("h3m6k2qa")),
            "expected trailing graph_problem past 1000 blocks, got {diags:?}"
        );
    }

    #[test]
    fn blocks_list_reads_confined_path_and_enforces_boundaries() {
        let root = TempDir::new("blocks-list-confined");
        let show = root.0.join("show");
        let outside = root.0.join("outside");
        fs::create_dir_all(&show).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let sample = "\
HikariSub Source 1
seed: q4m7d2xa

[style Default]
font: 48 Arial

@k3m5x2qa 0 2
style: Default
> Line from disk
";
        fs::write(show.join("ep01.hss"), sample).unwrap();
        fs::write(show.join(".env"), "SECRET=1\n").unwrap();
        fs::write(outside.join("leak.hss"), sample).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.join("leak.hss"), show.join("link.hss")).unwrap();

        struct DiskFiles;
        impl crate::host::FileHost for DiskFiles {
            fn read(&self, path: &str, at_most: usize) -> Option<Vec<u8>> {
                Some(fs::read(path).ok()?.into_iter().take(at_most).collect())
            }
            fn write(&mut self, _path: &str, _bytes: &[u8]) -> bool {
                false
            }
            fn app_places(&self) -> crate::AppPlaces {
                crate::AppPlaces::default()
            }
        }

        let mut api = Api::new();
        api.grant_folder("ai:test", &show.to_string_lossy(), false);
        let mut caller = ai_caller();
        caller.project = show.to_string_lossy().into_owned();
        let project = StubProject {
            root: show.to_string_lossy().into_owned(),
        };
        let mut files = DiskFiles;
        let host = ApiHost {
            project: Some(&project),
            files: Some(&mut files),
            ..ApiHost::default()
        };

        let listed = op_blocks_list(
            &api,
            &host,
            &caller,
            &json!({ "path": "ep01.hss", "kinds": ["line"] }),
        )
        .expect("blocks.list on confined path");
        assert_eq!(listed["path"], json!("ep01.hss"));
        assert_eq!(listed["total"], json!(1));
        assert_eq!(listed["blocks"][0]["id"], json!("k3m5x2qa"));

        assert_eq!(
            op_blocks_list(
                &api,
                &host,
                &caller,
                &json!({ "document": 1, "path": "ep01.hss" }),
            )
            .unwrap_err()
            .code,
            errors::INVALID_PARAMS
        );
        for blocked in ["../outside/leak.hss", ".env"] {
            assert!(
                op_blocks_list(&api, &host, &caller, &json!({ "path": blocked })).is_err(),
                "must refuse {blocked}"
            );
        }
        #[cfg(unix)]
        assert!(op_blocks_list(&api, &host, &caller, &json!({ "path": "link.hss" })).is_err());
    }
}
