//! La aplicación: ventana de vidrio, atajo global, teclado/ratón, animaciones y ciclo de vida.
//!
//! Vive en segundo plano (icono en la bandeja). Con el atajo, la ventana aparece en el monitor del
//! ratón; mientras está visible captura la pantalla para el vidrio. Al ocultarse, la captura se
//! detiene (no consume nada mientras no se usa).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::IDXGIOutput;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};
use windows_numerics::Vector2;

use winlight_glass::backdrop::Backdrop;
use winlight_glass::capture;
use winlight_glass::detect::ChangeDetector;
use winlight_glass::gpu::{Gpu, bitmap_props};
use winlight_glass::surface::{CompositionSurface, draw_offscreen};
use winlight_glass::{GlassRenderer, GlassStyle, snapshot};

use crate::apps::{self, AppIndex};
use crate::icons::{self, IconLoader, IconPixels};
use crate::log;
use crate::files::{FileHit, FileSearch};
use crate::providers::{self, calc::Separators, usage::Usage};
use crate::search::{Key, Query, score};
use crate::textfield::TextField;
use crate::tray::{self, Tray};
use crate::ui::{self, Action, Item, Ui, View};

const WM_APP_FRAME: u32 = WM_APP + 1;
const WM_APP_ICON: u32 = WM_APP + 3;
const WM_APP_APPS: u32 = WM_APP + 4;
const WM_APP_TRAY: u32 = WM_APP + 5;
/// Otra instancia pide que esta se muestre.
const WM_APP_SHOW: u32 = WM_APP + 6;
/// Llegaron resultados del índice de archivos.
const WM_APP_FILES: u32 = WM_APP + 7;
const WINDOW_CLASS: PCWSTR = w!("WinLightWindow");
const HOTKEY_ID: i32 = 1;
const TIMER_CARET: usize = 1;
const OPEN_MS: f32 = 190.0;
const CLOSE_MS: f32 = 120.0;
const APPS_MAX_AGE: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
pub struct Options {
    /// Fondo de prueba en vez de la pantalla.
    pattern: bool,
    /// Abrir al iniciar.
    show: bool,
    /// Modo de prueba: abrir, escribir `query`, guardar PNG y salir.
    snapshot: Option<String>,
    query: Option<String>,
    /// Diagnóstico: consultar el índice de archivos, registrar los resultados y salir.
    find: Option<String>,
    dark: Option<bool>,
}

impl Options {
    pub fn parse() -> Self {
        let mut o = Self::default();
        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            match a.as_str() {
                "--pattern" => o.pattern = true,
                "--show" => o.show = true,
                "--snapshot" => o.snapshot = args.next(),
                "--query" => o.query = args.next(),
                "--find" => o.find = args.next(),
                "--dark" => o.dark = Some(true),
                "--light" => o.dark = Some(false),
                other => log::log(format!("opción desconocida: {other}")),
            }
        }
        o
    }
}

enum Phase {
    Opening(Instant),
    Closing(Instant),
}

/// Qué espera el bucle de mensajes después de cada vuelta.
enum Wait {
    /// Nada que hacer: dormir hasta el próximo mensaje.
    Idle,
    /// Animación en curso: el próximo retrazo vertical del monitor (si se conoce su salida de video).
    Vsync(Option<IDXGIOutput>),
    /// Dibujo pendiente: que la swap chain acepte un cuadro (o un mensaje).
    Surface(HANDLE),
}

struct App {
    hwnd: HWND,
    gpu: Gpu,
    surface: Option<CompositionSurface>,
    renderer: GlassRenderer,
    backdrop: Option<Backdrop>,
    style: GlassStyle,
    ui: Ui,
    accent: [f32; 3],

    field: TextField,
    items: Vec<Item>,
    selected: usize,
    apps: Arc<AppIndex>,
    icons: IconLoader,
    icon_cache: HashMap<(String, u32), ID2D1Bitmap1>,

    visible: bool,
    phase: Option<Phase>,
    /// Alto actual del vidrio (animado) y el alto al que va, en px lógicos.
    panel_h: f32,
    target_h: f32,
    ticking: bool,
    /// Hay que dibujar al terminar de atender los mensajes pendientes.
    needs_render: bool,
    /// El último cuadro no se pudo presentar (compositor ocupado): esperar un refresco antes de reintentar.
    present_retry: bool,
    last_tick: Instant,
    caret_on: bool,
    high_surrogate: Option<u16>,
    last_mouse: (i32, i32),
    frame_pending: Arc<AtomicBool>,

    tray: Option<Tray>,
    stats: Stats,
    detector: ChangeDetector,
    /// Qué se abre más y qué se eligió para cada búsqueda.
    usage: Usage,
    /// Separadores decimal y de miles del sistema (para la calculadora).
    separators: Separators,
    /// Búsqueda en el índice de archivos (en otro hilo), lo último que llegó y el número del último pedido.
    files: FileSearch,
    file_hits: Vec<FileHit>,
    file_seq: u64,
    /// Cuántas filas caben en el monitor donde está abierta.
    max_rows: usize,
    /// Salida de video del monitor donde está abierta (para esperar su retrazo vertical).
    output: Option<IDXGIOutput>,
    taskbar_created: u32,
    opts: Options,
}

/// Diagnóstico: cuántas veces el bucle esperó cada cosa (inactivo, retrazo, swap chain).
static WAITS: [std::sync::atomic::AtomicU32; 3] = [const { std::sync::atomic::AtomicU32::new(0) }; 3];

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

