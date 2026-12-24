fn main() {
    println!("cargo:rerun-if-changed=../assets/icon.ico");
    println!("cargo:rerun-if-changed=app.manifest");
    let target = |name: &str| std::env::var(format!("CARGO_CFG_TARGET_{name}")).unwrap_or_default();
    if target("OS") != "windows" {
        return;
    }
    if target("ENV") == "msvc" {
        // 程式一開始就要用的 DLL 只從 System32 載入；GNU 的連結器沒有這個選項。
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon("../assets/icon.ico")
        .set_manifest_file("app.manifest")
        .set("ProductName", "MirrorBeat")
        .set("FileDescription", "MirrorBeat")
        .set("InternalName", "MirrorBeat")
        .set("OriginalFilename", "MirrorBeat.exe")
        .set("LegalCopyright", "Copyright (c) 2026 AndyL1n. MIT License.");
    resource.compile().expect("無法寫入圖示、版本資訊與相容性設定");
}
