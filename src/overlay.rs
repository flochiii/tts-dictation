use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::audio;
use crate::util;

pub const BARS: usize = 22;
const WAVE_SHAPE: [f32; BARS] = [
    0.25, 0.45, 0.30, 0.60, 0.85, 1.00, 0.70, 0.45, 0.30, 0.55, 0.80, 1.00, 0.65, 0.40, 0.25,
    0.50, 0.75, 0.95, 0.60, 0.35, 0.25, 0.45,
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OState {
    Hidden,
    Listen,
    Processing,
    Toast,
    Error,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Red,
    Green,
    Amber,
}

pub struct OverlayModel {
    pub state: OState,
    pub status: String,
    pub tone: Tone,
    pub hide_at: Option<Instant>,
    pub started_at: Option<Instant>,
    pub wave: [f32; BARS],
    pub tick: u64,
}

impl Default for OverlayModel {
    fn default() -> Self {
        OverlayModel {
            state: OState::Hidden,
            status: String::new(),
            tone: Tone::Red,
            hide_at: None,
            started_at: None,
            wave: [0.06; BARS],
            tick: 0,
        }
    }
}

static MODEL: OnceLock<Arc<Mutex<OverlayModel>>> = OnceLock::new();
static HWND_OVERLAY: OnceLock<isize> = OnceLock::new();

pub fn model() -> Arc<Mutex<OverlayModel>> {
    MODEL
        .get_or_init(|| Arc::new(Mutex::new(OverlayModel::default())))
        .clone()
}

pub fn reset_wave() {
    if let Some(m) = MODEL.get() {
        if let Ok(mut m) = m.lock() {
            m.wave = [0.06; BARS];
            m.tick = 0;
        }
    }
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | ((g as u32) << 8) | ((b as u32) << 16))
}

const CARD: COLORREF = COLORREF(0x00161212);
const BORDER: COLORREF = COLORREF(0x00403838);
const TOP_LINE: COLORREF = COLORREF(0x00322C2C);
const TEXT: COLORREF = COLORREF(0x00F2F4F5);
const MUTED: COLORREF = COLORREF(0x009A9A9C);
const GREEN: COLORREF = COLORREF(0x0094E08C);
const AMBER: COLORREF = COLORREF(0x0069C5FF);
const BAR: COLORREF = COLORREF(0x00EDEFF0);

const CARD_ALPHA: u8 = 246;

struct Fonts {
    st: HFONT,
    body: HFONT,
    timer: HFONT,
    icon: HFONT,
}

impl Fonts {
    fn new(dpi: u32) -> Fonts {
        let s = dpi as f32 / 96.0;
        Fonts {
            st: make_font(14.0 * s, 600),
            body: make_font(13.0 * s, 400),
            timer: make_font(11.0 * s, 400),
            icon: make_icon_font(15.0 * s),
        }
    }
    fn drop_all(&self) {
        unsafe {
            for f in [self.st, self.body, self.timer, self.icon] {
                let _ = DeleteObject(HGDIOBJ(f.0));
            }
        }
    }
}

fn make_font(px: f32, weight: i32) -> HFONT {
    make_named_font(px, weight, "Segoe UI Variable Text")
}

fn make_named_font(px: f32, weight: i32, face: &str) -> HFONT {
    let name = util::wide(face);
    unsafe {
        CreateFontW(
            -(px.round() as i32),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH.0 as u32,
            PCWSTR(name.as_ptr()),
        )
    }
}

fn font_matches(f: HFONT, face: &str) -> bool {
    unsafe {
        let dc = GetDC(None);
        let old = SelectObject(dc, HGDIOBJ(f.0));
        let mut buf = [0u16; 64];
        let n = GetTextFaceW(dc, Some(&mut buf));
        SelectObject(dc, old);
        let _ = ReleaseDC(None, dc);
        if n <= 0 {
            return false;
        }
        let count = (n as usize).min(buf.len());
        let end = buf[..count]
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(count);
        let got = String::from_utf16_lossy(&buf[..end]);
        got.eq_ignore_ascii_case(face)
    }
}

