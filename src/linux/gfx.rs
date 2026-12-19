use super::{State, Action, BUTTONS};
use crate::{layout::*, model::{self, Game}};
use cairo::Context;
use gtk4::{pango, prelude::*, gdk_pixbuf::{Pixbuf, InterpType}};
use std::{
    collections::HashMap, io::Cursor, path::Path, f64::consts::FRAC_PI_2,
};

#[link(name="pangocairo-1.0")]
unsafe extern "C" {
    fn pango_cairo_create_layout(cr: *mut cairo::ffi::cairo_t) -> *mut pango::ffi::PangoLayout;
    fn pango_cairo_show_layout(cr: *mut cairo::ffi::cairo_t,
        layout: *mut pango::ffi::PangoLayout);
}
pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

pub const CREAM: u32 = rgb(0xF4, 0xEB, 0xDD);
pub const SURFACE: u32 = rgb(0xFA, 0xF4, 0xEA);
pub const SURFACE_DOWN: u32 = rgb(0xEA, 0xDB, 0xC6);
pub const DIVIDER: u32 = rgb(0xD8, 0xC8, 0xB2);
pub const NAVY: u32 = rgb(0x17, 0x1E, 0x35);
pub const INK: u32 = rgb(0x1B, 0x20, 0x38);
pub const MUTED: u32 = rgb(0x5B, 0x5E, 0x73);
pub const ORANGE: u32 = rgb(0xF0, 0x7A, 0x45);
pub const ORANGE_DOWN: u32 = rgb(0xD4, 0x62, 0x32);
pub const PEACH: u32 = rgb(0xF7, 0xBC, 0x90);
pub const MINT: u32 = rgb(0x7E, 0xE8, 0xB0);
pub const SEG_OFF: u32 = rgb(0x22, 0x2A, 0x48);
pub const PILL_LINKED_BG: u32 = rgb(0xA7, 0xE8, 0xB8);
pub const PILL_LINKED_BORDER: u32 = rgb(0x69, 0xBA, 0x80);
pub const PILL_PENDING_BG: u32 = rgb(0xF7, 0xD8, 0x8B);
pub const PILL_PENDING_BORDER: u32 = rgb(0xC9, 0x9F, 0x43);
pub const DOT_GREEN: u32 = rgb(0x4C, 0xC9, 0x64);
pub const WHITE: u32 = rgb(0xFF, 0xFF, 0xFF);
pub fn decode(bytes: Vec<u8>, size: i32, upscale: bool) -> Option<Pixbuf> {
    let img = if bytes.starts_with(b"\x89PNG") {
        model::validate_png(&bytes).ok()?;
        let surface = cairo::ImageSurface::create_from_png(&mut Cursor::new(bytes)).ok()?;
        let mut rgba = Vec::new();
        let alpha = surface.format() == cairo::Format::ARgb32;
        surface.with_data(|data| {
            for pixel in data.chunks_exact(4) {
                let [a, r, g, b] = u32::from_ne_bytes(pixel.try_into().unwrap()).to_be_bytes();
                let a = if alpha { a } else { 255 };
                let channel = |c: u8| ((u32::from(c) * 255) / u32::from(a.max(1))).min(255) as u8;
                rgba.extend_from_slice(&[channel(r), channel(g), channel(b), a]);
            }
        }).ok()?;
        Pixbuf::from_mut_slice(rgba, gtk4::gdk_pixbuf::Colorspace::Rgb,
            true, 8, surface.width(), surface.height(), surface.width() * 4)
    } else { Pixbuf::from_read(Cursor::new(bytes)).ok()? };
    let (w, h) = (img.width(), img.height());
    let side = w.max(h);
    if side <= size && !upscale { return Some(img) }
    img.scale_simple((w * size / side).max(1), (h * size / side).max(1),
        if side <= 64 { InterpType::Nearest } else { InterpType::Bilinear })
}

#[derive(Default)]
pub struct Images {
    hero: Option<cairo::ImageSurface>,
    covers: HashMap<String, Option<Pixbuf>>,
}

fn cover(dir: &Path, g: &Game) -> Option<Pixbuf> {
    let custom = g.custom_icon.as_deref().filter(|s| model::is_safe_icon_filename(s)).map(|s|
        dir.join("icons").join(s));
    let hltb = g.hltb.as_ref().filter(|l| l.game_id !=
        0).map(|l| dir.join(format!("covers/{}.png",l.game_id)));
    custom.into_iter().chain(hltb).find_map(|p| decode(std::fs::read(p).ok()?, 48, true)).or_else(||
        g.locations().filter(|p| p.starts_with('/')).find_map(|p| decode(super::icons::executable(p)?, 48, true)))
}

