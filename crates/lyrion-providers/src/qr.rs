//! QR-code image helpers shared by the online providers.
//!
//! Folia's login window renders the string returned by `createQr(key)` as the
//! `src` of an `<img>`, so providers must return an image data URL (not the bare
//! QR payload text). We encode the payload as a QR code with the `qrcode` crate
//! and emit a compact SVG data URL; WebView2/Chromium renders `data:image/svg+xml`
//! in `<img>` and the app CSP already allows `img-src data:`.

use base64::Engine as _;
use lyrion_core::{ApiError, ApiResult};
use qrcode::{Color, EcLevel, QrCode};

/// Render `payload` as a QR code SVG data URL (`data:image/svg+xml;base64,...`).
pub fn qr_svg_data_url(payload: &str) -> ApiResult<String> {
    let code = QrCode::with_error_correction_level(payload.as_bytes(), EcLevel::M)
        .map_err(|error| ApiError::internal(format!("failed to encode QR code: {error}")))?;
    let width = code.width();
    let colors = code.to_colors();
    let border = 4usize;
    let size = width + border * 2;
    let mut path = String::new();
    for (index, color) in colors.iter().enumerate() {
        if *color == Color::Dark {
            use std::fmt::Write as _;
            let x = index % width + border;
            let y = index / width + border;
            let _ = write!(path, "M{x},{y}h1v1h-1z");
        }
    }
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {size} {size}\" shape-rendering=\"crispEdges\"><rect width=\"{size}\" height=\"{size}\" fill=\"#ffffff\"/><path d=\"{path}\" fill=\"#000000\"/></svg>"
    );
    Ok(format!(
        "data:image/svg+xml;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(svg.as_bytes())
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_svg_data_url() {
        let url = qr_svg_data_url("https://music.163.com/login?codekey=abc").unwrap();
        assert!(url.starts_with("data:image/svg+xml;base64,"));
        let raw = base64::engine::general_purpose::STANDARD
            .decode(url.trim_start_matches("data:image/svg+xml;base64,"))
            .unwrap();
        let svg = String::from_utf8(raw).unwrap();
        assert!(svg.starts_with("<svg "), "unexpected svg: {svg}");
        assert!(svg.contains("<path d=\"M"));
        assert!(svg.ends_with("</svg>"));
    }

    #[test]
    fn encodes_long_payloads() {
        let payload = format!("https://example.invalid/login?token={}", "a".repeat(200));
        let url = qr_svg_data_url(&payload).unwrap();
        assert!(url.starts_with("data:image/svg+xml;base64,"));
    }
}
