use std::collections::{BTreeSet, HashMap};
use std::ffi::{CStr, CString, c_char, c_double, c_int};
use std::path::PathBuf;
use std::ptr;

use hikari_fonts::{FaceListProgress, SystemFace};

type FcBool = c_int;
type FcChar8 = u8;
type FcChar32 = u32;

const FC_RESULT_MATCH: c_int = 0;
const FC_MATCH_PATTERN: c_int = 0;
const FC_SLANT_ROMAN: c_int = 0;
const FC_SLANT_ITALIC: c_int = 100;
const FC_WEIGHT_REGULAR: c_int = 80;
const FC_WEIGHT_BOLD: c_int = 200;
const FC_TRUE: FcBool = 1;

#[repr(C)]
struct FcPattern {
    _private: [u8; 0],
}

#[repr(C)]
struct FcObjectSet {
    _private: [u8; 0],
}

#[repr(C)]
struct FcConfig {
    _private: [u8; 0],
}

#[repr(C)]
struct FcCharSet {
    _private: [u8; 0],
}

#[repr(C)]
struct FcStrList {
    _private: [u8; 0],
}

#[repr(C)]
struct FcFontSet {
    nfont: c_int,
    sfont: c_int,
    fonts: *mut *mut FcPattern,
}

#[repr(C)]
struct FcConstant {
    name: *const FcChar8,
    object: *const c_char,
    value: c_int,
}

unsafe extern "C" {
    fn FcInit() -> FcBool;
    fn FcInitReinitialize() -> FcBool;
    fn FcGetVersion() -> c_int;
    fn FcPatternCreate() -> *mut FcPattern;
    fn FcPatternDestroy(p: *mut FcPattern);
    fn FcPatternAddInteger(p: *mut FcPattern, object: *const c_char, i: c_int) -> FcBool;
    fn FcPatternAddString(p: *mut FcPattern, object: *const c_char, s: *const FcChar8) -> FcBool;
    fn FcDefaultSubstitute(p: *mut FcPattern);
    fn FcFontMatch(config: *mut FcConfig, p: *mut FcPattern, result: *mut c_int) -> *mut FcPattern;
    fn FcPatternGetString(
        p: *const FcPattern,
        object: *const c_char,
        n: c_int,
        s: *mut *mut FcChar8,
    ) -> c_int;
    fn FcPatternGetInteger(
        p: *const FcPattern,
        object: *const c_char,
        n: c_int,
        i: *mut c_int,
    ) -> c_int;
    fn FcPatternGetDouble(
        p: *const FcPattern,
        object: *const c_char,
        n: c_int,
        d: *mut c_double,
    ) -> c_int;
    fn FcPatternGetCharSet(
        p: *const FcPattern,
        object: *const c_char,
        n: c_int,
        c: *mut *mut FcCharSet,
    ) -> c_int;
    fn FcObjectSetCreate() -> *mut FcObjectSet;
    fn FcObjectSetAdd(os: *mut FcObjectSet, object: *const c_char) -> FcBool;
    fn FcObjectSetDestroy(os: *mut FcObjectSet);
    fn FcFontList(config: *mut FcConfig, p: *mut FcPattern, os: *mut FcObjectSet)
    -> *mut FcFontSet;
    fn FcFontSetDestroy(s: *mut FcFontSet);
    fn FcCharSetHasChar(fcs: *const FcCharSet, ucs4: FcChar32) -> FcBool;
    fn FcWeightToOpenTypeDouble(fc_weight: c_double) -> c_double;
    fn FcConfigGetFontDirs(config: *mut FcConfig) -> *mut FcStrList;
    fn FcStrListNext(list: *mut FcStrList) -> *mut FcChar8;
    fn FcStrListDone(list: *mut FcStrList);
    fn FcNameGetConstantFor(string: *const FcChar8, object: *const c_char) -> *const FcConstant;
    fn FcConfigCreate() -> *mut FcConfig;
    fn FcConfigDestroy(config: *mut FcConfig);
    fn FcConfigParseAndLoadFromMemory(
        config: *mut FcConfig,
        buffer: *const FcChar8,
        complain: FcBool,
    ) -> FcBool;
    fn FcConfigSubstitute(config: *mut FcConfig, p: *mut FcPattern, kind: c_int) -> FcBool;
}

fn cstr_to_string(ptr: *const FcChar8) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: fontconfig returns valid NUL-terminated UTF-8 strings owned by the pattern/list.
    unsafe { CStr::from_ptr(ptr.cast::<c_char>()) }
        .to_string_lossy()
        .into_owned()
}

