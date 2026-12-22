/// Whether `drive` (a Windows drive letter) is a network drive, connected or not.
#[cfg(windows)]
pub fn is_remote_drive(drive: char) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows_sys::Win32::System::WindowsProgramming::DRIVE_REMOTE;

    let root: Vec<u16> = format!("{drive}:\\\0").encode_utf16().collect();
    // SAFETY: `root` is NUL-terminated and outlives the call.
    unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_REMOTE }
}

/// Whether `drive` is a network drive; only Windows has drive letters.
#[cfg(not(windows))]
pub fn is_remote_drive(_drive: char) -> bool {
    false
}
