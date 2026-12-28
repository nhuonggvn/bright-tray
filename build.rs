use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("Thieu OUT_DIR"));
    let res_obj = out_dir.join("app_icon.o");

    let status = Command::new("windres")
        .args(["app.rc", "-O", "coff", "-o"])
        .arg(&res_obj)
        .status()
        .expect("Khong the goi windres de dong goi icon cho BrightTray");
    assert!(status.success(), "windres that bai khi tao resource icon cho BrightTray");

    println!("cargo:rustc-link-arg={}", res_obj.display());
}