fn pattern_get_string(p: *const FcPattern, object: &CStr, n: c_int) -> Option<String> {
    let mut s: *mut FcChar8 = ptr::null_mut();
    // SAFETY: `p` is a valid FcPattern and `object` is NUL-terminated; `s` receives an owned pointer.
    let rc = unsafe { FcPatternGetString(p, object.as_ptr(), n, &mut s) };
    if rc == FC_RESULT_MATCH && !s.is_null() {
        Some(cstr_to_string(s))
    } else {
        None
    }
}

pub fn list_system_faces(mut progress: Option<FaceListProgress<'_>>) -> Vec<SystemFace> {
    let mut out = Vec::new();
    // SAFETY: FcInit is safe to call repeatedly to ensure fontconfig is initialized.
    if unsafe { FcInit() } == 0 {
        return out;
    }
    // SAFETY: FcPatternCreate and FcObjectSetCreate return newly allocated fontconfig handles.
    let pattern = unsafe { FcPatternCreate() };
    // SAFETY: creating an empty object set has no preconditions.
    let objects = unsafe { FcObjectSetCreate() };
    if pattern.is_null() || objects.is_null() {
        if !objects.is_null() {
            // SAFETY: `objects` was created by FcObjectSetCreate.
            unsafe { FcObjectSetDestroy(objects) };
        }
        if !pattern.is_null() {
            // SAFETY: `pattern` was created by FcPatternCreate.
            unsafe { FcPatternDestroy(pattern) };
        }
        return out;
    }
    for obj in [
        c"family",
        c"style",
        c"file",
        c"index",
        c"weight",
        c"width",
        c"slant",
        c"postscriptname",
    ] {
        // SAFETY: `objects` is non-null and `obj` is a static NUL-terminated string.
        unsafe { FcObjectSetAdd(objects, obj.as_ptr()) };
    }

    // SAFETY: `pattern` and `objects` are valid handles; null config uses the current config.
    let set = unsafe { FcFontList(ptr::null_mut(), pattern, objects) };
    if !set.is_null() {
        // SAFETY: `set` is non-null and valid until FcFontSetDestroy.
        let nfont = unsafe { (*set).nfont.max(0) as usize };
        let mut files: BTreeSet<String> = BTreeSet::new();
        let mut reported: i32 = -1;
        for i in 0..nfont {
            // SAFETY: `i < nfont` so `(*set).fonts.add(i)` points to a valid `FcPattern*`.
            let p = unsafe { *(*set).fonts.add(i) };
            let mut face = SystemFace::default();
            let mut n = 0;
            while let Some(fam) = pattern_get_string(p, c"family", n) {
                face.families.push(fam);
                n += 1;
            }
            if let Some(style) = pattern_get_string(p, c"style", 0) {
                face.style = style;
            }
            if let Some(ps) = pattern_get_string(p, c"postscriptname", 0) {
                face.postscript_name = ps;
            }
            if let Some(path) = pattern_get_string(p, c"file", 0) {
                face.path = path;
            }
            let mut val: c_int = 0;
            // SAFETY: `p` is valid and `val` is a valid out-pointer.
            if unsafe { FcPatternGetInteger(p, c"index".as_ptr(), 0, &mut val) } == FC_RESULT_MATCH
            {
                face.index = val;
            }
            let mut weight: c_double = 0.0;
            // SAFETY: `p` is valid and `weight` is a valid out-pointer.
            if unsafe { FcPatternGetDouble(p, c"weight".as_ptr(), 0, &mut weight) }
                == FC_RESULT_MATCH
            {
                // SAFETY: pure numeric conversion in fontconfig.
                face.weight = unsafe { FcWeightToOpenTypeDouble(weight) } as i32;
            }
            let mut width: c_double = 100.0;
            // SAFETY: `p` is valid and `width` is a valid out-pointer.
            unsafe { FcPatternGetDouble(p, c"width".as_ptr(), 0, &mut width) };
            face.width = width as i32;
            // SAFETY: `p` is valid and `val` is a valid out-pointer.
            if unsafe { FcPatternGetInteger(p, c"slant".as_ptr(), 0, &mut val) } == FC_RESULT_MATCH
            {
                face.italic = val != FC_SLANT_ROMAN;
            }
            files.insert(face.path.clone());
            out.push(face);

            let percent = ((i + 1) * 100).checked_div(nfont).unwrap_or(100) as i32;
            if percent != reported
                && let Some(cb) = progress.as_deref_mut()
            {
                reported = percent;
                if !cb(files.len(), percent) {
                    break;
                }
            }
        }
        // SAFETY: `set` was returned by FcFontList.
        unsafe { FcFontSetDestroy(set) };
    }
    // SAFETY: `objects` and `pattern` were created above.
    unsafe {
        FcObjectSetDestroy(objects);
        FcPatternDestroy(pattern);
    }
    out
}

