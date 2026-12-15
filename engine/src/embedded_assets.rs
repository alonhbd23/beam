//! Compile-time embedded UI & vector/icon assets so `beam-engine(.exe)` works standalone without external folders.

pub const DESKTOP_HTML: &[u8] = include_bytes!("../../ui/desktop.html");
pub const MOBILE_HTML: &[u8] = include_bytes!("../../ui/mobile.html");
pub const BEAM_SVG: &[u8] = include_bytes!("../../assets/beam.svg");
pub const QRCODE_JS: &[u8] = include_bytes!("../../assets/qrcode.min.js");

pub fn get_device_asset(fname: &str) -> Option<(&'static str, &'static [u8])> {
    match fname {
        "ipad.svg" => Some(("image/svg+xml", include_bytes!("../../assets/devices/ipad.svg"))),
        "ipad.png" => Some(("image/png", include_bytes!("../../assets/devices/ipad.png"))),
        "iphone.svg" => Some(("image/svg+xml", include_bytes!("../../assets/devices/iphone.svg"))),
        "iphone.png" => Some(("image/png", include_bytes!("../../assets/devices/iphone.png"))),
        "mac.svg" => Some(("image/svg+xml", include_bytes!("../../assets/devices/mac.svg"))),
        "mac.png" => Some(("image/png", include_bytes!("../../assets/devices/mac.png"))),
        "macbook.svg" => Some(("image/svg+xml", include_bytes!("../../assets/devices/macbook.svg"))),
        "macbook.png" => Some(("image/png", include_bytes!("../../assets/devices/macbook.png"))),
        "pc-workstation.svg" => Some((
            "image/svg+xml",
            include_bytes!("../../assets/devices/pc-workstation.svg"),
        )),
        "pc-workstation.png" => Some((
            "image/png",
            include_bytes!("../../assets/devices/pc-workstation.png"),
        )),
        _ => None,
    }
}