fn make_icon_font(px: f32) -> HFONT {
    for face in ["Segoe Fluent Icons", "Segoe MDL2 Assets"] {
        let f = make_named_font(px, 400, face);
        if font_matches(f, face) {
            return f;
        }
        unsafe {
            let _ = DeleteObject(HGDIOBJ(f.0));
        }
    }
    make_font(px, 400)
}

struct Dib {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    w: i32,
    h: i32,
}

struct WinState {
    hwnd: HWND,
    dpi: u32,
    fonts: Fonts,
    dib: Option<Dib>,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl WinState {
    fn ensure_dib(&mut self, w: i32, h: i32) {
        if let Some(d) = &self.dib {
            if d.w == w && d.h == h {
                return;
            }
        }
        unsafe {
            if let Some(d) = self.dib.take() {
                SelectObject(d.dc, d.old);
                let _ = DeleteObject(HGDIOBJ(d.bmp.0));
                let _ = DeleteDC(d.dc);
            }
            let bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w.max(1),
                    biHeight: -h.max(1),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                return;
            };
            let dc = CreateCompatibleDC(None);
            let old = SelectObject(dc, HGDIOBJ(bmp.0));
            self.dib = Some(Dib {
                dc,
                bmp,
                old,
                bits: bits as *mut u32,
                w,
                h,
            });
        }
    }

    fn update_layered(&self) {
        let Some(d) = &self.dib else { return };
        unsafe {
            let screen = GetDC(None);
            let dst = POINT {
                x: self.x,
                y: self.y,
            };
            let src = POINT { x: 0, y: 0 };
            let size = SIZE { cx: d.w, cy: d.h };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                self.hwnd,
                Some(screen),
                Some(&dst),
                Some(&size),
                Some(d.dc),
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            let _ = ReleaseDC(None, screen);
        }
    }
}

fn state_ptr(hwnd: HWND) -> Option<&'static mut WinState> {
    unsafe {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WinState;
        p.as_mut()
    }
}

struct Painter<'a> {
    hdc: HDC,
    s: f32,
    fonts: &'a Fonts,
}