pub fn fill_system_coverage(faces: &[SystemFace], characters: &[char], out: &mut [bool]) {
    // SAFETY: FcInit ensures fontconfig is initialized.
    if unsafe { FcInit() } == 0 {
        return;
    }
    // SAFETY: allocate pattern and object set.
    let pattern = unsafe { FcPatternCreate() };
    // SAFETY: allocate object set.
    let objects = unsafe { FcObjectSetCreate() };
    if pattern.is_null() || objects.is_null() {
        if !objects.is_null() {
            // SAFETY: free allocated object set.
            unsafe { FcObjectSetDestroy(objects) };
        }
        if !pattern.is_null() {
            // SAFETY: free allocated pattern.
            unsafe { FcPatternDestroy(pattern) };
        }
        return;
    }
    for obj in [c"file", c"index", c"charset"] {
        // SAFETY: `objects` is valid and `obj` is NUL-terminated.
        unsafe { FcObjectSetAdd(objects, obj.as_ptr()) };
    }
    // SAFETY: valid handles passed to FcFontList.
    let set = unsafe { FcFontList(ptr::null_mut(), pattern, objects) };
    if !set.is_null() {
        // SAFETY: `set` is non-null.
        let nfont = unsafe { (*set).nfont.max(0) as usize };
        let mut sets: HashMap<(String, i32), *const FcCharSet> = HashMap::new();
        for n in 0..nfont {
            // SAFETY: `n < nfont`.
            let p = unsafe { *(*set).fonts.add(n) };
            let Some(file) = pattern_get_string(p, c"file", 0) else {
                continue;
            };
            let mut index: c_int = 0;
            // SAFETY: `p` is valid and `index` is a valid out-pointer.
            unsafe { FcPatternGetInteger(p, c"index".as_ptr(), 0, &mut index) };
            let mut charset: *mut FcCharSet = ptr::null_mut();
            // SAFETY: `p` is valid and `charset` is a valid out-pointer.
            if unsafe { FcPatternGetCharSet(p, c"charset".as_ptr(), 0, &mut charset) }
                == FC_RESULT_MATCH
                && !charset.is_null()
            {
                sets.entry((file, index)).or_insert(charset);
            }
        }
        for (i, face) in faces.iter().enumerate() {
            if !face.external_file.is_empty() {
                continue;
            }
            if let Some(&cs) = sets.get(&(face.path.clone(), face.index)) {
                out[i] = characters.iter().all(|&ch| {
                    // SAFETY: `cs` is a valid FcCharSet owned by `set`, alive for this scope.
                    ch != '\0' && unsafe { FcCharSetHasChar(cs, ch as FcChar32) } != 0
                });
            }
        }
        // SAFETY: `set` was returned by FcFontList.
        unsafe { FcFontSetDestroy(set) };
    }
    // SAFETY: free handles created above.
    unsafe {
        FcObjectSetDestroy(objects);
        FcPatternDestroy(pattern);
    }
}

pub fn refresh() {
    // SAFETY: reinitializes fontconfig's process-wide configuration to pick up newly installed fonts.
    unsafe {
        FcInitReinitialize();
    }
}

pub fn font_directories() -> Vec<String> {
    let mut out = Vec::new();
    // SAFETY: ensure fontconfig is initialized.
    if unsafe { FcInit() } == 0 {
        return out;
    }
    // SAFETY: a null config stands for the current one, which fontconfig then keeps alive itself.
    let list = unsafe { FcConfigGetFontDirs(std::ptr::null_mut()) };
    if list.is_null() {
        return out;
    }
    loop {
        // SAFETY: `list` is a valid FcStrList until FcStrListDone.
        let next = unsafe { FcStrListNext(list) };
        if next.is_null() {
            break;
        }
        out.push(cstr_to_string(next));
    }
    // SAFETY: `list` was returned by FcConfigGetFontDirs.
    unsafe { FcStrListDone(list) };
    out
}

pub fn version() -> i32 {
    // SAFETY: FcGetVersion has no preconditions.
    unsafe { FcGetVersion() }
}

pub fn generic_family_constant(name: &str) -> Option<i32> {
    let cname = CString::new(name).ok()?;
    // SAFETY: `cname` and `c"genericfamily"` are valid NUL-terminated strings.
    let ptr = unsafe {
        FcNameGetConstantFor(cname.as_ptr().cast::<FcChar8>(), c"genericfamily".as_ptr())
    };
    if ptr.is_null() {
        None
    } else {
        // SAFETY: fontconfig returns a pointer to a static FcConstant struct.
        Some(unsafe { (*ptr).value })
    }
}

