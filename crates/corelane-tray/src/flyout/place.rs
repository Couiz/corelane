use super::Rect;
use std::time::{Duration, Instant};

/// Place above the icon, keeping the top and left on screen even if the
/// work area is smaller than the panel.
pub fn place(anchor: Rect, work: Rect, size: (i32, i32), gap: i32, margin: i32) -> Rect {
    let (width, height) = size;
    let x = anchor
        .x
        .saturating_add(anchor.w / 2)
        .saturating_sub(width / 2);
    let y = anchor.y.saturating_sub(gap).saturating_sub(height);
    let left = work.x.saturating_add(margin);
    let top = work.y.saturating_add(margin);
    let right = work.right().saturating_sub(margin).saturating_sub(width);
    let bottom = work.bottom().saturating_sub(margin).saturating_sub(height);
    Rect::new(
        x.min(right).max(left),
        y.min(bottom).max(top),
        width,
        height,
    )
}

/// Moves a box into an area. One that is larger starts at the top left.
fn inside(r: Rect, area: Rect) -> Rect {
    let right = area.right().saturating_sub(r.w);
    let bottom = area.bottom().saturating_sub(r.h);
    Rect::new(
        r.x.min(right).max(area.x),
        r.y.min(bottom).max(area.y),
        r.w,
        r.h,
    )
}

/// Where a window of this size goes that was put somewhere by hand. It
/// keeps the edges that are nearer to those of the screen, so one at the
/// bottom grows upwards.
pub fn stay(spot: Rect, screen: Rect, size: (i32, i32)) -> Rect {
    let (width, height) = size;
    let far = |from: i32, long: i32, start: i32, whole: i32| {
        i64::from(from) * 2 + i64::from(long) > i64::from(start) * 2 + i64::from(whole)
    };
    let x = if far(spot.x, spot.w, screen.x, screen.w) {
        spot.right().saturating_sub(width)
    } else {
        spot.x
    };
    let y = if far(spot.y, spot.h, screen.y, screen.h) {
        spot.bottom().saturating_sub(height)
    } else {
        spot.y
    };
    inside(Rect::new(x, y, width, height), screen)
}

/// Where a window goes that the pointer pulls to a place: on the screen,
/// and to an edge of it or of the work area that is within reach.
pub fn drag(to: Rect, work: Rect, screen: Rect, reach: i32) -> Rect {
    let snap = |at: i32, edges: [i32; 4]| {
        edges
            .into_iter()
            .min_by_key(|edge| edge.abs_diff(at))
            .filter(|edge| edge.abs_diff(at) <= reach.unsigned_abs())
            .unwrap_or(at)
    };
    let x = snap(
        to.x,
        [
            work.x,
            screen.x,
            work.right().saturating_sub(to.w),
            screen.right().saturating_sub(to.w),
        ],
    );
    let y = snap(
        to.y,
        [
            work.y,
            screen.y,
            work.bottom().saturating_sub(to.h),
            screen.bottom().saturating_sub(to.h),
        ],
    );
    inside(Rect::new(x, y, to.w, to.h), screen)
}

/// The mouse-down on the icon can hide the window before the shell
/// reports the corresponding mouse-up. Enter on the icon can be reported
/// twice.
#[derive(Default, Debug, Clone, Copy)]
pub struct Toggle {
    closed: Option<Instant>,
    key: Option<Instant>,
}

impl Toggle {
    /// Remember a deactivation over the icon only.
    pub fn deactivated(&mut self, over_icon: bool, now: Instant) {
        self.closed = over_icon.then_some(now);
    }

