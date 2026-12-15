fn main() {
    println!("cargo:rerun-if-changed=../assets/beam.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../assets/beam.ico");
        res.set("ProductName", "Beam");
        res.set(
            "FileDescription",
            "Beam - AirDrop & 100 MB/s Wi-Fi 6 File Sharing",
        );
        res.set("LegalCopyright", "Copyright (c) 2026 Alon Bendavid (MIT)");
        let _ = res.compile();
    }
}
