use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_double, c_int, c_long, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::ptr;
use std::slice;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hikari_fonts::{
    CollectedFont, FontCollection, FontError, FontReport, FontRequest, FontServiceEnvironment,
    NameMatch, ReimportCheck, RequestReport, ResolvedFace, SelectionStage, read_face_names,
    sha256_hex,
};

use crate::ass_ffi::{
    ASS_FONT_DIAGNOSTICS_VERSION, ASS_FONT_STAGE_DEFAULT_FAMILY, ASS_FONT_STAGE_DEFAULT_PATH,
    ASS_FONT_STAGE_FALLBACK, ASS_FONT_STAGE_REQUESTED, ASS_FONTPROVIDER_AUTODETECT,
    ASS_FONTPROVIDER_NONE, AssFontDiagnostics, AssFontSelection, AssLibrary, HikariFontMsgCtx,
    ass_add_font, ass_free_track, ass_library_done, ass_library_init, ass_library_version,
    ass_read_memory, ass_render_frame, ass_renderer_done, ass_renderer_init,
    ass_set_font_diagnostics, ass_set_fonts, ass_set_frame_size, hikari_font_render_frame_rgba,
    hikari_font_set_message_cb, hikari_font_track_event_count, hikari_font_track_event_midpoint,
};

const FRAME_WIDTH: i32 = 640;
const FRAME_HEIGHT: i32 = 360;

struct DiagState<'a> {
    report: FontReport,
    current: usize,
    uid_to_face: HashMap<i32, usize>,
    attachments: Vec<(String, String)>,
    externals: Vec<(String, String)>,
    collection: Option<&'a mut FontCollection>,
}

