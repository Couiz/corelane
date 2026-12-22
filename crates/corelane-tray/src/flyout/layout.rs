use super::{Action, Display, Glyph, Pattern, Rect, Shape, Style, Target, Text};
use crate::model::Status;
use crate::palette::{Colour, Palette};
use crate::scene::{Bank, Mark, Owner, Repair, Scene};
use crate::spectrum::ROWS;
use corelane_core::meter::{Alert, Finding};

/// Measures the same font that will draw the text.
pub trait Measure {
    /// Width and height in device pixels, optionally wrapping to a width.
    fn size(&self, text: &str, style: Style, wrap_at: Option<i32>) -> (i32, i32);
}

/// Local state of the open window.
#[derive(Clone, Copy, Debug, Default)]
pub struct Interaction {
    /// Row under the pointer.
    pub hover: Option<Action>,
    /// Row with a visible focus ring.
    pub focus: Option<Action>,
    /// Whether to include the proof.
    pub expanded: bool,
    /// Whether Windows rounded the window corners.
    pub rounded: bool,
}

/// Convert device-independent pixels once, rounding to the nearest pixel.
pub fn scale(dip: i32, dpi: u32) -> i32 {
    let factor = i32::try_from(dpi.clamp(48, 768)).unwrap_or(96);
    dip.saturating_mul(factor).saturating_add(48) / 96
}

struct Builder<'a> {
    out: Display,
    dpi: u32,
    theme: Palette,
    input: Interaction,
    measure: &'a dyn Measure,
    y: i32,
}

/// Lay out the panel in client coordinates.
pub fn layout(scene: &Scene, dpi: u32, input: Interaction, measure: &dyn Measure) -> Display {
    let theme = scene.appearance.panel();
    let mut b = Builder {
        out: Display {
            width: scale(312, dpi),
            panel: theme.panel,
            ..Display::default()
        },
        theme,
        dpi,
        input,
        measure,
        y: 0,
    };
    b.hero(scene);
    for bank in &scene.banks {
        b.bank(bank);
    }
    if !scene.banks.is_empty() {
        b.rows(scene);
    }
    b.out.height = b.y;
    let frame = Rect::new(0, 0, b.out.width, b.y);
    b.shape(
        frame,
        if input.rounded { 8 } else { 0 },
        theme.edge,
        Pattern::Outline {
            width: b.px(1),
            dash: 0,
        },
    );
    b.out
}

