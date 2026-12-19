use super::{wide, wide_path, ADD};
use crate::model::{self, Game};
use std::collections::HashMap;
use std::ffi::c_void;
use std::fs;
use std::mem::{size_of, zeroed};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use windows_sys::core::GUID;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{
        Gdi::*,
        GdiPlus::{
            GdipCreateBitmapFromScan0, GdipCreateBitmapFromStream, GdipCreateHBITMAPFromBitmap,
            GdipDeleteGraphics, GdipDisposeImage, GdipDrawImageRectI, GdipGetImageEncoders,
            GdipGetImageEncodersSize, GdipGetImageGraphicsContext, GdipGetImageHeight,
            GdipGetImageWidth, GdipSetInterpolationMode, GdipSetPixelOffsetMode,
            GdipSaveImageToFile, GdiplusShutdown, GdiplusStartup, GdiplusStartupInput, GpBitmap,
            GpGraphics, GpImage, ImageCodecInfo, InterpolationModeHighQualityBicubic,
            InterpolationModeNearestNeighbor, PixelFormatAlpha, PixelFormatCanonical,
            PixelFormatGDI, PixelFormatPAlpha, PixelOffsetModeHalf,
        },
    },
    Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH},
    UI::{
        Controls::{
            DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_GRAYED, ODS_SELECTED,
        },
        Shell::{ExtractIconExW, SHCreateMemStream, SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON},
        WindowsAndMessaging::{DestroyIcon, DrawIconEx, PrivateExtractIconsW, DI_NORMAL, HICON},
    },
};

const HERO_PNG: &[u8] = include_bytes!("../../assets/hero-bg.png");

const PIXEL_FORMAT_32BPP_ARGB: i32 =
    (10 | (32 << 8) | PixelFormatAlpha | PixelFormatGDI | PixelFormatCanonical) as i32;
const PIXEL_FORMAT_32BPP_PARGB: i32 =
    (11 | (32 << 8) | PixelFormatAlpha | PixelFormatPAlpha | PixelFormatGDI) as i32;

mod layout;
pub use layout::*;

pub const THUMB_BOX: i32 = 48;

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

static GDIPLUS: Mutex<(usize, usize)> = Mutex::new((0, 0));

/// Reference-counted GDI+ initialization guard, keeping GDI+ unloaded when hidden to tray.
pub struct GdiPlusSession;

impl GdiPlusSession {
    pub fn acquire() -> Option<Self> {
        let mut guard = GDIPLUS.lock().ok()?;
        if guard.0 == 0 {
            let input = GdiplusStartupInput {
                GdiplusVersion: 1,
                ..Default::default()
            };
            let mut token = 0_usize;
            if unsafe { GdiplusStartup(&mut token, &input, null_mut()) } != 0 {
                return None;
            }
            guard.1 = token;
        }
        guard.0 += 1;
        Some(Self)
    }
}

impl Drop for GdiPlusSession {
    fn drop(&mut self) {
        if let Ok(mut guard) = GDIPLUS.lock() {
            if guard.0 > 0 {
                guard.0 -= 1;
                if guard.0 == 0 && guard.1 != 0 {
                    let token = guard.1;
                    guard.1 = 0;
                    unsafe { GdiplusShutdown(token); }
                }
            }
        }
    }
}

unsafe fn release_com(object: *mut c_void) {
    if !object.is_null() {
        let vtable = unsafe { *object.cast::<*const *const c_void>() };
        let release: unsafe extern "system" fn(*mut c_void) -> u32 =
            unsafe { std::mem::transmute_copy(&*vtable.add(2)) };
        unsafe { release(object); }
    }
}

struct StreamImage {
    bitmap: *mut GpBitmap,
    stream: *mut c_void,
}

impl StreamImage {
    fn open(bytes: &[u8]) -> Option<Self> {
        let len = u32::try_from(bytes.len()).ok()?;
        if len == 0 {
            return None;
        }
        let stream = unsafe { SHCreateMemStream(bytes.as_ptr(), len) };
        if stream.is_null() {
            return None;
        }
        let mut bitmap = null_mut();
        if unsafe { GdipCreateBitmapFromStream(stream, &mut bitmap) } != 0 || bitmap.is_null() {
            unsafe { release_com(stream); }
            return None;
        }
        Some(Self { bitmap, stream })
    }

    fn size(&self) -> Option<(u32, u32)> {
        let (mut w, mut h) = (0_u32, 0_u32);
        unsafe {
            if GdipGetImageWidth(self.bitmap.cast(), &mut w) != 0
                || GdipGetImageHeight(self.bitmap.cast(), &mut h) != 0
            {
                return None;
            }
        }
        (w > 0 && h > 0).then_some((w, h))
    }
}

impl Drop for StreamImage {
    fn drop(&mut self) {
        // Dispose the GDI+ image before releasing the backing IStream.
        unsafe {
            GdipDisposeImage(self.bitmap.cast());
            release_com(self.stream);
        }
    }
}

fn fit_rect(src_w: u32, src_h: u32, box_size: i32) -> (i32, i32, i32, i32) {
    let sw = src_w.max(1) as i64;
    let sh = src_h.max(1) as i64;
    let bs = i64::from(box_size);
    let (dw, dh) = if sw * bs >= sh * bs {
        let w = bs;
        let h = ((sh * bs) / sw).max(1);
        (w as i32, h as i32)
    } else {
        let h = bs;
        let w = ((sw * bs) / sh).max(1);
        (w as i32, h as i32)
    };
    let dx = (box_size - dw) / 2;
    let dy = (box_size - dh) / 2;
    (dx, dy, dw, dh)
}

