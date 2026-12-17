//! On Windows, put the app icon into the .exe (Explorer, taskbar, shortcuts).

fn main() {
    println!("cargo:rerun-if-changed=../../packaging/icons/railcraft-trains.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../packaging/icons/railcraft-trains.ico");
        res.compile().expect("embedding the Windows icon");
    }
}
