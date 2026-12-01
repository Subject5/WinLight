//! El material: dibuja una pieza de vidrio (rectángulo redondeado) sobre un contexto de Direct2D,
//! tomando como fondo una imagen de la pantalla.
//!
//! Cadena de efectos, toda en la GPU:
//!
//! ```text
//! pantalla ─► Crop ─► Border(clamp) ─► GaussianBlur ─► ColorMatrix(saturación) ─► Traslación
//!                                                                                     │
//!                         mapa de desplazamiento (lens.rs) ─► DisplacementMap ◄───────┘
//!                                                       (×3 con aberración cromática)
//! ```
//!
//! Encima: tinte, brillo del borde y un filo de contraste. Debajo: sombra suave.

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Result;
use windows_numerics::{Matrix3x2, Vector2};

use crate::fx;
use crate::gpu::bitmap_props;
use crate::lens::{self, Lens, Rim};

/// Aspecto del vidrio. Las medidas están en píxeles lógicos (se multiplican por `scale`).
#[derive(Clone, Debug, PartialEq)]
pub struct GlassStyle {
    pub corner_radius: f32,
    /// Desenfoque (desviación estándar).
    pub blur: f32,
    /// 1 = sin cambio; > 1 colores más vivos.
    pub saturation: f32,
    /// Aclarado aditivo del fondo (0..0,2).
    pub lift: f32,
    /// Desplazamiento máximo de la refracción en el canto.
    pub refraction: f32,
    /// Ancho de la franja curva del borde.
    pub bezel: f32,
    /// Separación de colores en el borde (0 = desactivada; 0,05..0,2 sutil).
    pub chroma: f32,
    /// Tinte encima del fondo, RGBA sin premultiplicar.
    pub tint: [f32; 4],
    /// Intensidad del brillo del borde (0..1).
    pub rim: f32,
    /// Opacidad de la sombra (0 = sin sombra).
    pub shadow: f32,
    pub dark: bool,
    /// DPI / 96.
    pub scale: f32,
}

impl GlassStyle {
    pub fn light(scale: f32) -> Self {
        Self {
            corner_radius: 28.0,
            blur: 4.0,
            saturation: 1.6,
            lift: 0.04,
            refraction: 22.0,
            bezel: 20.0,
            chroma: 0.08,
            tint: [1.0, 1.0, 1.0, 0.18],
            rim: 0.9,
            shadow: 0.28,
            dark: false,
            scale,
        }
    }

    pub fn dark(scale: f32) -> Self {
        Self { lift: 0.0, tint: [0.08, 0.08, 0.10, 0.38], rim: 0.75, shadow: 0.45, dark: true, ..Self::light(scale) }
    }

    fn px(&self, v: f32) -> f32 {
        v * self.scale
    }
}

#[derive(Clone, Copy, PartialEq)]
struct MapKey {
    w: u32,
    h: u32,
    radius: f32,
    lens: Lens,
}

#[derive(Clone, Copy, PartialEq)]
struct RimKey {
    w: u32,
    h: u32,
    radius: f32,
    rim: Rim,
}

pub struct GlassRenderer {
    crop: ID2D1Effect,
    border: ID2D1Effect,
    blur: ID2D1Effect,
    color: ID2D1Effect,
    shift: ID2D1Effect,
    displace: [ID2D1Effect; 3],
    channel: [ID2D1Effect; 3],
    sum: ID2D1Effect,
    shadow: ID2D1Effect,
    map: Option<(MapKey, ID2D1Bitmap1, f32)>,
    rim: Option<(RimKey, ID2D1Bitmap1)>,
    mask: Option<((u32, u32, f32), ID2D1Bitmap1)>,
}

