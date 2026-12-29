use std::path::Path;

/// Mandatory integrity level applied to files/folders on Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegrityLabel {
    LowRightsMayWrite,
    LowRightsMayNotOpen,
}

/// Returns `true` if `path` exists, is not a symlink, and is accessible only to the current user.
pub fn is_for_user_alone(path: &Path) -> bool {
    platform::is_for_user_alone(path)
}

/// Restricts `path` (non-symlink) to the current user alone, including denying low-rights processes on Windows.
pub fn keep_for_user_alone(path: &Path) -> bool {
    platform::keep_for_user_alone(path)
}

/// Sets the Windows mandatory integrity label on `path` (no-op returning `Ok(())` on non-Windows).
pub fn set_integrity_label(path: &Path, label: IntegrityLabel) -> Result<(), u32> {
    platform::set_integrity_label(path, label)
}

#[cfg(unix)]
mod platform {
    use super::IntegrityLabel;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    pub fn is_for_user_alone(path: &Path) -> bool {
        let Ok(meta) = fs::symlink_metadata(path) else {
            return false;
        };
        if meta.file_type().is_symlink() {
            return false;
        }
        (meta.permissions().mode() & 0o077) == 0
    }

    pub fn keep_for_user_alone(path: &Path) -> bool {
        let Ok(meta) = fs::symlink_metadata(path) else {
            return false;
        };
        if meta.file_type().is_symlink() {
            return false;
        }
        let mode = if meta.is_dir() { 0o700 } else { 0o600 };
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).is_ok()
    }

    pub fn set_integrity_label(_path: &Path, _label: IntegrityLabel) -> Result<(), u32> {
        Ok(())
    }
}