    /// Whether a select should toggle the window.
    pub fn select(&mut self, keyboard: bool, now: Instant) -> bool {
        let after = |at: Option<Instant>, wait| {
            at.is_none_or(|at| now.saturating_duration_since(at) > Duration::from_millis(wait))
        };
        let closed = self.closed.take();
        if keyboard {
            after(self.key.replace(now), 200)
        } else {
            after(closed, 1000)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_edges_overflow_and_a_small_screen() {
        let work = Rect::new(-1000, 0, 1000, 800);
        let panel = |x, y| place(Rect::new(x, y, 20, 20), work, (312, 200), 12, 12);
        assert_eq!(panel(-500, 800), Rect::new(-646, 588, 312, 200));
        assert_eq!(panel(-25, 800).right(), -12);
        assert_eq!(panel(-500, -20).y, 12);
        assert_eq!(panel(-1020, 350).x, -988);
        assert_eq!(panel(-300, 520), Rect::new(-446, 308, 312, 200));
        assert_eq!(place(work, work, (312, 900), 12, 12).y, 12);
    }

    #[test]
    fn a_window_put_somewhere_keeps_the_nearer_edges() {
        let screen = Rect::new(-1000, 0, 1000, 800);
        let low = Rect::new(-330, 480, 312, 300);
        assert_eq!(
            stay(low, screen, (312, 100)),
            Rect::new(-330, 680, 312, 100)
        );
        assert_eq!(stay(low, screen, (312, 300)), low);
        assert_eq!(stay(low, screen, (468, 450)).right(), low.right());
        let high = Rect::new(-990, 10, 312, 300);
        assert_eq!(
            stay(high, screen, (468, 100)),
            Rect::new(-990, 10, 468, 100)
        );
        // On a smaller screen it is moved, and too large it starts at the top.
        let small = Rect::new(0, 0, 640, 480);
        assert_eq!(stay(low, small, (312, 300)), Rect::new(0, 180, 312, 300));
        assert_eq!(stay(low, small, (312, 900)).y, 0);
    }

    #[test]
    fn a_window_pulled_near_an_edge_goes_to_it() {
        let screen = Rect::new(0, 0, 1920, 1080);
        let work = Rect::new(0, 0, 1920, 1032);
        let pull = |x, y| {
            let r = drag(Rect::new(x, y, 312, 300), work, screen, 10);
            assert_eq!((r.w, r.h), (312, 300));
            (r.x, r.y)
        };
        assert_eq!(pull(500, 400), (500, 400));
        assert_eq!(pull(9, -4), (0, 0));
        assert_eq!(pull(11, 11), (11, 11));
        // The top of the taskbar, and the end of the screen behind it.
        assert_eq!(pull(1600, 725), (1608, 732));
        assert_eq!(pull(1700, 775), (1608, 780));
        assert_eq!(pull(-400, 2000), (0, 780));
    }

    #[test]
    fn the_closing_click_is_swallowed_once_and_only_for_a_second() {
        let mut toggle = Toggle::default();
        let now = Instant::now();
        toggle.deactivated(true, now);
        assert!(!toggle.select(false, now + Duration::from_millis(200)));
        assert!(toggle.select(false, now + Duration::from_millis(300)));
        toggle.deactivated(true, now);
        assert!(toggle.select(false, now + Duration::from_secs(2)));
        toggle.deactivated(true, now);
        assert!(toggle.select(true, now));
        toggle.deactivated(false, now);
        assert!(toggle.select(false, now));
    }

    #[test]
    fn enter_reported_twice_counts_once() {
        let mut toggle = Toggle::default();
        let now = Instant::now();
        assert!(toggle.select(true, now));
        assert!(!toggle.select(true, now + Duration::from_millis(1)));
        assert!(toggle.select(true, now + Duration::from_millis(500)));
        assert!(toggle.select(false, now + Duration::from_millis(501)));
    }

    #[test]
    fn a_change_of_height_moves_only_the_edge_away_from_the_taskbar() {
        let sizes = |icon, work| {
            [258, 328, 258].map(|height| {
                let r = place(icon, work, (312, height), 12, 12);
                (r.y, r.bottom())
            })
        };
        let bottom = sizes(Rect::new(1700, 1050, 24, 24), Rect::new(0, 0, 1920, 1040));
        assert_eq!(bottom, [(770, 1028), (700, 1028), (770, 1028)]);
        let top = sizes(Rect::new(1700, 8, 24, 24), Rect::new(0, 40, 1920, 1040));
        assert_eq!(top, [(52, 310), (52, 380), (52, 310)]);
    }
}
