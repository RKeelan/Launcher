//! Drawing with GDI, with ClearType text.
//!
//! Each frame is drawn into an off-screen bitmap and copied to the window in
//! one step, so a repaint never flickers.

use std::collections::HashMap;

use windows::Win32::Foundation::{COLORREF, HWND, RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateFontW, DC_BRUSH, DEFAULT_CHARSET, DEFAULT_PITCH, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, EndPaint, FF_DONTCARE, FW_NORMAL,
    FW_SEMIBOLD, FillRect, GetStockObject, GetTextExtentPoint32W, HBRUSH, HDC, HFONT, HGDIOBJ,
    NULL_PEN, OUT_DEFAULT_PRECIS, PAINTSTRUCT, RoundRect, SRCCOPY, SelectObject, SetBkMode,
    SetDCBrushColor, SetTextColor, TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::w;

use super::{Draw, Renderer};
use crate::ui::{Canvas, Colour, Font, Rect};

/// GDI state kept between frames: the fonts.
#[derive(Default)]
pub struct Gdi {
    fonts: HashMap<(u32, bool), HFONT>,
}

impl Renderer for Gdi {
    fn create(_hwnd: HWND, _mark: &mut dyn FnMut(&'static str)) -> windows::core::Result<Self> {
        Ok(Gdi::default())
    }

    fn paint(&mut self, hwnd: HWND, draw: &mut Draw) {
        let mut paint = PAINTSTRUCT::default();
        // SAFETY: the window is live and the structure is a live local.
        let hdc = unsafe { BeginPaint(hwnd, &mut paint) };
        let mut client = RECT::default();
        // SAFETY: the pointer is to a live local.
        let _ = unsafe { GetClientRect(hwnd, &mut client) };
        let (width, height) = (client.right, client.bottom);
        // SAFETY: the window's DC is live until EndPaint; the memory DC and
        // bitmap are made here and released below, after the bitmap is
        // selected out again.
        unsafe {
            let memory = CreateCompatibleDC(Some(hdc));
            let bitmap = CreateCompatibleBitmap(hdc, width, height);
            let old = SelectObject(memory, bitmap.into());
            self.draw_into(memory, width, height, draw);
            let _ = BitBlt(hdc, 0, 0, width, height, Some(memory), 0, 0, SRCCOPY);
            SelectObject(memory, old);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(memory);
            let _ = EndPaint(hwnd, &paint);
        }
    }

    fn resized(&mut self, _width: u32, _height: u32) {}
}

impl Gdi {
    /// Draws into `hdc`, a device context `width` by `height` pixels.
    pub fn draw_into(&mut self, hdc: HDC, width: i32, height: i32, draw: &mut Draw) {
        // SAFETY: the caller's DC is live.
        unsafe { SetBkMode(hdc, TRANSPARENT) };
        let mut canvas = GdiCanvas {
            hdc,
            fonts: &mut self.fonts,
            width,
            height,
        };
        draw(&mut canvas, width as f32);
    }
}

impl Drop for Gdi {
    fn drop(&mut self) {
        for font in self.fonts.values() {
            // SAFETY: each font was made by CreateFontW and is no longer
            // selected into any DC, since every frame's DC is deleted.
            let _ = unsafe { DeleteObject((*font).into()) };
        }
    }
}

/// A colour as a GDI `COLORREF`.
fn colorref(colour: Colour) -> COLORREF {
    COLORREF(u32::from(colour.0) | (u32::from(colour.1) << 8) | (u32::from(colour.2) << 16))
}

struct GdiCanvas<'a> {
    hdc: HDC,
    fonts: &'a mut HashMap<(u32, bool), HFONT>,
    width: i32,
    height: i32,
}

fn rect(r: Rect) -> RECT {
    RECT {
        left: r.left.round() as i32,
        top: r.top.round() as i32,
        right: r.right.round() as i32,
        bottom: r.bottom.round() as i32,
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

impl GdiCanvas<'_> {
    fn select_font(&mut self, font: Font) {
        let hfont = *self.fonts.entry(font.key()).or_insert_with(|| {
            let weight = if font.bold { FW_SEMIBOLD } else { FW_NORMAL };
            // SAFETY: the face name is a static string; the rest are plain
            // values. A negative height asks for the character height.
            unsafe {
                CreateFontW(
                    -(font.size.round() as i32),
                    0,
                    0,
                    0,
                    weight.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    u32::from(DEFAULT_PITCH.0 | FF_DONTCARE.0),
                    w!("Segoe UI"),
                )
            }
        });
        // SAFETY: the DC is live and the font outlives it (see Drop).
        unsafe { SelectObject(self.hdc, hfont.into()) };
    }

    fn dc_brush(&self, colour: Colour) -> HBRUSH {
        // SAFETY: the DC is live; the stock DC brush is never deleted.
        unsafe {
            SetDCBrushColor(self.hdc, colorref(colour));
            HBRUSH(GetStockObject(DC_BRUSH).0)
        }
    }
}

impl Canvas for GdiCanvas<'_> {
    fn clear(&mut self, colour: Colour) {
        let all = Rect::new(0.0, 0.0, self.width as f32, self.height as f32);
        self.fill(all, colour);
    }

    fn fill(&mut self, r: Rect, colour: Colour) {
        let brush = self.dc_brush(colour);
        // SAFETY: the DC and the rectangle are live.
        unsafe { FillRect(self.hdc, &rect(r), brush) };
    }

    fn fill_rounded(&mut self, r: Rect, radius: f32, colour: Colour) {
        let brush = self.dc_brush(colour);
        let r = rect(r);
        let diameter = (radius * 2.0).round() as i32;
        // SAFETY: the DC is live, and the stock brush and pen are never
        // deleted. With no pen, RoundRect leaves the right and bottom edges
        // unfilled, so they are extended by one pixel.
        unsafe {
            SelectObject(self.hdc, HGDIOBJ(brush.0));
            SelectObject(self.hdc, GetStockObject(NULL_PEN));
            let _ = RoundRect(
                self.hdc,
                r.left,
                r.top,
                r.right + 1,
                r.bottom + 1,
                diameter,
                diameter,
            );
        }
    }

    fn measure(&mut self, text: &str, font: Font) -> f32 {
        self.select_font(font);
        let mut size = SIZE::default();
        // SAFETY: the DC, text and size are live.
        let _ = unsafe { GetTextExtentPoint32W(self.hdc, &wide(text), &mut size) };
        size.cx as f32
    }

    fn text(&mut self, text: &str, r: Rect, font: Font, colour: Colour) {
        self.select_font(font);
        let mut r = rect(r);
        // SAFETY: the DC, text and rectangle are live.
        unsafe {
            SetTextColor(self.hdc, colorref(colour));
            DrawTextW(
                self.hdc,
                &mut wide(text),
                &mut r,
                DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Editor;
    use crate::samples::PROGRAMS;
    use crate::ui::{self, HEIGHT, Theme, WIDTH};
    use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};

    #[test]
    fn the_window_is_drawn_into_a_bitmap() {
        let (width, height) = (WIDTH as i32, HEIGHT as i32);
        let mut gdi = Gdi::create(HWND::default(), &mut |_| {}).unwrap();
        let theme = Theme::new(false);
        let mut editor = Editor::new(PROGRAMS);
        editor.type_char('c');
        // SAFETY: the screen DC is released, and the memory DC and bitmap
        // deleted, before the test ends.
        unsafe {
            let screen = GetDC(None);
            let memory = CreateCompatibleDC(Some(screen));
            let bitmap = CreateCompatibleBitmap(screen, width, height);
            let old = SelectObject(memory, bitmap.into());
            gdi.draw_into(memory, width, height, &mut |canvas, w| {
                ui::paint(&editor, &theme, 1.0, w, canvas)
            });
            assert_eq!(GetPixel(memory, 2, 2), colorref(theme.panel));
            assert_eq!(GetPixel(memory, 30, 30), colorref(theme.field));
            SelectObject(memory, old);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(memory);
            ReleaseDC(None, screen);
        }
        assert_eq!(
            gdi.fonts.len(),
            4,
            "the bold field font, the row fonts and the small font"
        );
        gdi.resized(1, 1);
    }

    #[test]
    fn colorrefs_are_red_first() {
        assert_eq!(colorref(Colour(0x12, 0x34, 0x56)), COLORREF(0x0056_3412));
    }
}
