//! Guarda un bitmap de Direct2D como PNG (para revisar el material sin mirar la pantalla y para
//! comparar cambios). La ventana de vidrio está excluida de las capturas de pantalla, así que un
//! "pantallazo" normal no la muestra: hay que guardarla desde dentro.

use windows::Win32::Foundation::GENERIC_WRITE;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::core::{HSTRING, Result};

use crate::gpu::bitmap_props;

pub fn save_png(dc: &ID2D1DeviceContext, bitmap: &ID2D1Bitmap1, path: &str) -> Result<()> {
    unsafe {
        let size = bitmap.GetPixelSize();
        let props = bitmap_props(
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D2D1_ALPHA_MODE_PREMULTIPLIED,
            D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        );
        let cpu = dc.CreateBitmap(size, None, 0, &props)?;
        cpu.CopyFromBitmap(None, bitmap, None)?;
        let mapped = cpu.Map(D2D1_MAP_OPTIONS_READ)?;
        // copia sin premultiplicar (PNG guarda alfa directo)
        let (w, h) = (size.width as usize, size.height as usize);
        let mut pixels = vec![0u8; w * h * 4];
        for y in 0..h {
            let row = std::slice::from_raw_parts(mapped.bits.add(y * mapped.pitch as usize), w * 4);
            for x in 0..w {
                let p = &row[x * 4..x * 4 + 4];
                let a = p[3] as f32 / 255.0;
                let un = |c: u8| if a > 0.0 { ((c as f32 / a).round()).min(255.0) as u8 } else { 0 };
                let o = &mut pixels[(y * w + x) * 4..(y * w + x) * 4 + 4];
                o.copy_from_slice(&[un(p[0]), un(p[1]), un(p[2]), p[3]]);
            }
        }
        cpu.Unmap()?;

        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(path), GENERIC_WRITE.0)?;
        let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.unwrap();
        frame.Initialize(None)?;
        frame.SetSize(w as u32, h as u32)?;
        let mut format = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut format)?;
        frame.WritePixels(h as u32, (w * 4) as u32, &pixels)?;
        frame.Commit()?;
        encoder.Commit()?;
        Ok(())
    }
}
