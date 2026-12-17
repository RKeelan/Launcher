//! The renderers: GDI with ClearType text, the default, and Direct2D with
//! DirectWrite text, built with the `direct2d` feature. Each draws what
//! [`crate::ui::paint`] describes.

#[cfg(feature = "direct2d")]
pub mod direct2d;
#[cfg(any(test, not(feature = "direct2d")))]
pub mod gdi;

use windows::Win32::Foundation::HWND;

use crate::ui::Canvas;

/// Draws the window's contents on a canvas the given number of physical
/// pixels wide.
pub type Draw<'a> = dyn FnMut(&mut dyn Canvas, f32) + 'a;

/// A way of painting the window.
pub trait Renderer: Sized {
    /// Prepares to paint `hwnd`, calling `mark` with the name of each step
    /// of the preparation as it finishes, for timing.
    fn create(hwnd: HWND, mark: &mut dyn FnMut(&'static str)) -> windows::core::Result<Self>;
    /// Paints the window in response to `WM_PAINT`, calling `draw` to draw
    /// its contents, and presents the result.
    fn paint(&mut self, hwnd: HWND, draw: &mut Draw);
    /// The window's client area is now `width` by `height` pixels.
    fn resized(&mut self, width: u32, height: u32);
}

/// The renderer this build uses.
#[cfg(feature = "direct2d")]
pub type Active = direct2d::Direct2D;
/// The renderer this build uses.
#[cfg(not(feature = "direct2d"))]
pub type Active = gdi::Gdi;