impl Builder<'_> {
    fn px(&self, n: i32) -> i32 {
        scale(n, self.dpi)
    }

    fn shape(&mut self, rect: Rect, radius: i32, colour: Colour, pattern: Pattern) {
        self.out.shapes.push(Shape {
            rect,
            radius: self.px(radius),
            colour,
            pattern,
            dpi: self.dpi,
        });
    }

    fn glyph(&mut self, icon: Glyph, colour: Colour, x: i32, center: i32, dip: i32) {
        let size = self.px(dip);
        self.shape(
            Rect::new(x, center - size / 2, size, size),
            0,
            colour,
            Pattern::Glyph(icon),
        );
    }

    fn width(&self, text: &str, style: Style) -> i32 {
        self.measure
            .size(text, style, None)
            .0
            .clamp(0, self.out.width)
    }

    fn text(&mut self, text: &str, rect: Rect, style: Style, colour: Colour) {
        if rect.w <= 0 {
            return;
        }
        self.out.texts.push(Text {
            value: text.into(),
            rect,
            style,
            colour,
            wrap: false,
        });
    }

    fn wrapped(&mut self, text: &str, rect: Rect, colour: Colour) {
        self.out.texts.push(Text {
            value: text.into(),
            rect,
            style: Style::Body,
            colour,
            wrap: true,
        });
    }

    fn lines(&self, text: &str, width: i32, max: i32) -> i32 {
        let line = self.measure.size("Ag", Style::Body, None).1.max(1);
        let height = self.measure.size(text, Style::Body, Some(width)).1;
        (height.saturating_add(line - 1) / line).clamp(1, max)
    }

    fn hero(&mut self, scene: &Scene) {
        let pad = self.px(if scene.banks.is_empty() { 19 } else { 11 });
        let (icon, colour) = match scene.status {
            Status::Starting => (None, self.theme.dim),
            Status::Paused => (Some(Glyph::Pause), self.theme.dim),
            Status::Stopped(_) => (Some(Glyph::Stop), self.theme.stop),
            Status::Running => (
                Some(Glyph::Controller),
                if scene.playing && scene.banks.len() == 2 {
                    self.theme.ok
                } else {
                    self.theme.dim
                },
            ),
        };
        let left = self.px(if icon.is_some() { 51 } else { 15 });
        let mut right = self.px(297);
        let line = self.px(22);
        let subtitle = scene.subtitle.as_ref().map_or(0, |s| {
            self.px(3) + self.lines(s, right - left, 3) * self.px(18)
        });
        let height = (line + subtitle).max(if icon.is_some() { self.px(28) } else { 0 });
        let center = pad + height / 2;
        if let Some(icon) = icon {
            self.glyph(icon, colour, self.px(15), center, 28);
        }
        if let Some(tag) = scene.tag {
            let width = self.width(tag, Style::Small).min(self.px(110));
            self.text(
                tag,
                Rect::new(right - width, pad, width, height),
                Style::Small,
                self.theme.slate,
            );
            let start = right - width - self.px(23);
            self.glyph(Glyph::Windows, self.theme.slate, start, center, 18);
            right = start - self.px(8);
        }
        let badge = match scene.finding {
            Finding::None => None,
            Finding::Kept => Some((Glyph::Ok, self.theme.ok)),
            Finding::Alert(_) => Some((Glyph::Alert, self.theme.warn)),
            Finding::Unclear(_) => Some((Glyph::Unclear, self.theme.dim)),
        };
        if badge.is_some() {
            right -= self.px(25);
        }
        let top = pad + (height - line - subtitle) / 2;
        let width = (right - left).max(0);
        let mut title = scene.title.clone();
        if self.width(&title, Style::Title) > width {
            while title.pop().is_some() && self.width(&format!("{title}…"), Style::Title) > width
            {
            }
            title.push('…');
        }
        self.text(
            &title,
            Rect::new(left, top, width, line),
            Style::Title,
            self.theme.fg,
        );
        if let Some((symbol, ink)) = badge {
            self.glyph(
                symbol,
                ink,
                left + self.width(&title, Style::Title).min(width) + self.px(6),
                center,
                19,
            );
        }
        if let Some(sub) = &scene.subtitle {
            self.wrapped(
                sub,
                Rect::new(left, top + line + self.px(3), width, subtitle - self.px(3)),
                self.theme.dim,
            );
        }
        self.y = 2 * pad + height;
        if matches!(scene.finding, Finding::Unclear(_))
            && let Some(reason) = &scene.verdict
        {
            self.text(
                reason,
                Rect::new(self.px(15), self.y, self.px(282), self.px(18)),
                Style::Body,
                self.theme.dim,
            );
            self.y += self.px(29);
        }
    }

    fn edge(&mut self) {
        self.shape(
            Rect::new(0, self.y, self.out.width, self.px(1)),
            0,
            self.theme.edge,
            Pattern::Solid,
        );
    }

    fn cells(&self, count: usize, height: i32) -> Vec<Rect> {
        let gap = self.px(if count > 8 { 2 } else { 4 });
        let width = self.px(182);
        let n = i32::try_from(count.min(64)).unwrap_or_default();
        let at = |i: i32| self.px(115) + i * (width + gap) / n.max(1);
        (0..n)
            .map(|i| Rect::new(at(i), self.y, at(i + 1) - gap - at(i), height))
            .collect()
    }

    fn bank(&mut self, bank: &Bank) {
        self.edge();
        self.y += self.px(1) + self.px(10);
        // Every row of the display is as high as the next.
        let height = self.px(3) * i32::from(ROWS);
        let name = if bank.alert {
            self.theme.warn
        } else {
            self.theme.fg
        };
        self.text(
            bank.name,
            Rect::new(self.px(15), self.y, self.px(95), height),
            Style::Bold,
            name,
        );
        let contrast = self.theme.highlight.is_some();
        let cells = self.cells(bank.levels.len(), height);
        let screen = Rect::new(self.px(111), self.y, self.px(190), height);
        self.shape(screen, 0, self.theme.screen, Pattern::Solid);
        self.shape(screen, 0, self.theme.dots, Pattern::Screen);
        let rows = if bank.alert {
            [self.theme.alert; 16]
        } else {
            self.theme.load
        };
        let check = if contrast && bank.alert {
            self.px(2)
        } else {
            0
        };
        for (cell, (core, &level)) in cells.into_iter().zip(bank.cores.iter().zip(&bank.levels)) {
            if core.parked {
                self.shape(
                    cell,
                    3,
                    self.theme.alert,
                    Pattern::Outline {
                        width: self.px(1),
                        dash: self.px(3),
                    },
                );
                let size = self.px(14);
                let width = cell.w.min(size);
                let symbol = Rect::new(
                    cell.x + (cell.w - width) / 2,
                    cell.y + (cell.h - size) / 2,
                    width,
                    size,
                );
                self.shape(symbol, 0, self.theme.alert, Pattern::Glyph(Glyph::Pause));
            } else {
                self.shape(cell, 0, self.theme.cap, Pattern::Bar { level, rows, check });
                if contrast {
                    self.shape(
                        cell,
                        0,
                        self.theme.fg,
                        Pattern::Outline {
                            width: self.px(1),
                            dash: self.px(1),
                        },
                    );
                }
            }
        }
        self.y += height;
        if bank.alert {
            self.shape(
                Rect::new(self.px(115), self.y + self.px(2), self.px(182), self.px(2)),
                0,
                self.theme.warn,
                Pattern::Dashes,
            );
            self.y += self.px(8);
        }
        for mark in &bank.marks {
            self.mark(mark);
        }
        self.y += self.px(10);
    }

    fn mark(&mut self, mark: &Mark) {
        self.y += self.px(4);
        let height = self.px(19);
        let (symbol, ink) = match mark.owner {
            Owner::Game => (Glyph::Controller, self.theme.ok),
            Owner::Apps => (Glyph::Windows, self.theme.slate),
        };
        let colour = if mark.extra { self.theme.warn } else { ink };
        self.text(
            mark.label(),
            Rect::new(self.px(15), self.y, self.px(69), height),
            Style::Small,
            colour,
        );
        self.glyph(
            symbol,
            colour,
            self.px(105) - height,
            self.y + height / 2,
            19,
        );
        let pattern = if mark.extra {
            Pattern::Extra
        } else if self.theme.highlight.is_some() && mark.owner == Owner::Apps {
            Pattern::Hatch
        } else {
            Pattern::Solid
        };
        for (mut cell, lit) in self
            .cells(mark.cells.len(), self.px(8))
            .into_iter()
            .zip(&mark.cells)
        {
            if *lit {
                cell.y += (height - cell.h) / 2;
                self.shape(cell, 2, colour, pattern);
            }
        }
        self.y += height;
    }

    fn row(&mut self, action: Option<Action>, ink: Colour) -> Rect {
        let rect = Rect::new(0, self.y, self.out.width, self.px(42));
        if let Some(action) = action {
            self.out.targets.push(Target { rect, action });
            let hover = self.input.hover == Some(action);
            if hover {
                self.shape(rect, 0, self.theme.hover, Pattern::Solid);
            }
            if self.input.focus == Some(action) || (hover && self.theme.highlight.is_some()) {
                let inset = self.px(3);
                let frame = Rect::new(
                    inset,
                    rect.y + inset,
                    rect.w - 2 * inset,
                    rect.h - 2 * inset,
                );
                self.shape(
                    frame,
                    0,
                    self.theme.highlight.unwrap_or(ink),
                    Pattern::Outline {
                        width: self.px(2),
                        dash: 0,
                    },
                );
            }
        }
        self.edge();
        self.y += rect.h;
        rect
    }

    fn rows(&mut self, scene: &Scene) {
        let left = self.px(41);
        let right = self.px(297);
        if let Some(repair) = &scene.repair {
            let colour = if repair.enabled {
                self.theme.warn
            } else {
                self.theme.dim
            };
            let row = self.row(repair.enabled.then_some(Action::Fix), colour);
            let center = row.y + row.h / 2;
            let glyph = match repair.owner {
                Owner::Apps => Glyph::Windows,
                Owner::Game => Glyph::Controller,
            };
            self.glyph(glyph, colour, self.px(15), center, 18);
            let width = right - self.px(23) - left;
            // Shorten the name, not the end, so the button still says what
            // it does and where to.
            let mut label = repair.label.clone();
            let mut name = repair.name.clone();
            while self.width(&label, Style::Bold) > width && name.pop().is_some() {
                label = Repair::text(repair.owner, &format!("{name}…"));
            }
            self.text(
                &label,
                Rect::new(left, row.y, width, row.h),
                Style::Bold,
                colour,
            );
            self.glyph(Glyph::Arrow, colour, right - self.px(15), center, 15);
        } else if let Some(note) = &scene.note {
            let row = self.row(None, self.theme.warn);
            let glyph = if matches!(scene.finding, Finding::Alert(Alert::Parked { .. })) {
                Glyph::Pause
            } else {
                Glyph::Alert
            };
            self.glyph(glyph, self.theme.warn, self.px(15), row.y + row.h / 2, 18);
            self.text(
                note,
                Rect::new(left, row.y, right - left, row.h),
                Style::Bold,
                self.theme.warn,
            );
        }
        if let Some(failure) = &scene.failure {
            let row = self.row(None, self.theme.warn);
            self.glyph(
                Glyph::Alert,
                self.theme.warn,
                self.px(15),
                row.y + row.h / 2,
                18,
            );
            self.wrapped(
                failure,
                Rect::new(left, row.y + self.px(3), right - left, row.h - self.px(6)),
                self.theme.warn,
            );
        }
        self.review(scene);
    }

    fn review(&mut self, scene: &Scene) {
        let left = self.px(41);
        let right = self.px(297);
        let Some(past) = scene.history.iter().find(|p| Some(p.bank) == scene.latest) else {
            return;
        };
        let available = scene.repair.is_none();
        let row = self.row(available.then_some(Action::Review), self.theme.dim);
        let center = row.y + row.h / 2;
        self.glyph(Glyph::Back, self.theme.warn, self.px(15), center, 18);
        let time = self.width(&past.time, Style::Small).min(self.px(80));
        self.text(
            &past.time,
            Rect::new(left, row.y, time, row.h),
            Style::Small,
            self.theme.fg,
        );
        let x = left + time + self.px(8);
        self.text(
            &past.issue,
            Rect::new(
                x,
                row.y,
                right - x - if available { self.px(23) } else { 0 },
                row.h,
            ),
            Style::Small,
            self.theme.dim,
        );
        if !available {
            return;
        }
        self.glyph(
            Glyph::Chevron(self.input.expanded),
            self.theme.warn,
            right - self.px(15),
            center,
            15,
        );
        if self.input.expanded {
            self.proof(scene);
        }
    }

    fn proof(&mut self, scene: &Scene) {
        for (i, past) in scene.history.iter().enumerate() {
            if i != 0 {
                self.y += self.px(7);
            }
            let left = self.px(16);
            let width = self.px(280);
            let line = self.px(19);
            self.text(
                &past.heading,
                Rect::new(left, self.y, width, line),
                Style::Bold,
                self.theme.fg,
            );
            self.y += line;
            let height = self.lines(&past.proof, width, 8) * line;
            self.wrapped(
                &past.proof,
                Rect::new(left, self.y, width, height),
                self.theme.fg,
            );
            self.y += height;
        }
        self.y += self.px(13);
    }
}

