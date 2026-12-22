/// Lets a command-line mode print into the terminal it was typed in: on Windows a window program isn't connected to it.
/// Output that already goes to a pipe or a file stays there.
pub fn print_to_callers_terminal() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_UNKNOWN, GetFileType};
        use windows_sys::Win32::System::Console::{
            ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
        };
        // SAFETY: None of these calls take pointers, and GetFileType accepts missing or stale handles.
        unsafe {
            if GetFileType(GetStdHandle(STD_OUTPUT_HANDLE)) == FILE_TYPE_UNKNOWN {
                AttachConsole(ATTACH_PARENT_PROCESS);
            }
        }
    }
}
