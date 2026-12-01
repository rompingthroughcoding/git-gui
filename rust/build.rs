fn main() {
    #[cfg(windows)]
    {
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let manifest = manifest_dir.join("git-gui.manifest");
        println!("cargo:rerun-if-changed={}", manifest.display());
        println!(
            "cargo:rustc-link-arg-bin=git-gui-rust=/MANIFESTINPUT:{}",
            manifest.display()
        );
        println!("cargo:rustc-link-arg-bin=git-gui-rust=/MANIFEST:EMBED");

        let icon = manifest_dir.join("..").join("lib").join("git-gui.ico");
        println!("cargo:rerun-if-changed={}", icon.display());
        let mut resources = winres::WindowsResource::new();
        resources.set_icon(icon.to_string_lossy().as_ref());
        resources.compile().expect("compile Win32 icon resource");
    }
}