#[cfg(test)]
mod tests {
    use super::super::paint;
    use super::*;
    use crate::palette::{Contrast, bgra};
    use crate::scene::{
        self, BenchView,
        tests::{frame, reading, take},
    };
    use std::time::Instant;

    struct Fixed(u32);
    impl Measure for Fixed {
        fn size(&self, text: &str, style: Style, wrap: Option<i32>) -> (i32, i32) {
            let width = i32::try_from(text.chars().count()).unwrap() * scale(7, self.0);
            let line = scale(style.height(), self.0);
            let limit = wrap.unwrap_or(width).max(1);
            (
                width.min(limit),
                line * ((width + limit - 1) / limit).max(1),
            )
        }
    }

    fn panel(scene: &Scene) -> Display {
        layout(scene, 96, Interaction::default(), &Fixed(96))
    }

    fn loads(display: &Display) -> Vec<Rect> {
        display
            .shapes
            .iter()
            .filter(|s| matches!(s.pattern, Pattern::Bar { .. }))
            .map(|s| s.rect)
            .collect()
    }

    #[test]
    fn heights_and_dpi_follow_the_contents() {
        let scene = frame(reading());
        let normal = panel(&scene);
        assert_eq!((normal.width, normal.height), (312, 234));
        let double = layout(&scene, 192, Interaction::default(), &Fixed(192));
        assert_eq!((double.width, double.height), (624, 468));
        for (a, b) in normal.texts.iter().zip(&double.texts) {
            assert_eq!(a.value, b.value);
            assert_eq!(b.rect.h, 2 * a.rect.h);
            assert_eq!(b.rect.x, 2 * a.rect.x);
            assert_eq!(b.rect.y, 2 * a.rect.y);
            assert_eq!(b.rect.w, 2 * a.rect.w);
        }
        let mut r = reading();
        r.game = None;
        assert_eq!(panel(&frame(r.clone())).height, 188);
        r.split = None;
        assert_eq!(panel(&frame(r)).height, 119);
        let mut r = reading();
        r.split = None;
        assert_eq!(panel(&frame(r)).height, 134);
        for (status, height) in [
            (Status::Starting, 60),
            (Status::Paused, 66),
            (Status::Stopped("Problem".into()), 81),
        ] {
            let solo = panel(&scene::compose(
                &status,
                &BenchView::default(),
                Instant::now(),
            ));
            assert_eq!(solo.height, height);
            assert_eq!(solo.targets, []);
        }
    }

