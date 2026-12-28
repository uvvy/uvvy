//! Encode the login link on the account worker. Only the resulting geometry
//! enters the UI, never the token string or an image on disk.
use super::Result;
use qrcodegen::{QrCode, QrCodeEcc};
use std::sync::Arc;
use syna::paint::{Brush, Layer, PathEl, Point, Rect, Shape};

pub fn layers(link: &str) -> Result<Arc<[Layer]>> {
    let code = QrCode::encode_text(link, QrCodeEcc::Medium)
        .map_err(|_| "Cannot display the Telegram QR code")?;
    let size = code.size();
    let scale = 180 / (size + 8);
    if scale < 2 {
        return Err("Telegram login link is too long to scan");
    }
    let start = (180 - size * scale) / 2;
    let point = |x: i32, y: i32| Point::new((start + x * scale).into(), (start + y * scale).into());
    let mut path = Vec::new();
    for y in 0..size {
        let mut x = 0;
        while x < size {
            if !code.get_module(x, y) {
                x += 1;
                continue;
            }
            let left = x;
            while x < size && code.get_module(x, y) {
                x += 1;
            }
            path.extend([
                PathEl::MoveTo(point(left, y)),
                PathEl::LineTo(point(x, y)),
                PathEl::LineTo(point(x, y + 1)),
                PathEl::LineTo(point(left, y + 1)),
                PathEl::ClosePath,
            ]);
        }
    }
    Ok(Arc::new([
        Layer::Fill {
            shape: Shape::Rounded {
                rect: Rect::new(0., 0., 180., 180.),
                radius: 6.,
            },
            brush: Brush::Solid(0xffffffff),
        },
        Layer::Fill {
            shape: Shape::Path(path.into()),
            brush: Brush::Solid(0x000000ff),
        },
    ]))
}
