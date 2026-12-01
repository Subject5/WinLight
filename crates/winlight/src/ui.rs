//! Medidas y dibujo de la interfaz (encima del vidrio): campo de búsqueda y lista de resultados.
//! Todas las medidas en píxeles lógicos; se multiplican por la escala del monitor.

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{HSTRING, Result, w};
use windows_numerics::Vector2;

use crate::textfield::TextField;

pub const WIDTH: f32 = 680.0;
pub const FIELD_H: f32 = 60.0;
pub const ROW_H: f32 = 46.0;
pub const HEADER_H: f32 = 30.0;
pub const LIST_PAD: f32 = 8.0;
pub const MAX_ROWS: usize = 8;
/// Margen transparente alrededor del vidrio, para la sombra.
pub const SHADOW_PAD: f32 = 40.0;
pub const ICON: f32 = 28.0;
const PLACEHOLDER: &str = "Búsqueda con WinLight";

pub fn panel_height(rows: usize) -> f32 {
    if rows == 0 { FIELD_H } else { FIELD_H + LIST_PAD + HEADER_H + rows as f32 * ROW_H + LIST_PAD }
}

pub fn max_panel_height() -> f32 {
    panel_height(MAX_ROWS)
}

/// Cápsula mientras solo está el campo; el panel con resultados conserva las mismas esquinas.
/// Un radio fijo deja que los mapas del vidrio se reutilicen mientras el panel crece (ver
/// `winlight_glass::material`): con un radio que cambiara habría que regenerarlos en cada cuadro.
pub fn corner_radius(_panel_h: f32) -> f32 {
    FIELD_H / 2.0
}

/// Fila de resultados bajo la coordenada `y` (lógica, desde el borde superior del vidrio).
pub fn row_at(y: f32, rows: usize) -> Option<usize> {
    let top = FIELD_H + LIST_PAD + HEADER_H;
    if y < top {
        return None;
    }
    let i = ((y - top) / ROW_H) as usize;
    (i < rows).then_some(i)
}

#[derive(Clone, Debug)]
pub enum Action {
    /// Abrir una app de AppsFolder.
    App(String),
}

pub struct Item {
    pub title: String,
    pub subtitle: String,
    pub action: Action,
}

impl Item {
    pub fn icon_id(&self) -> Option<&str> {
        match &self.action {
            Action::App(id) => Some(id),
        }
    }
}

pub struct View<'a> {
    pub field: &'a TextField,
    pub caret_visible: bool,
    pub section: &'a str,
    pub items: &'a [Item],
    pub icons: &'a [Option<ID2D1Bitmap1>],
    pub selected: usize,
    pub dark: bool,
    pub accent: [f32; 3],
}

pub struct Ui {
    dwrite: IDWriteFactory,
    scale: f32,
    field: IDWriteTextFormat,
    glyph: IDWriteTextFormat,
    title: IDWriteTextFormat,
    subtitle: IDWriteTextFormat,
    header: IDWriteTextFormat,
}

