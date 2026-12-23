//! GalaxyUpdate.exe is a windowed program, so starting the window (or a helper mode from an app)
//! never flashes a console. The command-line modes write to what they were given: a pipe or a file
//! (scripts, `| Out-String`, the .com front end's terminal), or else the terminal that started them,
//! which this attaches to. GalaxyUpdate.com is the comfortable way in a terminal: with it the
//! terminal waits for the command and gets its exit code.

pub fn attach() {
    use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, HANDLE};
    use windows::Win32::Storage::FileSystem::*;
    use windows::Win32::System::Console::*;
    use windows::core::w;
    unsafe {
        let redirected = |which: STD_HANDLE| GetStdHandle(which).ok().filter(|h: &HANDLE| !h.is_invalid() && !h.0.is_null())
            .is_some_and(|h| matches!(GetFileType(h), FILE_TYPE_DISK | FILE_TYPE_PIPE));
        let (out, err) = (redirected(STD_OUTPUT_HANDLE), redirected(STD_ERROR_HANDLE));
        if out && err { return; }
        if AttachConsole(ATTACH_PARENT_PROCESS).is_err() { return; }
        let Ok(con) = CreateFileW(w!("CONOUT$"), (GENERIC_READ | GENERIC_WRITE).0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) else { return };
        if !out { let _ = SetStdHandle(STD_OUTPUT_HANDLE, con); }
        if !err { let _ = SetStdHandle(STD_ERROR_HANDLE, con); }
        // the terminal already printed its prompt: start on a fresh line
        if !out { println!(); }
    }
}