pub fn r(x: i32, y: i32, w: i32, h: i32) -> Rect { Rect { x, y, w, h } }

fn inset(a: Rect, n: i32) -> Rect {
    r(a.x + n, a.y + n, a.w - 2 * n, a.h - 2 * n)
}

pub fn hit(a: Rect, x: i32, y: i32) -> bool {
    x >= a.x && y >= a.y && x < a.right() && y < a.bottom()
}

struct Paint<'a>(&'a Context);
impl Paint<'_> {
    fn color(&self, c: u32, alpha: u8) {
        let byte = |n: u32| f64::from((c >> n) & 255) / 255.;
        self.0.set_source_rgba(byte(0), byte(8), byte(16), f64::from(alpha) / 255.);
    }

    fn fill(&self, a: Rect, c: u32) {
        self.color(c, 255);
        self.0.rectangle(a.x.into(), a.y.into(), a.w.into(), a.h.into());
        let _ = self.0.fill();
    }

    fn panel(&self, a: Rect, radius: i32, bg: Option<(u32, u8)>, line: u32, width: i32) {
        let cr = self.0;
        let gap = f64::from(width) / 2.;
        let rad = (f64::from(radius) - gap).max(0.);
        let (x, y, right, bottom) = (f64::from(a.x) + gap, f64::from(a.y) + gap,
            f64::from(a.right()) - gap, f64::from(a.bottom()) - gap);
        if rad > 0. {
            cr.new_sub_path();
            for (i, (cx, cy)) in [(right - rad, y + rad), (right - rad, bottom - rad),
                (x + rad, bottom - rad), (x + rad, y + rad)].into_iter().enumerate() {
                cr.arc(cx, cy, rad, (i as f64 - 1.) * FRAC_PI_2, i as f64 * FRAC_PI_2);
            }
            cr.close_path();
        } else { cr.rectangle(x, y, right - x, bottom - y) }
        if let Some((color, alpha)) = bg {
            self.color(color, alpha);
            let _ = cr.fill_preserve();
        }
        if width > 0 {
            self.color(line, 255);
            cr.set_line_width(width.into());
            let _ = cr.stroke();
        } else { cr.new_path() }
    }

    fn dot(&self, x: i32, y: i32, size: i32, color: u32) {
        self.panel(r(x, y, size, size), size / 2, Some((color, 255)), INK, 1)
    }
    // Negative sizes denote regular weight. Positions are always in logical GTK pixels.
    fn label(&self, a: Rect, text: &str, size: i32, color: u32, align: pango::Alignment, mono: bool) {
        if a.w <= 0 || a.h <= 0 { return }
        let layout: pango::Layout = unsafe {
            gtk4::glib::translate::from_glib_full(pango_cairo_create_layout(self.0.to_raw_none()))
        };
        layout.set_text(&text.replace('\0', ""));
        let mut font = pango::FontDescription::new();
        font.set_family(if mono { "Monospace" } else { "Sans" });
        font.set_weight(if size > 0 {
            pango::Weight::Bold
        } else { pango::Weight::Normal });
        font.set_absolute_size(f64::from(size.abs() * pango::SCALE));
        layout.set_font_description(Some(&font));
        layout.set_ellipsize(pango::EllipsizeMode::End);
        layout.set_single_paragraph_mode(true);
        layout.set_width(a.w * pango::SCALE);
        layout.set_alignment(align);
        self.color(color, 255);
        self.0.move_to(a.x.into(), (a.y + (a.h - layout.pixel_size().1) / 2).into());
        // Both objects remain alive for the duration of the synchronous draw.
        unsafe {
            pango_cairo_show_layout(self.0.to_raw_none(), layout.as_ptr())
        }
    }

    fn left(&self, a: Rect, text: &str, size: i32, c: u32) {
        self.label(a, text, size, c, pango::Alignment::Left, false)
    }

    fn center(&self, a: Rect, text: &str, size: i32, c: u32) {
        self.label(a, text, size, c, pango::Alignment::Center, false)
    }

    fn pixels(&self, x: i32, y: i32, parts: &[(i32, i32, i32, i32, u32)]) {
        for &(dx, dy, w, h, c) in parts {
            self.fill(r(x + dx, y + dy, w, h), c)
        }
    }

    fn hero(&self, l: &Layout, s: &State, img: Option<&cairo::ImageSurface>, counting: bool) {
        let a = l.hero;
        let cr = self.0;
        self.fill(a, NAVY);
        if let Some(img) = img {
            let _ = cr.save();
            cr.rectangle(a.x.into(), a.y.into(), a.w.into(), a.h.into());
            cr.clip();
            let crop = ((img.width() * a.h + a.w / 2) / a.w).clamp(1, img.height());
            cr.translate(a.x.into(), a.y.into());
            cr.scale(a.w as f64 / img.width() as f64, a.h as f64 / crop as f64);
            let _ = cr.set_source_surface(img, 0., -f64::from((img.height() - crop) / 2));
            cr.source().set_filter(cairo::Filter::Nearest);
            let _ = cr.paint();
            let _ = cr.restore();
        }
        self.panel(inset(a, 3), 0, None, ORANGE, 2);
        for x in [a.x + 3, a.right() - 9] {
            for y in [a.y + 3, a.bottom() - 9] {
                self.pixels(x, y, &[(0, 0, 6, 6, NAVY), (2, 2, 2, 2, ORANGE)]);
            }
        }
        self.panel(l.text, 10, Some((NAVY, 150)), 0, 0);
        let selected = s.selected();
        let game = selected.filter(|g| g.running).or_else(||
            s.store.games.iter().find(|g| g.running)).or(selected);
        let eyebrow = if counting {
            "Oynanıyor"
        } else if game.is_some() { "Seçili oyun" } else { "Oyun yok" };
        self.left(l.eyebrow, s.status().unwrap_or(eyebrow), 13, if counting { MINT } else { PEACH });
        self.left(l.name, game.map_or("Henüz oyun seçilmedi", Game::name),
            if l.name.h < 30 { 16 } else { 24 }, CREAM);
        let session = game.is_some_and(|g| g.running || g.session_ms > 0);
        self.left(l.clock_label, if session { "Bu oturum" } else { "Toplam" },
            12, PEACH);
        let time = game.map_or(0, |g| if session { g.session_ms } else { g.played_ms });
        self.clock(l.clock, &model::format_ms(time));
        if let Some(g) = game {
            self.left(l.hero_total, &format!("Toplam: {}",model::format_ms(g.played_ms)), -13, CREAM);
            if let Some(link) = &g.hltb {
                self.left(l.hero_hltb, &format!("HLTB: {}",model::format_hms(link.target(g.played_ms))),
                    -13, CREAM);
            }
        }
        if let Some(card) = l.weekly {
            self.panel(card, 10, Some((SURFACE, 200)), NAVY, 2);
            let days = model::last_7_days(super::today());
            let totals = model::weekly_totals(&s.store.games, &days);
            let day = s.hover.or(s.pinned);
            let caption = match day {
                Some(i) => format!("{}: {}",days[i].short_label(),model::format_hours_minutes(totals[i])),
                None =>
                    format!("Bu hafta: {}",model::format_hours_minutes(totals.into_iter().fold(0,u64::saturating_add))),
            };
            self.left(r(card.x + 10, card.y + 3, 190, 18), &caption, 13, INK);
            let peak = totals.into_iter().max().unwrap_or(1).max(1);
            for (i, ms) in totals.into_iter().enumerate() {
                let x = week_column_center(card, i);
                let h = if ms == 0 {
                    3
                } else {
                    (u128::from(ms) * 26 / u128::from(peak)).max(5) as i32
                };
                let bar = r(x - 9, card.y + 50 - h, 18, h);
                let radius = (h / 2).min(5);
                self.panel(bar, radius,
                    Some((if i == 6 { ORANGE } else { MINT }, 255)), NAVY, 1);
                if day == Some(i) {
                    self.panel(inset(bar, -2), radius + 2, None, INK, 2)
                }
                self.center(r(x - 14, card.y + 51, 28, 16), days[i].weekday(), -12, INK);
            }
        }
    }

    fn clock(&self, a: Rect, text: &str) {
        let digits = text.len() as i32 - 2;
        let gap = if digits > 10 { 2 } else { 6 };
        let h = a.h;
        let w = ((a.w - 20 - (digits + 1) * gap) /
            digits).clamp(5, (h * 2 / 3).clamp(8, 34));
        let t = (w / 5).clamp(2, 7);
        let (mut x, y) = (a.x, a.y);
        for ch in text.bytes() {
            if ch == b':' {
                let dot = t.max(5);
                for cy in [h / 3, 2 * h / 3] {
                    self.fill(r(x + (10 - dot) / 2, y + cy - dot / 2, dot, dot), MINT)
                }
                x += 10 + gap;
                continue
            }
            let mask = model::seven_segment_mask(ch);
            let half = h / 2;
            let ht = t / 2;
            let pad = 2;
            let segment = |bit: u8, points: &[(i32, i32)]| {
                self.color(if mask & (1 << bit) != 0 {
                    MINT
                } else { SEG_OFF }, 255);
                for &(px, py) in points {
                    self.0.line_to((x + px).into(), (y + py).into())
                }
                self.0.close_path();
                let _ = self.0.fill();
            };
            for (bit, v, d) in [(0, 0, t), (3, h, -t)] {
                segment(bit, &[(pad, v), (w - pad, v), (w - t - pad, v + d), (t + pad, v + d)]);
            }
            for (top, bot, u, d) in [(1, 2, w, -t), (5, 4, 0, t)] {
                segment(top, &[(u, pad), (u, half - pad), (u + d, half - ht - pad), (u + d, t + pad)]);
                segment(bot, &[(u, half + pad), (u, h - pad), (u + d, h - t - pad),
                    (u + d, half + ht + pad)]);
            }
            segment(6, &[(pad, half), (pad + t, half - ht), (w - t - pad, half - ht),
                (w - pad, half), (w - t - pad, half + ht), (pad + t, half + ht)]);
            x += w + gap;
        }
    }

    fn list(&self, a: Rect, s: &State, images: &mut Images) {
        self.panel(inset(a, -1), 0, None, DIVIDER, 1);
        if s.store.games.is_empty() {
            self.fill(a, SURFACE);
            for (i, msg) in ["Henüz oyun eklenmedi.",
                "+ Oyun ekle ile çalıştırılabilir dosyayı seç."].iter().enumerate() {
                self.center(r(a.x, a.y + a.h / 2 - 32 + i as i32 * 24, a.w, 24), msg, 14, MUTED)
            }
            return
        }
        let cr = self.0;
        let _ = cr.save();
        cr.rectangle(a.x.into(), a.y.into(), a.w.into(), a.h.into());
        cr.clip();
        let scroll = s.store.games.len() as i32 * ROW_H > a.h;
        let width = a.w - if scroll { 10 } else { 0 };
        let x = a.x;
        for (i, g) in s.store.games.iter().enumerate().skip(s.first).take((a.h / ROW_H + 1) as usize) {
            let y = a.y + (i - s.first) as i32 * ROW_H;
            if i == s.index {
                self.pixels(x, y, &[(0, 0, width, ROW_H, PEACH), (0, 0, 4, ROW_H, ORANGE)])
            }
            self.fill(r(x, y + ROW_H - 1, width, 1), DIVIDER);
            let thumb = images.covers.entry(g.exe.clone()).or_insert_with(|| cover(s.storage.assets(), g));
            if let Some(img) = thumb {
                cr.set_source_pixbuf(img, (x + 14 + (48 - img.width()) / 2).into(),
                    (y + (ROW_H - img.height()) / 2).into());
                let _ = cr.paint();
            } else {
                self.panel(r(x + 14, y + 6, 48, 48), 0, Some((NAVY, 255)), INK, 2);
                self.panel(r(x + 18, y + 10, 40, 40), 0, None, ORANGE, 1);
                self.pixels(x + 14, y + 6, &[(12, 18, 24, 12, CREAM), (16, 21, 2, 6, NAVY),
                    (14, 23, 6, 2, NAVY), (28, 21, 3, 3, ORANGE), (31, 24, 3, 3, MINT)]);
            }
            let mut left = x + 76;
            if g.running { self.dot(left, y + 25, 10, DOT_GREEN); left += 16 }
            let right = x + width - 14 - if width >= 480 { 144 } else { 0 };
            self.left(r(left, y + 6, right - 137 - left, 48), g.name(), 16, INK);
            self.label(r(right - 127, y + 6, 127, if g.hltb.is_some() { 25 } else { 48 }),
                &model::format_ms(g.played_ms), -16, INK, pango::Alignment::Right, true);
            if let Some(link) = &g.hltb {
                self.label(r(right - 127, y + 31, 127, 23),
                    &format!("HLTB {}",model::format_hms(link.target(g.played_ms))),
                    -13, INK, pango::Alignment::Right, false);
            }
            if width >= 480 {
                let (bg, line, msg) = match &g.hltb {
                    Some(link) if link.needs_sync(g.played_ms) => (PILL_PENDING_BG, PILL_PENDING_BORDER,
                        "Gönderim bekliyor"),
                    Some(_) => (PILL_LINKED_BG, PILL_LINKED_BORDER, "HLTB bağlı"),
                    None => (SURFACE, INK, "HLTB bağla"),
                };
                let pill = r(right + 12, y + 16, 132, 28);
                self.panel(pill, 0, Some((bg, 255)), line, 1);
                self.center(pill, msg, 12, INK);
            }
        }
        if scroll {
            let len = s.store.games.len() as i32;
            let h = (a.h * (a.h / ROW_H) / len).max(12);
            self.fill(r(a.right() - 8, a.y + (a.h - h) * s.first as i32 / (len - a.h / ROW_H), 6, h), MUTED)
        }
        let _ = cr.restore();
    }

    fn buttons(&self, l: &Layout, s: &State) {
        for (i, ((action, label), a)) in BUTTONS.iter().zip(l.buttons).enumerate() {
            let primary = *action == Action::Add;
            let down = s.pressed == Some(i);
            let enabled = s.enabled(*action);
            let (bg, fg, line) = if !enabled {
                (CREAM, DIVIDER, DIVIDER)
            } else if primary {
                (if down { ORANGE_DOWN } else { ORANGE }, WHITE, INK)
            } else {
                (if down { SURFACE_DOWN } else { SURFACE }, INK, INK)
            };
            if enabled && !down {
                self.fill(r(a.x + 2, a.y + 2, a.w - 2, a.h - 2), INK)
            }
            let d = i32::from(down);
            let face = r(a.x + d, a.y + d, a.w - 2, a.h - 2);
            self.panel(face, 0, Some((bg, 255)), line, 2);
            if s.focus == Some(i) && enabled {
                self.panel(inset(face, 3), 0, None, if primary { WHITE } else { ORANGE }, 1)
            }
            let text = if *action == Action::Pause && s.paused {
                "Devam"
            } else { label };
            self.center(face, text, if text.len() > 13 { 12 } else { 13 },
                fg);
        }
    }
}

