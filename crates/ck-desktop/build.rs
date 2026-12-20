fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");

    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "Cervine Kitchen");
        res.set(
            "FileDescription",
            "Cervine Kitchen ROM Engineering Workstation",
        );
        res.set("OriginalFilename", "cervine-kitchen.exe");
        res.compile()
            .expect("failed to compile Windows icon and version resources");
    }
}