impl GlassRenderer {
    pub fn new(dc: &ID2D1DeviceContext) -> Result<Self> {
        unsafe {
            let make = |id: &windows::core::GUID| dc.CreateEffect(id);
            let r = Self {
                crop: make(&CLSID_D2D1Crop)?,
                border: make(&CLSID_D2D1Border)?,
                blur: make(&CLSID_D2D1GaussianBlur)?,
                color: make(&CLSID_D2D1ColorMatrix)?,
                shift: make(&CLSID_D2D12DAffineTransform)?,
                displace: [
                    make(&CLSID_D2D1DisplacementMap)?,
                    make(&CLSID_D2D1DisplacementMap)?,
                    make(&CLSID_D2D1DisplacementMap)?,
                ],
                channel: [
                    make(&CLSID_D2D1ColorMatrix)?,
                    make(&CLSID_D2D1ColorMatrix)?,
                    make(&CLSID_D2D1ColorMatrix)?,
                ],
                sum: make(&CLSID_D2D1Composite)?,
                shadow: make(&CLSID_D2D1Shadow)?,
                map: None,
                rim: None,
                mask: None,
            };
            // conexiones fijas de la cadena
            r.border.SetInput(0, &r.crop.GetOutput()?, true);
            r.blur.SetInput(0, &r.border.GetOutput()?, true);
            r.color.SetInput(0, &r.blur.GetOutput()?, true);
            r.shift.SetInput(0, &r.color.GetOutput()?, true);
            fx::set_enum(&r.border, D2D1_BORDER_PROP_EDGE_MODE_X.0 as u32, D2D1_BORDER_EDGE_MODE_CLAMP.0)?;
            fx::set_enum(&r.border, D2D1_BORDER_PROP_EDGE_MODE_Y.0 as u32, D2D1_BORDER_EDGE_MODE_CLAMP.0)?;
            fx::set_enum(&r.blur, D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32, D2D1_BORDER_MODE_HARD.0)?;
            fx::set_bool(&r.color, D2D1_COLORMATRIX_PROP_CLAMP_OUTPUT.0 as u32, true)?;
            for k in 0..3 {
                let d = &r.displace[k];
                d.SetInput(0, &r.shift.GetOutput()?, true);
                fx::set_enum(d, D2D1_DISPLACEMENTMAP_PROP_X_CHANNEL_SELECT.0 as u32, D2D1_CHANNEL_SELECTOR_R.0)?;
                fx::set_enum(d, D2D1_DISPLACEMENTMAP_PROP_Y_CHANNEL_SELECT.0 as u32, D2D1_CHANNEL_SELECTOR_G.0)?;
                let c = &r.channel[k];
                c.SetInput(0, &d.GetOutput()?, true);
                fx::set_matrix5x4(c, D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32, fx::channel_matrix(k))?;
                // sobre los valores premultiplicados tal cual: las tres pasadas suman la imagen original
                fx::set_enum(c, D2D1_COLORMATRIX_PROP_ALPHA_MODE.0 as u32, D2D1_COLORMATRIX_ALPHA_MODE_STRAIGHT.0)?;
            }
            r.sum.SetInputCount(3)?;
            for k in 0..3 {
                r.sum.SetInput(k as u32, &r.channel[k].GetOutput()?, true);
            }
            fx::set_enum(&r.sum, D2D1_COMPOSITE_PROP_MODE.0 as u32, D2D1_COMPOSITE_MODE_PLUS.0)?;
            Ok(r)
        }
    }

    /// Dibuja la pieza en `dest` (píxeles del contexto). `source` es la imagen de la pantalla y
    /// `source_origin` el punto de esa imagen que queda exactamente detrás de `dest.left/top`.
    /// El contexto debe estar entre BeginDraw y EndDraw.
    pub fn draw(
        &mut self,
        dc: &ID2D1DeviceContext,
        source: &ID2D1Image,
        source_origin: (f32, f32),
        dest: D2D_RECT_F,
        style: &GlassStyle,
    ) -> Result<()> {
        let w = (dest.right - dest.left).round().max(1.0);
        let h = (dest.bottom - dest.top).round().max(1.0);
        let (iw, ih) = (w as u32, h as u32);
        let radius = style.px(style.corner_radius).min(w / 2.0).min(h / 2.0);
        let (sx, sy) = source_origin;
        let shape = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F { left: dest.left, top: dest.top, right: dest.left + w, bottom: dest.top + h },
            radiusX: radius,
            radiusY: radius,
        };

