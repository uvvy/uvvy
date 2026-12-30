//! Application artwork in Syna logical coordinates. A single repeated path
//! keeps the wallpaper independent of the number of visible message cards.
use PathEl::{ClosePath as Close, LineTo as L, MoveTo as M, QuadTo as Q};
use std::sync::Arc;
use syna::paint::{Brush, Layer, PathEl, Point, Rect, Shape};
use syna::prelude::Size;

pub fn icon(name: &str, size: Size, color: u32) -> Arc<[Layer]> {
    let x = f64::from(size.width) / 2. - 12.;
    let y = f64::from(size.height) / 2. - 12.;
    let p = |a: f64, b: f64| Point::new(x + a, y + b);
    let path = match name {
        "Chevron" => vec![M(p(9., 6.)), L(p(15., 12.)), L(p(9., 18.))],
        "Copy" => vec![
            M(p(6., 16.)),
            L(p(3., 16.)),
            L(p(3., 3.)),
            L(p(15., 3.)),
            L(p(15., 6.)),
            M(p(8., 8.)),
            L(p(20., 8.)),
            L(p(20., 21.)),
            L(p(8., 21.)),
            Close,
        ],
        "Delete" => vec![
            M(p(3., 6.)),
            L(p(21., 6.)),
            M(p(9., 5.)),
            L(p(9., 3.)),
            L(p(15., 3.)),
            L(p(15., 5.)),
            M(p(5., 6.)),
            L(p(7., 21.)),
            L(p(17., 21.)),
            L(p(19., 6.)),
            M(p(10., 10.)),
            L(p(10., 17.)),
            M(p(14., 10.)),
            L(p(14., 17.)),
        ],
        "Photo" => vec![
            M(p(3., 4.)),
            L(p(21., 4.)),
            L(p(21., 20.)),
            L(p(3., 20.)),
            Close,
            M(p(3., 16.)),
            L(p(9., 10.)),
            L(p(14., 15.)),
            L(p(18., 12.)),
            L(p(21., 15.)),
        ],
        "Forward" => vec![
            M(p(3., 19.)),
            Q(p(4., 8.), p(14., 8.)),
            L(p(14., 3.)),
            L(p(22., 11.)),
            L(p(14., 19.)),
            L(p(14., 14.)),
            Q(p(7., 14.), p(3., 19.)),
            Close,
        ],
        "Emoji" => vec![
            M(p(12., 2.)),
            Q(p(22., 2.), p(22., 12.)),
            Q(p(22., 22.), p(12., 22.)),
            Q(p(2., 22.), p(2., 12.)),
            Q(p(2., 2.), p(12., 2.)),
            Close,
            M(p(8., 9.)),
            L(p(8., 10.)),
            M(p(16., 9.)),
            L(p(16., 10.)),
            M(p(7., 14.)),
            Q(p(12., 20.), p(17., 14.)),
        ],
        "Menu" => vec![
            M(p(4., 6.)),
            L(p(20., 6.)),
            M(p(4., 12.)),
            L(p(20., 12.)),
            M(p(4., 18.)),
            L(p(20., 18.)),
        ],
        "Find" => vec![
            M(p(16., 16.)),
            L(p(21., 21.)),
            M(p(10., 3.)),
            Q(p(17., 3.), p(17., 10.)),
            Q(p(17., 17.), p(10., 17.)),
            Q(p(3., 17.), p(3., 10.)),
            Q(p(3., 3.), p(10., 3.)),
            Close,
        ],
        "Back" => vec![
            M(p(19., 12.)),
            L(p(4., 12.)),
            M(p(11., 5.)),
            L(p(4., 12.)),
            L(p(11., 19.)),
        ],
        "Cancel" | "Done" => vec![M(p(5., 5.)), L(p(19., 19.)), M(p(5., 19.)), L(p(19., 5.))],
        "Check" | "Save" => vec![M(p(3., 12.)), L(p(9., 18.)), L(p(21., 5.))],
        "Retry" => vec![
            M(p(4., 10.)),
            Q(p(6., 1.), p(14., 4.)),
            Q(p(24., 8.), p(18., 17.)),
            Q(p(10., 25.), p(4., 15.)),
            M(p(3., 4.)),
            L(p(3., 10.)),
            L(p(9., 10.)),
        ],
        "Reply" => vec![
            M(p(10., 4.)),
            L(p(2., 11.)),
            L(p(10., 18.)),
            L(p(10., 14.)),
            Q(p(17., 14.), p(22., 20.)),
            Q(p(21., 9.), p(10., 8.)),
            Close,
        ],
        "Send" => vec![
            M(p(2., 2.)),
            L(p(23., 12.)),
            L(p(2., 22.)),
            L(p(4., 14.)),
            L(p(16., 12.)),
            L(p(4., 10.)),
            Close,
        ],
        "Next" | "Join" => vec![
            M(p(5., 12.)),
            L(p(20., 12.)),
            M(p(13., 5.)),
            L(p(20., 12.)),
            L(p(13., 19.)),
        ],
        "Previous" => return icon("Back", size, color),
        "Folder" | "Folders" => vec![
            M(p(2., 6.)),
            Q(p(2., 4.), p(4., 4.)),
            L(p(10., 4.)),
            L(p(13., 7.)),
            L(p(20., 7.)),
            Q(p(22., 7.), p(22., 9.)),
            L(p(22., 18.)),
            Q(p(22., 20.), p(20., 20.)),
            L(p(4., 20.)),
            Q(p(2., 20.), p(2., 18.)),
            Close,
        ],
        "Chats" => vec![
            M(p(11., 3.)),
            Q(p(20., 3.), p(20., 11.)),
            Q(p(20., 19.), p(10., 19.)),
            L(p(3., 22.)),
            L(p(5., 17.)),
            Q(p(1., 15.), p(1., 11.)),
            Q(p(1., 3.), p(11., 3.)),
            Close,
        ],
        "Pencil" => vec![
            M(p(3., 21.)),
            L(p(4., 16.)),
            L(p(17., 3.)),
            L(p(21., 7.)),
            L(p(8., 20.)),
            Close,
            M(p(14., 6.)),
            L(p(18., 10.)),
        ],
        "Bookmark" => vec![
            M(p(5., 3.)),
            L(p(19., 3.)),
            L(p(19., 21.)),
            L(p(12., 16.)),
            L(p(5., 21.)),
            Close,
        ],
        _ => return Arc::default(),
    };
    let shape = Shape::Path(path.into());
    let brush = Brush::Solid(color);
    vec![if matches!(name, "Folder" | "Chats" | "Reply" | "Send") {
        Layer::Fill { shape, brush }
    } else {
        Layer::Stroke {
            shape,
            brush,
            width: 1.75,
        }
    }]
    .into()
}

