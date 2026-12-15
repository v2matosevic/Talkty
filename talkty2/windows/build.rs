fn main() {
    println!("cargo:rerun-if-changed=../../Talkty.App/Resources/tray.ico");
    println!("cargo:rerun-if-changed=talkty.manifest");
    winresource::WindowsResource::new()
        .set_icon("../../Talkty.App/Resources/tray.ico")
        .set_manifest_file("talkty.manifest")
        .set("ProductName", "Talkty")
        .set("FileDescription", "Talkty · Voice dictation")
        .set("LegalCopyright", "Version2")
        .compile()
        .expect("Windows SDK resource compiler");
}