        unsafe {
            if style.shadow > 0.0 {
                self.draw_shadow(dc, iw, ih, radius, dest, style)?;
            }

            // 1. fondo desenfocado y saturado, llevado a coordenadas locales (0..w, 0..h)
            let lens = Lens {
                bezel: style.px(style.bezel).min(w.min(h) / 2.0),
                max_shift: style.px(style.refraction),
                ior: 1.5,
            };
            let blur = style.px(style.blur).max(0.0);
            let margin = 3.0 * blur + lens.max_shift + 4.0;
            self.crop.SetInput(0, source, true);
            fx::set_vec4(
                &self.crop,
                D2D1_CROP_PROP_RECT.0 as u32,
                [sx - margin, sy - margin, sx + w + margin, sy + h + margin],
            )?;
            fx::set_f32(&self.blur, D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, blur)?;
            fx::set_matrix5x4(
                &self.color,
                D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32,
                fx::saturation_matrix(style.saturation, style.lift),
            )?;
            fx::set_matrix3x2(
                &self.shift,
                D2D1_2DAFFINETRANSFORM_PROP_TRANSFORM_MATRIX.0 as u32,
                [1.0, 0.0, 0.0, 1.0, -sx, -sy],
            )?;

            // 2. refracción del borde
            let (map, scale) = self.lens_map(dc, iw, ih, radius, lens)?;
            let passes = if style.chroma > 0.0 { 3 } else { 1 };
            // pasada 0 = verde (la de referencia); 1 = rojo (dobla más); 2 = azul (dobla menos)
            let factors = [1.0, 1.0 + style.chroma, 1.0 - style.chroma];
            for (d, factor) in self.displace.iter().zip(factors).take(passes) {
                d.SetInput(1, &map, true);
                fx::set_f32(d, D2D1_DISPLACEMENTMAP_PROP_SCALE.0 as u32, scale * factor)?;
            }
            let glass: ID2D1Image = if passes == 3 {
                // canal R desde la pasada que más dobla, G desde la de referencia, B desde la que menos
                self.channel[0].SetInput(0, &self.displace[1].GetOutput()?, true);
                self.channel[1].SetInput(0, &self.displace[0].GetOutput()?, true);
                self.channel[2].SetInput(0, &self.displace[2].GetOutput()?, true);
                self.sum.GetOutput()?
            } else {
                self.displace[0].GetOutput()?
            };

            // 3. la imagen refractada rellena la forma redondeada (con antialias)
            let brush = dc.CreateImageBrush(
                &glass,
                &D2D1_IMAGE_BRUSH_PROPERTIES {
                    sourceRectangle: D2D_RECT_F { left: 0.0, top: 0.0, right: w, bottom: h },
                    extendModeX: D2D1_EXTEND_MODE_CLAMP,
                    extendModeY: D2D1_EXTEND_MODE_CLAMP,
                    interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
                },
                Some(&D2D1_BRUSH_PROPERTIES {
                    opacity: 1.0,
                    transform: Matrix3x2::translation(dest.left, dest.top),
                }),
            )?;
            dc.FillRoundedRectangle(&shape, &brush);

            // 4. tinte
            let [r, g, b, a] = style.tint;
            let tint = dc.CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a }, None)?;
            dc.FillRoundedRectangle(&shape, &tint);

            // 5. brillo del borde
            let rim = Rim {
                light: [0.35, 1.0],
                px: style.scale,
                glow: style.px(5.0),
                strength: style.rim,
            };
            let rim_bitmap = self.rim_bitmap(dc, iw, ih, radius, rim)?;
            dc.DrawBitmap(
                &rim_bitmap,
                Some(&shape.rect),
                1.0,
                D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                None,
                None,
            );

            // 6. filo de contraste: separa el vidrio de fondos de su mismo tono
            let edge_alpha = if style.dark { 0.45 } else { 0.10 };
            let edge = dc.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: edge_alpha }, None)?;
            let half = 0.5 * style.scale;
            let outline = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: shape.rect.left - half,
                    top: shape.rect.top - half,
                    right: shape.rect.right + half,
                    bottom: shape.rect.bottom + half,
                },
                radiusX: radius + half,
                radiusY: radius + half,
            };
            dc.DrawRoundedRectangle(&outline, &edge, style.scale, None);
        }
        Ok(())
    }

    unsafe fn draw_shadow(
        &mut self,
        dc: &ID2D1DeviceContext,
        w: u32,
        h: u32,
        radius: f32,
        dest: D2D_RECT_F,
        style: &GlassStyle,
    ) -> Result<()> {
        let key = (w, h, radius);
        if self.mask.as_ref().map(|(k, _)| *k) != Some(key) {
            let m = lens::coverage_mask(w, h, radius);
            let pixels: Vec<u32> = m.alpha.iter().map(|a| ((a * 255.0).round() as u32) << 24).collect();
            self.mask = Some((key, bitmap_bgra(dc, w, h, &pixels)?));
        }
        let (_, mask) = self.mask.as_ref().unwrap();
        unsafe {
            self.shadow.SetInput(0, mask, true);
            fx::set_f32(&self.shadow, D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32, style.px(16.0))?;
            fx::set_vec4(&self.shadow, D2D1_SHADOW_PROP_COLOR.0 as u32, [0.0, 0.0, 0.0, style.shadow])?;
            let offset = Vector2 { X: dest.left, Y: dest.top + style.px(8.0) };
            dc.DrawImage(
                &self.shadow.GetOutput()?,
                Some(&offset),
                None,
                D2D1_INTERPOLATION_MODE_LINEAR,
                D2D1_COMPOSITE_MODE_SOURCE_OVER,
            );
        }
        Ok(())
    }

    fn lens_map(&mut self, dc: &ID2D1DeviceContext, w: u32, h: u32, radius: f32, lens: Lens) -> Result<(ID2D1Bitmap1, f32)> {
        let key = MapKey { w, h, radius, lens };
        if let Some((k, b, s)) = &self.map {
            if *k == key {
                return Ok((b.clone(), *s));
            }
        }
        let field = lens::displacement_map(w, h, radius, &lens);
        let bitmap = bitmap_rgba_f32(dc, w, h, &field.rgba)?;
        self.map = Some((key, bitmap.clone(), field.scale));
        Ok((bitmap, field.scale))
    }

    fn rim_bitmap(&mut self, dc: &ID2D1DeviceContext, w: u32, h: u32, radius: f32, rim: Rim) -> Result<ID2D1Bitmap1> {
        let key = RimKey { w, h, radius, rim };
        if let Some((k, b)) = &self.rim {
            if *k == key {
                return Ok(b.clone());
            }
        }
        let m = lens::rim_mask(w, h, radius, &rim);
        // blanco premultiplicado: (a, a, a, a)
        let pixels: Vec<u32> = m
            .alpha
            .iter()
            .map(|a| {
                let v = (a * 255.0).round() as u32;
                v << 24 | v << 16 | v << 8 | v
            })
            .collect();
        let bitmap = bitmap_bgra(dc, w, h, &pixels)?;
        self.rim = Some((key, bitmap.clone()));
        Ok(bitmap)
    }
}

fn bitmap_bgra(dc: &ID2D1DeviceContext, w: u32, h: u32, pixels: &[u32]) -> Result<ID2D1Bitmap1> {
    let props = bitmap_props(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BITMAP_OPTIONS_NONE);
    unsafe { dc.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(pixels.as_ptr() as _), w * 4, &props) }
}

/// Mapa de desplazamiento en coma flotante (sin escalones). Si el driver no acepta el formato,
/// se cae a 8 bits por canal.
fn bitmap_rgba_f32(dc: &ID2D1DeviceContext, w: u32, h: u32, rgba: &[[f32; 4]]) -> Result<ID2D1Bitmap1> {
    let props = bitmap_props(DXGI_FORMAT_R32G32B32A32_FLOAT, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BITMAP_OPTIONS_NONE);
    let float = unsafe { dc.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(rgba.as_ptr() as _), w * 16, &props) };
    float.or_else(|_| {
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        let pixels: Vec<u32> = rgba.iter().map(|p| 0xFF00_0000 | q(p[0]) << 16 | q(p[1]) << 8 | q(p[2])).collect();
        bitmap_bgra(dc, w, h, &pixels)
    })
}
