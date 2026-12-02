//! Iconos de las apps. Pedirle un icono al shell puede tardar (sobre todo la primera vez), así que
//! se cargan en un hilo aparte; la interfaz pide, sigue dibujando sin icono y redibuja cuando llega.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::core::{HSTRING, Result};

/// Píxeles BGRA premultiplicados, filas de arriba abajo.
pub struct IconPixels {
    pub size: u32,
    pub bgra: Vec<u8>,
}

/// Carga el icono que el shell da para `parsing_name` (una ruta, o `shell:AppsFolder\<id>` para una
/// app), en este hilo (COM inicializado).
pub fn load_icon(parsing_name: &str, size: u32) -> Result<IconPixels> {
    unsafe {
        let path = HSTRING::from(parsing_name);
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&path, None)?;
        let size_i = size as i32;
        let hbm = factory.GetImage(SIZE { cx: size_i, cy: size_i }, SIIGBF_ICONONLY)?;
        let pixels = read_hbitmap(hbm, size);
        let _ = DeleteObject(hbm.into());
        pixels
    }
}

unsafe fn read_hbitmap(hbm: HBITMAP, expected: u32) -> Result<IconPixels> {
    unsafe {
        let mut bm = BITMAP::default();
        GetObjectW(hbm.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _));
        let (w, h) = (bm.bmWidth.max(1) as u32, bm.bmHeight.unsigned_abs().max(1));
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // de arriba abajo
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        let dc = CreateCompatibleDC(None);
        GetDIBits(dc, hbm, 0, h, Some(bgra.as_mut_ptr() as _), &mut info, DIB_RGB_COLORS);
        let _ = DeleteDC(dc);

        // El shell a veces entrega alfa directo y a veces premultiplicado. Si algún canal supera al
        // alfa, no puede estar premultiplicado: premultiplicar.
        let straight = bgra.chunks_exact(4).any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]);
        if straight {
            for p in bgra.chunks_exact_mut(4) {
                let a = p[3] as u32;
                for c in &mut p[..3] {
                    *c = ((*c as u32 * a + 127) / 255) as u8;
                }
            }
        }
        // casi siempre llega del tamaño pedido; si no, se escala al dibujar
        let _ = expected;
        Ok(IconPixels { size: w.max(h), bgra })
    }
}

type Ready = Arc<Mutex<HashMap<(String, u32), Option<IconPixels>>>>;

pub struct IconLoader {
    tx: Sender<(String, u32)>,
    ready: Ready,
    requested: HashSet<(String, u32)>,
}

impl IconLoader {
    /// `notify` se llama (desde el hilo de carga) cada vez que hay un icono listo.
    pub fn new(notify: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = channel::<(String, u32)>();
        let ready: Ready = Arc::default();
        let out = ready.clone();
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            while let Ok((id, size)) = rx.recv() {
                let icon = load_icon(&id, size).ok();
                out.lock().unwrap().insert((id, size), icon);
                notify();
            }
        });
        Self { tx, ready, requested: HashSet::new() }
    }

    /// Devuelve el icono si ya está cargado (y lo saca de la cola de listos); si no, lo pide.
    /// `Some(None)` = se intentó y no hay icono.
    pub fn take(&mut self, id: &str, size: u32) -> Option<Option<IconPixels>> {
        let key = (id.to_string(), size);
        if let Some(icon) = self.ready.lock().unwrap().remove(&key) {
            return Some(icon);
        }
        if self.requested.insert(key.clone()) {
            let _ = self.tx.send(key);
        }
        None
    }
}