fn decode_opaque_hbitmap(bytes: &[u8], bg_argb: u32) -> Option<(HBITMAP, i32, i32)> {
    let image = StreamImage::open(bytes)?;
    let (w, h) = image.size()?;
    let mut hbm = null_mut();
    if unsafe { GdipCreateHBITMAPFromBitmap(image.bitmap, &mut hbm, bg_argb) } != 0 || hbm.is_null()
    {
        return None;
    }
    Some((hbm, w as i32, h as i32))
}

fn decode_thumbnail_pargb(bytes: &[u8], box_size: i32) -> Option<HBITMAP> {
    let image = StreamImage::open(bytes)?;
    let (src_w, src_h) = image.size()?;
    let mut info: BITMAPINFO = unsafe { zeroed() };
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = box_size;
    info.bmiHeader.biHeight = -box_size;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;

    let mut bits = null_mut();
    let hbm = unsafe { CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
    if hbm.is_null() || bits.is_null() {
        if !hbm.is_null() {
            unsafe { DeleteObject(hbm); }
        }
        return None;
    }
    let byte_len = (box_size as usize) * (box_size as usize) * 4;
    unsafe { std::ptr::write_bytes(bits.cast::<u8>(), 0, byte_len); }

    let mut dst_bmp = null_mut();
    if unsafe {
        GdipCreateBitmapFromScan0(
            box_size,
            box_size,
            box_size * 4,
            PIXEL_FORMAT_32BPP_PARGB,
            bits.cast(),
            &mut dst_bmp,
        )
    } != 0
        || dst_bmp.is_null()
    {
        unsafe { DeleteObject(hbm); }
        return None;
    }

    let mut graphics: *mut GpGraphics = null_mut();
    let ok = unsafe {
        if GdipGetImageGraphicsContext(dst_bmp.cast(), &mut graphics) == 0 && !graphics.is_null() {
            let (mode, offset) = if src_w <= 64 && src_h <= 64 {
                (InterpolationModeNearestNeighbor, PixelOffsetModeHalf)
            } else {
                (InterpolationModeHighQualityBicubic, PixelOffsetModeHalf)
            };
            GdipSetInterpolationMode(graphics, mode);
            GdipSetPixelOffsetMode(graphics, offset);
            let (dx, dy, dw, dh) = fit_rect(src_w, src_h, box_size);
            let status = GdipDrawImageRectI(graphics, image.bitmap.cast::<GpImage>(), dx, dy, dw, dh);
            GdipDeleteGraphics(graphics);
            status == 0
        } else {
            false
        }
    };
    unsafe { GdipDisposeImage(dst_bmp.cast()); }
    if ok {
        Some(hbm)
    } else {
        unsafe { DeleteObject(hbm); }
        None
    }
}

/// Verify that GDI+ can decode `bytes` into a non-empty image.
pub fn validate_png_with_gdiplus(bytes: &[u8]) -> bool {
    let Some(_gdip) = GdiPlusSession::acquire() else {
        return false;
    };
    StreamImage::open(bytes).and_then(|img| img.size()).is_some()
}

fn png_encoder_clsid() -> Option<GUID> {
    let (mut count, mut size) = (0_u32, 0_u32);
    if unsafe { GdipGetImageEncodersSize(&mut count, &mut size) } != 0
        || count == 0
        || size < size_of::<ImageCodecInfo>() as u32
    {
        return None;
    }
    let words = (size as usize).div_ceil(size_of::<u64>());
    let mut storage = vec![0_u64; words];
    let ptr = storage.as_mut_ptr().cast::<ImageCodecInfo>();
    if unsafe { GdipGetImageEncoders(count, size, ptr) } != 0 {
        return None;
    }
    let codecs = unsafe { std::slice::from_raw_parts(ptr, count as usize) };
    let target = wide("image/png");
    for codec in codecs {
        if !codec.MimeType.is_null() {
            let matches = (0..target.len())
                .all(|i| unsafe { *codec.MimeType.add(i) } == target[i]);
            if matches {
                return Some(codec.Clsid);
            }
        }
    }
    None
}

/// Decode an image downloaded from HLTB, downscale to <= 96px max side, and save as PNG.
pub fn save_cover_thumbnail(bytes: &[u8], dest_path: &Path) -> Result<(), String> {
    let _gdip = GdiPlusSession::acquire().ok_or("GDI+ başlatılamadı.")?;
    let image = StreamImage::open(bytes).ok_or("Kapak görseli çözülemedi.")?;
    let (src_w, src_h) = image.size().ok_or("Kapak görseli boyutları okunamadı.")?;
    let max_side = src_w.max(src_h).min(96);
    let (_, _, tw, th) = fit_rect(src_w, src_h, max_side as i32);

    let mut buffer = vec![0_u8; (tw as usize) * (th as usize) * 4];
    let mut dst_bmp = null_mut();
    if unsafe {
        GdipCreateBitmapFromScan0(
            tw,
            th,
            tw * 4,
            PIXEL_FORMAT_32BPP_ARGB,
            buffer.as_mut_ptr(),
            &mut dst_bmp,
        )
    } != 0
        || dst_bmp.is_null()
    {
        return Err("Küçük kapak oluşturulamadı.".into());
    }

    let mut graphics = null_mut();
    let drawn = unsafe {
        if GdipGetImageGraphicsContext(dst_bmp.cast(), &mut graphics) == 0 && !graphics.is_null() {
            GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);
            GdipSetPixelOffsetMode(graphics, PixelOffsetModeHalf);
            let status = GdipDrawImageRectI(graphics, image.bitmap.cast::<GpImage>(), 0, 0, tw, th);
            GdipDeleteGraphics(graphics);
            status == 0
        } else {
            false
        }
    };
    if !drawn {
        unsafe { GdipDisposeImage(dst_bmp.cast()); }
        return Err("Kapak görseli ölçeklenemedi.".into());
    }

    let clsid = match png_encoder_clsid() {
        Some(clsid) => clsid,
        None => {
            unsafe { GdipDisposeImage(dst_bmp.cast()); }
            return Err("PNG kodlayıcı bulunamadı.".into());
        }
    };
    if let Some(parent) = dest_path.parent().filter(|p| !p.is_dir()) {
        fs::create_dir(parent).map_err(|e| format!("Kapak klasörü oluşturulamadı: {e}"))?;
    }
    let tmp = dest_path.with_extension("png.tmp");
    let saved = unsafe {
        GdipSaveImageToFile(dst_bmp.cast(), wide_path(&tmp).as_ptr(), &clsid, null())
    };
    unsafe { GdipDisposeImage(dst_bmp.cast()); }
    if saved != 0 {
        let _ = fs::remove_file(&tmp);
        return Err("Kapak dosyası kaydedilemedi.".into());
    }
    if unsafe {
        MoveFileExW(
            wide_path(&tmp).as_ptr(),
            wide_path(dest_path).as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        let _ = fs::remove_file(&tmp);
        return Err("Kapak dosyası yerine taşınamadı.".into());
    }
    Ok(())
}

fn extract_exe_icon(exe_path: &str) -> Option<HICON> {
    let wide_exe = wide(exe_path);
    let mut icon: HICON = null_mut();
    let mut icon_id = 0_u32;
    let count = unsafe {
        PrivateExtractIconsW(wide_exe.as_ptr(), 0, 48, 48, &mut icon, &mut icon_id, 1, 0)
    };
    if count > 0 && !icon.is_null() {
        return Some(icon);
    }
    let mut large: HICON = null_mut();
    if unsafe { ExtractIconExW(wide_exe.as_ptr(), 0, &mut large, null_mut(), 1) } > 0
        && !large.is_null()
    {
        return Some(large);
    }
    let mut info: SHFILEINFOW = unsafe { zeroed() };
    if unsafe {
        SHGetFileInfoW(
            wide_exe.as_ptr(),
            0,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        )
    } != 0
        && !info.hIcon.is_null()
    {
        return Some(info.hIcon);
    }
    None
}

pub enum CoverAsset {
    Bitmap(HBITMAP),
    Icon(HICON),
    Fallback,
}

impl Drop for CoverAsset {
    fn drop(&mut self) {
        match *self {
            Self::Bitmap(bmp) if !bmp.is_null() => unsafe {
                DeleteObject(bmp);
            },
            Self::Icon(icon) if !icon.is_null() => unsafe {
                DestroyIcon(icon);
            },
            _ => {}
        }
    }
}

struct BackBuffer {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    w: i32,
    h: i32,
}

impl BackBuffer {
    fn ensure(slot: &mut Option<Self>, ref_dc: HDC, w: i32, h: i32) -> Option<HDC> {
        let w = w.max(1);
        let h = h.max(1);
        let matches = slot.as_ref().is_some_and(|b| b.w == w && b.h == h);
        if !matches {
            *slot = None;
            unsafe {
                let dc = CreateCompatibleDC(ref_dc);
                if dc.is_null() {
                    return None;
                }
                let bmp = CreateCompatibleBitmap(ref_dc, w, h);
                if bmp.is_null() {
                    DeleteDC(dc);
                    return None;
                }
                let old = SelectObject(dc, bmp);
                *slot = Some(Self { dc, bmp, old, w, h });
            }
        }
        slot.as_ref().map(|b| b.dc)
    }
}

impl Drop for BackBuffer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

/// Holds GDI/GDI+ resources only while the main window is visible.
pub struct UiResources {
    _gdip: GdiPlusSession,
    hero_bmp: Option<(HBITMAP, i32, i32)>,
    pub br_cream: HBRUSH,
    font_title: HFONT,
    font_ver: HFONT,
    font_eyebrow: HFONT,
    font_hero_name: HFONT,
    font_row_name: HFONT,
    font_row_time: HFONT,
    font_pill: HFONT,
    font_btn: HFONT,
    font_status: HFONT,
    back_buf: Option<BackBuffer>,
    row_buf: Option<BackBuffer>,
    covers: HashMap<String, CoverAsset>,
    /// Weekly bar shown in detail (hovered or clicked), 0 = six days ago.
    pub week_day: Option<usize>,
}

fn make_font(height: i32, weight: i32, mono: bool) -> HFONT {
    let face = if mono { "Consolas" } else { "Segoe UI" };
    let pitch = if mono { FIXED_PITCH | FF_MODERN } else { DEFAULT_PITCH | FF_DONTCARE };
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            pitch as u32,
            wide(face).as_ptr(),
        )
    }
}

