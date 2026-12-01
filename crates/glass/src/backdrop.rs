//! Lo que hay "detrás" del vidrio: la pantalla en vivo o un fondo de prueba fijo.

use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO};
use windows::core::{Interface, Result, w};
use windows_numerics::Vector2;

use crate::capture::{self, ScreenCapture};
use crate::gpu::{Gpu, bitmap_props};

/// Qué cambió en la pantalla con un cuadro nuevo (coordenadas de pantalla).
#[derive(Debug, Clone)]
pub enum Change {
    /// Windows no lo informa (anterior a 11 24H2): hay que suponer que cambió todo.
    Unknown,
    Rects(Vec<RECT>),
}

impl Change {
    /// ¿El cambio toca `area`? (con un margen, porque el desenfoque y la refracción leen alrededor)
    pub fn touches(&self, area: RECT, margin: i32) -> bool {
        match self {
            Change::Unknown => true,
            Change::Rects(rects) => rects.iter().any(|r| {
                r.left < area.right + margin
                    && r.right > area.left - margin
                    && r.top < area.bottom + margin
                    && r.bottom > area.top - margin
            }),
        }
    }
}

enum Source {
    /// Copia propia del último cuadro capturado (el cuadro original vuelve enseguida al sistema).
    Live { capture: ScreenCapture, copy: Option<(ID3D11Texture2D, ID2D1Bitmap1)> },
    Static { bitmap: ID2D1Bitmap1 },
}

pub struct Backdrop {
    pub monitor: HMONITOR,
    /// Esquina superior izquierda del monitor en coordenadas de pantalla.
    pub origin: POINT,
    /// Tamaño del monitor en píxeles.
    pub size: (u32, u32),
    source: Source,
}

fn monitor_rect(monitor: HMONITOR) -> (POINT, (u32, u32)) {
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(monitor, &mut mi);
    }
    let r = mi.rcMonitor;
    (POINT { x: r.left, y: r.top }, ((r.right - r.left) as u32, (r.bottom - r.top) as u32))
}

impl Backdrop {
    /// Captura en vivo de `monitor`. `notify` se llama (desde otro hilo) con cada cuadro nuevo.
    pub fn live(gpu: &Gpu, monitor: HMONITOR, notify: Arc<dyn Fn() + Send + Sync>) -> Result<Self> {
        let (origin, size) = monitor_rect(monitor);
        let capture = ScreenCapture::start(&gpu.d3d, monitor, notify)?;
        Ok(Self { monitor, origin, size, source: Source::Live { capture, copy: None } })
    }

    /// Fondo de prueba del tamaño del monitor: franjas de colores, rayas y texto grande.
    pub fn test_pattern(gpu: &Gpu, monitor: HMONITOR) -> Result<Self> {
        let (origin, size) = monitor_rect(monitor);
        let bitmap = draw_pattern(gpu, size.0, size.1)?;
        Ok(Self { monitor, origin, size, source: Source::Static { bitmap } })
    }

    /// En vivo si se puede; si no, el fondo de prueba.
    pub fn best(gpu: &Gpu, monitor: HMONITOR, notify: Arc<dyn Fn() + Send + Sync>) -> Result<Self> {
        if capture::is_supported() {
            match Self::live(gpu, monitor, notify) {
                Ok(b) => return Ok(b),
                Err(e) => eprintln!("no se pudo capturar la pantalla ({e}); uso el fondo de prueba"),
            }
        }
        Self::test_pattern(gpu, monitor)
    }

    pub fn is_live(&self) -> bool {
        matches!(self.source, Source::Live { .. })
    }