fn post(hwnd_raw: isize, msg: u32) {
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd_raw as *mut _)), msg, WPARAM(0), LPARAM(0));
    }
}

pub fn run(opts: Options) -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    if let Some(text) = &opts.find {
        let started = Instant::now();
        match crate::files::search_blocking(text) {
            Ok(hits) => {
                log::log(format!("--find «{text}»: {} resultados en {} ms", hits.len(), started.elapsed().as_millis()));
                for h in hits.iter().take(15) {
                    log::log(format!("  {} {}", if h.is_dir { "[carpeta]" } else { "         " }, h.path));
                }
            }
            Err(e) => log::log(format!("--find «{text}»: error {e}")),
        }
        return Ok(());
    }
    // una sola instancia (salvo en modo de prueba): la segunda le pide a la primera que se muestre
    let _instance = if opts.snapshot.is_none() {
        let mutex = unsafe { CreateMutexW(None, true, w!("Local\\WinLight.SingleInstance"))? };
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe {
                if let Ok(other) = FindWindowW(WINDOW_CLASS, None) {
                    let mut pid = 0;
                    GetWindowThreadProcessId(other, Some(&mut pid));
                    let _ = AllowSetForegroundWindow(pid);
                    let _ = PostMessageW(Some(other), WM_APP_SHOW, WPARAM(0), LPARAM(0));
                }
            }
            return Ok(());
        }
        Some(mutex)
    } else {
        None
    };
    if !opts.pattern && capture::is_supported() {
        capture::request_borderless();
    }

    let hwnd = create_window()?;
    let app = App::new(hwnd, opts)?;
    APP.with(|a| *a.borrow_mut() = Some(app));
    with_app(|app| app.start());

    // Bucle de mensajes propio. Windows entrega los mensajes "posteados" antes que el teclado, así que
    // una animación que se encadena con mensajes posteados deja las teclas esperando hasta que termina.
    // Aquí, antes de cada cuadro de animación se atiende TODO lo pendiente (teclado incluido) y se dibuja
    // una sola vez lo que haya cambiado.
    let mut msg = MSG::default();
    'outer: loop {
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'outer;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        // lo que llegue mientras se espera (teclado incluido) se atiende en la próxima vuelta
        unsafe {
            match with_app(|app| app.step()).unwrap_or(Wait::Idle) {
                Wait::Idle => {
                    WAITS[0].fetch_add(1, Ordering::Relaxed);
                    let _ = WaitMessage();
                }
                // animación sin dibujo pendiente: al ritmo de la pantalla
                Wait::Vsync(output) => {
                    WAITS[1].fetch_add(1, Ordering::Relaxed);
                    // El retrazo vertical del monitor: un paso por cuadro de pantalla. DwmFlush y el reloj
                    // del compositor vuelven al instante mientras la app presenta cuadros (la animación
                    // giraba a ~1000 pasos por segundo).
                    if output.is_none_or(|o| o.WaitForVBlank().is_err()) {
                        std::thread::sleep(Duration::from_millis(8));
                    }
                }
                // hay que dibujar pero la swap chain todavía no acepta otro cuadro: se espera su aviso
                // junto con los mensajes, en vez de bloquear dentro de Present
                Wait::Surface(handle) => {
                    WAITS[2].fetch_add(1, Ordering::Relaxed);
                    if MsgWaitForMultipleObjects(Some(&[handle]), false, 100, QS_ALLINPUT) == WAIT_OBJECT_0 {
                        with_app(|app| app.surface_signaled());
                    }
                }
            }
        }
    }
    APP.with(|a| a.borrow_mut().take());
    Ok(())
}

fn create_window() -> Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: WINDOW_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            WINDOW_CLASS,
            w!("WinLight"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }
}

/// El vidrio de Spotlight lleva texto encima: más esmerilado y con más tinte que el vidrio
/// "transparente" de la demo, para que se lea sobre cualquier fondo. La refracción del borde se mantiene.
fn panel_style(dark: bool, scale: f32) -> GlassStyle {
    let base = if dark { GlassStyle::dark(scale) } else { GlassStyle::light(scale) };
    GlassStyle {
        blur: 14.0,
        tint: if dark { [0.10, 0.10, 0.12, 0.55] } else { [0.97, 0.97, 0.98, 0.62] },
        ..base
    }
}

fn monitor_scale(monitor: HMONITOR) -> f32 {
    let (mut dx, mut dy) = (96u32, 96u32);
    unsafe {
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    }
    dx as f32 / 96.0
}

/// La ventana: el panel en su alto máximo (con `max_rows` filas) más el margen de la sombra.
fn window_size(scale: f32, max_rows: usize) -> (u32, u32) {
    (
        ((ui::WIDTH + 2.0 * ui::SHADOW_PAD) * scale).round() as u32,
        ((ui::max_panel_height(max_rows) + 2.0 * ui::SHADOW_PAD) * scale).round() as u32,
    )
}

fn read_dword(path: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            path,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    (err == ERROR_SUCCESS).then_some(value)
}

fn system_dark_mode() -> bool {
    read_dword(w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("AppsUseLightTheme")) == Some(0)
}

/// Color de énfasis de Windows (Configuración > Personalización > Colores).
fn accent_color() -> [f32; 3] {
    match read_dword(w!("Software\\Microsoft\\Windows\\DWM"), w!("AccentColor")) {
        // ABGR
        Some(v) => [(v & 0xFF) as f32 / 255.0, ((v >> 8) & 0xFF) as f32 / 255.0, ((v >> 16) & 0xFF) as f32 / 255.0],
        None => [0.0, 0.47, 0.84],
    }
}

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn ctrl_down() -> bool {
    unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 }
}