impl UiResources {
    pub fn new() -> Option<Self> {
        let gdip = GdiPlusSession::acquire()?;
        let hero_bmp = decode_opaque_hbitmap(HERO_PNG, 0xFF00_0000 | ((0x17 << 16) | (0x1E << 8) | 0x35));
        Some(Self {
            _gdip: gdip,
            hero_bmp,
            br_cream: unsafe { CreateSolidBrush(CREAM) },
            font_title: make_font(-19, FW_BOLD as i32, false),
            font_ver: make_font(-12, FW_SEMIBOLD as i32, true),
            font_eyebrow: make_font(-13, FW_BOLD as i32, false),
            font_hero_name: make_font(-24, FW_BOLD as i32, false),
            font_row_name: make_font(-16, FW_SEMIBOLD as i32, false),
            font_row_time: make_font(-16, FW_NORMAL as i32, true),
            font_pill: make_font(-12, FW_BOLD as i32, false),
            font_btn: make_font(-13, FW_SEMIBOLD as i32, false),
            font_status: make_font(-13, FW_NORMAL as i32, false),
            back_buf: None,
            row_buf: None,
            covers: HashMap::new(),
            week_day: None,
        })
    }

    pub fn clear_covers(&mut self) {
        self.covers.clear();
    }

    fn cover_for(&mut self, dir: &Path, game: &Game) -> &CoverAsset {
        let custom_key = game
            .custom_icon
            .as_deref()
            .filter(|name| model::is_safe_icon_filename(name))
            .map(|name| format!("icon:{name}"));
        let hltb_key = game
            .hltb
            .as_ref()
            .filter(|link| link.game_id > 0)
            .map(|link| format!("hltb:{}", link.game_id));
        let key = custom_key
            .clone()
            .or_else(|| {
                hltb_key.as_ref().and_then(|k| {
                    let id = game.hltb.as_ref()?.game_id;
                    dir.join("covers").join(format!("{id}.png")).is_file().then(|| k.clone())
                })
            })
            .unwrap_or_else(|| format!("exe:{}", game.exe));

        self.covers
            .entry(key)
            .or_insert_with(|| load_cover_asset(dir, game))
    }

