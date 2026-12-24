fn main() {
    println!("cargo:rerun-if-changed=../assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon("../assets/icon.ico")
        .set("ProductName", "MirrorBeat")
        .set("FileDescription", "MirrorBeat")
        .set("InternalName", "MirrorBeat")
        .set("OriginalFilename", "MirrorBeat.exe")
        .set("LegalCopyright", "MIT License");
    resource.compile().expect("無法寫入圖示與版本資訊");
}
