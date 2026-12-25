//! Gives the Windows executable its icon and version details.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/icon.ico").set("FileDescription", "hexed").set("ProductName", "hexed");
        // Without the Windows SDK the program still works, it just has a plain icon.
        if let Err(e) = r.compile() {
            println!("cargo:warning=no icon embedded: {e}");
        }
    }
}
