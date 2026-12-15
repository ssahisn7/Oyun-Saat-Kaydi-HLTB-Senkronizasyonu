pub const CLIENT_W: i32 = 760;
pub const CLIENT_H: i32 = 726;
pub const MIN_W: i32 = 380;
pub const MIN_H: i32 = 360;
pub const ROW_H: i32 = 60;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(self) -> i32 { self.x + self.w }
    pub fn bottom(self) -> i32 { self.y + self.h }
}

pub struct Layout {
    pub header: Rect,
    pub title: Rect,
    pub version: Rect,
    pub badge: Rect,
    pub hero: Rect,
    pub text: Rect,
    pub eyebrow: Rect,
    pub name: Rect,
    pub clock_label: Rect,
    pub clock: Rect,
    pub hero_total: Rect,
    pub hero_hltb: Rect,
    pub weekly: Option<Rect>,
    pub list: Rect,
    pub buttons: [Rect; 9],
    pub status: Rect,
}

pub const WEEK_W: i32 = 206;
pub const WEEK_H: i32 = 70;

/// Horizontal center of day `i` (0 = six days ago) in the weekly card.
pub fn week_column_center(chart: Rect, i: usize) -> i32 {
    chart.x + 19 + i as i32 * 28
}

impl Layout {
    /// The weekly bar column under a client point, if any.
    pub fn weekly_day_at(&self, x: i32, y: i32) -> Option<usize> {
        let chart = self.weekly?;
        if y < chart.y + 20 || y >= chart.bottom() || x < chart.x || x >= chart.right() {
            return None;
        }
        (0..7).find(|&i| (x - week_column_center(chart, i)).abs() <= 14)
    }

