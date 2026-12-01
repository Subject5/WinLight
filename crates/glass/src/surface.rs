//! Contenido de una ventana `WS_EX_NOREDIRECTIONBITMAP` con DirectComposition: una swap chain con
//! transparencia por píxel colgada de un visual. El visual se puede animar (opacidad, escala) sin
//! redibujar.
//!
//! La swap chain avisa (objeto de espera, "frame latency waitable object") cuándo acepta un cuadro
//! nuevo. Quien dibuja no debe bloquearse dentro de `Present` (con la captura de pantalla activa esa
//! espera llegaba a 30 ms, y algunos drivers la hacen con la CPU girando): pregunta con
//! [`CompositionSurface::ready`] y, si no está lista, espera el aviso en su bucle de mensajes
//! ([`CompositionSurface::waitable`]) sin dejar de atender el teclado.

use windows::Win32::Foundation::{HANDLE, HWND, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::core::{Interface, Result};
use windows_numerics::Matrix3x2;

use crate::gpu::Gpu;

pub struct CompositionSurface {
    /// Duración del último EndDraw y del último Present (diagnóstico).
    pub last_timing: (std::time::Duration, std::time::Duration),
    swap: IDXGISwapChain1,
    waitable: Option<HANDLE>,
    /// Ya se consumió un aviso de "lista" y todavía no se presentó el cuadro correspondiente.
    token: bool,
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
        let waitable = swap.cast::<IDXGISwapChain2>().ok().and_then(|s2| unsafe {
            s2.SetMaximumFrameLatency(1).ok()?;
            let h = s2.GetFrameLatencyWaitableObject();
            (!h.is_invalid()).then_some(h)
        });
        unsafe {
            let device: IDCompositionDevice = DCompositionCreateDevice(&gpu.dxgi)?;
            let target = device.CreateTargetForHwnd(hwnd, true)?;
            let visual = device.CreateVisual()?;
            let effects = device.CreateEffectGroup()?;
            visual.SetContent(&swap)?;
            visual.SetEffect(&effects)?;
            target.SetRoot(&visual)?;
            device.Commit()?;
            Ok(Self {
                last_timing: Default::default(),
                swap,
                waitable,
                token: false,
                target: None,
                size,
                device,
                _target: target,
                visual,
                effects,
            })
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
            let flags = if self.waitable.is_some() {
                DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT
            } else {
                DXGI_SWAP_CHAIN_FLAG(0)
            };
            self.swap.ResizeBuffers(0, size.0, size.1, DXGI_FORMAT_UNKNOWN, flags)?;
        }
        self.size = size;
        Ok(())
    }

    /// Objeto que se señala cuando la swap chain acepta un cuadro nuevo (para esperarlo junto con
    /// los mensajes). `None` si el sistema no lo ofrece: entonces siempre está "lista".
    pub fn waitable(&self) -> Option<HANDLE> {
        self.waitable
    }

    /// ¿Se puede dibujar sin que `Present` bloquee? Consume el aviso (queda reservado hasta el
    /// próximo `draw`).
    pub fn ready(&mut self) -> bool {
        if self.token {
            return true;
        }
        match self.waitable {
            None => true,
            Some(h) => {
                self.token = unsafe { WaitForSingleObject(h, 0) } == WAIT_OBJECT_0;
                self.token
            }
        }
    }

    /// Quien esperó el objeto de [`waitable`](Self::waitable) fuera (y lo vio señalado) avisa aquí:
    /// esa espera ya consumió el aviso.
    pub fn signaled(&mut self) {
        self.token = true;
    }

    /// Dibuja un cuadro (el contexto empieza transparente) y lo presenta sin bloquear. Llamar solo
    /// con [`ready`](Self::ready) en `true`. Devuelve `false` si el compositor todavía no podía
    /// recibirlo (el cuadro se descarta): reintentar en el próximo refresco de pantalla.
    pub fn draw(&mut self, gpu: &Gpu, f: impl FnOnce(&ID2D1DeviceContext) -> Result<()>) -> Result<bool> {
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
            // sin esperar el refresco (el compositor ya sincroniza con la pantalla) y sin bloquear si el
            // compositor está ocupado: con la captura activa, esa espera llegaba a 30 ms por cuadro
            let hr = self.swap.Present(0, DXGI_PRESENT_DO_NOT_WAIT);
            self.last_timing = (end_time, t.elapsed());
            if hr == DXGI_ERROR_WAS_STILL_DRAWING {
                return Ok(false);
            }
            self.token = false;
            hr.ok().map(|_| true)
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
