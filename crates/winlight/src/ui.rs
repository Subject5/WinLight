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
/// Lo más que puede llegar a mostrar `providers::results`: calculadora, mejor resultado, 4 apps,
/// 2 páginas de Configuración y 2 filas de web, en 5 secciones.
pub const MAX_ROWS: usize = 10;
pub const MAX_SECTIONS: usize = 7;
/// Margen transparente alrededor del vidrio, para la sombra.
pub const SHADOW_PAD: f32 = 40.0;
pub const ICON: f32 = 28.0;
const PLACEHOLDER: &str = "Búsqueda con WinLight";

/// Un renglón de la lista: el encabezado de una sección o un resultado (índice en `items`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Slot {
    Header(&'static str),
    Row(usize),
}

/// Renglones con su borde superior (lógico, desde el borde superior del vidrio). Los resultados
/// llegan ordenados por sección; cada sección nueva lleva su encabezado.
pub fn layout(items: &[Item]) -> Vec<(f32, Slot)> {
    let mut out = Vec::new();
    let mut y = FIELD_H + LIST_PAD;
    let mut section = "";
    for (i, item) in items.iter().enumerate() {
        if item.section != section {
            section = item.section;
            out.push((y, Slot::Header(section)));
            y += HEADER_H;
        }
        out.push((y, Slot::Row(i)));
        y += ROW_H;
    }
    out
}

pub fn panel_height(items: &[Item]) -> f32 {
    match layout(items).last() {
        None => FIELD_H,
        Some((top, Slot::Row(_))) => top + ROW_H + LIST_PAD,
        Some((top, Slot::Header(_))) => top + HEADER_H + LIST_PAD,
    }
}

/// Alto máximo del panel con `rows` filas como mucho (y todas las secciones posibles).
pub fn max_panel_height(rows: usize) -> f32 {
    FIELD_H + LIST_PAD + MAX_SECTIONS as f32 * HEADER_H + rows as f32 * ROW_H + LIST_PAD
}

/// Cuántas filas caben en un monitor de `available_h` px lógicos de alto útil: el panel no pasa del
/// 72 % (abre a un quinto de la altura y deja aire abajo). Entre 4 y `MAX_ROWS`.
pub fn rows_that_fit(available_h: f32) -> usize {
    let room = available_h * 0.72 - (FIELD_H + 2.0 * LIST_PAD + MAX_SECTIONS as f32 * HEADER_H);
    ((room / ROW_H).floor().max(0.0) as usize).clamp(4, MAX_ROWS)
}

/// Cápsula mientras solo está el campo; el panel con resultados conserva las mismas esquinas.
/// Un radio fijo deja que los mapas del vidrio se reutilicen mientras el panel crece (ver
/// `winlight_glass::material`): con un radio que cambiara habría que regenerarlos en cada cuadro.
pub fn corner_radius(_panel_h: f32) -> f32 {
    FIELD_H / 2.0
}

/// Resultado bajo la coordenada `y` (lógica, desde el borde superior del vidrio).
pub fn row_at(y: f32, items: &[Item]) -> Option<usize> {
    layout(items).into_iter().find_map(|(top, slot)| match slot {
        Slot::Row(i) if y >= top && y < top + ROW_H => Some(i),
        _ => None,
    })
}

#[derive(Clone, Debug)]
pub enum Action {
    /// Abrir una app de AppsFolder.
    App(String),
    /// Abrir una URI: página de Configuración (`ms-settings:`), sitio o búsqueda web.
    Open(String),
    /// Copiar texto al portapapeles (el resultado de la calculadora).
    Copy(String),
    /// Un archivo o carpeta: Enter lo abre, Ctrl+Enter lo muestra en el Explorador.
    File(String),
}

#[derive(Clone, Debug)]
pub enum Icon {
    /// El icono que da el shell para este "nombre analizable": una ruta de archivo o
    /// `shell:AppsFolder\<id>` para una app.
    Shell(String),
    /// Un glifo de Segoe Fluent Icons en un cuadrado redondeado.
    Glyph(u16),
}

pub struct Item {
    pub title: String,
    pub subtitle: String,
    pub action: Action,
    pub icon: Icon,
    pub section: &'static str,
}

impl Item {
    /// Nombre analizable cuyo icono hay que pedirle al shell, si corresponde.
    pub fn icon_id(&self) -> Option<&str> {
        match &self.icon {
            Icon::Shell(name) => Some(name),
            Icon::Glyph(_) => None,
        }
    }
}