    /// Copia el cuadro más reciente, si llegó uno, y dice qué zonas de la pantalla cambiaron.
    /// La copia es siempre completa (barata, en la GPU); las zonas sirven para decidir si vale la pena
    /// redibujar el vidrio.
    pub fn pull(&mut self, gpu: &Gpu) -> Result<Option<Change>> {
        let origin = self.origin;
        let Source::Live { capture, copy } = &mut self.source else { return Ok(None) };
        let Some(frame) = capture.latest() else { return Ok(None) };
        let change = match &frame.dirty {
            Some(rects) => Change::Rects(
                rects
                    .iter()
                    .map(|r| RECT {
                        left: r.left + origin.x,
                        top: r.top + origin.y,
                        right: r.right + origin.x,
                        bottom: r.bottom + origin.y,
                    })
                    .collect(),
            ),
            None => Change::Unknown,
        };
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            frame.texture.GetDesc(&mut desc);
            let stale = match copy {
                Some((t, _)) => {
                    let mut d = D3D11_TEXTURE2D_DESC::default();
                    t.GetDesc(&mut d);
                    d.Width != desc.Width || d.Height != desc.Height
                }
                None => true,
            };
            if stale {
                desc.Usage = D3D11_USAGE_DEFAULT;
                desc.BindFlags = D3D11_BIND_SHADER_RESOURCE.0 as u32;
                desc.CPUAccessFlags = 0;
                desc.MiscFlags = 0;
                let mut texture = None;
                gpu.d3d.CreateTexture2D(&desc, None, Some(&mut texture))?;
                let texture = texture.unwrap();
                let surface: IDXGISurface = texture.cast()?;
                let props = bitmap_props(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE, D2D1_BITMAP_OPTIONS_NONE);
                let bitmap = gpu.dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
                *copy = Some((texture, bitmap));
            }
            let (texture, _) = copy.as_ref().unwrap();
            gpu.context.CopyResource(texture, &frame.texture);
        }
        Ok(Some(change))
    }

    /// Espera (como mucho `timeout`) a tener una imagen. Para mostrar el vidrio ya con fondo al abrirse.
    pub fn wait_ready(&mut self, gpu: &Gpu, timeout: Duration) -> Result<bool> {
        let start = Instant::now();
        loop {
            self.pull(gpu)?;
            if self.image().is_some() {
                return Ok(true);
            }
            if start.elapsed() >= timeout {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn image(&self) -> Option<ID2D1Image> {
        match &self.source {
            Source::Live { copy, .. } => copy.as_ref().and_then(|(_, b)| b.cast().ok()),
            Source::Static { bitmap } => bitmap.cast().ok(),
        }
    }

    /// Punto de la imagen del fondo que está detrás del punto de pantalla (x, y).
    pub fn to_source(&self, x: i32, y: i32) -> (f32, f32) {
        ((x - self.origin.x) as f32, (y - self.origin.y) as f32)
    }
}

fn draw_pattern(gpu: &Gpu, w: u32, h: u32) -> Result<ID2D1Bitmap1> {
    let dc = &gpu.dc;
    let bitmap = gpu.offscreen_target(w, h)?;
    unsafe {
        let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        dc.SetTarget(&bitmap);
        dc.BeginDraw();
        dc.Clear(Some(&D2D1_COLOR_F { r: 0.96, g: 0.96, b: 0.97, a: 1.0 }));
        let stripe = 56.0;
        let mut i = 0;
        let mut x = 0.0;
        while x < w as f32 {
            let [r, g, b] = hue((i as f32 * 0.085) % 1.0);
            let brush = dc.CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a: 1.0 }, None)?;
            dc.FillRectangle(&D2D_RECT_F { left: x, top: 0.0, right: x + stripe * 0.5, bottom: h as f32 }, &brush);
            x += stripe;
            i += 1;
        }
        let grid = dc.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.55 }, None)?;
        let mut y = 0.0;
        while y < h as f32 {
            dc.DrawLine(Vector2 { X: 0.0, Y: y }, Vector2 { X: w as f32, Y: y }, &grid, 2.0, None);
            y += 28.0;
        }
        let format = dwrite.CreateTextFormat(
            w!("Segoe UI Variable Display"),
            None,
            DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            64.0,
            w!("es-es"),
        )?;
        let ink = dc.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.05, g: 0.05, b: 0.08, a: 1.0 }, None)?;
        let text: Vec<u16> = "WinLight · Liquid Glass · Spotlight para Windows · ".repeat(4).encode_utf16().collect();
        let mut y = 0.0;
        while y < h as f32 {
            let rect =
                D2D_RECT_F { left: -((y as i32 * 7) % 400) as f32, top: y, right: w as f32 * 2.0, bottom: y + 90.0 };
            dc.DrawText(&text, &format, &rect, &ink, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
            y += 96.0;
        }
        dc.EndDraw(None, None)?;
        dc.SetTarget(None);
    }
    Ok(bitmap)
}

/// Tono (0..1) a RGB vivo.
fn hue(h: f32) -> [f32; 3] {
    let f = |n: f32| {
        let k = (n + h * 6.0) % 6.0;
        0.9 - 0.75 * (k.min(4.0 - k).clamp(0.0, 1.0))
    };
    [f(5.0), f(3.0), f(1.0)]
}