fn clipboard_text(hwnd: HWND) -> Option<String> {
    unsafe {
        OpenClipboard(Some(hwnd)).ok()?;
        let text = GetClipboardData(CF_UNICODETEXT.0 as u32).ok().and_then(|h| {
            let p = GlobalLock(HGLOBAL(h.0)) as *const u16;
            if p.is_null() {
                return None;
            }
            let mut len = 0;
            while *p.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            let _ = GlobalUnlock(HGLOBAL(h.0));
            Some(s)
        });
        let _ = CloseClipboard();
        text
    }
}

fn set_clipboard_text(hwnd: HWND, text: &str) {
    let mut data: Vec<u16> = text.encode_utf16().collect();
    data.push(0);
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2) {
            let p = GlobalLock(mem) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
                let _ = GlobalUnlock(mem);
                // si se entrega al portapapeles, ahora es del sistema
                if SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(mem.0))).is_err() {
                    let _ = GlobalFree(Some(mem));
                }
            }
        }
        let _ = CloseClipboard();
    }
}

impl App {
    fn new(hwnd: HWND, opts: Options) -> Result<Self> {
        let gpu = Gpu::new()?;
        let surface = CompositionSurface::new(&gpu, hwnd, 1, 1)?;
        if let Err(e) = capture::exclude_from_capture(hwnd) {
            log::log(format!("no se pudo excluir la ventana de la captura: {e}"));
        }
        let renderer = GlassRenderer::new(&gpu.dc)?;
        let raw = hwnd.0 as isize;
        let icons = IconLoader::new(move || post(raw, WM_APP_ICON));
        let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        Ok(Self {
            hwnd,
            gpu,
            surface: Some(surface),
            renderer,
            backdrop: None,
            style: GlassStyle::light(1.0),
            ui: Ui::new(1.0)?,
            accent: accent_color(),
            field: TextField::default(),
            items: Vec::new(),
            selected: 0,
            apps: Arc::new(AppIndex::default()),
            icons,
            icon_cache: HashMap::new(),
            visible: false,
            phase: None,
            panel_h: ui::FIELD_H,
            target_h: ui::FIELD_H,
            ticking: false,
            needs_render: false,
            present_retry: false,
            last_tick: Instant::now(),
            caret_on: true,
            high_surrogate: None,
            last_mouse: (i32::MIN, i32::MIN),
            frame_pending: Arc::new(AtomicBool::new(false)),
            tray: None,
            stats: Stats::default(),
            detector: ChangeDetector::default(),
            usage: Usage::load(),
            separators: system_separators(),
            files: FileSearch::new(move || post(raw, WM_APP_FILES)),
            file_hits: Vec::new(),
            file_seq: 0,
            max_rows: ui::MAX_ROWS,
            output: None,
            taskbar_created,
            opts,
        })
    }

    fn start(&mut self) {
        if self.opts.snapshot.is_some() {
            if let Err(e) = self.run_snapshot() {
                log::log(format!("snapshot: {e}"));
            }
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            return;
        }
        let hotkey = self.register_hotkey();
        log::log(format!("WinLight listo; atajo: {hotkey}; GPU: {}", self.gpu.adapter_name()));
        self.tray = Some(Tray::new(self.hwnd, WM_APP_TRAY, &format!("WinLight ({hotkey})")));
        self.refresh_apps();
        if self.opts.show {
            self.show_or_log();
        }
    }

    /// Alt+Espacio; si otro programa lo tiene tomado (PowerToys Run, por ejemplo), Ctrl+Alt+Espacio.
    fn register_hotkey(&self) -> &'static str {
        let tries: [(HOT_KEY_MODIFIERS, &'static str); 2] =
            [(MOD_ALT, "Alt+Espacio"), (MOD_CONTROL | MOD_ALT, "Ctrl+Alt+Espacio")];
        for (mods, label) in tries {
            if unsafe { RegisterHotKey(Some(self.hwnd), HOTKEY_ID, mods | MOD_NOREPEAT, VK_SPACE.0 as u32) }.is_ok() {
                return label;
            }
            log::log(format!("{label} está ocupado por otro programa"));
        }
        "sin atajo (usa el icono de la bandeja)"
    }

    fn refresh_apps(&self) {
        let raw = self.hwnd.0 as isize;
        self.apps.refresh(move || post(raw, WM_APP_APPS));
    }

    // ---------------------------------------------------------------- mostrar / ocultar

    fn show_or_log(&mut self) {
        if let Err(e) = self.show() {
            log::log(format!("no se pudo abrir: {e}"));
        }
    }

    fn show(&mut self) -> Result<()> {
        if self.visible {
            if matches!(self.phase, Some(Phase::Closing(_))) {
                self.phase = Some(Phase::Opening(Instant::now()));
                self.start_ticking();
            }
            unsafe {
                let _ = SetForegroundWindow(self.hwnd);
            }
            return Ok(());
        }
        // en el monitor del ratón, centrado y a un quinto de la altura
        let mut pt = POINT::default();
        unsafe { GetCursorPos(&mut pt)? };
        let monitor = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
        let scale = monitor_scale(monitor);
        self.output = self.gpu.output_for(monitor);
        let dark = self.opts.dark.unwrap_or_else(system_dark_mode);
        self.style = panel_style(dark, scale);
        self.accent = accent_color();
        self.ui.set_scale(scale)?;
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            let _ = GetMonitorInfoW(monitor, &mut mi);
        }
        let work = mi.rcWork;
        // cuántas filas caben en este monitor (en un portátil al 150 % caben menos)
        self.max_rows = ui::rows_that_fit((work.bottom - work.top) as f32 / scale);
        let (w, h) = window_size(scale, self.max_rows);
        let pad = (ui::SHADOW_PAD * scale).round() as i32;
        let x = work.left + ((work.right - work.left) - w as i32) / 2;
        // a un quinto de la altura, sin que el panel lleno se salga por abajo
        let y = (work.top + ((work.bottom - work.top) as f32 * 0.2) as i32 - pad)
            .min(work.bottom - h as i32)
            .max(work.top - pad);
        unsafe {
            SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, w as i32, h as i32, SWP_NOACTIVATE)?;
        }
        if let Some(surface) = self.surface.as_mut() {
            surface.resize(&self.gpu, w, h)?;
        }

