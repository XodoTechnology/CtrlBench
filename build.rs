fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");

    let target = std::env::var("TARGET").unwrap_or_default();
    // Only the gnu toolchain is supported here; msvc builds would need
    // llvm-rc/embed-resource instead of windres.
    if !target.contains("windows") || !target.contains("gnu") {
        return;
    }
    let windres = "x86_64-w64-mingw32-windres";
    if std::process::Command::new(windres)
        .arg("--version")
        .output()
        .is_err()
    {
        return;
    }

    let out_dir = std::env::var("OUT_DIR").unwrap();
    let ico = std::fs::canonicalize("assets/icon.ico").unwrap();
    let rc_path = std::path::Path::new(&out_dir).join("ctrlbench.rc");
    std::fs::write(&rc_path, format!("1 ICON \"{}\"\n", ico.display())).unwrap();
    let obj_path = std::path::Path::new(&out_dir).join("ctrlbench-icon.o");
    let status = std::process::Command::new(windres)
        .arg(&rc_path)
        .args(["-O", "coff", "-o"])
        .arg(&obj_path)
        .status()
        .expect("windres failed to run");
    assert!(status.success(), "windres failed compiling icon.rc");
    println!("cargo:rustc-link-arg={}", obj_path.display());
}
