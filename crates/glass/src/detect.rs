//! ¿Cambió de verdad lo que hay detrás del vidrio?
//!
//! Las "zonas cambiadas" que informa la captura no alcanzan: una ventana excluida de la captura igual
//! marca su zona como cambiada cada vez que presenta un cuadro, y el sistema fusiona esa zona con otras.
//! Así, cada dibujo del vidrio provocaría un cuadro "nuevo" y otro dibujo, en bucle.
//!
//! La solución es mirar el contenido: la zona detrás del vidrio se reduce a una miniatura (1/8 del
//! tamaño, con filtro de calidad para que ningún píxel se pierda) y se compara con la anterior. El
//! vidrio está desenfocado, así que lo que no cambia la miniatura tampoco cambia lo que se ve.

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Result;
use windows_numerics::Vector2;

use crate::fx;
use crate::gpu::{Gpu, bitmap_props};

const FACTOR: f32 = 8.0;
/// Diferencia mínima (0..255) en algún canal para considerar que hubo cambio.
const THRESHOLD: u8 = 2;

#[derive(Default)]
pub struct ChangeDetector {
    crop: Option<ID2D1Effect>,
    scale: Option<ID2D1Effect>,
    target: Option<(ID2D1Bitmap1, ID2D1Bitmap1)>,
    size: (u32, u32),
    region: [i32; 4],
    last: Vec<u8>,
}

impl ChangeDetector {
    /// Olvida la última miniatura: la próxima comparación dirá "cambió".
    pub fn reset(&mut self) {
        self.last.clear();
    }

    /// Compara la zona `region` (coordenadas de `source`) con la de la última llamada.
    pub fn changed(&mut self, gpu: &Gpu, source: &ID2D1Image, region: D2D_RECT_F) -> Result<bool> {
        let dc = &gpu.dc;
        let key = [region.left as i32, region.top as i32, region.right as i32, region.bottom as i32];
        let size = (
            ((region.right - region.left) / FACTOR).ceil().max(1.0) as u32,
            ((region.bottom - region.top) / FACTOR).ceil().max(1.0) as u32,
        );
        if key != self.region || size != self.size {
            // otra zona (la ventana se movió o el panel creció): no hay con qué comparar
            self.region = key;
            self.last.clear();
        }
        unsafe {
            if self.crop.is_none() {
                let crop = dc.CreateEffect(&CLSID_D2D1Crop)?;
                let scale = dc.CreateEffect(&CLSID_D2D1Scale)?;
                scale.SetInput(0, &crop.GetOutput()?, true);
                fx::set_enum(
                    &scale,
                    D2D1_SCALE_PROP_INTERPOLATION_MODE.0 as u32,
                    D2D1_SCALE_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC.0,
                )?;
                self.crop = Some(crop);
                self.scale = Some(scale);
            }
            if self.size != size || self.target.is_none() {
                let target = gpu.offscreen_target(size.0, size.1)?;
                let props = bitmap_props(
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    D2D1_ALPHA_MODE_PREMULTIPLIED,
                    D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                );
                let cpu = dc.CreateBitmap(D2D_SIZE_U { width: size.0, height: size.1 }, None, 0, &props)?;
                self.target = Some((target, cpu));
                self.size = size;
                self.last.clear();
            }
            let crop = self.crop.as_ref().unwrap();
            let scale = self.scale.as_ref().unwrap();
            crop.SetInput(0, source, true);
            fx::set_vec4(crop, D2D1_CROP_PROP_RECT.0 as u32, [region.left, region.top, region.right, region.bottom])?;
            let k = 1.0 / FACTOR;
            fx::set_raw_vec2(scale, D2D1_SCALE_PROP_SCALE.0 as u32, [k, k])?;
            let (target, cpu) = self.target.as_ref().unwrap();
            dc.SetTarget(target);
            dc.BeginDraw();
            dc.Clear(Some(&D2D1_COLOR_F::default()));
            dc.DrawImage(
                &scale.GetOutput()?,
                Some(&Vector2 { X: -region.left * k, Y: -region.top * k }),
                None,
                D2D1_INTERPOLATION_MODE_LINEAR,
                D2D1_COMPOSITE_MODE_SOURCE_OVER,
            );
            let ended = dc.EndDraw(None, None);
            dc.SetTarget(None);
            ended?;
            cpu.CopyFromBitmap(None, target, None)?;
            let mapped = cpu.Map(D2D1_MAP_OPTIONS_READ)?;
            let row = size.0 as usize * 4;
            let mut now = Vec::with_capacity(row * size.1 as usize);
            for y in 0..size.1 as usize {
                now.extend_from_slice(std::slice::from_raw_parts(mapped.bits.add(y * mapped.pitch as usize), row));
            }
            cpu.Unmap()?;
            let changed = self.last.len() != now.len()
                || self.last.iter().zip(&now).any(|(a, b)| a.abs_diff(*b) > THRESHOLD);
            self.last = now;
            Ok(changed)
        }
    }
}