    pub fn new(w: i32, h: i32) -> Self {
        // Gradually return the compact controls to their full sizes.
        let extra = (h - MIN_H).clamp(0, 80);
        let header_h = 40 + extra * 6 / 80;
        let gap = 6 + extra * 3 / 80;
        let button_h = 26 + extra / 10;
        let footer_h = 30 + extra / 10;
        let header = Rect::new(14, 0, w - 28, header_h);
        let title = Rect::new(42, 8, 114, 26);
        let badge = Rect::new(w - 166, 10, 152, 24);
        let version = Rect::new(160, 13, (badge.x - 162).min(60), 21);
        let status = Rect::new(14, h - footer_h + 4, w - 28, 26);

        let mut buttons = [Rect::default(); 9];
        let mut x = 14;
        let mut y = 0;
        for (rect, width) in buttons.iter_mut().zip([116, 104, 96, 100, 80, 122, 78, 140, 90]) {
            if x + width > w - 14 {
                x = 14;
                y += button_h + 6;
            }
            *rect = Rect::new(x, y, width, button_h);
            x += width + 6;
        }
        let button_top = h - footer_h - button_h - y;
        for rect in &mut buttons {
            rect.y += button_top;
        }

        let available = button_top - header_h - 2 * gap;
        let hero_h = ((w - 28) / 2).min(available - 2 * ROW_H).max(60);
        let hero = Rect::new(14, header_h, w - 28, hero_h);
        let list = Rect::new(15, hero.bottom() + gap, w - 30, available - hero_h);

        let text_h = (hero_h * 34 / 100).clamp(84, 142).min(hero_h - 10);
        let inset = ((hero_h - text_h) / 2).min((hero_h / 11).clamp(5, 32));
        let text = Rect::new(26, hero.y + inset, (hero.w - 24).min(342), text_h);
        let x = text.x + 10;
        let width = text.w - 20;
        let (eyebrow, name) = if text_h < 90 {
            let y = text.y + 3;
            (Rect::new(x, y, 158, 17), Rect::new(x + 166, y, width - 166, 17))
        } else {
            let eyebrow = Rect::new(x, text.y + 6, width, 20);
            let name = Rect::new(x, eyebrow.bottom(), width, (text_h / 5).clamp(24, 40));
            (eyebrow, name)
        };
        let clock_label = Rect::new(x, name.bottom(), width - 140, 15);
        let clock_y = clock_label.bottom() + 2;
        let clock = Rect::new(x, clock_y, clock_label.w, (text.bottom() - clock_y - 4).min(49));
        let totals_y = clock_label.y + (clock.bottom() - clock_label.y - 32) / 2;
        let hero_total = Rect::new(clock.right() + 12, totals_y, 128, 16);
        let hero_hltb = Rect::new(hero_total.x, hero_total.bottom(), hero_total.w, 16);

        let bottom = hero.bottom() - 14;
        let room = bottom - text.bottom() - 8;
        let weekly = (room >= WEEK_H && hero.w >= 28 + WEEK_W)
            .then(|| Rect::new(hero.right() - 14 - WEEK_W, bottom - WEEK_H, WEEK_W, WEEK_H));

        Self { header, title, version, badge, hero, text, eyebrow, name, clock_label, clock, hero_total, hero_hltb,
            weekly, list, buttons, status }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(parent: Rect, children: &[Rect]) {
        for (i, a) in children.iter().enumerate() {
            assert!(a.w > 0 && a.h > 0 && a.x >= parent.x && a.y >= parent.y
                && a.right() <= parent.right() && a.bottom() <= parent.bottom(), "{a:?} in {parent:?}");
            for b in &children[..i] {
                assert!(a.right() <= b.x || b.right() <= a.x || a.bottom() <= b.y
                    || b.bottom() <= a.y, "{a:?} overlaps {b:?}");
            }
        }
    }

    fn verify(w: i32, h: i32) -> Layout {
        let l = Layout::new(w, h);
        let mut outer = vec![l.header, l.hero, l.list, l.status];
        outer.extend(l.buttons);
        check(Rect::new(0, 0, w, h), &outer);
        check(l.header, &[l.title, l.version, l.badge]);
        let mut panels = vec![l.text];
        panels.extend(l.weekly);
        check(l.hero, &panels);
        check(l.text, &[l.eyebrow, l.name, l.clock_label, l.clock, l.hero_total, l.hero_hltb]);
        assert!(l.list.h >= ROW_H * 2);
        l
    }

    #[test]
    fn default_geometry() {
        let l = verify(CLIENT_W, CLIENT_H);
        assert_eq!(l.hero, Rect::new(14, 46, 732, 366));
        assert!(l.weekly.is_some());
        assert_eq!(l.buttons[0].y, l.buttons[6].y);
    }

    #[test]
    fn minimum_and_wrapping_boundaries() {
        for w in [MIN_W, CLIENT_W, 1024] {
            for h in MIN_H..=CLIENT_H {
                verify(w, h);
            }
        }
        for w in MIN_W..=950 {
            for h in [MIN_H, 439, 440, 560, 720] {
                verify(w, h);
            }
        }
    }

    #[test]
    fn wide_window_crops_hero_and_keeps_rows() {
        let l = verify(1920, 700);
        assert_eq!(l.list.h, ROW_H * 2);
        assert_eq!(l.buttons[0].y, l.buttons[8].y);
    }

    #[test]
    fn weekly_card_needs_room() {
        let weekly = |w, h| verify(w, h).weekly.is_some();
        assert!(weekly(760, 650));
        assert!(weekly(760, 500));
        assert!(!weekly(760, 480));
        assert!(weekly(480, 800));
        assert!(!weekly(400, 800));
        let l = verify(760, 650);
        let chart = l.weekly.unwrap();
        for i in 0..7 {
            assert_eq!(l.weekly_day_at(week_column_center(chart, i), chart.bottom() - 10), Some(i));
        }
        assert_eq!(l.weekly_day_at(chart.x + 19, chart.y + 5), None);
        assert_eq!(l.weekly_day_at(chart.x - 1, chart.bottom() - 10), None);
    }
}
