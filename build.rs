// Embeds the app icon and version info into the Windows executable
// (used by Explorer and by the pinned taskbar shortcut).
fn main() {
    println!("cargo:rerun-if-changed=assets/icons/app.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icons/app.ico")
            .set("ProductName", "Prism")
            .set("FileDescription", "Prism");
        res.compile().expect("embed Windows resources");
    }
}