pub fn draw(cr: &Context, w: i32, h: i32, s: &State, images: &mut Images) {
    let p = Paint(cr);
    let l = Layout::new(w, h);
    p.fill(r(0, 0, w, h), CREAM);
    p.pixels(l.header.x, l.header.y + 10, &[(7, 0, 6, 2, INK), (9, 2, 2, 2, INK), (3, 4, 14, 16, INK),
        (5, 6, 10, 12, ORANGE), (6, 7, 8, 10, CREAM), (9, 9, 2, 4, INK), (9, 12, 4, 2, INK)]);
    p.left(l.title, "Oyun Saat", 19, INK);
    p.label(l.version, concat!("v",env!("APP_VERSION")), 12, MUTED, pango::Alignment::Left, true);
    let counting = s.running() && s.status().is_none();
    let b = l.badge;
    p.dot(b.x, b.y + 7, 10, if s.status().is_some() { ORANGE } else { DOT_GREEN });
    p.left(r(b.x + 16, b.y, b.w - 16, b.h), if counting {
        "Oyun kaydediliyor"
    } else if s.status().is_some() {
        "Süre sayılmıyor"
    } else { "Takip açık" }, -13, INK);
    if images.hero.is_none() {
        images.hero =
            cairo::ImageSurface::create_from_png(&mut &include_bytes!("../../assets/hero-bg.png")[..]).ok();
    }
    p.hero(&l, s, images.hero.as_ref(), counting);
    p.list(l.list, s, images);
    p.buttons(&l, s);
    let a = l.status;
    p.dot(a.x + 2, a.y + 9, 8, if counting { DOT_GREEN } else { ORANGE });
    p.left(r(a.x + 18, a.y, a.w - 18, a.h), &s.activity(), -13, INK);
}