    #[test]
    fn cells_use_the_full_width_and_unselected_marks_are_blank() {
        let mut scene = frame(reading());
        let bank = scene.banks.first_mut().unwrap();
        bank.marks.first_mut().unwrap().cells.fill(false);
        let display = panel(&scene);
        let boxes = loads(&display);
        assert_eq!(boxes.len(), 16);
        assert!(boxes.iter().all(|rect| matches!(rect.w, 19 | 20)));
        assert_eq!(boxes.first().unwrap().x, 115);
        assert_eq!(boxes.last().unwrap().right(), 297);
        assert!(
            display
                .shapes
                .iter()
                .any(|s| matches!(s.pattern, Pattern::Bar { level, .. } if level.bar == 8))
        );
        let pixels = paint(&display);
        assert_eq!(pixels.get(121 * 312 + 124), Some(&bgra(display.panel, 255)));
        let mut r = reading();
        r.lower.extend(r.upper.clone());
        r.upper.first_mut().unwrap().parked = true;
        let display = panel(&frame(r));
        let boxes = loads(&display);
        assert_eq!(boxes.len(), 23);
        assert_eq!(boxes.first().unwrap().x, 138);
        assert_eq!(boxes.last().unwrap().right(), 297);
        assert_eq!(
            boxes.last().unwrap().x - boxes.iter().rev().nth(1).unwrap().right(),
            2
        );
        assert!(
            display
                .shapes
                .iter()
                .any(|s| s.pattern == Pattern::Glyph(Glyph::Pause))
        );
    }