pub fn test_generic_rule(xml: &str, generic_family: &str) -> Option<String> {
    let constant = generic_family_constant(generic_family)?;
    let cxml = CString::new(xml).ok()?;
    // SAFETY: creates an isolated FcConfig for rule evaluation.
    let config = unsafe { FcConfigCreate() };
    if config.is_null() {
        return None;
    }
    // SAFETY: `config` and `cxml` are valid pointers.
    let loaded =
        unsafe { FcConfigParseAndLoadFromMemory(config, cxml.as_ptr().cast::<FcChar8>(), FC_TRUE) };
    if loaded == 0 {
        // SAFETY: `config` was created by FcConfigCreate.
        unsafe { FcConfigDestroy(config) };
        return None;
    }
    // SAFETY: creates an empty pattern.
    let pattern = unsafe { FcPatternCreate() };
    if pattern.is_null() {
        // SAFETY: `config` was created by FcConfigCreate.
        unsafe { FcConfigDestroy(config) };
        return None;
    }
    // SAFETY: `pattern` and `config` are valid handles.
    unsafe {
        FcPatternAddInteger(pattern, c"genericfamily".as_ptr(), constant);
        FcConfigSubstitute(config, pattern, FC_MATCH_PATTERN);
    }
    let family = pattern_get_string(pattern, c"family", 0);
    // SAFETY: destroy handles created in this function.
    unsafe {
        FcPatternDestroy(pattern);
        FcConfigDestroy(config);
    }
    family
}

fn best_match(family: &str, bold: bool, italic: bool) -> *mut FcPattern {
    // SAFETY: FcInit is idempotent and initializes fontconfig.
    unsafe { FcInit() };
    // SAFETY: FcPatternCreate returns an owned pattern or null.
    let pattern = unsafe { FcPatternCreate() };
    if pattern.is_null() {
        return ptr::null_mut();
    }
    if let Ok(cfamily) = CString::new(family) {
        // SAFETY: `pattern`, `c"family"`, and `cfamily` are valid NUL-terminated pointers.
        unsafe {
            FcPatternAddString(
                pattern,
                c"family".as_ptr(),
                cfamily.as_ptr().cast::<FcChar8>(),
            );
        }
    }
    let weight = if bold {
        FC_WEIGHT_BOLD
    } else {
        FC_WEIGHT_REGULAR
    };
    let slant = if italic {
        FC_SLANT_ITALIC
    } else {
        FC_SLANT_ROMAN
    };
    // SAFETY: `pattern` is valid and owned by this function.
    unsafe {
        FcPatternAddInteger(pattern, c"weight".as_ptr(), weight);
        FcPatternAddInteger(pattern, c"slant".as_ptr(), slant);
        FcConfigSubstitute(ptr::null_mut(), pattern, FC_MATCH_PATTERN);
        FcDefaultSubstitute(pattern);
    }
    let mut result: c_int = 0;
    // SAFETY: `pattern` is valid and `result` is a valid out-pointer.
    let matched = unsafe { FcFontMatch(ptr::null_mut(), pattern, &mut result) };
    // SAFETY: `pattern` was created by FcPatternCreate.
    unsafe { FcPatternDestroy(pattern) };
    matched
}

pub fn match_family(family: &str) -> Option<String> {
    let matched = best_match(family, false, false);
    if matched.is_null() {
        return None;
    }
    let found = pattern_get_string(matched, c"family", 0);
    // SAFETY: `matched` was returned by FcFontMatch.
    unsafe { FcPatternDestroy(matched) };
    found.filter(|f| !f.is_empty())
}

pub fn match_face(family: &str, bold: bool, italic: bool) -> Option<(PathBuf, u32)> {
    let matched = best_match(family, bold, italic);
    if matched.is_null() {
        None
    } else {
        let file = pattern_get_string(matched, c"file", 0);
        let mut raw_index: c_int = 0;
        // SAFETY: `matched` is a valid FcPattern and `raw_index` is a valid out-pointer.
        let index = if unsafe { FcPatternGetInteger(matched, c"index".as_ptr(), 0, &mut raw_index) }
            == FC_RESULT_MATCH
        {
            raw_index.max(0) as u32
        } else {
            0
        };
        // SAFETY: `matched` was returned by FcFontMatch.
        unsafe { FcPatternDestroy(matched) };
        file.filter(|f| !f.is_empty())
            .map(|f| (PathBuf::from(f), index))
    }
}
