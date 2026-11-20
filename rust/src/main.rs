#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod win32;

#[cfg(windows)]
fn main() {
    match win32::parse_run_options(std::env::args_os().skip(1)) {
        Ok(options) => match win32::run(options) {
            Ok(true) => {}
            Ok(false) => std::process::exit(1),
            Err(error) => {
                win32::show_error(&error.to_string());
                std::process::exit(1);
            }
        },
        Err(error) => {
            win32::show_error(&error);
            std::process::exit(1);
        }
    }
}

#[cfg(all(windows, test))]
mod tests {
    #[test]
    fn native_launch_uses_citool_parser() {
        let options =
            crate::win32::parse_run_options(["citool", "--amend"].map(std::ffi::OsString::from))
                .unwrap();
        assert!(options.citool);
        assert!(options.amend);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("git-gui-rust currently requires Windows");
    std::process::exit(1);
}
