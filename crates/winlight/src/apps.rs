//! Aplicaciones instaladas: la carpeta virtual "AppsFolder" de Windows (la misma lista de "Todas las
//! aplicaciones" del menú Inicio), con apps de escritorio y de la Store juntas. Cada una se abre con
//! `shell:AppsFolder\<id>`.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, PWSTR, Result, w};

use crate::log;
use crate::search::{self, Key};

pub struct AppEntry {
    pub name: String,
    /// AUMID (Store) o ruta "parseable" relativa a AppsFolder (escritorio).
    pub id: String,
    pub key: Key,
}

fn take_pwstr(p: PWSTR) -> String {
    let s = unsafe { p.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(p.0 as _)) };
    s
}

/// Entradas que el menú Inicio lista pero que no son programas que uno quiera abrir desde aquí.
fn is_noise(name: &str, id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    const DOCS: [&str; 8] = [".url", ".chm", ".txt", ".pdf", ".htm", ".html", ".rtf", ".ini"];
    let folded = search::fold(name);
    DOCS.iter().any(|ext| id.ends_with(ext))
        || folded.starts_with("uninstall")
        || folded.starts_with("desinstalar")
        || folded.contains("readme")
}

/// Lee la lista (lenta: cientos de milisegundos). El hilo que llama debe tener COM inicializado.
pub fn enumerate() -> Result<Vec<AppEntry>> {
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        loop {
            let mut slot = [None];
            if items.Next(&mut slot, None).is_err() {
                break;
            }
            let Some(item) = slot[0].take() else { break };
            let Ok(name) = item.GetDisplayName(SIGDN_NORMALDISPLAY).map(take_pwstr) else { continue };
            let Ok(id) = item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).map(take_pwstr) else { continue };
            if name.is_empty() || is_noise(&name, &id) || !seen.insert(search::fold(&name)) {
                continue;
            }
            out.push(AppEntry { key: Key::new(&name), name, id });
        }
        Ok(out)
    }
}

pub fn launch(id: &str) -> Result<()> {
    open(&format!("shell:AppsFolder\\{id}"))
}

/// Abre lo que el shell sepa abrir: `shell:AppsFolder\…`, `ms-settings:…`, `https://…`, un archivo.
pub fn open(target: &str) -> Result<()> {
    execute(target, None)
}

/// Muestra el archivo o carpeta seleccionado en una ventana del Explorador.
pub fn reveal(path: &str) -> Result<()> {
    execute("explorer.exe", Some(&format!("/select,\"{path}\"")))
}

fn execute(file: &str, parameters: Option<&str>) -> Result<()> {
    let file = HSTRING::from(file);
    let parameters = parameters.map(HSTRING::from);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        lpVerb: w!("open"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: parameters.as_ref().map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }
}

/// Lista compartida entre el hilo que la carga y la interfaz.
#[derive(Default)]
pub struct AppIndex {
    list: Mutex<Arc<Vec<AppEntry>>>,
    loaded_at: Mutex<Option<Instant>>,
    loading: AtomicBool,
}

impl AppIndex {
    pub fn snapshot(&self) -> Arc<Vec<AppEntry>> {
        self.list.lock().unwrap().clone()
    }

    pub fn is_stale(&self, max_age: Duration) -> bool {
        self.loaded_at.lock().unwrap().is_none_or(|t| t.elapsed() > max_age)
    }

    fn load_now(&self) {
        let start = Instant::now();
        match enumerate() {
            Ok(list) => {
                log::log(format!("apps: {} en {} ms", list.len(), start.elapsed().as_millis()));
                *self.list.lock().unwrap() = Arc::new(list);
                *self.loaded_at.lock().unwrap() = Some(Instant::now());
            }
            Err(e) => log::log(format!("apps: no se pudo leer la lista: {e}")),
        }
    }

    /// Carga en este hilo (para los modos de prueba).
    pub fn load_blocking(&self) {
        self.load_now();
    }

    /// Recarga en segundo plano; `done` se llama al terminar (desde ese hilo).
    pub fn refresh(self: &Arc<Self>, done: impl FnOnce() + Send + 'static) {
        if self.loading.swap(true, Ordering::AcqRel) {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            me.load_now();
            me.loading.store(false, Ordering::Release);
            done();
            unsafe { CoUninitialize() };
        });
    }
}