        // el fondo: se espera el primer cuadro para que el vidrio aparezca ya con imagen
        self.backdrop = None;
        let mut backdrop = if self.opts.pattern {
            Backdrop::test_pattern(&self.gpu, monitor)?
        } else {
            let raw = self.hwnd.0 as isize;
            let pending = self.frame_pending.clone();
            Backdrop::best(
                &self.gpu,
                monitor,
                Arc::new(move || {
                    if !pending.swap(true, Ordering::AcqRel) {
                        post(raw, WM_APP_FRAME);
                    }
                }),
            )?
        };
        if !backdrop.wait_ready(&self.gpu, Duration::from_millis(250))? {
            log::log("la captura tardó en entregar el primer cuadro");
        }
        self.backdrop = Some(backdrop);

        // como en el Mac: la búsqueda anterior queda seleccionada (escribir la reemplaza)
        self.field.select_all();
        self.update_results();
        self.panel_h = self.target_h;
        self.caret_on = true;
        self.last_mouse = (i32::MIN, i32::MIN);
        if let Some(surface) = &self.surface {
            surface.set_presentation(0.0, 0.96, self.scale_center())?;
        }
        self.visible = true;
        self.stats = Stats::default();
        self.detector.reset();
        self.render();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd);
            SetTimer(Some(self.hwnd), TIMER_CARET, 530, None);
        }
        self.phase = Some(Phase::Opening(Instant::now()));
        self.start_ticking();
        if self.apps.is_stale(APPS_MAX_AGE) {
            self.refresh_apps();
        }
        Ok(())
    }

    fn hide(&mut self, animated: bool) {
        if !self.visible || matches!(self.phase, Some(Phase::Closing(_))) {
            return;
        }
        if animated {
            self.phase = Some(Phase::Closing(Instant::now()));
            self.start_ticking();
        } else {
            self.finish_hide();
        }
    }

    fn finish_hide(&mut self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            let _ = KillTimer(Some(self.hwnd), TIMER_CARET);
        }
        self.visible = false;
        self.phase = None;
        // detiene la captura de pantalla
        self.backdrop = None;
    }

    /// Copia el cuadro capturado nuevo y dice si cambió algo visible detrás del vidrio: primero por las
    /// zonas que informa la captura (descarta lo que cambia lejos) y después comparando el contenido
    /// (descarta los cuadros que provoca nuestro propio dibujo; ver `winlight_glass::detect`).
    fn backdrop_changed(&mut self) -> bool {
        // Zona vigilada: la ventana entera (el vidrio en su alto máximo, más la sombra), que no cambia
        // mientras está abierta. Si dependiera del alto animado del panel, cada paso de la animación
        // cambiaría la zona, el detector se reiniciaría y siempre respondería "cambió".
        let mut area = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut area);
        }
        // el desenfoque y la refracción leen un poco alrededor del vidrio
        let margin = ((self.style.blur * 3.0 + self.style.refraction) * self.style.scale) as i32;
        let Some(backdrop) = self.backdrop.as_mut() else { return false };
        let Ok(Some(change)) = backdrop.pull(&self.gpu) else { return false };
        if !change.touches(area, margin) {
            return false;
        }
        let Some(image) = backdrop.image() else { return false };
        let (left, top) = backdrop.to_source(area.left - margin, area.top - margin);
        let (right, bottom) = backdrop.to_source(area.right + margin, area.bottom + margin);
        self.detector.changed(&self.gpu, &image, D2D_RECT_F { left, top, right, bottom }).unwrap_or(true)
    }

    /// Centro de la animación de escala: el centro del campo de búsqueda.
    fn scale_center(&self) -> (f32, f32) {
        let s = self.ui.scale();
        let (w, _) = window_size(s, self.max_rows);
        (w as f32 / 2.0, (ui::SHADOW_PAD + ui::FIELD_H / 2.0) * s)
    }

    // ---------------------------------------------------------------- animación

    /// La animación avanza desde el bucle de mensajes (ver `run`), un paso por refresco de pantalla.
    fn start_ticking(&mut self) {
        if !self.ticking {
            self.ticking = true;
            self.last_tick = Instant::now();
        }
    }

    /// Pide un dibujo para después de atender los mensajes pendientes: varias teclas seguidas se
    /// dibujan una sola vez.
    fn invalidate(&mut self) {
        self.needs_render = true;
    }

    fn flush_render(&mut self) {
        if std::mem::take(&mut self.needs_render) {
            self.render();
        }
    }

    /// Una vuelta del bucle de mensajes (ver `run`), después de atender todo lo pendiente: avanza la
    /// animación, dibuja si hace falta y dice qué esperar.
    fn step(&mut self) -> Wait {
        if self.ticking {
            self.tick();
        }
        self.flush_render();
        if std::mem::take(&mut self.present_retry) {
            return Wait::Vsync(self.output.clone());
        }
        if self.needs_render {
            if let Some(h) = self.surface.as_ref().and_then(|s| s.waitable()) {
                return Wait::Surface(h);
            }
        }
        if self.ticking { Wait::Vsync(self.output.clone()) } else { Wait::Idle }
    }

    fn surface_signaled(&mut self) {
        if let Some(s) = self.surface.as_mut() {
            s.signaled();
        }
    }

    fn tick(&mut self) {
        self.stats.ticks += 1;
        let now = Instant::now();
        let dt = (now - self.last_tick).as_secs_f32().min(0.05);
        self.last_tick = now;
        let mut more = false;
        let center = self.scale_center();
        match self.phase {
            Some(Phase::Opening(t0)) => {
                let p = (t0.elapsed().as_secs_f32() * 1000.0 / OPEN_MS).min(1.0);
                let e = ease_out(p);
                if let Some(s) = &self.surface {
                    let _ = s.set_presentation(e, 0.96 + 0.04 * e, center);
                }
                if p < 1.0 {
                    more = true;
                } else {
                    self.phase = None;
                }
            }
            Some(Phase::Closing(t0)) => {
                let p = (t0.elapsed().as_secs_f32() * 1000.0 / CLOSE_MS).min(1.0);
                let e = ease_out(p);
                if let Some(s) = &self.surface {
                    let _ = s.set_presentation(1.0 - e, 1.0 - 0.03 * e, center);
                }
                if p >= 1.0 {
                    self.finish_hide();
                    self.ticking = false;
                    self.needs_render = false;
                    return;
                }
                more = true;
            }
            None => {}
        }
        // el panel crece o se encoge hacia su alto nuevo (decaimiento exponencial, ~40 ms)
        if self.panel_h != self.target_h {
            let diff = self.panel_h - self.target_h;
            self.panel_h = if diff.abs() < 0.3 { self.target_h } else { self.target_h + diff * (-dt / 0.04).exp() };
            self.render();
            more |= self.panel_h != self.target_h;
        }
        self.ticking = more;
    }

    // ---------------------------------------------------------------- resultados

    /// Cambió lo escrito: pide los archivos al índice (llegan después, con `WM_APP_FILES`) y arma la
    /// lista ya con lo que hay. Mientras tanto se conservan los archivos anteriores que todavía
    /// coinciden, para que la lista no salte.
    fn update_results(&mut self) {
        self.file_seq += 1;
        let text = self.field.text().to_string();
        if text.trim().is_empty() {
            self.file_hits.clear();
        } else {
            self.files.request(self.file_seq, &text);
            let q = Query::new(&text);
            self.file_hits.retain(|h| score(&q, &Key::new(&h.name)).is_some());
        }
        self.rebuild_items(false);
    }

    /// Arma la lista con lo que hay. `keep_selection`: si el elegido sigue en la lista, sigue elegido
    /// (los archivos que llegan tarde no deben mover la selección bajo el dedo).
    fn rebuild_items(&mut self, keep_selection: bool) {
        let previous = keep_selection.then(|| self.items.get(self.selected).map(|i| (i.title.clone(), i.section))).flatten();
        let apps = self.apps.snapshot();
        let ctx = providers::Context {
            apps: &apps,
            files: &self.file_hits,
            usage: &self.usage,
            separators: self.separators,
            max_rows: self.max_rows,
        };
        self.items = providers::results(self.field.text(), &ctx);
        self.selected = previous
            .and_then(|(title, section)| self.items.iter().position(|i| i.title == title && i.section == section))
            .unwrap_or(0);
        self.target_h = ui::panel_height(&self.items);
        if self.panel_h != self.target_h && self.visible {
            self.start_ticking();
        }
    }

    /// Abre lo elegido. `reveal` (Ctrl+Enter): un archivo o carpeta se muestra en el Explorador.
    fn activate(&mut self, reveal: bool) {
        let Some(item) = self.items.get(self.selected) else { return };
        let action = item.action.clone();
        if let Some(key) = providers::usage_key(&action) {
            self.usage.record(self.field.text(), &key);
        }
        if let Action::Copy(text) = &action {
            set_clipboard_text(self.hwnd, text);
        }
        self.hide(false);
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }
        let result = match &action {
            Action::App(id) => apps::launch(id),
            Action::Open(uri) => apps::open(uri),
            Action::Copy(_) => Ok(()),
            Action::File(path) if reveal => apps::reveal(path),
            Action::File(path) => apps::open(path),
        };
        if let Err(e) = result {
            log::log(format!("no se pudo abrir {action:?}: {e}"));
        }
    }

    fn icon_bitmap(&self, pixels: &IconPixels) -> Option<ID2D1Bitmap1> {
        let props = bitmap_props(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BITMAP_OPTIONS_NONE);
        unsafe {
            self.gpu
                .dc
                .CreateBitmap(
                    D2D_SIZE_U { width: pixels.size, height: pixels.size },
                    Some(pixels.bgra.as_ptr() as _),
                    pixels.size * 4,
                    &props,
                )
                .ok()
        }
    }

    fn icon_size(&self) -> u32 {
        (ui::ICON * self.ui.scale()).round() as u32
    }

    /// Iconos de las filas visibles (los que faltan se piden al hilo de carga).
    fn resolve_icons(&mut self) -> Vec<Option<ID2D1Bitmap1>> {
        let size = self.icon_size();
        let ids: Vec<Option<String>> = self.items.iter().map(|i| i.icon_id().map(str::to_string)).collect();
        ids.into_iter()
            .map(|id| {
                let id = id?;
                let key = (id.clone(), size);
                if let Some(b) = self.icon_cache.get(&key) {
                    return Some(b.clone());
                }
                let pixels = self.icons.take(&id, size)??;
                let bitmap = self.icon_bitmap(&pixels)?;
                self.icon_cache.insert(key, bitmap.clone());
                Some(bitmap)
            })
            .collect()
    }

    // ---------------------------------------------------------------- dibujo

    /// Dibuja ya si la swap chain acepta un cuadro; si no, queda pendiente para el bucle de mensajes.
    /// Nunca bloquea.
    fn render(&mut self) {
        if !self.visible {
            return;
        }
        if !self.surface.as_mut().is_some_and(|s| s.ready()) {
            self.needs_render = true;
            return;
        }
        // este dibujo satisface cualquier pedido pendiente (si no, la animación gastaba el turno de la
        // swap chain, el pedido quedaba vivo y el bucle lo perseguía ~1000 veces por segundo); si el
        // compositor no acepta el cuadro, `render_frame` lo vuelve a pedir
        self.needs_render = false;
        if let Err(e) = self.try_render() {
            log::log(format!("error al dibujar: {e}"));
        }
    }

    fn try_render(&mut self) -> Result<()> {
        self.stats.renders += 1;
        let started = Instant::now();
        let result = self.render_frame();
        self.stats.render_time += started.elapsed();
        result
    }

    fn render_frame(&mut self) -> Result<()> {
        let Some(backdrop) = self.backdrop.as_mut() else { return Ok(()) };
        let t0 = Instant::now();
        backdrop.pull(&self.gpu)?;
        self.stats.pull_time += t0.elapsed();
        let icons = self.resolve_icons();
        // la superficie se toma prestada mientras se dibuja (el dibujo necesita el resto de `self`)
        let mut surface = self.surface.take().expect("superficie");
        let gpu = self.gpu.clone();
        let mut scene = Duration::ZERO;
        let result = surface.draw(&gpu, |dc| {
            let t = Instant::now();
            let r = self.draw(dc, &icons, false);
            scene = t.elapsed();
            r
        });
        self.stats.scene_time += scene;
        self.stats.end_time += surface.last_timing.0;
        self.stats.present_time += surface.last_timing.1;
        self.surface = Some(surface);
        if !result? {
            // el compositor no podía recibir el cuadro: reintentar en el próximo refresco
            self.stats.retries += 1;
            self.needs_render = true;
            self.present_retry = true;
        }
        Ok(())
    }

    fn draw(&mut self, dc: &ID2D1DeviceContext, icons: &[Option<ID2D1Bitmap1>], with_background: bool) -> Result<()> {
        let Some(backdrop) = self.backdrop.as_ref() else { return Ok(()) };
        let Some(source) = backdrop.image() else { return Ok(()) };
        let mut wr = RECT::default();
        unsafe { GetWindowRect(self.hwnd, &mut wr)? };
        let (ox, oy) = backdrop.to_source(wr.left, wr.top);
        if with_background {
            let (w, h) = ((wr.right - wr.left) as f32, (wr.bottom - wr.top) as f32);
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
        let s = self.ui.scale();
        let pad = (ui::SHADOW_PAD * s).round();
        let glass = D2D_RECT_F {
            left: pad,
            top: pad,
            right: pad + (ui::WIDTH * s).round(),
            bottom: pad + (self.panel_h * s).round(),
        };
        self.style.corner_radius = ui::corner_radius(self.panel_h);
        self.renderer.draw(dc, &source, (ox + pad, oy + pad), glass, &self.style)?;
        let view = View {
            field: &self.field,
            caret_visible: self.caret_on,
            items: &self.items,
            icons,
            selected: self.selected,
            dark: self.style.dark,
            accent: self.accent,
        };
        self.ui.draw(dc, glass, &view)
    }

    /// Modo de prueba: abre, escribe la búsqueda, espera los iconos, guarda el PNG.
    fn run_snapshot(&mut self) -> Result<()> {
        self.apps.load_blocking();
        self.show()?;
        if let Some(q) = self.opts.query.clone() {
            self.field.clear();
            self.field.insert(&q);
        }
        self.update_results();
        // los archivos, en este hilo (en uso normal llegan después, desde el hilo de búsqueda)
        match crate::files::search_blocking(self.field.text()) {
            Ok(hits) => self.file_hits = hits,
            Err(e) => log::log(format!("índice de archivos: {e}")),
        }
        self.rebuild_items(false);
        self.panel_h = self.target_h;
        self.caret_on = true;
        let size = self.icon_size();
        for item in &self.items {
            if let Some(id) = item.icon_id() {
                if let Ok(pixels) = icons::load_icon(id, size) {
                    if let Some(b) = self.icon_bitmap(&pixels) {
                        self.icon_cache.insert((id.to_string(), size), b);
                    }
                }
            }
        }
        let icons = self.resolve_icons();
        let (w, h) = window_size(self.ui.scale(), self.max_rows);
        let gpu = self.gpu.clone();
        let bitmap = draw_offscreen(&gpu, w, h, |dc| self.draw(dc, &icons, true))?;
        let path = self.opts.snapshot.clone().unwrap_or_default();
        snapshot::save_png(&self.gpu.dc, &bitmap, &path)?;
        log::log(format!(
            "guardado {path}: {} resultados [{}]",
            self.items.len(),
            self.items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>().join(", ")
        ));
        Ok(())
    }

    // ---------------------------------------------------------------- entrada

    fn text_changed(&mut self) {
        self.caret_on = true;
        unsafe {
            // reinicia el parpadeo: el cursor queda visible mientras se escribe
            SetTimer(Some(self.hwnd), TIMER_CARET, 530, None);
        }
        self.update_results();
        self.invalidate();
    }

    fn on_key(&mut self, vk: VIRTUAL_KEY) -> bool {
        let ctrl = ctrl_down();
        match vk {
            VK_ESCAPE => {
                // primero borra; con el campo vacío (o todo seleccionado), cierra
                if !self.field.text().is_empty() && !self.field.is_all_selected() {
                    self.field.clear();
                    self.text_changed();
                } else {
                    self.hide(true);
                }
            }
            VK_RETURN => self.activate(ctrl),
            VK_UP => {
                self.selected = self.selected.saturating_sub(1);
                self.invalidate();
            }
            VK_DOWN => {
                if self.selected + 1 < self.items.len() {
                    self.selected += 1;
                }
                self.invalidate();
            }
            VK_LEFT => {
                self.field.left(ctrl);
                self.caret_moved();
            }
            VK_RIGHT => {
                self.field.right(ctrl);
                self.caret_moved();
            }
            VK_HOME => {
                self.field.home();
                self.caret_moved();
            }
            VK_END => {
                self.field.end();
                self.caret_moved();
            }
            VK_BACK => {
                self.field.backspace(ctrl);
                self.text_changed();
            }
            VK_DELETE => {
                self.field.delete(ctrl);
                self.text_changed();
            }
            VK_A if ctrl => {
                self.field.select_all();
                self.invalidate();
            }
            VK_V if ctrl => {
                if let Some(text) = clipboard_text(self.hwnd) {
                    self.field.insert(&text.replace(['\r', '\n', '\t'], " "));
                    self.text_changed();
                }
            }
            VK_C if ctrl => set_clipboard_text(self.hwnd, self.field.text()),
            _ => return false,
        }
        true
    }

    fn caret_moved(&mut self) {
        self.caret_on = true;
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_CARET, 530, None);
        }
        self.invalidate();
    }

    fn on_char(&mut self, unit: u16) {
        let text = match unit {
            0xD800..=0xDBFF => {
                self.high_surrogate = Some(unit);
                return;
            }
            0xDC00..=0xDFFF => match self.high_surrogate.take() {
                Some(high) => String::from_utf16_lossy(&[high, unit]),
                None => return,
            },
            _ => String::from_utf16_lossy(&[unit]),
        };
        if text.chars().all(char::is_control) {
            return;
        }
        self.field.insert(&text);
        self.text_changed();
    }

    /// Posición del ratón (px de la ventana) a coordenadas lógicas dentro del vidrio.
    fn to_glass(&self, lp: LPARAM) -> (f32, f32, bool) {
        let x = (lp.0 & 0xFFFF) as i16 as f32;
        let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
        let s = self.ui.scale();
        let (gx, gy) = (x / s - ui::SHADOW_PAD, y / s - ui::SHADOW_PAD);
        let inside = (0.0..=ui::WIDTH).contains(&gx) && (0.0..=self.panel_h).contains(&gy);
        (gx, gy, inside)
    }

    fn handle(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let done = Some(LRESULT(0));
        match msg {
            WM_HOTKEY => {
                if self.visible && self.phase.is_none() {
                    self.hide(true);
                } else {
                    self.show_or_log();
                }
                done
            }
            WM_APP_SHOW => {
                self.show_or_log();
                done
            }
            WM_APP_FRAME => {
                self.stats.frames += 1;
                self.frame_pending.store(false, Ordering::Release);
                let t = Instant::now();
                let changed = self.backdrop_changed();
                self.stats.frame_time += t.elapsed();
                if changed {
                    self.stats.relevant += 1;
                    self.render();
                }
                done
            }
            WM_APP_ICON => {
                self.render();
                done
            }
            WM_APP_FILES => {
                // solo sirve la respuesta al último pedido (lo escrito pudo cambiar mientras tanto)
                if let Some((seq, hits)) = self.files.take() {
                    if seq == self.file_seq && self.visible {
                        self.file_hits = hits;
                        self.rebuild_items(true);
                        self.invalidate();
                    }
                }
                done
            }
            WM_APP_APPS => {
                if self.visible {
                    self.update_results();
                    self.render();
                }
                done
            }
            WM_APP_TRAY => {
                match (lp.0 as u32) & 0xFFFF {
                    WM_LBUTTONUP => self.show_or_log(),
                    WM_RBUTTONUP | WM_CONTEXTMENU => {
                        let cmd = self.tray.as_ref().and_then(|t| t.menu().ok()).unwrap_or(0);
                        if cmd == tray::MENU_OPEN {
                            self.show_or_log();
                        } else if cmd == tray::MENU_QUIT {
                            unsafe {
                                let _ = DestroyWindow(self.hwnd);
                            }
                        }
                    }
                    _ => {}
                }
                done
            }
            m if m == self.taskbar_created && m != 0 => {
                if let Some(t) = &self.tray {
                    t.add();
                }
                done
            }
            WM_ACTIVATE => {
                // perder el foco (clic en otra ventana, Alt+Tab) cierra, como en el Mac
                if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE && self.visible {
                    self.hide(true);
                }
                None
            }
            WM_TIMER if wp.0 == TIMER_CARET => {
                self.stats.maybe_log();
                self.caret_on = !self.caret_on;
                self.render();
                done
            }
            WM_KEYDOWN => {
                self.stats.input_lag();
                if self.on_key(VIRTUAL_KEY(wp.0 as u16)) { done } else { None }
            }
            WM_CHAR => {
                self.stats.input_lag();
                self.on_char(wp.0 as u16);
                done
            }
            WM_MOUSEMOVE => {
                let pos = ((lp.0 & 0xFFFF) as i32, ((lp.0 >> 16) & 0xFFFF) as i32);
                // el ratón quieto bajo la ventana que aparece no debe mover la selección
                if pos != self.last_mouse {
                    let first = self.last_mouse.0 == i32::MIN;
                    self.last_mouse = pos;
                    let (_, gy, inside) = self.to_glass(lp);
                    if !first && inside {
                        if let Some(i) = ui::row_at(gy, &self.items) {
                            if i != self.selected {
                                self.selected = i;
                                self.render();
                            }
                        }
                    }
                }
                done
            }
            WM_LBUTTONDOWN => {
                let (_, gy, inside) = self.to_glass(lp);
                if !inside {
                    self.hide(true);
                } else if let Some(i) = ui::row_at(gy, &self.items) {
                    self.selected = i;
                    self.activate(false);
                }
                done
            }
            WM_CLOSE => {
                // Alt+F4 solo oculta; para salir, el menú de la bandeja
                self.hide(true);
                done
            }
            WM_DPICHANGED => done, // las medidas se calculan al abrir, según el monitor
            WM_PAINT => {
                unsafe {
                    let _ = ValidateRect(Some(self.hwnd), None);
                }
                self.render();
                done
            }
            _ => None,
        }
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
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

/// Diagnóstico de consumo: con la variable de entorno `WINLIGHT_STATS`, cada ~4 s abierta se
/// registra cuántas veces se dibujó, cuántos cuadros llegaron de la captura y cuántos pasos de animación hubo.
struct Stats {
    since: Instant,
    renders: u32,
    frames: u32,
    relevant: u32,
    ticks: u32,
    keys: u32,
    retries: u32,
    lag_ms_sum: u32,
    lag_ms_max: u32,
    render_time: Duration,
    pull_time: Duration,
    scene_time: Duration,
    end_time: Duration,
    present_time: Duration,
    frame_time: Duration,
    enabled: bool,
}

impl Default for Stats {
    fn default() -> Self {
        Self { since: Instant::now(), renders: 0, frames: 0, relevant: 0, ticks: 0, keys: 0, retries: 0, lag_ms_sum: 0, lag_ms_max: 0, render_time: Duration::ZERO, pull_time: Duration::ZERO, scene_time: Duration::ZERO, end_time: Duration::ZERO, present_time: Duration::ZERO, frame_time: Duration::ZERO, enabled: std::env::var_os("WINLIGHT_STATS").is_some() }
    }
}

impl Stats {
    /// Cuánto esperó en la cola la tecla que se está atendiendo (desde que se pulsó).
    fn input_lag(&mut self) {
        let lag = unsafe { GetTickCount().wrapping_sub(GetMessageTime() as u32) };
        self.keys += 1;
        self.lag_ms_sum = self.lag_ms_sum.saturating_add(lag);
        self.lag_ms_max = self.lag_ms_max.max(lag);
    }

    fn maybe_log(&mut self) {
        let secs = self.since.elapsed().as_secs_f32();
        if !self.enabled || secs < 4.0 {
            return;
        }
        log::log(format!(
            "esperas: inactivo {}, retrazo {}, swap chain {}",
            WAITS[0].swap(0, Ordering::Relaxed),
            WAITS[1].swap(0, Ordering::Relaxed),
            WAITS[2].swap(0, Ordering::Relaxed)
        ));
        if self.keys > 0 {
            log::log(format!(
                "teclado: {} mensajes, espera media {:.0} ms, máxima {} ms",
                self.keys,
                self.lag_ms_sum as f32 / self.keys as f32,
                self.lag_ms_max
            ));
        }
        log::log(format!(
            "stats {secs:.1} s: {:.0} dibujos/s ({:.1} ms c/u: copia {:.1}, escena {:.1}, EndDraw {:.1}, Present {:.1}), {} reintentos, {:.0} cuadros/s ({:.1} ms c/u, {:.0} detrás del vidrio), {:.0} pasos/s",
            self.renders as f32 / secs,
            self.render_time.as_secs_f32() * 1000.0 / self.renders.max(1) as f32,
            self.pull_time.as_secs_f32() * 1000.0 / self.renders.max(1) as f32,
            self.scene_time.as_secs_f32() * 1000.0 / self.renders.max(1) as f32,
            self.end_time.as_secs_f32() * 1000.0 / self.renders.max(1) as f32,
            self.present_time.as_secs_f32() * 1000.0 / self.renders.max(1) as f32,
            self.retries,
            self.frames as f32 / secs,
            self.frame_time.as_secs_f32() * 1000.0 / self.frames.max(1) as f32,
            self.relevant as f32 / secs,
            self.ticks as f32 / secs
        ));
        *self = Self::default();
    }
}

/// Separadores decimal y de miles de la configuración regional del usuario.
fn system_separators() -> Separators {
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SDECIMAL, LOCALE_STHOUSAND};
    let read = |kind: u32, fallback: char| -> char {
        let mut buf = [0u16; 8];
        let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), kind, Some(&mut buf)) };
        if n > 1 { String::from_utf16_lossy(&buf[..n as usize - 1]).chars().next().unwrap_or(fallback) } else { fallback }
    };
    Separators { decimal: read(LOCALE_SDECIMAL, '.'), thousands: read(LOCALE_STHOUSAND, ',') }
}
