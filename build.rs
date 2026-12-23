fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        winresource::WindowsResource::new()
            .set("ProductName", "PorofessorPatch")
            .set("FileDescription", "PorofessorPatch")
            .set_icon("assets/icon.ico")
            .compile()
            .expect("embed icon and version info");
    }
}