    #[test]
    fn only_a_live_problem_gets_dashes_and_matching_extra_marks() {
        let mut r = reading();
        let game = r.game.as_mut().unwrap();
        game.game_sets = corelane_core::meter::Assignment::Known {
            assigned: vec![true; 8],
            extra: vec![true; 8],
            offenders: vec![],
        };
        let quiet = panel(&frame(r.clone()));
        assert!(!quiet.shapes.iter().any(|s| s.pattern == Pattern::Extra));
        r.game.as_mut().unwrap().b.max = 25;
        r.game.as_mut().unwrap().a.max = 75;
        let mut bench = BenchView::default();
        take(&mut bench, r);
        let live = panel(&scene::compose(&Status::Running, &bench, Instant::now()));
        let inks = |display: &Display| {
            let ink = |s: &Shape| match s.pattern {
                Pattern::Bar { rows, .. } => Some(rows),
                _ => None,
            };
            display.shapes.iter().filter_map(ink).collect::<Vec<_>>()
        };
        let theme = crate::palette::Appearance::default().panel();
        assert_eq!(
            inks(&live),
            [[theme.load; 8], [[theme.alert; 16]; 8]].concat()
        );
        assert_eq!(live.height, 307);
        assert_eq!(
            live.shapes
                .iter()
                .filter(|s| s.pattern == Pattern::Dashes)
                .count(),
            1
        );
        assert_eq!(
            live.shapes
                .iter()
                .filter(|s| s.pattern == Pattern::Extra)
                .count(),
            8
        );
        assert_eq!(live.targets, []);
        take(&mut bench, reading());
        let scene = scene::compose(&Status::Running, &bench, Instant::now());
        let closed = panel(&scene);
        assert_eq!(closed.tab(None, false), Some(Action::Review));
        assert_eq!(closed.tab(Some(Action::Review), true), Some(Action::Review));
        assert_eq!(closed.hit(20, 248), Some(Action::Review));
        let open = layout(
            &scene,
            96,
            Interaction {
                expanded: true,
                ..Default::default()
            },
            &Fixed(96),
        );
        assert!(open.height > closed.height);
        assert!(open.texts.iter().any(|t| t.value.contains("25%")));
    }

