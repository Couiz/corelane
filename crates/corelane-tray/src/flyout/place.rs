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
