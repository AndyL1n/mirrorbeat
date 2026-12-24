fn main() {
    println!("cargo:rerun-if-changed=../assets/icon.ico");
    println!("cargo:rerun-if-changed=app.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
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