    #[test]
    fn title_ends_before_badge_and_tag_and_contrast_uses_patterns() {
        let mut scene = frame(reading());
        scene.title = "long".repeat(10);
        scene.appearance.contrast = Some(Contrast {
            canvas: 0,
            text: 1,
            highlight: 2,
        });
        let display = panel(&scene);
        let title = display
            .texts
            .iter()
            .find(|t| t.style == Style::Title)
            .unwrap();
        assert!(title.value.ends_with('…'));
        let badge = display
            .shapes
            .iter()
            .find(|s| s.pattern == Pattern::Glyph(Glyph::Ok))
            .unwrap();
        let tag = display
            .shapes
            .iter()
            .find(|s| s.pattern == Pattern::Glyph(Glyph::Windows))
            .unwrap();
        assert!(title.rect.right() <= badge.rect.x);
        assert!(badge.rect.right() < tag.rect.x);
        assert!(display.shapes.iter().any(|s| s.pattern == Pattern::Hatch));
        let checks = |display: &Display| {
            let check = |s: &Shape| match s.pattern {
                Pattern::Bar { check, .. } => Some(check),
                _ => None,
            };
            display.shapes.iter().filter_map(check).collect::<Vec<_>>()
        };
        assert_eq!(checks(&display), [0; 16]);
        scene.banks.last_mut().unwrap().alert = true;
        assert_eq!(checks(&panel(&scene)), [[0; 8], [2; 8]].concat());
    }

    #[test]
    fn repair_precedes_review_and_waiting_is_inert() {
        use crate::scene::{Fix, tests::contention};
        let mut bench = BenchView::default();
        take(&mut bench, contention(0));
        take(&mut bench, reading());
        take(&mut bench, contention(1));
        let show = |b: &BenchView| panel(&scene::compose(&Status::Running, b, Instant::now()));
        let ready = show(&bench);
        assert_eq!(ready.targets.len(), 1);
        assert_eq!(ready.tab(None, false), Some(Action::Fix));
        assert!(
            ready
                .shapes
                .iter()
                .any(|s| s.pattern == Pattern::Glyph(Glyph::Arrow))
        );
        assert!(
            ready
                .shapes
                .iter()
                .any(|s| s.pattern == Pattern::Glyph(Glyph::Back))
        );
        assert!(
            !ready
                .shapes
                .iter()
                .any(|s| matches!(s.pattern, Pattern::Glyph(Glyph::Chevron(_))))
        );
        bench.fix = Fix::Asked {
            since: Instant::now(),
        };
        let waiting = show(&bench);
        assert_eq!(waiting.targets, []);
        assert_eq!(waiting.height, ready.height);
        for why in [
            "the cores read back differ",
            "nothing to change",
            "corelane did not answer",
            "corelane could not take that just now",
            "Windows denied access to the process",
        ] {
            bench.fix = Fix::Failed(why.into());
            let failed = show(&bench);
            assert_eq!(failed.tab(None, false), Some(Action::Fix));
            assert_eq!(failed.height, ready.height + 42);
            assert!(
                failed
                    .texts
                    .iter()
                    .any(|t| t.value == format!("Not confirmed: {why}"))
            );
        }
    }

    #[test]
    fn a_long_name_gives_way_before_where_the_repair_goes() {
        use crate::scene::tests::contention;
        let mut bench = BenchView::default();
        for _ in 0..3 {
            take(&mut bench, contention(1));
        }
        let mut scene = scene::compose(&Status::Running, &bench, Instant::now());
        let repair = scene.repair.as_mut().unwrap();
        repair.name = "a-very-long-background-program".into();
        repair.label = Repair::text(repair.owner, &repair.name);
        let shown = panel(&scene);
        let label = shown
            .texts
            .iter()
            .find(|t| t.value.starts_with("Move "))
            .unwrap();
        assert!(label.value.ends_with("… to other cores"), "{}", label.value);
        assert!(label.value.len() < "Move a-very-long-background-program to other cores".len());
        assert!(i32::try_from(label.value.chars().count()).unwrap() * 7 <= label.rect.w);
    }
}