#[cfg(windows)]
mod platform {
    use super::IntegrityLabel;
    use crate::sandbox::OWN_PROFILE_NAMES;
    use crate::wide::wide;
    use std::ffi::{OsStr, c_void};
    use std::fs;
    use std::path::Path;
    use std::ptr;
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_SUCCESS, GetLastError, HANDLE, LocalFree,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        EXPLICIT_ACCESS_W, GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT, SET_ACCESS,
        SetEntriesInAclW, SetNamedSecurityInfoW, TRUSTEE_IS_SID, TRUSTEE_IS_USER, TRUSTEE_W,
    };
    use windows_sys::Win32::Security::Isolation::DeriveAppContainerSidFromAppContainerName;
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, CopySid, DACL_SECURITY_INFORMATION, EqualSid, FreeSid,
        GetAce, GetLengthSid, GetSecurityDescriptorSacl, GetTokenInformation,
        LABEL_SECURITY_INFORMATION, NO_INHERITANCE, PROTECTED_DACL_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR, PSID, SUB_CONTAINERS_AND_OBJECTS_INHERIT, TOKEN_QUERY, TOKEN_USER,
        TokenUser,
    };
    use windows_sys::Win32::Storage::FileSystem::FILE_ALL_ACCESS;
    use windows_sys::Win32::System::SystemServices::{
        ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    pub(crate) struct LocalFreeGuard(pub(crate) *mut c_void);

    impl Drop for LocalFreeGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was allocated by a Win32 API documented to use LocalFree.
                unsafe { LocalFree(self.0) };
            }
        }
    }

    pub(crate) fn read_dacl(path: impl AsRef<OsStr>) -> Result<(*mut ACL, LocalFreeGuard), u32> {
        let path_w = wide(path);
        let mut acl: *mut ACL = ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: `path_w` is NUL-terminated; `sd` is freed via LocalFreeGuard.
        let status = unsafe {
            GetNamedSecurityInfoW(
                path_w.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut acl,
                ptr::null_mut(),
                &mut sd,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(status);
        }
        Ok((acl, LocalFreeGuard(sd)))
    }

    fn current_user_sid_bytes() -> Option<Vec<u8>> {
        // SAFETY: GetCurrentProcess has no preconditions.
        user_sid_bytes(unsafe { GetCurrentProcess() })
    }

    pub(crate) fn user_sid_bytes(process: HANDLE) -> Option<Vec<u8>> {
        let mut token: HANDLE = ptr::null_mut();
        // SAFETY: Querying the token of a live process handle with a valid out-pointer.
        let opened = unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) };
        if opened == 0 || token.is_null() {
            return None;
        }
        let mut size = 0u32;
        // SAFETY: First call queries required buffer length for TokenUser.
        unsafe {
            GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut size);
        }
        if size == 0 {
            // SAFETY: Token handle was opened by OpenProcessToken.
            unsafe { CloseHandle(token) };
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        // SAFETY: Buffer has `size` bytes as reported by GetTokenInformation.
        let ok = unsafe {
            GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), size, &mut size)
        };
        // SAFETY: Token handle is closed once token info has been read.
        unsafe { CloseHandle(token) };
        if ok == 0 {
            return None;
        }
        // SAFETY: `buf` holds a valid TOKEN_USER written by GetTokenInformation.
        let sid: PSID = unsafe { (*(buf.as_ptr().cast::<TOKEN_USER>())).User.Sid };
        // SAFETY: `sid` points to a valid SID inside `buf`.
        let len = unsafe { GetLengthSid(sid) };
        let mut out = vec![0u8; len as usize];
        // SAFETY: `out` has `len` bytes matching `GetLengthSid(sid)`.
        let copied = unsafe { CopySid(len, out.as_mut_ptr().cast(), sid) };
        if copied == 0 {
            return None;
        }
        Some(out)
    }

    pub(crate) fn current_user_sid_string() -> Option<String> {
        sid_string(current_user_sid_bytes()?.as_mut_ptr().cast())
    }

    pub(crate) fn sid_string(sid: PSID) -> Option<String> {
        let mut wide_ptr: *mut u16 = ptr::null_mut();
        // SAFETY: `sid` is a valid SID; `wide_ptr` is freed via LocalFree.
        let ok = unsafe { ConvertSidToStringSidW(sid, &mut wide_ptr) };
        if ok == 0 || wide_ptr.is_null() {
            return None;
        }
        // SAFETY: ConvertSidToStringSidW returns a NUL-terminated UTF-16 string.
        let result = unsafe {
            let mut len = 0usize;
            while *wide_ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(wide_ptr, len);
            let s = String::from_utf16_lossy(slice);
            LocalFree(wide_ptr.cast());
            s
        };
        Some(result)
    }

    fn own_container_sids() -> &'static [Vec<u8>] {
        static OWN: OnceLock<Vec<Vec<u8>>> = OnceLock::new();
        OWN.get_or_init(|| {
            let mut sids = Vec::new();
            for name in OWN_PROFILE_NAMES {
                let name_w = wide(name);
                let mut derived: PSID = ptr::null_mut();
                // SAFETY: `name_w` is NUL-terminated UTF-16; `derived` is freed immediately after copying.
                let hr = unsafe {
                    DeriveAppContainerSidFromAppContainerName(name_w.as_ptr(), &mut derived)
                };
                if hr >= 0 && !derived.is_null() {
                    // SAFETY: `derived` is a valid SID returned by DeriveAppContainerSidFromAppContainerName.
                    let len = unsafe { GetLengthSid(derived) };
                    let mut copy = vec![0u8; len as usize];
                    // SAFETY: `copy` has `len` bytes matching `GetLengthSid(derived)`.
                    let ok = unsafe { CopySid(len, copy.as_mut_ptr().cast(), derived) };
                    // SAFETY: `derived` was allocated by DeriveAppContainerSidFromAppContainerName.
                    unsafe { FreeSid(derived) };
                    if ok != 0 {
                        sids.push(copy);
                    }
                }
            }
            sids
        })
    }

    fn is_own_container_sid(sid: PSID) -> bool {
        own_container_sids().iter().any(|own| {
            // SAFETY: `own` holds a valid copied SID and `sid` is a valid ACE SID.
            unsafe { EqualSid(own.as_ptr().cast_mut().cast(), sid) != 0 }
        })
    }

    pub fn is_for_user_alone(path: &Path) -> bool {
        let Ok(meta) = fs::symlink_metadata(path) else {
            return false;
        };
        if meta.file_type().is_symlink() {
            return false;
        }
        let Some(mut user) = current_user_sid_bytes() else {
            return false;
        };
        let Ok((acl, _guard)) = read_dacl(path) else {
            return false;
        };
        if acl.is_null() {
            return false;
        }
        // SAFETY: `acl` is valid while `_guard` lives.
        let count = unsafe { (*acl).AceCount };
        for i in 0..count {
            let mut ace: *mut c_void = ptr::null_mut();
            // SAFETY: `i < (*acl).AceCount` within the valid ACL.
            if unsafe { GetAce(acl, u32::from(i), &mut ace) } == 0 || ace.is_null() {
                return false;
            }
            // SAFETY: Every ACE starts with ACE_HEADER.
            let ace_type = u32::from(unsafe { (*(ace.cast::<ACE_HEADER>())).AceType });
            if ace_type == ACCESS_DENIED_ACE_TYPE {
                continue;
            }
            if ace_type != ACCESS_ALLOWED_ACE_TYPE {
                return false;
            }
            // SAFETY: `ace_type == ACCESS_ALLOWED_ACE_TYPE` guarantees ACCESS_ALLOWED_ACE layout.
            let allowed = unsafe { &*(ace.cast::<ACCESS_ALLOWED_ACE>()) };
            let sid: PSID = (&raw const allowed.SidStart).cast_mut().cast();
            // SAFETY: `sid` and `user` are valid SIDs.
            let same_user = unsafe { EqualSid(sid, user.as_mut_ptr().cast()) } != 0;
            if allowed.Mask != 0 && !same_user && !is_own_container_sid(sid) {
                return false;
            }
        }
        true
    }

    pub fn set_integrity_label(path: &Path, label: IntegrityLabel) -> Result<(), u32> {
        let sddl = match label {
            IntegrityLabel::LowRightsMayWrite => "S:(ML;OICI;NW;;;LW)\0",
            IntegrityLabel::LowRightsMayNotOpen => "S:(ML;OICI;NRNW;;;ME)\0",
        };
        let sddl_w: Vec<u16> = sddl.encode_utf16().collect();
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: Valid NUL-terminated SDDL string; `sd` is freed via LocalFree.
        let parsed = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_w.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                ptr::null_mut(),
            )
        };
        if parsed == 0 || sd.is_null() {
            // SAFETY: Calling GetLastError immediately after a failed Win32 API call.
            return Err(unsafe { GetLastError() });
        }
        let mut present = 0;
        let mut defaulted = 0;
        let mut sacl: *mut ACL = ptr::null_mut();
        // SAFETY: `sd` is a valid security descriptor allocated above.
        unsafe {
            GetSecurityDescriptorSacl(sd, &mut present, &mut sacl, &mut defaulted);
        }
        let path_w = wide(path);
        // SAFETY: Applying mandatory integrity SACL to `path_w` while `sd` stays alive.
        let status = unsafe {
            SetNamedSecurityInfoW(
                path_w.as_ptr(),
                SE_FILE_OBJECT,
                LABEL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
                sacl,
            )
        };
        // SAFETY: `sd` was allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe { LocalFree(sd) };
        if status == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(status)
        }
    }

    pub fn keep_for_user_alone(path: &Path) -> bool {
        let Ok(meta) = fs::symlink_metadata(path) else {
            return false;
        };
        if meta.file_type().is_symlink() {
            return false;
        }
        let Some(mut user) = current_user_sid_bytes() else {
            return false;
        };
        let entry = EXPLICIT_ACCESS_W {
            grfAccessPermissions: FILE_ALL_ACCESS,
            grfAccessMode: SET_ACCESS,
            grfInheritance: if meta.is_dir() {
                SUB_CONTAINERS_AND_OBJECTS_INHERIT
            } else {
                NO_INHERITANCE
            },
            Trustee: TRUSTEE_W {
                pMultipleTrustee: ptr::null_mut(),
                MultipleTrusteeOperation: 0,
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_USER,
                ptstrName: user.as_mut_ptr().cast(),
            },
        };
        let mut acl: *mut ACL = ptr::null_mut();
        // SAFETY: `entry` references `user` for the duration of SetEntriesInAclW; `acl` is freed via LocalFree.
        let acl_status = unsafe { SetEntriesInAclW(1, &entry, ptr::null(), &mut acl) };
        if acl_status != ERROR_SUCCESS || acl.is_null() {
            return false;
        }
        let path_w = wide(path);
        // SAFETY: Applying protected user-only DACL to `path_w`.
        let set_status = unsafe {
            SetNamedSecurityInfoW(
                path_w.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                acl,
                ptr::null(),
            )
        };
        // SAFETY: `acl` was allocated by SetEntriesInAclW.
        unsafe { LocalFree(acl.cast()) };
        if set_status != ERROR_SUCCESS {
            return false;
        }
        set_integrity_label(path, IntegrityLabel::LowRightsMayNotOpen).is_ok()
    }
}

#[cfg(windows)]
pub(crate) use platform::{
    LocalFreeGuard, current_user_sid_string, read_dacl, sid_string, user_sid_bytes,
};
