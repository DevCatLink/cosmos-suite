#![cfg_attr(windows, windows_subsystem = "windows")]
//! `GalaxyFind.exe --install | --uninstall` switches the file search on or off (Windows asks for an
//! administrator); `--service` is what Windows starts. Exit code: 0, or Windows' error number.

#[cfg(windows)]
fn main() {
    use galaxy_find::win::{install, service};
    let arg = std::env::args().nth(1).unwrap_or_default();
    let code = |r: windows::core::Result<()>| r.map_or_else(|e| e.code().0 & 0xFFFF, |_| 0);
    std::process::exit(match arg.as_str() {
        "--service" => code(service::run()),
        "--install" | "--uninstall" if !install::is_admin() => install::as_admin(&arg).map_or_else(|e| e.code().0 & 0xFFFF, |c| c as i32),
        "--install" => code(install::install()),
        "--uninstall" => code(install::uninstall()),
        #[cfg(feature = "test-source")]
        "--test-service" => {
            let folder = std::env::args().nth(2).expect("a folder like C:\\test");
            let stop = unsafe { windows::Win32::System::Threading::CreateEventW(None, true, false, None) }.expect("event");
            code(galaxy_find::win::server::Server::for_test(folder.into(), stop).run())
        }
        _ => 2,
    });
}

#[cfg(not(windows))]
fn main() { eprintln!("GalaxyFind runs on Windows only."); }
