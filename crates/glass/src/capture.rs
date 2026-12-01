//! Captura en vivo de un monitor con Windows.Graphics.Capture.
//!
//! El vidrio necesita los píxeles de lo que hay detrás. La ventana de vidrio debe excluirse de la
//! captura ([`exclude_from_capture`]) para no verse a sí misma (refracción infinita).

use std::sync::Arc;

use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::*;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::*;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE};
use windows::core::{Interface, Result, factory};

/// Oculta la ventana de cualquier captura de pantalla (incluida la nuestra). Windows 10 2004 o superior.
pub fn exclude_from_capture(hwnd: HWND) -> Result<()> {
    unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) }
}

pub fn is_supported() -> bool {
    GraphicsCaptureSession::IsSupported().unwrap_or(false)
}

/// Pide permiso para capturar sin el marco amarillo de Windows 11. En apps de escritorio sin paquete
/// se concede solo; se hace en otro hilo porque la API es asíncrona.
pub fn request_borderless() {
    let _ = std::thread::spawn(|| {
        if let Ok(op) = GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless) {
            let _ = op.join();
        }
    })
    .join();
}

pub struct ScreenCapture {
    device: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: SizeInt32,
    pub monitor: HMONITOR,
}

/// Un cuadro capturado. Mientras viva, la textura es nuestra (el pool no la reutiliza).
pub struct Frame {
    _frame: Direct3D11CaptureFrame,
    pub texture: ID3D11Texture2D,
    /// Zonas que cambiaron desde el cuadro anterior entregado (en píxeles del monitor), sumando las de
    /// los cuadros intermedios descartados. `None` = no se sabe (Windows anterior a 24H2): todo cambió.
    pub dirty: Option<Vec<RECT>>,
}

/// Zonas cambiadas que informa el sistema para un cuadro (Windows 11 24H2 o superior).
fn dirty_regions(frame: &Direct3D11CaptureFrame) -> Option<Vec<RECT>> {
    let list = frame.DirtyRegions().ok()?;
    let n = list.Size().ok()?;
    let mut out = Vec::with_capacity(n as usize);
    for i in 0..n {
        let r = list.GetAt(i).ok()?;
        out.push(RECT { left: r.X, top: r.Y, right: r.X + r.Width, bottom: r.Y + r.Height });
    }
    Some(out)
}

impl ScreenCapture {
    /// Empieza a capturar `monitor`. `on_frame` se llama desde un hilo del sistema cada vez que llega
    /// un cuadro nuevo (solo cuando algo cambió en pantalla); lo normal es enviar un mensaje a la ventana.
    pub fn start(d3d: &ID3D11Device, monitor: HMONITOR, on_frame: Arc<dyn Fn() + Send + Sync>) -> Result<Self> {
        unsafe {
            let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            let item: GraphicsCaptureItem = interop.CreateForMonitor(monitor)?;
            let dxgi: IDXGIDevice = d3d.cast()?;
            let device: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?;
            let size = item.Size()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                size,
            )?;
            pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
                on_frame();
                Ok(())
            }))?;
            let session = pool.CreateCaptureSession(&item)?;
            let _ = session.SetIsCursorCaptureEnabled(false);
            let _ = session.SetIsBorderRequired(false);
            // que cada cuadro diga qué zonas cambiaron: lo que cambia lejos del vidrio no obliga a redibujar
            let _ = session.SetDirtyRegionMode(GraphicsCaptureDirtyRegionMode::ReportAndRender);
            session.StartCapture()?;
            Ok(Self { device, pool, session, size, monitor })
        }
    }

    /// El cuadro más reciente (descarta los intermedios), o `None` si no llegó nada nuevo.
    pub fn latest(&mut self) -> Option<Frame> {
        let mut last = None;
        let mut dirty = Some(Vec::new());
        while let Ok(f) = self.pool.TryGetNextFrame() {
            dirty = match (dirty, dirty_regions(&f)) {
                (Some(mut all), Some(d)) => {
                    all.extend(d);
                    Some(all)
                }
                _ => None,
            };
            last = Some(f);
        }
        let frame = last?;
        if let Ok(cs) = frame.ContentSize() {
            if cs.Width != self.size.Width || cs.Height != self.size.Height {
                // cambió la resolución del monitor
                self.size = cs;
                let _ = self.pool.Recreate(&self.device, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, cs);
            }
        }
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface().ok()?.cast().ok()?;
        let texture = unsafe { access.GetInterface::<ID3D11Texture2D>() }.ok()?;
        Some(Frame { _frame: frame, texture, dirty })
    }
}

impl Drop for ScreenCapture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}
