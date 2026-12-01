//! Dispositivos de GPU compartidos: Direct3D 11 (captura, swap chains) y Direct2D (dibujo y efectos).

use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{Interface, Result};

#[derive(Clone)]
pub struct Gpu {
    pub d3d: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub dxgi: IDXGIDevice,
    pub d2d_factory: ID2D1Factory1,
    pub d2d_device: ID2D1Device,
    /// Contexto de dibujo en píxeles físicos (DPI fijo en 96: el escalado lo hace quien dibuja).
    pub dc: ID2D1DeviceContext,
}

impl Gpu {
    pub fn new() -> Result<Self> {
        unsafe {
            let (d3d, context) =
                create_d3d(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| create_d3d(D3D_DRIVER_TYPE_WARP))?;
            // la captura de pantalla usa el mismo dispositivo desde sus propios hilos
            if let Ok(mt) = d3d.cast::<ID3D11Multithread>() {
                let _ = mt.SetMultithreadProtected(true);
            }
            let dxgi: IDXGIDevice = d3d.cast()?;
            let options = D2D1_FACTORY_OPTIONS { debugLevel: D2D1_DEBUG_LEVEL_NONE };
            let d2d_factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, Some(&options))?;
            let d2d_device = d2d_factory.CreateDevice(&dxgi)?;
            let dc = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetDpi(96.0, 96.0);
            dc.SetUnitMode(D2D1_UNIT_MODE_PIXELS);
            // búferes intermedios de 16 bits: sin escalones en el desenfoque ni en la refracción
            let mut rc = dc.GetRenderingControls();
            rc.bufferPrecision = D2D1_BUFFER_PRECISION_16BPC_FLOAT;
            dc.SetRenderingControls(&rc);
            Ok(Self { d3d, context, dxgi, d2d_factory, d2d_device, dc })
        }
    }

    /// Swap chain para DirectComposition (alfa premultiplicado: las esquinas quedan transparentes).
    pub fn create_composition_swapchain(&self, width: u32, height: u32) -> Result<IDXGISwapChain1> {
        unsafe {
            let adapter = self.dxgi.GetAdapter()?;
            let factory: IDXGIFactory2 = adapter.GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width.max(1),
                Height: height.max(1),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 3,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                // avisa cuándo acepta un cuadro nuevo: Present no bloquea (ver surface.rs)
                Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
                ..Default::default()
            };
            factory.CreateSwapChainForComposition(&self.d3d, &desc, None)
        }
    }

    /// Bitmap de destino de Direct2D sobre el búfer 0 de una swap chain.
    pub fn swapchain_target(&self, swap: &IDXGISwapChain1) -> Result<ID2D1Bitmap1> {
        unsafe {
            let surface: IDXGISurface = swap.GetBuffer(0)?;
            let props = bitmap_props(
                DXGI_FORMAT_B8G8R8A8_UNORM,
                D2D1_ALPHA_MODE_PREMULTIPLIED,
                D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            );
            self.dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))
        }
    }

    /// Bitmap vacío en el que se puede dibujar y que se puede usar como imagen.
    pub fn offscreen_target(&self, width: u32, height: u32) -> Result<ID2D1Bitmap1> {
        unsafe {
            let props =
                bitmap_props(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BITMAP_OPTIONS_TARGET);
            self.dc.CreateBitmap(D2D_SIZE_U { width, height }, None, 0, &props)
        }
    }
}

pub fn bitmap_props(
    format: DXGI_FORMAT,
    alpha: D2D1_ALPHA_MODE,
    options: D2D1_BITMAP_OPTIONS,
) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format, alphaMode: alpha },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: options,
        ..Default::default()
    }
}

unsafe fn create_d3d(kind: D3D_DRIVER_TYPE) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let mut device = None;
    let mut context = None;
    unsafe {
        D3D11CreateDevice(
            None,
            kind,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
    }
    Ok((device.unwrap(), context.unwrap()))
}

impl Gpu {
    /// Nombre de la tarjeta gráfica en uso (para el registro).
    pub fn adapter_name(&self) -> String {
        unsafe {
            self.dxgi
                .GetAdapter()
                .and_then(|a| a.GetDesc())
                .map(|d| String::from_utf16_lossy(&d.Description).trim_end_matches('\0').to_string())
                .unwrap_or_default()
        }
    }
}

impl Gpu {
    /// La salida de video (monitor) de esta tarjeta que muestra `monitor`, para esperar su retrazo
    /// vertical (`IDXGIOutput::WaitForVBlank`): el ritmo fiable de "un paso por cuadro de pantalla".
    pub fn output_for(&self, monitor: windows::Win32::Graphics::Gdi::HMONITOR) -> Option<IDXGIOutput> {
        unsafe {
            let adapter = self.dxgi.GetAdapter().ok()?;
            (0..16)
                .map_while(|i| adapter.EnumOutputs(i).ok())
                .find(|o| o.GetDesc().is_ok_and(|d| d.Monitor == monitor))
        }
    }
}
