//! Contenido de una ventana `WS_EX_NOREDIRECTIONBITMAP` con DirectComposition: una swap chain con
//! transparencia por píxel colgada de un visual. El visual se puede animar (opacidad, escala) sin
//! redibujar.

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::Result;
use windows_numerics::Matrix3x2;

use crate::gpu::Gpu;

pub struct CompositionSurface {
    /// Duración del último EndDraw y del último Present (diagnóstico).
    pub last_timing: (std::time::Duration, std::time::Duration),
    swap: IDXGISwapChain1,
    target: Option<ID2D1Bitmap1>,
    size: (u32, u32),
    device: IDCompositionDevice,
    _target: IDCompositionTarget,
    visual: IDCompositionVisual,
    effects: IDCompositionEffectGroup,
}

impl CompositionSurface {
    pub fn new(gpu: &Gpu, hwnd: HWND, width: u32, height: u32) -> Result<Self> {
        let size = (width.max(1), height.max(1));
        let swap = gpu.create_composition_swapchain(size.0, size.1)?;
        unsafe {
            let device: IDCompositionDevice = DCompositionCreateDevice(&gpu.dxgi)?;
            let target = device.CreateTargetForHwnd(hwnd, true)?;
            let visual = device.CreateVisual()?;
            let effects = device.CreateEffectGroup()?;
            visual.SetContent(&swap)?;
            visual.SetEffect(&effects)?;
            target.SetRoot(&visual)?;
            device.Commit()?;
            Ok(Self { last_timing: Default::default(), swap, target: None, size, device, _target: target, visual, effects })
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn resize(&mut self, gpu: &Gpu, width: u32, height: u32) -> Result<()> {
        let size = (width.max(1), height.max(1));
        if size == self.size {
            return Ok(());
        }
        unsafe {
            gpu.dc.SetTarget(None);
            self.target = None;
            self.swap.ResizeBuffers(0, size.0, size.1, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
        }
        self.size = size;
        Ok(())
    }

    /// Dibuja un cuadro (el contexto empieza transparente) y lo presenta sincronizado con la pantalla.
    pub fn draw(&mut self, gpu: &Gpu, f: impl FnOnce(&ID2D1DeviceContext) -> Result<()>) -> Result<()> {
        if self.target.is_none() {
            self.target = Some(gpu.swapchain_target(&self.swap)?);
        }
        let dc = &gpu.dc;
        unsafe {
            dc.SetTarget(self.target.as_ref().unwrap());
            dc.BeginDraw();
            dc.Clear(Some(&D2D1_COLOR_F::default()));
            let drawn = f(dc);
            let t = std::time::Instant::now();
            let ended = dc.EndDraw(None, None);
            let end_time = t.elapsed();
            dc.SetTarget(None);
            drawn?;
            ended?;
            let t = std::time::Instant::now();
            // sin esperar el refresco: el compositor del sistema ya sincroniza con la pantalla
            let presented = self.swap.Present(0, DXGI_PRESENT(0)).ok();
            self.last_timing = (end_time, t.elapsed());
            presented
        }
    }

    /// Opacidad y escala (alrededor de `center`, en píxeles) de todo el contenido. Lo aplica el
    /// compositor del sistema: no hace falta redibujar.
    pub fn set_presentation(&self, opacity: f32, scale: f32, center: (f32, f32)) -> Result<()> {
        let (cx, cy) = center;
        let m = Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: cx - cx * scale, M32: cy - cy * scale };
        unsafe {
            self.effects.SetOpacity2(opacity.clamp(0.0, 1.0))?;
            self.visual.SetTransform2(&m)?;
            self.device.Commit()
        }
    }
}

/// Dibuja en un bitmap fuera de pantalla (para guardar PNG).
pub fn draw_offscreen(
    gpu: &Gpu,
    width: u32,
    height: u32,
    f: impl FnOnce(&ID2D1DeviceContext) -> Result<()>,
) -> Result<ID2D1Bitmap1> {
    let bitmap = gpu.offscreen_target(width, height)?;
    let dc = &gpu.dc;
    unsafe {
        dc.SetTarget(&bitmap);
        dc.BeginDraw();
        dc.Clear(Some(&D2D1_COLOR_F::default()));
        let drawn = f(dc);
        let ended = dc.EndDraw(None, None);
        dc.SetTarget(None);
        drawn?;
        ended?;
    }
    Ok(bitmap)
}