fn color(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

impl Ui {
    pub fn new(scale: f32) -> Result<Self> {
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let make = |family: &str, weight: DWRITE_FONT_WEIGHT, size: f32, trailing: bool| -> Result<IDWriteTextFormat> {
            unsafe {
                let f = dwrite.CreateTextFormat(
                    &HSTRING::from(family),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size * scale,
                    w!("es-es"),
                )?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                if trailing {
                    f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)?;
                }
                let sign = dwrite.CreateEllipsisTrimmingSign(&f)?;
                let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
                f.SetTrimming(&trimming, &sign)?;
                Ok(f)
            }
        };
        Ok(Self {
            field: make("Segoe UI Variable Display", DWRITE_FONT_WEIGHT_NORMAL, 22.0, false)?,
            glyph: make("Segoe Fluent Icons", DWRITE_FONT_WEIGHT_NORMAL, 19.0, false)?,
            title: make("Segoe UI Variable Text", DWRITE_FONT_WEIGHT_NORMAL, 15.0, false)?,
            subtitle: make("Segoe UI Variable Text", DWRITE_FONT_WEIGHT_NORMAL, 12.5, true)?,
            header: make("Segoe UI Variable Text", DWRITE_FONT_WEIGHT_SEMI_BOLD, 12.0, false)?,
            dwrite,
            scale,
        })
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn set_scale(&mut self, scale: f32) -> Result<()> {
        if (scale - self.scale).abs() > f32::EPSILON {
            *self = Self::new(scale)?;
        }
        Ok(())
    }

    /// Dibuja campo y resultados dentro de `glass` (píxeles del contexto).
    pub fn draw(&self, dc: &ID2D1DeviceContext, glass: D2D_RECT_F, v: &View) -> Result<()> {
        let s = self.scale;
        let fg = if v.dark { 1.0 } else { 0.0 };
        let [ar, ag, ab] = v.accent;
        unsafe {
            let primary = dc.CreateSolidColorBrush(&color(fg, fg, fg, 0.90), None)?;
            let secondary = dc.CreateSolidColorBrush(&color(fg, fg, fg, 0.55), None)?;
            let faint = dc.CreateSolidColorBrush(&color(fg, fg, fg, 0.12), None)?;
            let accent = dc.CreateSolidColorBrush(&color(ar, ag, ab, 1.0), None)?;
            let selection = dc.CreateSolidColorBrush(&color(ar, ag, ab, 0.35), None)?;
            let highlight = dc.CreateSolidColorBrush(&color(ar, ag, ab, if v.dark { 0.80 } else { 0.88 }), None)?;
            let on_accent = dc.CreateSolidColorBrush(&color(1.0, 1.0, 1.0, 0.97), None)?;
            let on_accent_dim = dc.CreateSolidColorBrush(&color(1.0, 1.0, 1.0, 0.75), None)?;

            dc.PushAxisAlignedClip(&glass, D2D1_ANTIALIAS_MODE_ALIASED);

            // --- campo ---
            let field = D2D_RECT_F { bottom: glass.top + FIELD_H * s, ..glass };
            let mid = (field.top + field.bottom) / 2.0;
            let icon_rect = D2D_RECT_F { left: field.left + 22.0 * s, right: field.left + 52.0 * s, ..field };
            dc.DrawText(&[0xE721], &self.glyph, &icon_rect, &secondary, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);

            let text_left = field.left + 56.0 * s;
            let text_w = field.right - 24.0 * s - text_left;
            let text = v.field.text();
            if text.is_empty() {
                let rect = D2D_RECT_F { left: text_left, ..field };
                dc.DrawText(&utf16(PLACEHOLDER), &self.field, &rect, &secondary, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
            }
            let layout = self.dwrite.CreateTextLayout(&utf16(text), &self.field, text_w, FIELD_H * s)?;
            if v.field.is_all_selected() {
                let mut m = DWRITE_TEXT_METRICS::default();
                layout.GetMetrics(&mut m)?;
                let sel = D2D_RECT_F {
                    left: text_left + m.left,
                    top: mid - 15.0 * s,
                    right: text_left + m.left + m.widthIncludingTrailingWhitespace,
                    bottom: mid + 15.0 * s,
                };
                dc.FillRectangle(&sel, &selection);
            }
            dc.DrawTextLayout(Vector2 { X: text_left, Y: field.top }, &layout, &primary, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            if v.caret_visible && !v.field.is_all_selected() {
                let (mut x, mut y) = (0.0f32, 0.0f32);
                let mut hit = DWRITE_HIT_TEST_METRICS::default();
                layout.HitTestTextPosition(v.field.caret_utf16(), false, &mut x, &mut y, &mut hit)?;
                let cx = (text_left + x).round() + 0.5 * s;
                let caret = D2D_RECT_F { left: cx - s, top: mid - 13.0 * s, right: cx + s, bottom: mid + 13.0 * s };
                dc.FillRectangle(&caret, &accent);
            }

            // --- resultados ---
            if !v.items.is_empty() {
                let sep = D2D_RECT_F {
                    left: glass.left + 18.0 * s,
                    top: field.bottom - 0.5 * s,
                    right: glass.right - 18.0 * s,
                    bottom: field.bottom + 0.5 * s,
                };
                dc.FillRectangle(&sep, &faint);
                let header = D2D_RECT_F {
                    left: glass.left + 24.0 * s,
                    top: field.bottom + LIST_PAD * s,
                    right: glass.right - 24.0 * s,
                    bottom: field.bottom + (LIST_PAD + HEADER_H) * s,
                };
                dc.DrawText(&utf16(v.section), &self.header, &header, &secondary, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);

                for (i, item) in v.items.iter().enumerate() {
                    let top = header.bottom + i as f32 * ROW_H * s;
                    let row = D2D_RECT_F { left: glass.left, top, right: glass.right, bottom: top + ROW_H * s };
                    if row.top > glass.bottom {
                        break;
                    }
                    let selected = i == v.selected;
                    if selected {
                        let r = 11.0 * s;
                        let pill = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: row.left + 8.0 * s,
                                top: row.top + 1.0 * s,
                                right: row.right - 8.0 * s,
                                bottom: row.bottom - 1.0 * s,
                            },
                            radiusX: r,
                            radiusY: r,
                        };
                        dc.FillRoundedRectangle(&pill, &highlight);
                    }
                    let icon_top = row.top + (ROW_H - ICON) / 2.0 * s;
                    let icon_rect = D2D_RECT_F {
                        left: row.left + 22.0 * s,
                        top: icon_top,
                        right: row.left + (22.0 + ICON) * s,
                        bottom: icon_top + ICON * s,
                    };
                    match v.icons.get(i).and_then(|b| b.as_ref()) {
                        Some(bitmap) => dc.DrawBitmap(
                            bitmap,
                            Some(&icon_rect),
                            1.0,
                            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                            None,
                            None,
                        ),
                        None => {
                            let r = 7.0 * s;
                            dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: icon_rect, radiusX: r, radiusY: r }, &faint);
                        }
                    }
                    let (title_brush, sub_brush) = if selected { (&on_accent, &on_accent_dim) } else { (&primary, &secondary) };
                    let title_rect = D2D_RECT_F { left: row.left + 62.0 * s, right: row.right - 150.0 * s, ..row };
                    dc.DrawText(&utf16(&item.title), &self.title, &title_rect, title_brush, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                    let sub_rect = D2D_RECT_F { left: row.right - 170.0 * s, right: row.right - 24.0 * s, ..row };
                    dc.DrawText(&utf16(&item.subtitle), &self.subtitle, &sub_rect, sub_brush, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                }
            }
            dc.PopAxisAlignedClip();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_map_back_to_indices() {
        let top = FIELD_H + LIST_PAD + HEADER_H;
        assert_eq!(row_at(top - 1.0, 3), None);
        assert_eq!(row_at(top + 1.0, 3), Some(0));
        assert_eq!(row_at(top + ROW_H * 2.5, 3), Some(2));
        assert_eq!(row_at(top + ROW_H * 3.5, 3), None);
    }

    #[test]
    fn capsule_when_empty() {
        assert_eq!(panel_height(0), FIELD_H);
        assert_eq!(corner_radius(FIELD_H), FIELD_H / 2.0);
        assert_eq!(corner_radius(panel_height(3)), FIELD_H / 2.0);
    }
}