pub fn wallpaper(size: Size) -> Arc<[Layer]> {
    let (w, h) = (f64::from(size.width), f64::from(size.height));
    if w <= 0. || h <= 0. {
        return Arc::default();
    }
    let paper = Shape::Rounded {
        rect: Rect::new(0., 0., w, h),
        radius: 0.,
    };
    let mut path = vec![];
    // Original line drawings in staggered cells, with alternating orientations.
    for j in 0..(h / 53.).ceil() as i32 {
        for i in 0..(w / 61.).ceil() as i32 {
            let hash = (i * 41 + j * 37 + i * j * 17) % 137;
            let (x, y) = (
                18. + (i * 61 + j % 2 * 30) as f64,
                21. + (j * 53 + hash % 13) as f64,
            );
            let angle = (hash as f64 - 68.) * 0.012;
            let (s, c) = angle.sin_cos();
            let scale = 0.72 + f64::from(hash % 9) * 0.065;
            let p = |a: f64, b: f64| {
                Point::new(x + (a * c - b * s) * scale, y + (a * s + b * c) * scale)
            };
            let mut outline = |points: &[(f64, f64)]| {
                for (n, &(a, b)) in points.iter().enumerate() {
                    path.push(if n == 0 { M(p(a, b)) } else { L(p(a, b)) });
                }
            };
            match hash % 7 {
                0 => outline(&[
                    (-14., -3.),
                    (14., -12.),
                    (8., 13.),
                    (-1., 5.),
                    (9., -7.),
                    (-5., 3.),
                    (-14., -3.),
                    (-5., 3.),
                    (-5., 11.),
                    (-1., 5.),
                ]),
                1 => path.extend([
                    M(p(-11., 4.)),
                    Q(p(-16., -12.), p(1., -12.)),
                    Q(p(15., -12.), p(12., 1.)),
                    Q(p(11., 12.), p(-3., 9.)),
                    L(p(-11., 14.)),
                    L(p(-8., 7.)),
                    Close,
                    M(p(-6., -5.)),
                    L(p(5., -5.)),
                    M(p(-6., 0.)),
                    L(p(1., 0.)),
                ]),
                2 => outline(&[
                    (0., -13.),
                    (4., -4.),
                    (14., -3.),
                    (6., 4.),
                    (9., 13.),
                    (0., 8.),
                    (-9., 13.),
                    (-6., 4.),
                    (-14., -3.),
                    (-4., -4.),
                    (0., -13.),
                ]),
                3 => path.extend([
                    M(p(-11., -4.)),
                    L(p(9., -4.)),
                    Q(p(10., 10.), p(0., 10.)),
                    Q(p(-11., 10.), p(-11., -4.)),
                    M(p(9., -2.)),
                    Q(p(19., -2.), p(8., 6.)),
                    M(p(-13., 12.)),
                    L(p(12., 12.)),
                    M(p(-4., -8.)),
                    Q(p(-7., -11.), p(-4., -14.)),
                    M(p(2., -8.)),
                    Q(p(-1., -11.), p(2., -14.)),
                ]),
                4 => path.extend([
                    M(p(0., 12.)),
                    Q(p(-23., -2.), p(-10., -10.)),
                    Q(p(-4., -13.), p(0., -6.)),
                    Q(p(4., -13.), p(10., -10.)),
                    Q(p(23., -2.), p(0., 12.)),
                    Close,
                ]),
                5 => path.extend([
                    M(p(-12., 10.)),
                    Q(p(-12., -12.), p(12., -12.)),
                    Q(p(13., 13.), p(-12., 10.)),
                    Close,
                    M(p(-15., 14.)),
                    L(p(7., -7.)),
                    M(p(-4., 3.)),
                    L(p(-4., -4.)),
                    M(p(0., -1.)),
                    L(p(8., -1.)),
                ]),
                _ => path.extend([
                    M(p(-11., -11.)),
                    L(p(11., -11.)),
                    Q(p(15., -11.), p(15., -7.)),
                    L(p(15., 8.)),
                    Q(p(15., 12.), p(11., 12.)),
                    L(p(-11., 12.)),
                    Q(p(-15., 12.), p(-15., 8.)),
                    L(p(-15., -7.)),
                    Q(p(-15., -11.), p(-11., -11.)),
                    M(p(-15., 7.)),
                    L(p(-5., -3.)),
                    L(p(1., 4.)),
                    L(p(6., -1.)),
                    L(p(15., 8.)),
                ]),
            }
            path.extend([
                M(p(19., 15.)),
                L(p(25., 15.)),
                M(p(22., 12.)),
                L(p(22., 18.)),
            ]);
        }
    }
    vec![
        Layer::Fill {
            shape: paper.clone(),
            brush: Brush::Linear {
                start: Point::new(0., 0.),
                end: Point::new(w, h),
                colors: [0xffe6a1ff, 0x68b29cff],
            },
        },
        Layer::Fill {
            shape: paper.clone(),
            brush: Brush::Radial {
                center: Point::new(w, 0.),
                radius: hypot(w, h),
                colors: [0x7fbc86ff, 0x7fbc8600],
            },
        },
        Layer::Fill {
            shape: paper.clone(),
            brush: Brush::Radial {
                center: Point::new(0., h),
                radius: hypot(w, h),
                colors: [0x62a589ff, 0x62a58900],
            },
        },
        Layer::Fill {
            shape: paper,
            brush: Brush::Radial {
                center: Point::new(w, h * 0.8),
                radius: hypot(w, h) * 0.62,
                colors: [0xf6e2afff, 0xf6e2af00],
            },
        },
        Layer::Stroke {
            shape: Shape::Path(path.into()),
            brush: Brush::Solid(0x235c4933),
            width: 1.,
        },
    ]
    .into()
}
fn hypot(w: f64, h: f64) -> f32 {
    w.hypot(h) as f32 * 0.78
}
