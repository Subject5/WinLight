//! Demo del material Liquid Glass: un campo de búsqueda de vidrio sobre el escritorio, en vivo.
//!
//!   cargo run --release --example glass_demo
//!   cargo run --release --example glass_demo -- --pattern                  (fondo de prueba en vez del escritorio)
//!   cargo run --release --example glass_demo -- --pattern --snapshot a.png (dibuja una vez, guarda y sale)
//!   opciones: --pos X,Y  --height H  --dark | --light
//!
//! Teclas: arrastrar con el ratón · Esc salir · ↑/↓ desenfoque · ←/→ refracción · [ ] bisel
//!         S saturación · C aberración cromática · D claro/oscuro · +/- alto del panel · P guardar PNG

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};
use windows_numerics::Vector2;

use winlight_glass::backdrop::Backdrop;
use winlight_glass::capture;
use winlight_glass::detect::ChangeDetector;
use winlight_glass::gpu::Gpu;
use winlight_glass::surface::{CompositionSurface, draw_offscreen};
use winlight_glass::{GlassRenderer, GlassStyle, snapshot};

const WM_APP_FRAME: u32 = WM_APP + 1;
/// Margen alrededor del vidrio para la sombra (px lógicos).
const PAD: f32 = 40.0;
const GLASS_W: f32 = 680.0;

#[derive(Default)]
struct Options {
    pattern: bool,
    snapshot: Option<String>,
    pos: Option<(i32, i32)>,
    height: Option<f32>,
    dark: Option<bool>,
}

fn parse_args() -> Options {
    let mut o = Options::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--pattern" => o.pattern = true,
            "--snapshot" => o.snapshot = args.next(),
            "--dark" => o.dark = Some(true),
            "--light" => o.dark = Some(false),
            "--height" => o.height = args.next().and_then(|v| v.parse().ok()),
            "--pos" => {
                o.pos = args.next().and_then(|v| {
                    let (x, y) = v.split_once(',')?;
                    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
                })
            }
            other => eprintln!("opción desconocida: {other}"),
        }
    }
    o
}

struct App {
    hwnd: HWND,
    gpu: Gpu,
    surface: Option<CompositionSurface>,
    backdrop: Option<Backdrop>,
    renderer: GlassRenderer,
    style: GlassStyle,
    dwrite: IDWriteFactory,
    glass_h: f32,
    opts: Options,
    shots: u32,
    frame_pending: Arc<AtomicBool>,
    detector: ChangeDetector,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn main() -> Result<()> {
    let opts = parse_args();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    if !opts.pattern && capture::is_supported() {
        capture::request_borderless();
    }

    let hwnd = create_window(&opts)?;
    let app = App::new(hwnd, opts)?;
    APP.with(|a| *a.borrow_mut() = Some(app));
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
    with_app(|app| app.render());

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    APP.with(|a| a.borrow_mut().take());
    Ok(())
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

fn create_window(opts: &Options) -> Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = w!("WinLightGlassDemo");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        // centrado arriba en el monitor principal, como Spotlight
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut mi);
        let scale = monitor_scale(monitor);
        let (w, h) = window_size(scale, opts.height.unwrap_or(72.0));
        let work = mi.rcWork;
        let (x, y) = opts.pos.unwrap_or((
            work.left + ((work.right - work.left) - w as i32) / 2,
            work.top + (work.bottom - work.top) / 5,
        ));
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class,
            w!("WinLight · Liquid Glass"),
            WS_POPUP,
            x,
            y,
            w as i32,
            h as i32,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }
}

fn monitor_scale(monitor: HMONITOR) -> f32 {
    let (mut dx, mut dy) = (96u32, 96u32);
    unsafe {
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    }
    dx as f32 / 96.0
}

fn window_size(scale: f32, glass_h: f32) -> (u32, u32) {
    (((GLASS_W + 2.0 * PAD) * scale).round() as u32, ((glass_h + 2.0 * PAD) * scale).round() as u32)
}

fn system_dark_mode() -> bool {
    let mut value = 1u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    err == ERROR_SUCCESS && value == 0
}