fn cstr_opt(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: libass passes valid NUL-terminated strings for the duration of callbacks.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

fn code_name(code: u32) -> String {
    format!("U+{code:04X}")
}

fn add_unique<T: PartialEq>(list: &mut Vec<T>, value: T) {
    if !list.contains(&value) {
        list.push(value);
    }
}

fn stage_of(stage: c_int) -> SelectionStage {
    match stage {
        ASS_FONT_STAGE_DEFAULT_FAMILY => SelectionStage::DefaultFamily,
        ASS_FONT_STAGE_FALLBACK => SelectionStage::Fallback,
        ASS_FONT_STAGE_DEFAULT_PATH => SelectionStage::DefaultPath,
        _ => SelectionStage::Requested,
    }
}

fn collect_face(col: &mut FontCollection, face: &ResolvedFace, bytes: &[u8]) {
    if face.stage != SelectionStage::Requested
        && face.code == 0
        && !face.requested_family.is_empty()
    {
        add_unique(&mut col.missing_families, face.requested_family.clone());
    }
    if face.stage == SelectionStage::Requested
        && face.code == 0
        && face.name_match == NameMatch::None
    {
        add_unique(&mut col.substituted_families, face.requested_family.clone());
    }
    if face.stage == SelectionStage::Fallback && face.code != 0 {
        add_unique(&mut col.fallback_glyphs, face.code);
    }
    if face.sha256.is_empty() {
        return;
    }
    let idx = if let Some(pos) = col.fonts.iter().position(|f| f.sha256 == face.sha256) {
        pos
    } else {
        let name = if !face.attachment.is_empty() {
            face.attachment.clone()
        } else if !face.path.is_empty() {
            Path::new(&face.path)
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_else(|| face.path.clone())
        } else {
            format!("{}.font", face.postscript_name)
        };
        col.fonts.push(CollectedFont {
            sha256: face.sha256.clone(),
            bytes: Some(Arc::from(bytes)),
            name,
            path: face.path.clone(),
            attachment: face.attachment.clone(),
            roles: Vec::new(),
            faces: Vec::new(),
        });
        col.fonts.len() - 1
    };
    let role = match face.stage {
        SelectionStage::Requested => format!("requested {}", face.requested_family),
        SelectionStage::DefaultFamily => "default family".to_owned(),
        SelectionStage::Fallback => format!("fallback {}", code_name(face.code)),
        SelectionStage::DefaultPath => "default path".to_owned(),
    };
    add_unique(&mut col.fonts[idx].roles, role);
}

unsafe extern "C" fn on_selected(data: *mut c_void, raw: *const AssFontSelection) {
    if data.is_null() || raw.is_null() {
        return;
    }
    // SAFETY: `data` points to the live `DiagState` registered for this library call; `raw` is valid during callback.
    let st = unsafe { &mut *data.cast::<DiagState<'_>>() };
    // SAFETY: `raw` is non-null and guaranteed valid by libass for the duration of the callback.
    let s = unsafe { &*raw };
    if s.uid >= 0 && st.uid_to_face.contains_key(&s.uid) {
        return;
    }
    let mut face = ResolvedFace {
        stage: stage_of(s.stage),
        requested_family: cstr_opt(s.requested_family),
        bold: s.bold as i32,
        italic: s.italic as i32,
        code: s.code,
        embedded: s.embedded != 0,
        postscript_name: cstr_opt(s.postscript_name),
        face_index: i64::from(s.index),
        ..ResolvedFace::default()
    };
    const MAX_FONT_BYTES: usize = 64 * 1024 * 1024;
    let mut bytes = Vec::new();
    if let Some(read_fn) = s.read {
        // SAFETY: libass stream reader returns total byte length when dst is null.
        let size = unsafe { read_fn(s.read_data, ptr::null_mut(), 0, 0) };
        if size > 0 && size <= MAX_FONT_BYTES {
            bytes.resize(size, 0);
            // SAFETY: `bytes` has length `size` and is writable.
            let got = unsafe { read_fn(s.read_data, bytes.as_mut_ptr(), 0, size) };
            bytes.truncate(got);
        }
    } else if !s.path.is_null() {
        face.path = cstr_opt(s.path);
        if let Ok(meta) = fs::metadata(&face.path)
            && meta.len() <= MAX_FONT_BYTES as u64
            && let Ok(read) = fs::read(&face.path)
        {
            bytes = read;
        }
    }
    face.size = bytes.len();
    if !bytes.is_empty() {
        face.sha256 = sha256_hex(&bytes);
        let (names, matched) = read_face_names(
            &bytes,
            (s.index & 0xFFFF).max(0) as u32,
            &face.requested_family,
        );
        face.family_names = names;
        face.name_match = matched;
    }
    for (name, hash) in &st.attachments {
        if hash == &face.sha256 {
            face.attachment = name.clone();
            break;
        }
    }
    if face.attachment.is_empty() && face.path.is_empty() {
        for (name, hash) in &st.externals {
            if hash == &face.sha256 {
                face.path = name.clone();
                break;
            }
        }
    }
    if let Some(col) = st.collection.as_deref_mut() {
        collect_face(col, &face, &bytes);
    }
    let idx = st.report.faces.len();
    st.report.faces.push(face);
    if s.uid >= 0 {
        st.uid_to_face.insert(s.uid, idx);
    }
    if st.collection.is_some() {
        return;
    }
    let Some(request) = st.report.requests.get_mut(st.current) else {
        return;
    };
    request.faces.push(idx);
    let added = &st.report.faces[idx];
    if s.stage != ASS_FONT_STAGE_REQUESTED {
        request.fallback_used = true;
    } else if added.name_match == NameMatch::None {
        request.substituted = true;
    } else {
        request.requested_family_found = true;
    }
}

#[allow(clippy::useless_conversion)]
fn c_long_to_i64(v: c_long) -> i64 {
    i64::from(v)
}

unsafe extern "C" fn on_face_opened(
    data: *mut c_void,
    uid: c_int,
    face_index: c_long,
    num_faces: c_long,
    postscript: *const c_char,
    n_coords: c_int,
    coords: *const c_double,
) {
    if data.is_null() {
        return;
    }
    // SAFETY: `data` points to the live `DiagState` registered for this library call.
    let st = unsafe { &mut *data.cast::<DiagState<'_>>() };
    let Some(&idx) = st.uid_to_face.get(&uid) else {
        return;
    };
    let face = &mut st.report.faces[idx];
    let face_index_i64 = c_long_to_i64(face_index);
    face.face_index = face_index_i64;
    face.face_count = c_long_to_i64(num_faces);
    if !postscript.is_null() && face.postscript_name.is_empty() {
        face.postscript_name = cstr_opt(postscript);
    }
    if n_coords > 0 && !coords.is_null() {
        // SAFETY: libass guarantees `coords` points to `n_coords` doubles during this callback.
        face.coords = unsafe { slice::from_raw_parts(coords, n_coords as usize) }.to_vec();
    }
    if let Some(col) = st.collection.as_deref_mut()
        && !face.sha256.is_empty()
    {
        for font in &mut col.fonts {
            if font.sha256 == face.sha256 {
                add_unique(&mut font.faces, face_index_i64);
            }
        }
    }
}

unsafe extern "C" fn on_glyph_simulated(
    data: *mut c_void,
    uid: c_int,
    _glyph_index: c_uint,
    embolden: c_int,
    italicize: c_int,
) {
    if data.is_null() {
        return;
    }
    // SAFETY: `data` points to the live `DiagState` registered for this library call.
    let st = unsafe { &mut *data.cast::<DiagState<'_>>() };
    let Some(&idx) = st.uid_to_face.get(&uid) else {
        return;
    };
    st.report.faces[idx].emboldened |= embolden != 0;
    st.report.faces[idx].italicized |= italicize != 0;
}

unsafe extern "C" fn on_glyph_missing(
    data: *mut c_void,
    code: u32,
    _family: *const c_char,
    _bold: c_uint,
    _italic: c_uint,
) {
    if data.is_null() {
        return;
    }
    // SAFETY: `data` points to the live `DiagState` registered for this library call.
    let st = unsafe { &mut *data.cast::<DiagState<'_>>() };
    if let Some(col) = st.collection.as_deref_mut() {
        add_unique(&mut col.missing_glyphs, code);
        return;
    }
    if let Some(req) = st.report.requests.get_mut(st.current) {
        add_unique(&mut req.missing_glyphs, code);
    }
}

unsafe extern "C" fn on_message(data: *mut c_void, msg: *const c_char, len: usize) {
    if data.is_null() || msg.is_null() {
        return;
    }
    // SAFETY: `data` points to the live `DiagState` and `msg..msg+len` is valid for this callback.
    let st = unsafe { &mut *data.cast::<DiagState<'_>>() };
    // SAFETY: shim passes valid UTF-8/ASCII bytes of length `len`.
    let slice = unsafe { slice::from_raw_parts(msg.cast::<u8>(), len) };
    let text = String::from_utf8_lossy(slice);
    if let Some(rest) = text.strip_prefix("Using font provider ") {
        st.report.provider = rest.trim_end_matches(['\r', '\n']).to_owned();
    }
}

fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '{' | '}' | '\\' => {}
            '\n' => out.push_str("\\N"),
            other => out.push(other),
        }
    }
    out
}

fn add_memory_fonts(
    lib: *mut AssLibrary,
    environment: &FontServiceEnvironment,
    mut state: Option<&mut DiagState<'_>>,
) {
    for att in &environment.attachments {
        if let Ok(cname) = CString::new(att.name.as_str()) {
            // SAFETY: `lib` is valid, `cname` is NUL-terminated, and `att.bytes` is readable for `len` bytes.
            unsafe {
                ass_add_font(
                    lib,
                    cname.as_ptr(),
                    att.bytes.as_ptr().cast::<c_char>(),
                    att.bytes.len() as c_int,
                );
            }
            if let Some(st) = state.as_deref_mut() {
                st.attachments
                    .push((att.name.clone(), sha256_hex(&att.bytes)));
            }
        }
    }
    for ext in &environment.external_fonts {
        if let Ok(cname) = CString::new(ext.name.as_str()) {
            // SAFETY: `lib` is valid, `cname` is NUL-terminated, and `ext.bytes` is readable for `len` bytes.
            unsafe {
                ass_add_font(
                    lib,
                    cname.as_ptr(),
                    ext.bytes.as_ptr().cast::<c_char>(),
                    ext.bytes.len() as c_int,
                );
            }
            if let Some(st) = state.as_deref_mut() {
                st.externals
                    .push((ext.name.clone(), sha256_hex(&ext.bytes)));
            }
        }
    }
}

struct Rendering {
    times: Vec<i64>,
    hashes: Vec<String>,
}

fn render_document(
    lib: *mut AssLibrary,
    script: &[u8],
    environment: &FontServiceEnvironment,
    cancel: Option<&AtomicBool>,
) -> Result<Rendering, FontError> {
    // SAFETY: `lib` is a valid AssLibrary handle.
    let renderer = unsafe { ass_renderer_init(lib) };
    if renderer.is_null() {
        return Err(FontError::RendererUnavailable);
    }
    let default_family_c = if environment.default_family.is_empty() {
        None
    } else {
        CString::new(environment.default_family.as_str()).ok()
    };
    let provider = if environment.system_fonts {
        ASS_FONTPROVIDER_AUTODETECT
    } else {
        ASS_FONTPROVIDER_NONE
    };
    // SAFETY: `renderer` is valid and `default_family_c` lives past `ass_set_fonts`.
    unsafe {
        ass_set_frame_size(renderer, FRAME_WIDTH, FRAME_HEIGHT);
        ass_set_fonts(
            renderer,
            ptr::null(),
            default_family_c
                .as_ref()
                .map_or(ptr::null(), |c| c.as_ptr()),
            provider,
            ptr::null(),
            1,
        );
    }
    let mut buffer = script.to_vec();
    // SAFETY: `lib` is valid and `buffer` is valid for `buffer.len()` bytes.
    let track = unsafe {
        ass_read_memory(
            lib,
            buffer.as_mut_ptr().cast::<c_char>(),
            buffer.len(),
            ptr::null(),
        )
    };
    if track.is_null() {
        // SAFETY: `renderer` was created above.
        unsafe { ass_renderer_done(renderer) };
        return Err(FontError::InvalidInput);
    }

    // SAFETY: `track` is non-null.
    let n_events = unsafe { hikari_font_track_event_count(track) };
    let mut times = Vec::with_capacity(n_events.max(0) as usize);
    for i in 0..n_events {
        // SAFETY: `0 <= i < n_events`.
        times.push(unsafe { hikari_font_track_event_midpoint(track, i) });
    }
    times.sort_unstable();
    times.dedup();

    let mut rgba = vec![0u8; (FRAME_WIDTH * FRAME_HEIGHT * 4) as usize];
    let mut hashes = Vec::with_capacity(times.len());
    for &t in &times {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            // SAFETY: free allocated track and renderer before returning.
            unsafe {
                ass_free_track(track);
                ass_renderer_done(renderer);
            }
            return Err(FontError::Cancelled);
        }
        // SAFETY: `renderer`, `track`, and `rgba` buffer of size `FRAME_WIDTH * FRAME_HEIGHT * 4` are valid.
        unsafe {
            hikari_font_render_frame_rgba(
                renderer,
                track,
                t,
                rgba.as_mut_ptr(),
                FRAME_WIDTH,
                FRAME_HEIGHT,
            );
        }
        hashes.push(sha256_hex(&rgba));
    }

    // SAFETY: free allocated track and renderer.
    unsafe {
        ass_free_track(track);
        ass_renderer_done(renderer);
    }
    Ok(Rendering { times, hashes })
}

pub fn resolve(
    environment: &FontServiceEnvironment,
    requests: &[FontRequest],
) -> Result<FontReport, FontError> {
    for r in requests {
        if r.family.contains([',', '\r', '\n']) {
            return Err(FontError::InvalidInput);
        }
    }
    // SAFETY: initializes a fresh isolated ASS_Library instance.
    let lib = unsafe { ass_library_init() };
    if lib.is_null() {
        return Err(FontError::RendererUnavailable);
    }
    // SAFETY: pure version query.
    let version_hex = format!("0x{:08x}", unsafe { ass_library_version() } as u32);
    let mut state = Box::new(DiagState {
        report: FontReport {
            generation: environment.generation,
            libass_version: version_hex,
            provider: if environment.system_fonts {
                String::new()
            } else {
                "none".to_owned()
            },
            faces: Vec::new(),
            requests: Vec::new(),
        },
        current: 0,
        uid_to_face: HashMap::new(),
        attachments: Vec::new(),
        externals: Vec::new(),
        collection: None,
    });
    let state_ptr: *mut c_void = (&mut *state as *mut DiagState<'_>).cast();
    let mut msg_ctx = Box::new(HikariFontMsgCtx {
        cb: Some(on_message),
        data: state_ptr,
    });
    let diag = AssFontDiagnostics {
        version: ASS_FONT_DIAGNOSTICS_VERSION,
        selected: Some(on_selected),
        face_opened: Some(on_face_opened),
        glyph_simulated: Some(on_glyph_simulated),
        glyph_missing: Some(on_glyph_missing),
    };
    // SAFETY: `state` and `msg_ctx` are heap-pinned and outlive `lib`.
    unsafe {
        hikari_font_set_message_cb(lib, &mut *msg_ctx);
        ass_set_font_diagnostics(lib, &diag, state_ptr);
    }
    add_memory_fonts(lib, environment, Some(&mut state));

    let default_family_c = if environment.default_family.is_empty() {
        None
    } else {
        CString::new(environment.default_family.as_str()).ok()
    };
    let provider = if environment.system_fonts {
        ASS_FONTPROVIDER_AUTODETECT
    } else {
        ASS_FONTPROVIDER_NONE
    };

    for (i, request) in requests.iter().enumerate() {
        state.report.requests.push(RequestReport {
            request: request.clone(),
            ..RequestReport::default()
        });
        state.current = i;
        state.uid_to_face.clear();

        // A fresh renderer per request: libass's font cache would hide repeated selections.
        // SAFETY: `lib` is valid.
        let renderer = unsafe { ass_renderer_init(lib) };
        if renderer.is_null() {
            // SAFETY: detach callbacks before dropping `state`/`msg_ctx` and free `lib`.
            unsafe {
                ass_set_font_diagnostics(lib, ptr::null(), ptr::null_mut());
                hikari_font_set_message_cb(lib, ptr::null_mut());
                ass_library_done(lib);
            }
            return Err(FontError::RendererUnavailable);
        }
        // SAFETY: `renderer` is valid and `default_family_c` outlives the call.
        unsafe {
            ass_set_frame_size(renderer, FRAME_WIDTH, FRAME_HEIGHT);
            ass_set_fonts(
                renderer,
                ptr::null(),
                default_family_c
                    .as_ref()
                    .map_or(ptr::null(), |c| c.as_ptr()),
                provider,
                ptr::null(),
                1,
            );
        }
        let script = format!(
            "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n\
[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, \
BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, \
Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: R,{},40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,{},{},0,0,100,100,0,0,1,0,0,7,10,10,10,1\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:00.00,0:00:01.00,R,,0,0,0,,{}\n",
            request.family,
            if request.bold { "-1" } else { "0" },
            if request.italic { "-1" } else { "0" },
            escape_text(&request.text),
        );
        let mut buf = script.into_bytes();
        // SAFETY: `lib`, `buf`, and `renderer` are valid.
        let track = unsafe {
            ass_read_memory(
                lib,
                buf.as_mut_ptr().cast::<c_char>(),
                buf.len(),
                ptr::null(),
            )
        };
        if !track.is_null() {
            let mut changed: c_int = 0;
            // SAFETY: `renderer` and `track` are valid.
            unsafe {
                ass_render_frame(renderer, track, 500, &mut changed);
                ass_free_track(track);
            }
        }
        // SAFETY: `renderer` was created above.
        unsafe { ass_renderer_done(renderer) };
    }

    // SAFETY: detach callbacks before dropping `state`/`msg_ctx` and free `lib`.
    unsafe {
        ass_set_font_diagnostics(lib, ptr::null(), ptr::null_mut());
        hikari_font_set_message_cb(lib, ptr::null_mut());
        ass_library_done(lib);
    }
    Ok(state.report)
}

pub fn collect(
    script: &[u8],
    environment: &FontServiceEnvironment,
    cancel: Option<&AtomicBool>,
) -> Result<FontCollection, FontError> {
    // SAFETY: initializes an isolated ASS_Library instance.
    let lib = unsafe { ass_library_init() };
    if lib.is_null() {
        return Err(FontError::RendererUnavailable);
    }
    let mut collection = FontCollection {
        generation: environment.generation,
        ..FontCollection::default()
    };
    let mut state = Box::new(DiagState {
        report: FontReport {
            provider: if environment.system_fonts {
                String::new()
            } else {
                "none".to_owned()
            },
            ..FontReport::default()
        },
        current: 0,
        uid_to_face: HashMap::new(),
        attachments: Vec::new(),
        externals: Vec::new(),
        collection: Some(&mut collection),
    });
    let state_ptr: *mut c_void = (&mut *state as *mut DiagState<'_>).cast();
    let mut msg_ctx = Box::new(HikariFontMsgCtx {
        cb: Some(on_message),
        data: state_ptr,
    });
    let diag = AssFontDiagnostics {
        version: ASS_FONT_DIAGNOSTICS_VERSION,
        selected: Some(on_selected),
        face_opened: Some(on_face_opened),
        glyph_simulated: Some(on_glyph_simulated),
        glyph_missing: Some(on_glyph_missing),
    };
    // SAFETY: `state` and `msg_ctx` outlive `lib` and are unregistered before drop.
    unsafe {
        hikari_font_set_message_cb(lib, &mut *msg_ctx);
        ass_set_font_diagnostics(lib, &diag, state_ptr);
    }
    add_memory_fonts(lib, environment, Some(&mut state));

    let rendering = render_document(lib, script, environment, cancel);
    // SAFETY: detach callbacks before dropping `state`/`msg_ctx` and free `lib`.
    unsafe {
        ass_set_font_diagnostics(lib, ptr::null(), ptr::null_mut());
        hikari_font_set_message_cb(lib, ptr::null_mut());
        ass_library_done(lib);
    }
    let provider = std::mem::take(&mut state.report.provider);
    let selections = std::mem::take(&mut state.report.faces);
    drop(state);

    let rendering = rendering?;
    collection.provider = provider;
    collection.selections = selections;
    collection.frame_times_ms = rendering.times;
    collection.frame_hashes = rendering.hashes;
    Ok(collection)
}

pub fn verify_reimport(
    script: &[u8],
    collection: &FontCollection,
    default_family: &str,
) -> Result<ReimportCheck, FontError> {
    let mut clean = FontServiceEnvironment {
        system_fonts: false,
        default_family: default_family.to_owned(),
        ..FontServiceEnvironment::default()
    };
    for font in &collection.fonts {
        if let Some(bytes) = &font.bytes {
            clean.attachments.push(hikari_fonts::FontAttachment {
                name: font.name.clone(),
                bytes: Arc::clone(bytes),
            });
        }
    }
    // SAFETY: initializes an isolated ASS_Library instance.
    let lib = unsafe { ass_library_init() };
    if lib.is_null() {
        return Err(FontError::RendererUnavailable);
    }
    let mut silent_ctx = Box::new(HikariFontMsgCtx {
        cb: None,
        data: ptr::null_mut(),
    });
    // SAFETY: `silent_ctx` outlives `lib` and silences libass stderr noise.
    unsafe {
        hikari_font_set_message_cb(lib, &mut *silent_ctx);
    }
    add_memory_fonts(lib, &clean, None);
    let rendering = render_document(lib, script, &clean, None);
    // SAFETY: detach callback and free `lib`.
    unsafe {
        hikari_font_set_message_cb(lib, ptr::null_mut());
        ass_library_done(lib);
    }
    let rendering = rendering?;
    let mut differing_frames = Vec::new();
    for (i, (got, want)) in rendering
        .hashes
        .iter()
        .zip(collection.frame_hashes.iter())
        .enumerate()
    {
        if got != want {
            differing_frames.push(i);
        }
    }
    let identical =
        differing_frames.is_empty() && rendering.hashes.len() == collection.frame_hashes.len();
    Ok(ReimportCheck {
        identical,
        differing_frames,
    })
}
