//! Mide cuánto cuesta dibujar una pieza de vidrio, con variantes de la cadena de efectos.
//!   cargo run --release --example bench

use std::time::Instant;

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::Foundation::POINT;
use windows::Win32::System::Com::*;
use windows::core::Result;

use winlight_glass::backdrop::Backdrop;
use winlight_glass::gpu::{Gpu, bitmap_props};
use winlight_glass::surface::draw_offscreen;
use winlight_glass::{GlassRenderer, GlassStyle};

/// Espera a que la GPU termine todo lo pendiente (copiando un píxel a la CPU).
fn sync(gpu: &Gpu, bitmap: &ID2D1Bitmap1) -> Result<()> {
    unsafe {
        let props = bitmap_props(
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D2D1_ALPHA_MODE_PREMULTIPLIED,
            D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        );
        let cpu = gpu.dc.CreateBitmap(D2D_SIZE_U { width: 1, height: 1 }, None, 0, &props)?;
        cpu.CopyFromBitmap(None, bitmap, Some(&D2D_RECT_U { left: 0, top: 0, right: 1, bottom: 1 }))?;
        let _ = cpu.Map(D2D1_MAP_OPTIONS_READ)?;
        cpu.Unmap()
    }
}

fn main() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let gpu = Gpu::new()?;
    println!("GPU: {}", gpu.adapter_name());
    let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let backdrop = Backdrop::test_pattern(&gpu, monitor)?;
    let source = backdrop.image().unwrap();
    let mut renderer = GlassRenderer::new(&gpu.dc)?;
    let (w, h) = (760u32, 554u32);
    let glass = D2D_RECT_F { left: 40.0, top: 40.0, right: 720.0, bottom: 514.0 };

    // generar los mapas en la CPU (pasa cada vez que el panel cambia de tamaño)
    {
        use winlight_glass::lens;
        let lens_p = lens::Lens { bezel: 20.0, max_shift: 22.0, ior: 1.5 };
        let rim = lens::Rim { light: [0.35, 1.0], px: 1.0, glow: 5.0, strength: 0.9 };
        let t = Instant::now();
        let _ = lens::displacement_map(680, 468, 26.0, &lens_p);
        let a = t.elapsed();
        let t = Instant::now();
        let _ = lens::rim_mask(680, 468, 26.0, &rim);
        let b = t.elapsed();
        let t = Instant::now();
        let _ = lens::coverage_mask(680, 468, 26.0);
        let c = t.elapsed();
        println!("mapas 680×468: refracción {a:.2?}, brillo {b:.2?}, silueta {c:.2?}");
    }

    let base = GlassStyle { blur: 14.0, ..GlassStyle::light(1.0) };
    let variants: Vec<(&str, GlassStyle)> = vec![
        ("completo", base.clone()),
        ("sin cromática", GlassStyle { chroma: 0.0, ..base.clone() }),
        ("sin cromática ni sombra", GlassStyle { chroma: 0.0, shadow: 0.0, ..base.clone() }),
        ("sin desenfoque", GlassStyle { blur: 0.0, chroma: 0.0, shadow: 0.0, ..base.clone() }),
        ("sin refracción", GlassStyle { refraction: 0.0, chroma: 0.0, shadow: 0.0, ..base.clone() }),
    ];
    const N: u32 = 120;
    for (name, style) in variants {
        let target = gpu.offscreen_target(w, h)?;
        // calentamiento (mapas en caché)
        draw_offscreen(&gpu, w, h, |dc| renderer.draw(dc, &source, (300.0, 200.0), glass, &style))?;
        let start = Instant::now();
        for i in 0..N {
            unsafe {
                gpu.dc.SetTarget(&target);
                gpu.dc.BeginDraw();
                gpu.dc.Clear(Some(&D2D1_COLOR_F::default()));
                // el fondo "cambia" de posición como si llegaran cuadros nuevos
                renderer.draw(&gpu.dc, &source, (300.0 + (i % 7) as f32, 200.0), glass, &style)?;
                gpu.dc.EndDraw(None, None)?;
                gpu.dc.SetTarget(None);
            }
        }
        sync(&gpu, &target)?;
        let ms = start.elapsed().as_secs_f64() * 1000.0 / N as f64;
        println!("{name:<26} {ms:6.2} ms por cuadro");
    }

    // un alto distinto en cada cuadro, como cuando el panel crece al aparecer resultados
    {
        let style = GlassStyle { corner_radius: 30.0, ..base.clone() };
        let target = gpu.offscreen_target(w, h)?;
        let heights: Vec<f32> = (0..120).map(|i| 60.0 + (i as f32 * 3.4) % 408.0).collect();
        let start = Instant::now();
        for &gh in &heights {
            unsafe {
                gpu.dc.SetTarget(&target);
                gpu.dc.BeginDraw();
                gpu.dc.Clear(Some(&D2D1_COLOR_F::default()));
                let g = D2D_RECT_F { bottom: 40.0 + gh, ..glass };
                renderer.draw(&gpu.dc, &source, (300.0, 200.0), g, &style)?;
                gpu.dc.EndDraw(None, None)?;
                gpu.dc.SetTarget(None);
            }
        }
        sync(&gpu, &target)?;
        let ms = start.elapsed().as_secs_f64() * 1000.0 / heights.len() as f64;
        println!("{:<26} {ms:6.2} ms por cuadro", "alto cambiando (animación)");
    }

    // con la pantalla en vivo: copiar cada cuadro capturado y dibujar
    let mut live = Backdrop::live(&gpu, monitor, std::sync::Arc::new(|| {}))?;
    live.wait_ready(&gpu, std::time::Duration::from_millis(500))?;
    let target = gpu.offscreen_target(w, h)?;
    let (mut frames, mut pull_ms, mut draw_ms) = (0u32, 0.0f64, 0.0f64);
    let start = Instant::now();
    while start.elapsed().as_secs_f32() < 3.0 {
        let t = Instant::now();
        let fresh = live.pull(&gpu)?.is_some();
        pull_ms += t.elapsed().as_secs_f64() * 1000.0;
        if !fresh {
            std::thread::sleep(std::time::Duration::from_millis(1));
            continue;
        }
        frames += 1;
        let t = Instant::now();
        let src = live.image().unwrap();
        unsafe {
            gpu.dc.SetTarget(&target);
            gpu.dc.BeginDraw();
            renderer.draw(&gpu.dc, &src, (300.0, 200.0), glass, &base)?;
            gpu.dc.EndDraw(None, None)?;
            gpu.dc.SetTarget(None);
        }
        sync(&gpu, &target)?;
        draw_ms += t.elapsed().as_secs_f64() * 1000.0;
    }
    println!(
        "en vivo: {frames} cuadros en 3 s; copia total {pull_ms:.0} ms; dibujo {:.2} ms por cuadro",
        draw_ms / frames.max(1) as f64
    );
    Ok(())
}