    /// Paint the entire main window (header, navy hero panel, list border/empty card, status line).
    pub fn paint_window(
        &mut self,
        hdc: HDC,
        w: i32,
        h: i32,
        eyebrow: &str,
        hero_game: Option<&Game>,
        any_running: bool,
        tracking_status: Option<&str>,
        games: &[Game],
        today: model::LocalDay,
        activity: &str,
    ) {
        let Some(dc) = BackBuffer::ensure(&mut self.back_buf, hdc, w, h) else {
            return;
        };
        unsafe {
            SetBkMode(dc, TRANSPARENT as i32);
            fill_solid(dc, 0, 0, w, h, CREAM);

            let layout = Layout::new(w, h);
            let label = |r: Rect, font, color, text: &str| {
                draw_text_rect(dc, font, color, text, r.x, r.y, r.right(), r.bottom(),
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
            };
            draw_pixel_stopwatch(dc, layout.header.x, layout.header.y + 10);
            label(layout.title, self.font_title, INK, "Oyun Saat");
            label(layout.version, self.font_ver, MUTED, concat!("v", env!("APP_VERSION")));
            let mut badge = layout.badge;
            let counting = any_running && tracking_status.is_none();
            draw_dot(dc, badge.x, badge.y + 7, 10, if tracking_status.is_some() { ORANGE } else { DOT_GREEN }, INK);
            badge.x += 16;
            badge.w -= 16;
            let badge_label = if counting { "Oyun kaydediliyor" } else if tracking_status.is_some() {
                "Süre sayılmıyor"
            } else { "Takip açık" };
            label(badge, self.font_status, INK, badge_label);

            let hero = layout.hero;
            fill_solid(dc, hero.x, hero.y, hero.w, hero.h, NAVY);
            if let Some((bmp, bw, bh)) = self.hero_bmp {
                let mem = CreateCompatibleDC(dc);
                if !mem.is_null() {
                    let old = SelectObject(mem, bmp);
                    // The panel is always at least as wide as the 2:1 source.
                    let crop_h = ((bw * hero.h + hero.w / 2) / hero.w).clamp(1, bh);
                    SetStretchBltMode(dc, COLORONCOLOR as i32);
                    StretchBlt(dc, hero.x, hero.y, hero.w, hero.h,
                        mem, 0, (bh - crop_h) / 2, bw, crop_h, SRCCOPY);
                    SelectObject(mem, old);
                    DeleteDC(mem);
                }
            }
            draw_notched_hero_frame(dc, hero.x, hero.y, hero.w, hero.h);
            let panel = layout.text;
            alpha_fill_round(dc, panel.x, panel.y, panel.w, panel.h, NAVY, 150, PANEL_RADIUS);
            label(layout.eyebrow, self.font_eyebrow, if counting { MINT } else { PEACH },
                tracking_status.unwrap_or(eyebrow));
            let font = if layout.name.h < 30 { self.font_row_name } else { self.font_hero_name };
            label(layout.name, font, CREAM, hero_game.map_or("Henüz oyun seçilmedi", Game::name));
            let show_session = hero_game.is_some_and(|game| game.running || game.session_ms > 0);
            label(layout.clock_label, self.font_pill, PEACH, if show_session { "Bu oturum" } else { "Toplam" });
            let hero_time = model::format_ms(hero_game.map_or(0, |game| {
                if show_session { game.session_ms } else { game.played_ms }
            }));
            let clock = layout.clock;
            draw_seven_segment_clock(dc, &hero_time, clock.x, clock.y, clock.w, clock.h);
            if let Some(game) = hero_game {
                label(layout.hero_total, self.font_status, CREAM, &format!("Toplam: {}", model::format_ms(game.played_ms)));
                if let Some(link) = &game.hltb {
                    let time = model::format_hms(link.target(game.played_ms));
                    label(layout.hero_hltb, self.font_status, CREAM, &format!("HLTB: {time}"));
                }
            }
            self.draw_stats(dc, &layout, games, today);

            let list = layout.list;
            draw_rect_border(dc, list.x - 1, list.y - 1, list.w + 2, list.h + 2, DIVIDER);
            if games.is_empty() {
                fill_solid(dc, list.x, list.y, list.w, list.h, SURFACE);
                draw_text_rect(dc, self.font_row_name, MUTED,
                    "Henüz oyun eklenmedi.\nAşağıdaki + Oyun ekle düğmesiyle oyunun .exe dosyasını seç.",
                    list.x + 24, list.y + list.h / 2 - 40, list.right() - 24, list.bottom(),
                    DT_CENTER | DT_WORDBREAK | DT_NOPREFIX);
            }

            let mut status = layout.status;
            draw_dot(dc, status.x + 2, status.y + 9, 8, if counting { DOT_GREEN } else { ORANGE }, INK);
            status.x += 18;
            status.w -= 18;
            label(status, self.font_status, INK, activity);

            BitBlt(hdc, 0, 0, w, h, dc, 0, 0, SRCCOPY);
        }
    }

    fn draw_stats(&self, dc: HDC, layout: &Layout, games: &[Game], today: model::LocalDay) {
        let Some(chart) = layout.weekly else { return };
        let left = DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX;
        alpha_fill_round(dc, chart.x, chart.y, chart.w, chart.h, SURFACE, 200, PANEL_RADIUS);
        draw_round_rect(dc, chart.x, chart.y, chart.w, chart.h, PANEL_RADIUS, 2, NAVY, None);
        let y = chart.y;
        let days = model::last_7_days(today);
        let totals = model::weekly_totals(games, &days);
        let week = totals.iter().copied().fold(0, u64::saturating_add);
        let caption = match self.week_day.filter(|&i| i < 7) {
            Some(i) => format!("{}: {}", days[i].short_label(), model::format_hours_minutes(totals[i])),
            None => format!("Bu hafta: {}", model::format_hours_minutes(week)),
        };
        draw_text_rect(dc, self.font_eyebrow, INK, &caption, chart.x + 10, y + 3, chart.right() - 6, y + 21, left);

        let peak = totals.into_iter().max().unwrap_or(0).max(1);
        for (i, ms) in totals.into_iter().enumerate() {
            let center = layout::week_column_center(chart, i);
            let height = if ms == 0 { 3 } else { (u128::from(ms) * 26 / u128::from(peak)).max(5) as i32 };
            let bottom = y + 50;
            let color = if i == 6 { ORANGE } else { MINT };
            let radius = (height / 2).min(BAR_RADIUS);
            draw_round_rect(dc, center - 9, bottom - height, 18, height, radius, 1, NAVY, Some(color));
            if self.week_day == Some(i) {
                draw_round_rect(dc, center - 11, bottom - height - 2, 22, height + 4, radius + 2, 2, INK, None);
            }
            draw_text_rect(dc, self.font_status, INK, days[i].weekday(), center - 14,
                bottom + 1, center + 14, chart.bottom() - 3, DT_CENTER | DT_SINGLELINE | DT_VCENTER);
        }
    }

    /// Paint a single owner-drawn row inside the game listbox.
    pub fn draw_list_item(
        &mut self,
        dis: &DRAWITEMSTRUCT,
        dir: &Path,
        game: &Game,
        selected: bool,
    ) {
        let rc = dis.rcItem;
        let rw = (rc.right - rc.left).max(1);
        let rh = (rc.bottom - rc.top).max(1);
        let Some(dc) = BackBuffer::ensure(&mut self.row_buf, dis.hDC, rw, rh) else {
            return;
        };

        let bg = if selected { PEACH } else { CREAM };
        unsafe {
            SetBkMode(dc, TRANSPARENT as i32);
            fill_solid(dc, 0, 0, rw, rh, bg);
            if selected {
                fill_solid(dc, 0, 0, 4, rh, ORANGE);
            }
            fill_solid(dc, 0, rh - 1, rw, 1, DIVIDER);
        }

        // Cover thumbnail at (14, 6, 48, 48)
        let cover_x = 14;
        let cover_y = (rh - THUMB_BOX) / 2;
        match self.cover_for(dir, game) {
            CoverAsset::Bitmap(bmp) => unsafe {
                let mem = CreateCompatibleDC(dc);
                if !mem.is_null() {
                    let old = SelectObject(mem, *bmp);
                    let blend = BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: 255,
                        AlphaFormat: AC_SRC_ALPHA as u8,
                    };
                    AlphaBlend(
                        dc,
                        cover_x,
                        cover_y,
                        THUMB_BOX,
                        THUMB_BOX,
                        mem,
                        0,
                        0,
                        THUMB_BOX,
                        THUMB_BOX,
                        blend,
                    );
                    SelectObject(mem, old);
                    DeleteDC(mem);
                }
            },
            CoverAsset::Icon(icon) => unsafe {
                DrawIconEx(
                    dc,
                    cover_x,
                    cover_y,
                    *icon,
                    THUMB_BOX,
                    THUMB_BOX,
                    0,
                    null_mut(),
                    DI_NORMAL,
                );
            },
            CoverAsset::Fallback => draw_fallback_cover(dc, cover_x, cover_y, THUMB_BOX),
        }

        // Running green dot + display name
        let mut name_left = cover_x + THUMB_BOX + 14;
        if game.running {
            draw_dot(dc, name_left, (rh - 10) / 2, 10, DOT_GREEN, INK);
            name_left += 16;
        }
        let pill_w = if rw >= 480 { 132 } else { 0 };
        let pill_x = rw - pill_w - 14;
        let time_right = if pill_w > 0 { pill_x - 12 } else { rw - 14 };
        let time_x = time_right - 127;
        let pill_y = (rh - 28) / 2;
        let time_text = model::format_ms(game.played_ms);

        draw_text_rect(
            dc,
            self.font_row_name,
            INK,
            game.name(),
            name_left,
            6,
            time_x - 10,
            rh - 6,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        draw_text_rect(
            dc,
            self.font_row_time,
            INK,
            &time_text,
            time_x,
            6,
            time_right,
            if game.hltb.is_some() { rh / 2 + 1 } else { rh - 6 },
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        if let Some(link) = &game.hltb {
            let time = model::format_hms(link.target(game.played_ms));
            draw_text_rect(dc, self.font_status, INK, &format!("HLTB {time}"),
                time_x, rh / 2 + 1, time_right, rh - 6,
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
        }

        if pill_w > 0 {
            let (pill_bg, pill_border, pill_text, pill_fg) = match &game.hltb {
                Some(link) if link.needs_sync(game.played_ms) => {
                    (PILL_PENDING_BG, PILL_PENDING_BORDER, "Gönderim bekliyor", INK)
                }
                Some(_) => (PILL_LINKED_BG, PILL_LINKED_BORDER, "HLTB bağlı", INK),
                None => (SURFACE, INK, "HLTB bağla", INK),
            };
            unsafe { fill_solid(dc, pill_x, pill_y, pill_w, 28, pill_bg); }
            draw_rect_border(dc, pill_x, pill_y, pill_w, 28, pill_border);
            draw_text_rect(
                dc,
                self.font_pill,
                pill_fg,
                pill_text,
                pill_x + 4,
                pill_y,
                pill_x + pill_w - 4,
                pill_y + 28,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        }

        unsafe {
            BitBlt(dis.hDC, rc.left, rc.top, rw, rh, dc, 0, 0, SRCCOPY);
        }
    }

    /// Paint an owner-drawn retro push button (`BS_OWNERDRAW`).
    pub fn draw_button(&mut self, dis: &DRAWITEMSTRUCT) {
        let rc = dis.rcItem;
        let w = (rc.right - rc.left).max(1);
        let h = (rc.bottom - rc.top).max(1);
        let Some(dc) = BackBuffer::ensure(&mut self.row_buf, dis.hDC, w, h) else {
            return;
        };
        let primary = dis.CtlID as usize == ADD;
        let pressed = (dis.itemState & ODS_SELECTED) != 0;
        let disabled = (dis.itemState & (ODS_DISABLED | ODS_GRAYED)) != 0;
        let focused = (dis.itemState & ODS_FOCUS) != 0;

        let mut buf = [0_u16; 64];
        let len = unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW(
                dis.hwndItem,
                buf.as_mut_ptr(),
                buf.len() as i32,
            )
        };
        let label = String::from_utf16_lossy(&buf[..len.max(0) as usize]);

        let (fill, fg, border) = if disabled {
            (CREAM, DIVIDER, DIVIDER)
        } else if primary {
            (if pressed { ORANGE_DOWN } else { ORANGE }, WHITE, INK)
        } else {
            (if pressed { SURFACE_DOWN } else { SURFACE }, INK, INK)
        };

        unsafe {
            SetBkMode(dc, TRANSPARENT as i32);
            fill_solid(dc, 0, 0, w, h, CREAM);
            let offset = if pressed { 1 } else { 0 };
            let bh = h - 2;
            if !pressed && !disabled {
                fill_solid(dc, 2, 2, w - 2, bh, INK);
            }
            fill_solid(dc, offset, offset, w - 2, bh, fill);
            draw_rect_border_thick(dc, offset, offset, w - 2, bh, border, 2);
            if focused && !disabled {
                draw_rect_border(dc, offset + 3, offset + 3, w - 8, bh - 6, if primary { WHITE } else { ORANGE });
            }
            draw_text_rect(
                dc,
                self.font_btn,
                fg,
                &label,
                offset + 4,
                offset,
                offset + w - 6,
                offset + bh,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            BitBlt(dis.hDC, rc.left, rc.top, w, h, dc, 0, 0, SRCCOPY);
        }
    }
}

impl Drop for UiResources {
    fn drop(&mut self) {
        self.covers.clear();
        self.back_buf = None;
        self.row_buf = None;
        unsafe {
            if let Some((bmp, _, _)) = self.hero_bmp.take() {
                DeleteObject(bmp);
            }
            for obj in [
                self.br_cream as HGDIOBJ,
                self.font_title as HGDIOBJ,
                self.font_ver as HGDIOBJ,
                self.font_eyebrow as HGDIOBJ,
                self.font_hero_name as HGDIOBJ,
                self.font_row_name as HGDIOBJ,
                self.font_row_time as HGDIOBJ,
                self.font_pill as HGDIOBJ,
                self.font_btn as HGDIOBJ,
                self.font_status as HGDIOBJ,
            ] {
                if !obj.is_null() {
                    DeleteObject(obj);
                }
            }
        }
    }
}

fn load_cover_asset(dir: &Path, game: &Game) -> CoverAsset {
    if let Some(name) = game.custom_icon.as_deref() {
        if model::is_safe_icon_filename(name) {
            if let Ok(bytes) = fs::read(dir.join("icons").join(name)) {
                if let Some(bmp) = decode_thumbnail_pargb(&bytes, THUMB_BOX) {
                    return CoverAsset::Bitmap(bmp);
                }
            }
        }
    }
    if let Some(link) = &game.hltb {
        if link.game_id > 0 {
            let cached = dir.join("covers").join(format!("{}.png", link.game_id));
            if let Ok(bytes) = fs::read(cached) {
                if let Some(bmp) = decode_thumbnail_pargb(&bytes, THUMB_BOX) {
                    return CoverAsset::Bitmap(bmp);
                }
            }
        }
    }
    if let Some(icon) = game.locations().filter(|p| model::windows_path(p)).find_map(extract_exe_icon) {
        return CoverAsset::Icon(icon);
    }
    CoverAsset::Fallback
}

/// Fill a rectangle with `color` at constant opacity `alpha` (0–255) over what is already drawn.
const PANEL_RADIUS: i32 = 10;
const BAR_RADIUS: i32 = 5;

/// `alpha_fill` with rounded corners: corner rows are filled one line at a time,
/// inset along a circle of radius `r`.
fn alpha_fill_round(dc: HDC, x: i32, y: i32, w: i32, h: i32, color: u32, alpha: u8, r: i32) {
    let r = r.min(w / 2).min(h / 2).max(0);
    if r == 0 {
        alpha_fill(dc, x, y, w, h, color, alpha);
        return;
    }
    for row in 0..r {
        let dy = f64::from(r - row) - 0.5;
        let inset = (f64::from(r) - (f64::from(r * r) - dy * dy).max(0.0).sqrt()).round() as i32;
        alpha_fill(dc, x + inset, y + row, w - 2 * inset, 1, color, alpha);
        alpha_fill(dc, x + inset, y + h - 1 - row, w - 2 * inset, 1, color, alpha);
    }
    alpha_fill(dc, x, y + r, w, h - 2 * r, color, alpha);
}

/// Rounded rectangle outline `t` px thick, filled with `fill` when given.
fn draw_round_rect(dc: HDC, x: i32, y: i32, w: i32, h: i32, r: i32, t: i32, color: u32, fill: Option<u32>) {
    unsafe {
        let pen = CreatePen(PS_INSIDEFRAME, t, color);
        let brush = match fill {
            Some(fill) => CreateSolidBrush(fill),
            None => GetStockObject(NULL_BRUSH) as HBRUSH,
        };
        let old_pen = SelectObject(dc, pen);
        let old_brush = SelectObject(dc, brush);
        RoundRect(dc, x, y, x + w, y + h, 2 * r, 2 * r);
        SelectObject(dc, old_pen);
        SelectObject(dc, old_brush);
        DeleteObject(pen);
        if fill.is_some() { DeleteObject(brush); }
    }
}

fn alpha_fill(dc: HDC, x: i32, y: i32, w: i32, h: i32, color: u32, alpha: u8) {
    unsafe {
        let mem = CreateCompatibleDC(dc);
        if mem.is_null() { return; }
        let bmp = CreateCompatibleBitmap(dc, 1, 1);
        if bmp.is_null() { DeleteDC(mem); return; }
        let old = SelectObject(mem, bmp);
        SetPixel(mem, 0, 0, color);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: 0,
        };
        AlphaBlend(dc, x, y, w, h, mem, 0, 0, 1, 1, blend);
        SelectObject(mem, old);
        DeleteObject(bmp);
        DeleteDC(mem);
    }
}

unsafe fn fill_solid(dc: HDC, x: i32, y: i32, w: i32, h: i32, color: u32) {
    let rect = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    let brush = CreateSolidBrush(color);
    if !brush.is_null() {
        FillRect(dc, &rect, brush);
        DeleteObject(brush);
    }
}

fn draw_rect_border(dc: HDC, x: i32, y: i32, w: i32, h: i32, color: u32) {
    draw_rect_border_thick(dc, x, y, w, h, color, 1);
}

fn draw_rect_border_thick(dc: HDC, x: i32, y: i32, w: i32, h: i32, color: u32, t: i32) {
    unsafe {
        fill_solid(dc, x, y, w, t, color);
        fill_solid(dc, x, y + h - t, w, t, color);
        fill_solid(dc, x, y, t, h, color);
        fill_solid(dc, x + w - t, y, t, h, color);
    }
}

fn draw_dot(dc: HDC, x: i32, y: i32, size: i32, fill_color: u32, border_color: u32) {
    unsafe {
        let pen = CreatePen(PS_SOLID, 1, border_color);
        let brush = CreateSolidBrush(fill_color);
        let old_pen = SelectObject(dc, pen);
        let old_brush = SelectObject(dc, brush);
        Ellipse(dc, x, y, x + size, y + size);
        SelectObject(dc, old_pen);
        SelectObject(dc, old_brush);
        DeleteObject(pen);
        DeleteObject(brush);
    }
}

fn draw_text_rect(
    dc: HDC,
    font: HFONT,
    color: u32,
    text: &str,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    flags: u32,
) {
    if right <= left || bottom <= top {
        return;
    }
    let wide_text = wide(text);
    let mut rect = RECT {
        left,
        top,
        right,
        bottom,
    };
    unsafe {
        let old_font = SelectObject(dc, font);
        SetTextColor(dc, color);
        DrawTextW(dc, wide_text.as_ptr(), -1, &mut rect, flags);
        SelectObject(dc, old_font);
    }
}

fn draw_notched_hero_frame(dc: HDC, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        // Outer navy pixel outline + 2px orange frame + corner pixel notches
        draw_rect_border_thick(dc, x + 3, y + 3, w - 6, h - 6, ORANGE, 2);
        let notch = 6;
        for (nx, ny) in [
            (x + 3, y + 3),
            (x + w - 3 - notch, y + 3),
            (x + 3, y + h - 3 - notch),
            (x + w - 3 - notch, y + h - 3 - notch),
        ] {
            fill_solid(dc, nx, ny, notch, notch, NAVY);
            fill_solid(dc, nx + 2, ny + 2, 2, 2, ORANGE);
        }
    }
}

fn draw_pixel_stopwatch(dc: HDC, x: i32, y: i32) {
    unsafe {
        // Top crown + body
        fill_solid(dc, x + 7, y, 6, 2, INK);
        fill_solid(dc, x + 9, y + 2, 2, 2, INK);
        fill_solid(dc, x + 3, y + 4, 14, 16, INK);
        fill_solid(dc, x + 5, y + 6, 10, 12, ORANGE);
        fill_solid(dc, x + 6, y + 7, 8, 10, CREAM);
        // Hands
        fill_solid(dc, x + 9, y + 9, 2, 4, INK);
        fill_solid(dc, x + 9, y + 12, 4, 2, INK);
    }
}

fn draw_fallback_cover(dc: HDC, x: i32, y: i32, size: i32) {
    unsafe {
        fill_solid(dc, x, y, size, size, NAVY);
        draw_rect_border_thick(dc, x, y, size, size, INK, 2);
        draw_rect_border(dc, x + 4, y + 4, size - 8, size - 8, ORANGE);
        // Retro gamepad silhouette
        fill_solid(dc, x + 12, y + 18, 24, 12, CREAM);
        fill_solid(dc, x + 16, y + 21, 2, 6, NAVY);
        fill_solid(dc, x + 14, y + 23, 6, 2, NAVY);
        fill_solid(dc, x + 28, y + 21, 3, 3, ORANGE);
        fill_solid(dc, x + 31, y + 24, 3, 3, MINT);
    }
}

fn draw_seven_segment_clock(dc: HDC, text: &str, x: i32, y: i32, max_w: i32, h: i32) {
    let bytes = text.as_bytes();
    let digit_count = bytes.iter().filter(|b| b.is_ascii_digit()).count() as i32;
    let colon_count = bytes.iter().filter(|&&b| b == b':').count() as i32;
    if digit_count == 0 {
        return;
    }
    let gap = if digit_count > 10 { 2 } else { 6 };
    let colon_w = 10;
    let total_gaps = (bytes.len() as i32 - 1).max(0) * gap;
    let max_digit_w = (h * 2 / 3).clamp(8, 34);
    let digit_w = ((max_w - colon_count * colon_w - total_gaps) / digit_count).clamp(5, max_digit_w);
    let thick = (digit_w / 5).clamp(2, 7);

    unsafe {
        let on_brush = CreateSolidBrush(MINT);
        let off_brush = CreateSolidBrush(SEG_OFF);
        let null_pen = GetStockObject(NULL_PEN);
        let old_pen = SelectObject(dc, null_pen);
        let old_brush = SelectObject(dc, on_brush);

        let mut cx = x;
        for &ch in bytes {
            if ch == b':' {
                let dot = thick.max(5);
                let dx = cx + (colon_w - dot) / 2;
                SelectObject(dc, on_brush);
                fill_solid(dc, dx, y + h / 3 - dot / 2, dot, dot, MINT);
                fill_solid(dc, dx, y + (2 * h) / 3 - dot / 2, dot, dot, MINT);
                cx += colon_w + gap;
            } else {
                let mask = model::seven_segment_mask(ch);
                draw_seven_seg_digit(dc, cx, y, digit_w, h, thick, mask, on_brush, off_brush);
                cx += digit_w + gap;
            }
        }

        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        DeleteObject(on_brush);
        DeleteObject(off_brush);
    }
}

unsafe fn draw_seven_seg_digit(
    dc: HDC,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    t: i32,
    mask: u8,
    on_brush: HBRUSH,
    off_brush: HBRUSH,
) {
    let half = h / 2;
    let ht = t / 2;
    let pad = 2;
    let segments: [(u8, [POINT; 6]); 7] = [
        // a: top
        (0, [
            POINT { x: x + pad, y: y },
            POINT { x: x + w - pad, y: y },
            POINT { x: x + w - t - pad, y: y + t },
            POINT { x: x + t + pad, y: y + t },
            POINT { x: x + pad, y: y },
            POINT { x: x + pad, y: y },
        ]),
        // b: top-right
        (1, [
            POINT { x: x + w, y: y + pad },
            POINT { x: x + w, y: y + half - pad },
            POINT { x: x + w - t, y: y + half - ht - pad },
            POINT { x: x + w - t, y: y + t + pad },
            POINT { x: x + w, y: y + pad },
            POINT { x: x + w, y: y + pad },
        ]),
        // c: bottom-right
        (2, [
            POINT { x: x + w, y: y + half + pad },
            POINT { x: x + w, y: y + h - pad },
            POINT { x: x + w - t, y: y + h - t - pad },
            POINT { x: x + w - t, y: y + half + ht + pad },
            POINT { x: x + w, y: y + half + pad },
            POINT { x: x + w, y: y + half + pad },
        ]),
        // d: bottom
        (3, [
            POINT { x: x + t + pad, y: y + h - t },
            POINT { x: x + w - t - pad, y: y + h - t },
            POINT { x: x + w - pad, y: y + h },
            POINT { x: x + pad, y: y + h },
            POINT { x: x + t + pad, y: y + h - t },
            POINT { x: x + t + pad, y: y + h - t },
        ]),
        // e: bottom-left
        (4, [
            POINT { x: x, y: y + half + pad },
            POINT { x: x + t, y: y + half + ht + pad },
            POINT { x: x + t, y: y + h - t - pad },
            POINT { x: x, y: y + h - pad },
            POINT { x: x, y: y + half + pad },
            POINT { x: x, y: y + half + pad },
        ]),
        // f: top-left
        (5, [
            POINT { x: x, y: y + pad },
            POINT { x: x + t, y: y + t + pad },
            POINT { x: x + t, y: y + half - ht - pad },
            POINT { x: x, y: y + half - pad },
            POINT { x: x, y: y + pad },
            POINT { x: x, y: y + pad },
        ]),
        // g: middle
        (6, [
            POINT { x: x + pad, y: y + half },
            POINT { x: x + t + pad, y: y + half - ht },
            POINT { x: x + w - t - pad, y: y + half - ht },
            POINT { x: x + w - pad, y: y + half },
            POINT { x: x + w - t - pad, y: y + half + ht },
            POINT { x: x + t + pad, y: y + half + ht },
        ]),
    ];

    for (bit, pts) in segments {
        let active = (mask & (1 << bit)) != 0;
        unsafe {
            SelectObject(dc, if active { on_brush } else { off_brush });
            let n = if bit == 6 { 6 } else { 4 };
            Polygon(dc, pts.as_ptr(), n);
        }
    }
}