pub struct View<'a> {
    pub field: &'a TextField,
    pub caret_visible: bool,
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
    /// Glifo centrado dentro del cuadrado del icono.
    badge: IDWriteTextFormat,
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
            badge: {
                let f = make("Segoe Fluent Icons", DWRITE_FONT_WEIGHT_NORMAL, 15.0, false)?;
                unsafe { f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)? };
                f
            },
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
            let on_accent_faint = dc.CreateSolidColorBrush(&color(1.0, 1.0, 1.0, 0.22), None)?;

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
            let text_layout = self.dwrite.CreateTextLayout(&utf16(text), &self.field, text_w, FIELD_H * s)?;
            if v.field.is_all_selected() {
                let mut m = DWRITE_TEXT_METRICS::default();
                text_layout.GetMetrics(&mut m)?;
                let sel = D2D_RECT_F {
                    left: text_left + m.left,
                    top: mid - 15.0 * s,
                    right: text_left + m.left + m.widthIncludingTrailingWhitespace,
                    bottom: mid + 15.0 * s,
                };
                dc.FillRectangle(&sel, &selection);
            }
            dc.DrawTextLayout(Vector2 { X: text_left, Y: field.top }, &text_layout, &primary, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            if v.caret_visible && !v.field.is_all_selected() {
                let (mut x, mut y) = (0.0f32, 0.0f32);
                let mut hit = DWRITE_HIT_TEST_METRICS::default();
                text_layout.HitTestTextPosition(v.field.caret_utf16(), false, &mut x, &mut y, &mut hit)?;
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

                for (top, slot) in layout(v.items) {
                    let top = glass.top + top * s;
                    if top > glass.bottom {
                        break;
                    }
                    let i = match slot {
                        Slot::Header(name) => {
                            let header = D2D_RECT_F {
                                left: glass.left + 24.0 * s,
                                top,
                                right: glass.right - 24.0 * s,
                                bottom: top + HEADER_H * s,
                            };
                            dc.DrawText(&utf16(name), &self.header, &header, &secondary, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                            continue;
                        }
                        Slot::Row(i) => i,
                    };
                    let item = &v.items[i];
                    let row = D2D_RECT_F { left: glass.left, top, right: glass.right, bottom: top + ROW_H * s };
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
                    let (title_brush, sub_brush) = if selected { (&on_accent, &on_accent_dim) } else { (&primary, &secondary) };
                    let badge = D2D1_ROUNDED_RECT { rect: icon_rect, radiusX: 7.0 * s, radiusY: 7.0 * s };
                    match (&item.icon, v.icons.get(i).and_then(|b| b.as_ref())) {
                        (Icon::Shell(_), Some(bitmap)) => dc.DrawBitmap(
                            bitmap,
                            Some(&icon_rect),
                            1.0,
                            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                            None,
                            None,
                        ),
                        (Icon::Shell(_), None) => dc.FillRoundedRectangle(&badge, &faint),
                        (&Icon::Glyph(g), _) => {
                            dc.FillRoundedRectangle(&badge, if selected { &on_accent_faint } else { &faint });
                            dc.DrawText(&[g], &self.badge, &icon_rect, title_brush, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                        }
                    }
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

    fn item(section: &'static str) -> Item {
        Item { title: String::new(), subtitle: String::new(), action: Action::Copy(String::new()), icon: Icon::Glyph(0), section }
    }

    #[test]
    fn headers_open_each_section() {
        let items = [item("A"), item("A"), item("B")];
        let slots: Vec<Slot> = layout(&items).into_iter().map(|(_, s)| s).collect();
        assert_eq!(slots, [Slot::Header("A"), Slot::Row(0), Slot::Row(1), Slot::Header("B"), Slot::Row(2)]);
        assert_eq!(panel_height(&items), FIELD_H + LIST_PAD + 2.0 * HEADER_H + 3.0 * ROW_H + LIST_PAD);
    }

    #[test]
    fn rows_map_back_to_indices() {
        let items = [item("A"), item("B")];
        let first = FIELD_H + LIST_PAD + HEADER_H;
        assert_eq!(row_at(first - 1.0, &items), None); // encabezado
        assert_eq!(row_at(first + 1.0, &items), Some(0));
        let second = first + ROW_H + HEADER_H;
        assert_eq!(row_at(second - 1.0, &items), None); // encabezado de B
        assert_eq!(row_at(second + 1.0, &items), Some(1));
        assert_eq!(row_at(second + ROW_H + 1.0, &items), None);
    }

    #[test]
    fn capsule_when_empty_and_max_fits() {
        assert_eq!(panel_height(&[]), FIELD_H);
        assert_eq!(corner_radius(FIELD_H), FIELD_H / 2.0);
        let full: Vec<Item> = (0..MAX_ROWS).map(|i| item(["A", "B", "C", "D", "E", "F", "G"][i % MAX_SECTIONS])).collect();
        let sorted: Vec<Item> = { let mut v = full; v.sort_by_key(|i| i.section); v };
        assert!(panel_height(&sorted) <= max_panel_height(MAX_ROWS));
        assert_eq!(rows_that_fit(2000.0), MAX_ROWS);
        assert_eq!(rows_that_fit(500.0), 4);
        // 1080p al 100 % (área útil ~1032): el panel lleno cabe en el 72 %
        assert!(max_panel_height(rows_that_fit(1032.0)) <= 1032.0 * 0.72);
    }
}
