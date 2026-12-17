//! Drawing with Direct2D, with DirectWrite text.
//!
//! The window has a Direct2D render target of its own, which presents without
//! waiting for the display's refresh, as GDI does.

use std::collections::HashMap;

use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_U, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_IMMEDIATELY,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT, D2D1CreateFactory, ID2D1Factory,
    ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::w;

use super::{Draw, Renderer};
use crate::ui::{Canvas, Colour, Font, Rect};

/// Direct2D and DirectWrite state kept between frames.
pub struct Direct2D {
    factory: ID2D1Factory,
    write: IDWriteFactory,
    /// The render target and its one brush, made on first paint and again
    /// whenever the device is lost.
    target: Option<(ID2D1HwndRenderTarget, ID2D1SolidColorBrush)>,
    formats: HashMap<(u32, bool), IDWriteTextFormat>,
}

fn colour_f(colour: Colour) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: f32::from(colour.0) / 255.0,
        g: f32::from(colour.1) / 255.0,
        b: f32::from(colour.2) / 255.0,
        a: 1.0,
    }
}

fn rect_f(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

impl Renderer for Direct2D {
    fn create(hwnd: HWND, mark: &mut dyn FnMut(&'static str)) -> windows::core::Result<Self> {
        // SAFETY: plain values; no options.
        let factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }?;
        mark("d2d_factory");
        // SAFETY: a plain value.
        let write: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }?;
        mark("dwrite_factory");
        let mut renderer = Direct2D {
            factory,
            write,
            target: None,
            formats: HashMap::new(),
        };
        renderer.target(hwnd)?;
        Ok(renderer)
    }

    fn paint(&mut self, hwnd: HWND, draw: &mut Draw) {
        let mut paint = PAINTSTRUCT::default();
        // SAFETY: the window is live and the structure is a live local.
        unsafe { BeginPaint(hwnd, &mut paint) };
        if let Ok((target, brush)) = self.target(hwnd) {
            let mut client = RECT::default();
            // SAFETY: the pointer is to a live local.
            let _ = unsafe { GetClientRect(hwnd, &mut client) };
            // SAFETY: the target is live.
            unsafe { target.BeginDraw() };
            let mut canvas = Direct2DCanvas {
                target: &target,
                brush: &brush,
                write: &self.write,
                formats: &mut self.formats,
            };
            draw(&mut canvas, client.right as f32);
            // SAFETY: the target is live and drawing; no tags are wanted.
            let result = unsafe { target.EndDraw(None, None) };
            if result.is_err_and(|e| e.code() == D2DERR_RECREATE_TARGET) {
                self.target = None;
            }
        }
        // SAFETY: the structure came from BeginPaint.
        let _ = unsafe { EndPaint(hwnd, &paint) };
    }

    fn resized(&mut self, width: u32, height: u32) {
        if let Some((target, _)) = &self.target {
            // SAFETY: the size is a live local.
            let _ = unsafe { target.Resize(&D2D_SIZE_U { width, height }) };
        }
    }
}

impl Direct2D {
    /// The render target and brush, made if need be.
    fn target(
        &mut self,
        hwnd: HWND,
    ) -> windows::core::Result<(ID2D1HwndRenderTarget, ID2D1SolidColorBrush)> {
        if let Some(target) = &self.target {
            return Ok(target.clone());
        }
        let mut client = RECT::default();
        // SAFETY: the pointer is to a live local.
        unsafe { GetClientRect(hwnd, &mut client) }?;
        // At 96 DPI, Direct2D's units are physical pixels, as the canvas's are.
        let properties = D2D1_RENDER_TARGET_PROPERTIES {
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        let window = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U {
                width: client.right.max(1) as u32,
                height: client.bottom.max(1) as u32,
            },
            presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
        };
        // SAFETY: both property structures are live locals.
        let target = unsafe { self.factory.CreateHwndRenderTarget(&properties, &window) }?;
        // SAFETY: the colour is a live local; no brush properties.
        let brush = unsafe { target.CreateSolidColorBrush(&colour_f(Colour(0, 0, 0)), None) }?;
        self.target = Some((target.clone(), brush.clone()));
        Ok((target, brush))
    }
}

struct Direct2DCanvas<'a> {
    target: &'a ID2D1HwndRenderTarget,
    brush: &'a ID2D1SolidColorBrush,
    write: &'a IDWriteFactory,
    formats: &'a mut HashMap<(u32, bool), IDWriteTextFormat>,
}

impl Direct2DCanvas<'_> {
    fn format(&mut self, font: Font) -> Option<IDWriteTextFormat> {
        if let Some(format) = self.formats.get(&font.key()) {
            return Some(format.clone());
        }
        let weight = if font.bold {
            DWRITE_FONT_WEIGHT_SEMI_BOLD
        } else {
            DWRITE_FONT_WEIGHT_NORMAL
        };
        // SAFETY: the strings are static; no collection means the system's.
        let format = unsafe {
            self.write.CreateTextFormat(
                w!("Segoe UI"),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                font.size,
                w!(""),
            )
        }
        .ok()?;
        // SAFETY: the format is live; these take plain values.
        unsafe {
            let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        }
        self.formats.insert(font.key(), format.clone());
        Some(format)
    }

    fn colour(&self, colour: Colour) {
        // SAFETY: the brush and colour are live.
        unsafe { self.brush.SetColor(&colour_f(colour)) };
    }
}

impl Canvas for Direct2DCanvas<'_> {
    fn clear(&mut self, colour: Colour) {
        // SAFETY: the target is drawing and the colour is a live local.
        unsafe { self.target.Clear(Some(&colour_f(colour))) };
    }

    fn fill(&mut self, r: Rect, colour: Colour) {
        self.colour(colour);
        // SAFETY: the target is drawing; the rectangle and brush are live.
        unsafe { self.target.FillRectangle(&rect_f(r), self.brush) };
    }

    fn fill_rounded(&mut self, r: Rect, radius: f32, colour: Colour) {
        self.colour(colour);
        let rounded = D2D1_ROUNDED_RECT {
            rect: rect_f(r),
            radiusX: radius,
            radiusY: radius,
        };
        // SAFETY: the target is drawing; the shape and brush are live.
        unsafe { self.target.FillRoundedRectangle(&rounded, self.brush) };
    }

    fn measure(&mut self, text: &str, font: Font) -> f32 {
        let Some(format) = self.format(font) else {
            return 0.0;
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: the text and format are live.
        let Ok(layout) = (unsafe { self.write.CreateTextLayout(&wide, &format, 1.0e6, 1.0e4) })
        else {
            return 0.0;
        };
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: the metrics are a live local.
        let _ = unsafe { layout.GetMetrics(&mut metrics) };
        metrics.widthIncludingTrailingWhitespace
    }

    fn text(&mut self, text: &str, r: Rect, font: Font, colour: Colour) {
        let Some(format) = self.format(font) else {
            return;
        };
        self.colour(colour);
        let wide: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: the target is drawing; the text, format, rectangle and brush
        // are live.
        unsafe {
            self.target.DrawText(
                &wide,
                &format,
                &rect_f(r),
                self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            )
        };
    }
}