impl App {
    fn new(hwnd: HWND, opts: Options) -> Result<Self> {
        let gpu = Gpu::new()?;
        let mut rc = RECT::default();
        unsafe { GetClientRect(hwnd, &mut rc)? };
        let surface = CompositionSurface::new(&gpu, hwnd, rc.right as u32, rc.bottom as u32)?;
        if let Err(e) = capture::exclude_from_capture(hwnd) {
            eprintln!("no se pudo excluir la ventana de la captura: {e}");
        }
        let renderer = GlassRenderer::new(&gpu.dc)?;
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let scale = monitor_scale(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) });
        let dark = opts.dark.unwrap_or_else(system_dark_mode);
        let style = if dark { GlassStyle::dark(scale) } else { GlassStyle::light(scale) };
        let glass_h = opts.height.unwrap_or(72.0);
        Ok(Self {
            hwnd,
            gpu,
            surface: Some(surface),
            backdrop: None,
            renderer,
            style,
            dwrite,
            glass_h,
            opts,
            shots: 0,
            frame_pending: Arc::new(AtomicBool::new(false)),
            detector: ChangeDetector::default(),
        })
    }

    /// (Re)crea el fondo si la ventana cambió de monitor.
    fn ensure_backdrop(&mut self) -> Result<()> {
        let monitor = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
        if self.backdrop.as_ref().is_some_and(|b| b.monitor == monitor) {
            return Ok(());
        }
        self.backdrop = None;
        self.backdrop = Some(if self.opts.pattern {
            Backdrop::test_pattern(&self.gpu, monitor)?
        } else {
            let raw = self.hwnd.0 as isize;
            let pending = self.frame_pending.clone();
            // un solo aviso en la cola a la vez: si llegan cuadros más rápido de lo que se dibuja, se toma el último
            Backdrop::best(
                &self.gpu,
                monitor,
                Arc::new(move || {
                    if !pending.swap(true, Ordering::AcqRel) {
                        unsafe {
                            let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_APP_FRAME, WPARAM(0), LPARAM(0));
                        }
                    }
                }),
            )?
        });
        Ok(())
    }

    /// Redibujar solo si cambió algo visible detrás de la ventana (ver `winlight_glass::detect`).
    fn backdrop_changed(&mut self) -> bool {
        let mut wr = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut wr);
        }
        let Some(backdrop) = self.backdrop.as_mut() else { return false };
        let Ok(Some(change)) = backdrop.pull(&self.gpu) else { return false };
        if !change.touches(wr, 0) {
            return false;
        }
        let Some(image) = backdrop.image() else { return false };
        let (left, top) = backdrop.to_source(wr.left, wr.top);
        let (right, bottom) = backdrop.to_source(wr.right, wr.bottom);
        self.detector.changed(&self.gpu, &image, D2D_RECT_F { left, top, right, bottom }).unwrap_or(true)
    }

    fn render(&mut self) {
        if let Err(e) = self.try_render() {
            eprintln!("error al dibujar: {e}");
        }
    }

    fn try_render(&mut self) -> Result<()> {
        self.ensure_backdrop()?;
        let backdrop = self.backdrop.as_mut().unwrap();
        backdrop.pull(&self.gpu)?;
        if backdrop.image().is_none() {
            return Ok(());
        }
        let mut rc = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut rc)? };

        // la superficie se toma prestada mientras se dibuja (el dibujo necesita el resto de `self`)
        let mut surface = self.surface.take().expect("superficie");
        surface.resize(&self.gpu, rc.right as u32, rc.bottom as u32)?;
        let gpu = self.gpu.clone();
        let result = surface.draw(&gpu, |dc| self.draw_scene(dc, false));
        self.surface = Some(surface);
        result?; // si el compositor estaba ocupado, el próximo cuadro lo reemplaza

        // modo --snapshot: el primer cuadro con fondo se guarda y la demo termina
        if let Some(path) = self.opts.snapshot.take() {
            self.save_snapshot(&path)?;
            println!("guardado {path}");
            unsafe { PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0))? };
        }
        Ok(())
    }

    fn draw_scene(&mut self, dc: &ID2D1DeviceContext, with_background: bool) -> Result<()> {
        let backdrop = self.backdrop.as_ref().unwrap();
        let Some(source) = backdrop.image() else { return Ok(()) };
        let s = self.style.scale;
        let mut wr = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut wr);
        }
        let (ox, oy) = backdrop.to_source(wr.left, wr.top);
        let (w, h) = ((wr.right - wr.left) as f32, (wr.bottom - wr.top) as f32);
        if with_background {
            // para el PNG: el fondo sin vidrio alrededor, para ver el contraste
            unsafe {
                dc.DrawImage(
                    &source,
                    Some(&Vector2 { X: 0.0, Y: 0.0 }),
                    Some(&D2D_RECT_F { left: ox, top: oy, right: ox + w, bottom: oy + h }),
                    D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                    D2D1_COMPOSITE_MODE_SOURCE_OVER,
                );
            }
        }
        let pad = (PAD * s).round();
        let glass = D2D_RECT_F { left: pad, top: pad, right: w - pad, bottom: h - pad };
        self.style.corner_radius = if self.glass_h <= 80.0 { self.glass_h / 2.0 } else { 26.0 };
        self.renderer.draw(dc, &source, (ox + pad, oy + pad), glass, &self.style)?;
        self.draw_text(dc, glass)
    }

    fn draw_text(&self, dc: &ID2D1DeviceContext, glass: D2D_RECT_F) -> Result<()> {
        let s = self.style.scale;
        let fg = if self.style.dark { 1.0 } else { 0.0 };
        unsafe {
            let primary = dc.CreateSolidColorBrush(&D2D1_COLOR_F { r: fg, g: fg, b: fg, a: 0.88 }, None)?;
            let secondary = dc.CreateSolidColorBrush(&D2D1_COLOR_F { r: fg, g: fg, b: fg, a: 0.50 }, None)?;
            let row = D2D_RECT_F { left: glass.left, top: glass.top, right: glass.right, bottom: glass.top + 72.0 * s };
            let text_format = |family: PCWSTR, size: f32| -> Result<IDWriteTextFormat> {
                let f = self.dwrite.CreateTextFormat(
                    family,
                    None,
                    DWRITE_FONT_WEIGHT_REGULAR,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size * s,
                    w!("es-es"),
                )?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                Ok(f)
            };
            let icon = text_format(w!("Segoe Fluent Icons"), 22.0)?;
            let rect = D2D_RECT_F { left: row.left + 26.0 * s, right: row.left + 60.0 * s, ..row };
            dc.DrawText(&[0xE721], &icon, &rect, &secondary, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);

            let big = text_format(w!("Segoe UI Variable Display"), 24.0)?;
            let label: Vec<u16> = "Buscar en WinLight".encode_utf16().collect();
            let rect = D2D_RECT_F { left: row.left + 64.0 * s, ..row };
            dc.DrawText(&label, &big, &rect, &primary, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);

            let small = text_format(w!("Segoe UI Variable Text"), 11.0)?;
            small.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)?;
            let st = &self.style;
            let info = format!(
                "desenfoque {:.0} · refracción {:.0} · bisel {:.0} · saturación {:.1} · cromática {}",
                st.blur,
                st.refraction,
                st.bezel,
                st.saturation,
                if st.chroma > 0.0 { "sí" } else { "no" }
            );
            let info: Vec<u16> = info.encode_utf16().collect();
            // en la cápsula, a la derecha del campo; en el panel alto, abajo a la derecha
            let rect = if glass.bottom - glass.top > 100.0 * s {
                D2D_RECT_F { right: glass.right - 24.0 * s, top: glass.bottom - 36.0 * s, bottom: glass.bottom, ..glass }
            } else {
                D2D_RECT_F { right: row.right - 32.0 * s, ..row }
            };
            dc.DrawText(&info, &small, &rect, &secondary, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
        Ok(())
    }

    fn save_snapshot(&mut self, path: &str) -> Result<()> {
        let (w, h) = self.surface.as_ref().map(|s| s.size()).unwrap_or((1, 1));
        let gpu = self.gpu.clone();
        let bitmap = draw_offscreen(&gpu, w, h, |dc| self.draw_scene(dc, true))?;
        snapshot::save_png(&self.gpu.dc, &bitmap, path)
    }

    fn set_glass_height(&mut self, h: f32) {
        self.glass_h = h.clamp(56.0, 520.0);
        let (w, h) = window_size(self.style.scale, self.glass_h);
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, 0, 0, w as i32, h as i32, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    fn on_key(&mut self, vk: VIRTUAL_KEY) {
        let st = &mut self.style;
        match vk {
            VK_ESCAPE => unsafe {
                let _ = DestroyWindow(self.hwnd);
                return;
            },
            VK_UP => st.blur = (st.blur + 1.0).min(40.0),
            VK_DOWN => st.blur = (st.blur - 1.0).max(0.0),
            VK_RIGHT => st.refraction = (st.refraction + 2.0).min(80.0),
            VK_LEFT => st.refraction = (st.refraction - 2.0).max(0.0),
            VK_OEM_6 => st.bezel = (st.bezel + 2.0).min(60.0),
            VK_OEM_4 => st.bezel = (st.bezel - 2.0).max(2.0),
            VK_S => st.saturation = if st.saturation >= 2.0 { 1.0 } else { st.saturation + 0.2 },
            VK_C => st.chroma = if st.chroma > 0.0 { 0.0 } else { 0.08 },
            VK_D => {
                let keep = st.clone();
                *st = if st.dark { GlassStyle::light(keep.scale) } else { GlassStyle::dark(keep.scale) };
                st.blur = keep.blur;
                st.refraction = keep.refraction;
                st.bezel = keep.bezel;
                st.saturation = keep.saturation;
                st.chroma = keep.chroma;
            }
            VK_OEM_PLUS | VK_ADD => return self.set_glass_height(self.glass_h + 48.0),
            VK_OEM_MINUS | VK_SUBTRACT => return self.set_glass_height(self.glass_h - 48.0),
            VK_P => {
                self.shots += 1;
                let path = format!("winlight-glass-{}.png", self.shots);
                match self.save_snapshot(&path) {
                    Ok(()) => println!("guardado {path}"),
                    Err(e) => eprintln!("no se pudo guardar {path}: {e}"),
                }
                return;
            }
            _ => return,
        }
        self.render();
    }

    fn handle(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_APP_FRAME => {
                self.frame_pending.store(false, Ordering::Release);
                if self.backdrop_changed() {
                    self.render();
                }
                Some(LRESULT(0))
            }
            WM_WINDOWPOSCHANGED => {
                self.render();
                Some(LRESULT(0))
            }
            WM_PAINT => {
                unsafe {
                    let _ = ValidateRect(Some(self.hwnd), None);
                }
                self.render();
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                self.on_key(VIRTUAL_KEY(wp.0 as u16));
                Some(LRESULT(0))
            }
            WM_DPICHANGED => {
                self.style.scale = ((wp.0 >> 16) & 0xFFFF) as f32 / 96.0;
                let suggested = unsafe { &*(lp.0 as *const RECT) };
                let (w, h) = window_size(self.style.scale, self.glass_h);
                unsafe {
                    let _ = SetWindowPos(
                        self.hwnd,
                        None,
                        suggested.left,
                        suggested.top,
                        w as i32,
                        h as i32,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        // toda la ventana se arrastra; sin maximizar con doble clic
        WM_NCHITTEST => return LRESULT(HTCAPTION as isize),
        WM_NCLBUTTONDBLCLK => return LRESULT(0),
        WM_ERASEBKGND => return LRESULT(1),
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            return LRESULT(0);
        }
        _ => {}
    }
    match with_app(|app| app.handle(msg, wp, lp)).flatten() {
        Some(r) => r,
        None => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}
