//! Generate the symbol locally. No invite is sent to a QR service.
use gpui::{Bounds, black, canvas, fill, point, prelude::*, px, size, white};
use qrcodegen::{QrCode, QrCodeEcc};

pub(super) fn encode(link: &str) -> Option<QrCode> {
    if !link.starts_with("so://join/") {
        return None;
    }
    QrCode::encode_text(link, QrCodeEcc::Medium).ok()
}

pub(super) fn symbol(code: QrCode) -> impl IntoElement {
    let unit = 3.0;
    let side = px((code.size() + 8) as f32 * unit);
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            window.paint_quad(fill(bounds, white()));
            for y in 0..code.size() {
                for x in 0..code.size() {
                    if code.get_module(x, y) {
                        let origin = bounds.origin
                            + point(px((x + 4) as f32 * unit), px((y + 4) as f32 * unit));
                        window.paint_quad(fill(
                            Bounds::new(origin, size(px(unit), px(unit))),
                            black(),
                        ));
                    }
                }
            }
        },
    )
    .size(side)
    .flex_shrink_0()
}

#[cfg(test)]
mod tests {
    #[test]
    fn mesh_001_invite_matrix_encodes_exact_link() {
        let link = "so://join/test-link-1234";
        let code = super::encode(link).unwrap();
        let expected =
            qrcodegen::QrCode::encode_binary(link.as_bytes(), qrcodegen::QrCodeEcc::Medium)
                .unwrap();
        assert_eq!(code.size(), expected.size());
        for y in 0..code.size() {
            for x in 0..code.size() {
                assert_eq!(code.get_module(x, y), expected.get_module(x, y));
            }
        }
        assert!(super::encode("").is_none());
    }
}
