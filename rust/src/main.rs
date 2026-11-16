#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod win32;

#[cfg(windows)]
fn main() {
    let repository_path = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    if let Err(error) = win32::run(repository_path) {
        win32::show_error(&error.to_string());
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("git-gui-rust currently requires Windows");
    std::process::exit(1);
}