impl<'a> Painter<'a> {
    fn px(&self, v: f32) -> i32 {
        (v * self.s).round() as i32
    }

    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> RECT {
        RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + h),
        }
    }

    fn text(&self, text: &str, font: HFONT, color: COLORREF, rc: &mut RECT, flags: DRAW_TEXT_FORMAT) {
        if text.is_empty() {
            return;
        }
        unsafe {
            SelectObject(self.hdc, HGDIOBJ(font.0));
            SetTextColor(self.hdc, color);
            SetBkMode(self.hdc, TRANSPARENT);
            let mut wide: Vec<u16> = text.encode_utf16().collect();
            DrawTextW(self.hdc, &mut wide, rc, flags);
        }
    }

    fn measure(&self, text: &str, font: HFONT) -> i32 {
        if text.is_empty() {
            return 0;
        }
        unsafe {
            SelectObject(self.hdc, HGDIOBJ(font.0));
            let mut wide: Vec<u16> = text.encode_utf16().collect();
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            DrawTextW(
                self.hdc,
                &mut wide,
                &mut rc,
                DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
            );
            rc.right - rc.left
        }
    }

    fn fill(&self, rc: &RECT, color: COLORREF) {
        unsafe {
            let b = CreateSolidBrush(color);
            FillRect(self.hdc, rc, b);
            let _ = DeleteObject(HGDIOBJ(b.0));
        }
    }

    fn round_fill(&self, x: f32, y: f32, w: f32, h: f32, r: f32, color: COLORREF) {
        unsafe {
            let b = CreateSolidBrush(color);
            let old = SelectObject(self.hdc, HGDIOBJ(b.0));
            let rc = self.rect(x, y, w, h);
            let _ = RoundRect(
                self.hdc,
                rc.left,
                rc.top,
                rc.right,
                rc.bottom,
                self.px(r * 2.0),
                self.px(r * 2.0),
            );
            SelectObject(self.hdc, old);
            let _ = DeleteObject(HGDIOBJ(b.0));
        }
    }

    fn round_frame(&self, x: f32, y: f32, w: f32, h: f32, r: f32, color: COLORREF, width: i32) {
        unsafe {
            let pen = CreatePen(PS_SOLID, width, color);
            let old_pen = SelectObject(self.hdc, HGDIOBJ(pen.0));
            let old_brush = SelectObject(self.hdc, HGDIOBJ(GetStockObject(NULL_BRUSH).0));
            let rc = self.rect(x, y, w, h);
            let _ = RoundRect(
                self.hdc,
                rc.left,
                rc.top,
                rc.right,
                rc.bottom,
                self.px(r * 2.0),
                self.px(r * 2.0),
            );
            SelectObject(self.hdc, old_pen);
            SelectObject(self.hdc, old_brush);
            let _ = DeleteObject(HGDIOBJ(pen.0));
        }
    }

    fn dot(&self, cx: f32, cy: f32, r: f32, color: COLORREF) {
        unsafe {
            let b = CreateSolidBrush(color);
            let old_brush = SelectObject(self.hdc, HGDIOBJ(b.0));
            let pen = CreatePen(PS_SOLID, 1, color);
            let old_pen = SelectObject(self.hdc, HGDIOBJ(pen.0));
            let c = POINT {
                x: self.px(cx),
                y: self.px(cy),
            };
            let rr = self.px(r);
            let _ = Ellipse(self.hdc, c.x - rr, c.y - rr, c.x + rr, c.y + rr);
            SelectObject(self.hdc, old_pen);
            SelectObject(self.hdc, old_brush);
            let _ = DeleteObject(HGDIOBJ(pen.0));
            let _ = DeleteObject(HGDIOBJ(b.0));
        }
    }

    fn glyph(&self, cx: f32, cy: f32, code: u16, color: COLORREF) {
        let mut buf = [code];
        let mut rc = self.rect(cx - 9.0, cy - 9.0, 18.0, 18.0);
        unsafe {
            SelectObject(self.hdc, HGDIOBJ(self.fonts.icon.0));
            SetTextColor(self.hdc, color);
            SetBkMode(self.hdc, TRANSPARENT);
            DrawTextW(
                self.hdc,
                &mut buf,
                &mut rc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        }
    }

    fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32, color: COLORREF, width: i32) {
        unsafe {
            let pen = CreatePen(PS_SOLID, width, color);
            let old = SelectObject(self.hdc, HGDIOBJ(pen.0));
            let _ = MoveToEx(self.hdc, self.px(x1), self.px(y1), None);
            let _ = LineTo(self.hdc, self.px(x2), self.px(y2));
            SelectObject(self.hdc, old);
            let _ = DeleteObject(HGDIOBJ(pen.0));
        }
    }
}

fn base_size(state: OState) -> (f32, f32) {
    match state {
        OState::Listen => (372.0, 56.0),
        OState::Processing => (288.0, 48.0),
        OState::Toast => (208.0, 44.0),
        OState::Error => (392.0, 48.0),
        OState::Hidden => (10.0, 10.0),
    }
}

fn elapsed_label(m: &OverlayModel) -> String {
    let secs = m.started_at.map(|t| t.elapsed().as_secs()).unwrap_or(0);
    format!("{}:{:02}", secs / 60, secs % 60)
}

