//! Small native line icons on a shared 24-unit grid.
use crate::paint::Canvas;
use std::f32::consts::{PI, TAU};
#[derive(Clone, Copy)]
pub enum Mark {
    Mic,
    Clock,
    Stack,
    Book,
    Tune,
    Copy,
    Star,
    Search,
    Check,
    Trash,
    Device,
    Cloud,
    Pointer,
    Replay,
    Globe,
    Keyboard,
    Link,
    Lock,
    Speaker,
    Info,
    Undo,
    Exit,
    Down,
    Right,
    Arrow,
    Left,
    Close,
    Minus,
    Stop,
    Plus,
}
impl Canvas {
    pub fn mark(&self, kind: Mark, x: i32, y: i32, size: i32, color: u32) {
        use Mark::*;
        let k = size as f32 / 24.;
        let (x, y) = (x as f32, y as f32);
        let w = (1.8 * k).max(1.25);
        let point = |u: f32, v: f32| (x + (u - 12.) * k, y + (v - 12.) * k);
        let line = |pts: &[(i32, i32)]| {
            let mut path = [(0., 0.); 18];
            for (slot, &(u, v)) in path.iter_mut().zip(pts) {
                *slot = point(u as f32, v as f32)
            }
            self.stroke(&path[..pts.len()], w, color)
        };
        let arc = |u: f32, v: f32, r: f32, start: f32, end: f32| {
            self.arc(point(u, v), r * k, (start, end), w, color)
        };
        match kind {
            Mic => {
                arc(12., 6., 3.5, PI, TAU);
                self.stroke(&[point(8.5, 6.), point(8.5, 11.)], w, color);
                self.stroke(&[point(15.5, 6.), point(15.5, 11.)], w, color);
                arc(12., 11., 3.5, 0., PI);
                arc(12., 11., 7., 0., PI);
                line(&[(12, 18), (12, 22)])
            }
            Clock => {
                arc(12., 12., 9., 0., TAU);
                line(&[(12, 7), (12, 12), (15, 14)])
            }
            Stack => {
                line(&[(2, 7), (12, 2), (22, 7), (12, 12), (2, 7)]);
                line(&[(2, 12), (12, 17), (22, 12)]);
                line(&[(2, 17), (12, 22), (22, 17)])
            }
            Book => line(&[
                (12, 6),
                (8, 4),
                (2, 4),
                (2, 19),
                (8, 19),
                (12, 21),
                (16, 19),
                (22, 19),
                (22, 4),
                (16, 4),
                (12, 6),
                (12, 21),
            ]),
            Tune => {
                for (i, u) in [15, 9, 14].into_iter().enumerate() {
                    let v = 5 + i as i32 * 7;
                    line(&[(2, v), (u - 3, v)]);
                    line(&[(u + 3, v), (22, v)]);
                    arc(u as f32, v as f32, 2.4, 0., TAU)
                }
            }
            Copy => {
                line(&[
                    (10, 8),
                    (20, 8),
                    (21, 9),
                    (21, 20),
                    (20, 21),
                    (10, 21),
                    (9, 20),
                    (9, 9),
                    (10, 8),
                ]);
                line(&[(5, 16), (3, 16), (3, 4), (4, 3), (15, 3), (15, 5)])
            }
            Star => line(&[
                (12, 2),
                (15, 9),
                (22, 9),
                (17, 14),
                (18, 21),
                (12, 18),
                (6, 21),
                (7, 14),
                (2, 9),
                (9, 9),
                (12, 2),
            ]),
            Search => {
                arc(10., 10., 6.8, 0., TAU);
                line(&[(15, 15), (21, 21)])
            }
            Check => line(&[(4, 12), (10, 18), (21, 6)]),
            Trash => {
                line(&[(3, 6), (21, 6)]);
                line(&[(6, 6), (7, 21), (17, 21), (18, 6)]);
                line(&[(9, 6), (9, 3), (15, 3), (15, 6)]);
                for i in [10, 14] {
                    line(&[(i, 10), (i, 17)])
                }
            }
            Device => {
                line(&[(4, 4), (20, 4), (21, 5), (21, 16), (3, 16), (3, 5), (4, 4)]);
                line(&[(8, 20), (16, 20)]);
                line(&[(12, 16), (12, 20)])
            }
            Cloud => {
                arc(10., 11., 6.5, PI, TAU - 0.18);
                arc(17.5, 14., 4.5, -1.68, PI / 2.);
                self.stroke(&[point(17.5, 18.5), point(6., 18.5)], w, color);
                arc(6., 14., 4.5, PI / 2., 4.05)
            }
            Pointer => line(&[
                (4, 3),
                (20, 10),
                (14, 12),
                (20, 18),
                (17, 21),
                (11, 15),
                (9, 21),
                (4, 3),
            ]),
            Replay => {
                arc(12., 12., 8.5, 3.8, TAU + 2.55);
                line(&[(4, 3), (4, 9), (10, 9)]);
                line(&[(12, 8), (12, 12), (15, 14)])
            }
            Globe => {
                arc(12., 12., 9., 0., TAU);
                line(&[(3, 12), (21, 12)]);
                line(&[
                    (12, 3),
                    (9, 8),
                    (9, 16),
                    (12, 21),
                    (15, 16),
                    (15, 8),
                    (12, 3),
                ])
            }
            Keyboard => {
                line(&[(2, 5), (22, 5), (22, 19), (2, 19), (2, 5)]);
                for i in 0..4 {
                    for j in [9, 12] {
                        line(&[(6 + i * 4, j), (6 + i * 4, j)])
                    }
                }
                line(&[(8, 16), (16, 16)])
            }
            Link => {
                line(&[(8, 12), (5, 15), (4, 18), (6, 20), (9, 20), (12, 17)]);
                line(&[(12, 7), (15, 4), (18, 4), (20, 6), (20, 9), (17, 12)]);
                line(&[(8, 16), (16, 8)])
            }
            Lock => {
                arc(12., 9., 5., PI, TAU);
                line(&[(5, 10), (19, 10), (19, 21), (5, 21), (5, 10)]);
                line(&[(12, 14), (12, 16)])
            }
            Speaker => {
                line(&[(3, 9), (7, 9), (12, 5), (12, 19), (7, 15), (3, 15), (3, 9)]);
                arc(12., 12., 5., -0.8, 0.8);
                arc(12., 12., 9., -0.8, 0.8)
            }
            Info => {
                arc(12., 12., 9., 0., TAU);
                line(&[(12, 11), (12, 16)]);
                line(&[(12, 7), (12, 7)])
            }
            Undo => {
                line(&[(9, 4), (4, 9), (9, 14)]);
                line(&[(4, 9), (15, 9)]);
                arc(15., 14., 5., -PI / 2., PI / 2.);
                line(&[(15, 19), (10, 19)])
            }
            Exit => {
                line(&[(12, 3), (12, 11)]);
                arc(12., 12., 8.5, -0.87, PI + 0.87)
            }
            Down => line(&[(5, 9), (12, 16), (19, 9)]),
            Right => line(&[(9, 5), (16, 12), (9, 19)]),
            Arrow => {
                line(&[(3, 12), (21, 12)]);
                line(&[(14, 5), (21, 12), (14, 19)]);
            }
            Left => line(&[(15, 5), (8, 12), (15, 19)]),
            Close => {
                line(&[(5, 5), (19, 19)]);
                line(&[(5, 19), (19, 5)])
            }
            Minus => line(&[(5, 12), (19, 12)]),
            Stop => {
                let r = (6. * k) as i32;
                self.rect([x as i32 - r, y as i32 - r, 2 * r, 2 * r], 3, color)
            }
            Plus => {
                line(&[(12, 4), (12, 20)]);
                line(&[(4, 12), (20, 12)])
            }
        }
    }
}
