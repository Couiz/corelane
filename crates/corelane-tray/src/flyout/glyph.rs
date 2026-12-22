//! Line icons on a 24 by 24 grid. Curves are flattened once per glyph.

/// Symbol on the core map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    /// Game controller.
    Controller,
    /// Overlapping app windows.
    Windows,
    /// Warning triangle.
    Alert,
    /// Check in a filled disc.
    Ok,
    /// Question mark in a ring.
    Unclear,
    /// Filled triangle.
    Play,
    /// Two pillars.
    Pause,
    /// Filled square.
    Stop,
    /// Earlier alert.
    Back,
    /// Disclosure arrow, pointing up when open.
    Chevron(bool),
    /// Restore the assignment.
    Arrow,
    /// Shut the window.
    Close,
    /// Three lanes, the mark of corelane.
    Lanes,
}

type Point = (f64, f64);

#[derive(Default)]
pub(super) struct Path(Vec<(Point, Point)>);

impl Path {
    fn line(&mut self, points: &[Point]) {
        self.0
            .extend(points.iter().copied().zip(points.iter().copied().skip(1)));
    }

    fn curve(&mut self, a: Point, control: Point, c: Point) {
        let mut last = a;
        for i in 1..=8 {
            let t = f64::from(i) / 8.;
            let s = 1. - t;
            let point = (
                s * s * a.0 + 2. * s * t * control.0 + t * t * c.0,
                s * s * a.1 + 2. * s * t * control.1 + t * t * c.1,
            );
            self.0.push((last, point));
            last = point;
        }
    }

    fn arc(&mut self, (x, y): Point, r: f64, start: f64, end: f64) {
        let point = |angle: f64| {
            (
                x + r * angle.to_radians().cos(),
                y + r * angle.to_radians().sin(),
            )
        };
        let mut last = point(start);
        for i in 1..=32 {
            let next = point(start + (end - start) * f64::from(i) / 32.);
            self.0.push((last, next));
            last = next;
        }
    }

    /// Distance to the nearest segment, including round ends.
    pub(super) fn distance(&self, x: f64, y: f64) -> f64 {
        let mut best = f64::INFINITY;
        for &((ax, ay), (bx, by)) in &self.0 {
            let (dx, dy) = (bx - ax, by - ay);
            let length = dx * dx + dy * dy;
            let projection = if length > 0. {
                (((x - ax) * dx + (y - ay) * dy) / length).clamp(0., 1.)
            } else {
                0.
            };
            let (u, v) = (x - ax - dx * projection, y - ay - dy * projection);
            best = best.min(u * u + v * v);
        }
        best.sqrt()
    }
}

impl Glyph {
    pub(super) fn path(self) -> Path {
        let mut p = Path::default();
        match self {
            Self::Controller => {
                p.curve((7., 5.), (4., 5.), (3., 10.));
                p.line(&[(3., 10.), (1.5, 16.)]);
                p.curve((1.5, 16.), (1., 19.), (3.5, 19.));
                p.curve((3.5, 19.), (5., 19.), (8., 15.));
                p.line(&[(8., 15.), (16., 15.)]);
                p.curve((16., 15.), (19., 19.), (20.5, 19.));
                p.curve((20.5, 19.), (23., 19.), (22.5, 16.));
                p.line(&[(22.5, 16.), (21., 10.)]);
                p.curve((21., 10.), (20., 5.), (17., 5.));
                p.line(&[(17., 5.), (7., 5.)]);
                p.line(&[(6., 10.), (10., 10.)]);
                p.line(&[(8., 8.), (8., 12.)]);
                p.line(&[(15., 11.), (15.2, 11.)]);
                p.line(&[(18., 9.), (18.2, 9.)]);
            }
            Self::Windows => {
                p.line(&[(4., 3.), (15., 3.)]);
                p.line(&[(2., 7.), (17., 7.)]);
                p.line(&[(2., 5.), (2., 14.)]);
                p.line(&[(17., 5.), (17., 14.)]);
                p.line(&[(4., 16.), (15., 16.)]);
                for (x, y, start) in [
                    (4., 5., 180.),
                    (15., 5., 270.),
                    (15., 14., 0.),
                    (4., 14., 90.),
                ] {
                    p.arc((x, y), 2., start, start + 90.);
                }
                p.line(&[(7., 19.), (7., 19.5)]);
                p.arc((8.5, 19.5), 1.5, 90., 180.);
                p.line(&[(8.5, 21.), (20.5, 21.)]);
                p.arc((20.5, 19.5), 1.5, 0., 90.);
                p.line(&[(22., 19.5), (22., 9.)]);
                p.arc((20., 9.), 2., 270., 360.);
            }
            Self::Alert => {
                p.line(&[(12., 3.), (1.5, 21.), (22.5, 21.), (12., 3.)]);
                p.line(&[(12., 10.), (12., 14.)]);
                p.line(&[(12., 17.), (12.01, 17.)]);
            }
            Self::Ok => p.line(&[(6.5, 12.), (10., 15.5), (17.5, 7.5)]),
            Self::Unclear => {
                p.arc((12., 12.), 10., 0., 360.);
                p.arc((12., 9.), 3., 180., 408.);
                p.curve((14., 11.2), (12., 12.), (12., 14.));
                p.line(&[(12., 17.), (12.01, 17.)]);
            }
            Self::Pause => {
                for x in [8., 16.] {
                    p.line(&[(x, 5.), (x, 19.)]);
                }
            }
            Self::Stop | Self::Play => {}
            Self::Close => {
                p.line(&[(5., 5.), (19., 19.)]);
                p.line(&[(19., 5.), (5., 19.)]);
            }
            Self::Lanes => {
                for y in [5., 12., 19.] {
                    p.line(&[(3., y), (21., y)]);
                }
            }
            Self::Back => {
                p.line(&[(3., 5.), (3., 11.), (9., 11.)]);
                p.arc((12.2, 11.9), 9., 186., 496.);
                p.line(&[(12., 7.), (12., 12.), (15., 14.)]);
            }
            Self::Chevron(up) => {
                let (end, mid) = if up { (15., 8.) } else { (9., 16.) };
                p.line(&[(5., end), (12., mid), (19., end)]);
            }
            Self::Arrow => {
                p.line(&[(4., 12.), (20., 12.)]);
                p.line(&[(14., 6.), (20., 12.), (14., 18.)]);
            }
        }
        p
    }
}