fn draw_listen(p: &Painter, m: &OverlayModel, w: f32, h: f32) {
    let cy = h / 2.0;
    let phase = m.tick as f32 * 0.11;
    let raw = 0.5 + 0.5 * phase.sin();
    let pulse = raw * raw * (3.0 - 2.0 * raw);
    let dot_r = 3.3 + 0.5 * pulse;
    let dot_col = mix(rgb(134, 32, 32), rgb(206, 56, 56), 0.35 + 0.65 * pulse);
    soft_dot(p, 20.0, cy, dot_r, dot_col);
    let mut sr = p.rect(32.0, 0.0, w - 32.0 - 58.0, h);
    p.text(
        &m.status,
        p.fonts.st,
        TEXT,
        &mut sr,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    let sw = p.measure(&m.status, p.fonts.st) as f32 / p.s;
    let wave_x0 = 32.0 + sw + 14.0;
    let wave_x1 = w - 58.0;
    let area = (wave_x1 - wave_x0).max(0.0);
    let bw = 3.0;
    let gap = 3.0;
    let total = BARS as f32 * bw + (BARS as f32 - 1.0) * gap;
    let x0 = wave_x0 + (area - total) / 2.0;
    for i in 0..BARS {
        let bh = 3.0 + m.wave[i].clamp(0.0, 1.0) * 17.0;
        let x = x0 + i as f32 * (bw + gap);
        p.round_fill(x, cy - bh / 2.0, bw, bh, 1.5, BAR);
    }
    let mut tr = p.rect(w - 56.0, 0.0, 40.0, h);
    p.text(
        &elapsed_label(m),
        p.fonts.timer,
        MUTED,
        &mut tr,
        DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
}

fn draw_processing(p: &Painter, m: &OverlayModel, w: f32, h: f32) {
    let cy = h / 2.0;
    for i in 0..3 {
        let phase = m.tick as f32 * 0.16 - i as f32;
        let raw = 0.5 + 0.5 * phase.sin();
        let v = raw * raw * (3.0 - 2.0 * raw);
        let color = mix(rgb(74, 72, 74), TEXT, v);
        p.dot(21.0 + i as f32 * 8.0, cy, 2.3, color);
    }
    let mut sr = p.rect(44.0, 0.0, w - 44.0 - 14.0, h);
    p.text(
        &m.status,
        p.fonts.st,
        TEXT,
        &mut sr,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
}

fn draw_toast(p: &Painter, m: &OverlayModel, w: f32, h: f32) {
    let cy = h / 2.0;
    let (tint, glyph) = match m.tone {
        Tone::Green => (GREEN, 0xE73E),
        Tone::Amber => (AMBER, 0xE8C8),
        Tone::Red => (rgb(226, 74, 74), 0xE783),
    };
    p.dot(22.0, cy, 9.0, mix(CARD, tint, 0.22));
    p.glyph(22.0, cy + 0.5, glyph, tint);
    let mut tr = p.rect(40.0, 0.0, w - 40.0 - 12.0, h);
    p.text(
        &m.status,
        p.fonts.body,
        TEXT,
        &mut tr,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
}

fn draw_error(p: &Painter, m: &OverlayModel, w: f32, h: f32) {
    let cy = h / 2.0;
    let tint = rgb(226, 74, 74);
    p.dot(20.0, cy, 8.6, mix(CARD, tint, 0.20));
    p.glyph(20.0, cy + 0.5, 0xE783, tint);
    let mut tr = p.rect(36.0, 0.0, w - 36.0 - 12.0, h);
    p.text(
        &m.status,
        p.fonts.body,
        TEXT,
        &mut tr,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
}

fn mix(a: COLORREF, b: COLORREF, t: f32) -> COLORREF {
    let t = t.clamp(0.0, 1.0);
    let ch = |shift: u32| -> u8 {
        let av = ((a.0 >> shift) & 0xFF) as f32;
        let bv = ((b.0 >> shift) & 0xFF) as f32;
        (av + (bv - av) * t).round() as u8
    };
    rgb(ch(0), ch(8), ch(16))
}

fn soft_dot(p: &Painter, cx: f32, cy: f32, r: f32, color: COLORREF) {
    p.dot(cx, cy, r + 1.3, mix(CARD, color, 0.16));
    p.dot(cx, cy, r + 0.5, mix(CARD, color, 0.45));
    p.dot(cx, cy, r - 0.3, color);
}

fn rounded_coverage(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let cx = w / 2.0;
    let cy = h / 2.0;
    let qx = (x - cx).abs() - (cx - r);
    let qy = (y - cy).abs() - (cy - r);
    let ax = qx.max(0.0);
    let ay = qy.max(0.0);
    let dist = (ax * ax + ay * ay).sqrt() + qx.max(qy).min(0.0) - r;
    (0.5 - dist).clamp(0.0, 1.0)
}

fn apply_alpha(st: &WinState, radius: f32, fade: f32) {
    let Some(d) = &st.dib else { return };
    if d.bits.is_null() {
        return;
    }
    let w = d.w.max(1);
    let h = d.h.max(1);
    let base = (CARD_ALPHA as f32 * fade.clamp(0.0, 1.0)).round() as u32;
    for y in 0..h {
        for x in 0..w {
            let cov = rounded_coverage(x as f32 + 0.5, y as f32 + 0.5, w as f32, h as f32, radius);
            let a = (base as f32 * cov).round() as u32;
            unsafe {
                let p = d.bits.add((y * w + x) as usize);
                let px = *p;
                let r = (px & 0xFF) * a / 255;
                let g = ((px >> 8) & 0xFF) * a / 255;
                let b = ((px >> 16) & 0xFF) * a / 255;
                *p = (a << 24) | (b << 16) | (g << 8) | r;
            }
        }
    }
}

fn render_frame(st: &mut WinState) {
    let mut m = match MODEL.get() {
        Some(m) => match m.lock() {
            Ok(m) => m,
            Err(_) => return,
        },
        None => return,
    };
    if m.state == OState::Hidden {
        return;
    }
    let w = st.w.max(1);
    let h = st.h.max(1);
    st.ensure_dib(w, h);
    let Some(d) = &st.dib else { return };
    let scale = st.dpi as f32 / 96.0;
    let p = Painter {
        hdc: d.dc,
        s: scale,
        fonts: &st.fonts,
    };
    let full = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    p.fill(&full, CARD);
    let wd = w as f32 / scale;
    let hd = h as f32 / scale;
    p.line(14.0, 1.0, wd - 14.0, 1.0, TOP_LINE, 1);
    p.round_frame(
        0.0,
        0.0,
        wd - 1.0 / scale,
        hd - 1.0 / scale,
        14.0,
        BORDER,
        1,
    );

    match m.state {
        OState::Listen => draw_listen(&p, &m, wd, hd),
        OState::Processing => draw_processing(&p, &m, wd, hd),
        OState::Toast => draw_toast(&p, &m, wd, hd),
        OState::Error => draw_error(&p, &m, wd, hd),
        OState::Hidden => {}
    }

    let fade = m
        .hide_at
        .map(|t| {
            let left = t.saturating_duration_since(Instant::now()).as_millis() as f32;
            (left / 220.0).clamp(0.0, 1.0)
        })
        .unwrap_or(1.0);
    drop(m);
    apply_alpha(st, 14.0 * scale, fade);
    st.update_layered();
}

fn tick(st: &mut WinState) -> bool {
    let mut m = match MODEL.get() {
        Some(m) => match m.lock() {
            Ok(m) => m,
            Err(_) => return true,
        },
        None => return true,
    };
    m.tick = m.tick.wrapping_add(1);
    if m.state == OState::Listen {
        let level = (audio::level() * 14.0).sqrt().min(1.0);
        for i in 0..BARS {
            let target = level * WAVE_SHAPE[i] + 0.06;
            m.wave[i] += (target - m.wave[i]) * 0.35;
        }
    }
    let hide = m.hide_at.map(|t| Instant::now() >= t).unwrap_or(false);
    if hide {
        m.state = OState::Hidden;
        drop(m);
        unsafe {
            let _ = KillTimer(Some(st.hwnd), 1);
            let _ = ShowWindow(st.hwnd, SW_HIDE);
        }
        return false;
    }
    true
}

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let _ = ValidateRect(Some(hwnd), None);
            LRESULT(0)
        }
        WM_TIMER => {
            if let Some(st) = state_ptr(hwnd) {
                let d = GetDpiForWindow(hwnd);
                let d = if d == 0 { 96 } else { d };
                if d != st.dpi {
                    st.fonts.drop_all();
                    st.dpi = d;
                    st.fonts = Fonts::new(d);
                    st.dib = None;
                }
                if tick(st) {
                    render_frame(st);
                }
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_DPICHANGED => {
            if let Some(st) = state_ptr(hwnd) {
                st.fonts.drop_all();
                let d = GetDpiForWindow(hwnd);
                st.dpi = if d == 0 { 96 } else { d };
                st.fonts = Fonts::new(st.dpi);
                st.dib = None;
            }
            present();
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(Some(hwnd), 1);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub fn init(hinst: windows::Win32::Foundation::HINSTANCE) -> Option<HWND> {
    unsafe {
        let wc = WNDCLASSW {
            style: WNDCLASS_STYLES(0),
            lpfnWndProc: Some(overlay_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: HICON::default(),
            hCursor: HCURSOR::default(),
            hbrBackground: HBRUSH::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: w!("TTS.Overlay"),
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED,
            w!("TTS.Overlay"),
            w!("TTS Overlay"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            Some(hinst),
            None,
        )
        .ok()?;
        let dpi = GetDpiForWindow(hwnd);
        let dpi = if dpi == 0 { 96 } else { dpi };
        let st = Box::new(WinState {
            hwnd,
            dpi,
            fonts: Fonts::new(dpi),
            dib: None,
            x: 0,
            y: 0,
            w: 10,
            h: 10,
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(st) as isize);
        let _ = HWND_OVERLAY.set(hwnd.0 as isize);
        Some(hwnd)
    }
}

pub fn present() {
    let Some(&raw) = HWND_OVERLAY.get() else {
        return;
    };
    let hwnd = HWND(raw as *mut core::ffi::c_void);
    let state = {
        let m = match MODEL.get() {
            Some(m) => match m.lock() {
                Ok(m) => m,
                Err(_) => return,
            },
            None => return,
        };
        m.state
    };
    if state == OState::Hidden {
        hide();
        return;
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let dpi = if dpi == 0 { 96 } else { dpi };
    let scale = dpi as f32 / 96.0;
    let (bw, bh) = base_size(state);
    let w = (bw * scale).round() as i32;
    let h = (bh * scale).round() as i32;

    unsafe {
        let fg = GetForegroundWindow();
        let target = if fg.0.is_null() { hwnd } else { fg };
        let mon = MonitorFromWindow(target, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let work_w = mi.rcWork.right - mi.rcWork.left;
        let x = mi.rcWork.left + (work_w - w) / 2;
        let y = mi.rcWork.bottom - h - (36.0 * scale) as i32;
        if let Some(st) = state_ptr(hwnd) {
            if st.dpi != dpi {
                st.fonts.drop_all();
                st.dpi = dpi;
                st.fonts = Fonts::new(dpi);
                st.dib = None;
            }
            st.x = x;
            st.y = y;
            st.w = w;
            st.h = h;
            render_frame(st);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let interval = if matches!(state, OState::Listen | OState::Processing) {
                33
            } else {
                150
            };
            SetTimer(Some(hwnd), 1, interval, None);
        }
    }
}

pub fn hide() {
    let Some(&raw) = HWND_OVERLAY.get() else {
        return;
    };
    let hwnd = HWND(raw as *mut core::ffi::c_void);
    unsafe {
        let _ = KillTimer(Some(hwnd), 1);
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

pub fn hide_model() {
    if let Some(m) = MODEL.get() {
        if let Ok(mut m) = m.lock() {
            m.state = OState::Hidden;
        }
    }
    hide();
}
