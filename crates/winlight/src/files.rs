//! Archivos y carpetas desde el índice de Windows Search (el mismo que usa el Explorador).
//!
//! El índice se consulta con SQL por OLE DB (proveedor `Search.CollatorDSO`). Las consultas corren
//! en un hilo aparte: la interfaz pide, sigue respondiendo y dibuja cuando llegan los resultados. Si
//! se escribe rápido, el hilo descarta los pedidos viejos y solo consulta el último.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use windows::Win32::System::Com::*;
use windows::Win32::System::Search::*;
use windows::core::{GUID, HSTRING, IUnknown, Interface, Result};

use crate::log;

/// `CLSID_MSDAINITIALIZE` (oledb.h): el "inicializador" de OLE DB, que abre un proveedor por su cadena.
const CLSID_MSDAINITIALIZE: GUID = GUID::from_u128(0x2206cdb0_19c1_11d1_89e0_00c04fd7a829);
/// `DBGUID_DEFAULT` (oledb.h): el dialecto SQL por omisión del proveedor.
const DBGUID_DEFAULT: GUID = GUID::from_u128(0xc8b521fb_5cf3_11ce_ade5_00aa0044773d);
const CONNECTION: &str = "Provider=Search.CollatorDSO;Extended Properties='Application=Windows';";
/// Filas pedidas al índice (después se ordenan y se recortan).
const TOP: u32 = 60;

#[derive(Clone, Debug, PartialEq)]
pub struct FileHit {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
}

/// Arma la consulta SQL: cada palabra debe empezar alguna palabra del nombre del archivo
/// (`"palabra*"`), lo más reciente primero. `None` si no queda nada que buscar.
pub fn build_sql(text: &str) -> Option<String> {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| w.chars().filter(|c| !matches!(c, '"' | '\'' | '*' | '(' | ')')).collect::<String>())
        .filter(|w| !w.is_empty())
        .map(|w| format!("\"{w}*\""))
        .collect();
    if words.is_empty() || text.trim().chars().count() < 2 {
        return None;
    }
    Some(format!(
        "SELECT TOP {TOP} System.ItemUrl, System.FileName, System.ItemType \
         FROM SystemIndex WHERE SCOPE='file:' AND CONTAINS(System.FileName, '{}') \
         ORDER BY System.DateModified DESC",
        words.join(" AND ")
    ))
}

/// `file:C:/Users/x/a b.txt` (System.ItemUrl) → `C:\Users\x\a b.txt`. La ruta "para mostrar"
/// (System.ItemPathDisplay) no sirve: viene traducida ("C:\Usuarios\x\Escritorio") y no se puede abrir.
fn url_to_path(url: &str) -> Option<String> {
    let rest = url.strip_prefix("file:")?.trim_start_matches("///");
    let path = rest.replace('/', "\\");
    let is_drive = path.len() >= 3 && path.as_bytes()[1] == b':' && path.as_bytes()[2] == b'\\';
    let is_share = path.starts_with("\\\\") && path.len() > 2;
    (is_drive || is_share).then_some(path)
}

/// Carpetas donde casi nunca está lo que se busca (dependencias, compilados, control de versiones).
const DEV_DIRS: [&str; 7] =
    ["\\node_modules\\", "\\site-packages\\", "\\.git\\", "\\__pycache__\\", "\\target\\debug\\", "\\target\\release\\", "\\.vs\\"];

/// Accesos directos y similares: las apps ya salen por su lado; las carpetas internas de las apps
/// (AppData), la papelera y las de desarrollo no interesan.
fn is_noise(hit: &FileHit) -> bool {
    let lower = hit.path.to_lowercase();
    let ext = hit.name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    (!hit.is_dir && matches!(ext.as_str(), "lnk" | "url" | "tmp" | "ini"))
        || lower.contains("\\appdata\\")
        || lower.contains("\\$recycle.bin\\")
        || DEV_DIRS.iter().any(|d| lower.contains(d))
        || hit.name.starts_with('~')
}

/// Conexión abierta con el índice (abrirla cuesta; se reutiliza entre consultas).
struct Index {
    commands: IDBCreateCommand,
}

/// Una celda de la fila: estado, largo en bytes y el texto (UTF-16) como lo deja el proveedor.
const CELL_CHARS: usize = 1024;
#[repr(C)]
struct Cell {
    status: u32,
    len: usize,
    value: [u16; CELL_CHARS],
}

impl Cell {
    fn text(&self) -> Option<String> {
        if self.status != DBSTATUS_S_OK.0 as u32 {
            return None;
        }
        let chars = (self.len / 2).min(CELL_CHARS);
        Some(String::from_utf16_lossy(&self.value[..chars]).trim_end_matches('\0').to_string())
    }
}

const COLUMNS: usize = 3;
#[repr(C)]
struct Row {
    cells: [Cell; COLUMNS],
}

impl Index {
    fn open() -> Result<Self> {
        unsafe {
            let init: IDataInitialize = CoCreateInstance(&CLSID_MSDAINITIALIZE, None, CLSCTX_INPROC_SERVER)?;
            let mut source: Option<IUnknown> = None;
            init.GetDataSource(None, CLSCTX_INPROC_SERVER.0, &HSTRING::from(CONNECTION), &IDBInitialize::IID, &mut source)?;
            let source: IDBInitialize = source.ok_or_else(windows::core::Error::empty)?.cast()?;
            source.Initialize()?;
            let sessions: IDBCreateSession = source.cast()?;
            let commands: IDBCreateCommand = sessions.CreateSession(None, &IDBCreateCommand::IID)?.cast()?;
            Ok(Self { commands })
        }
    }

    fn query(&self, sql: &str) -> Result<Vec<FileHit>> {
        unsafe {
            let command: ICommandText = self.commands.CreateCommand(None, &ICommandText::IID)?.cast()?;
            command.SetCommandText(&DBGUID_DEFAULT, &HSTRING::from(sql))?;
            let mut rowset: Option<IUnknown> = None;
            command.Execute(None, &IRowset::IID, None, None, Some(&mut rowset))?;
            let rowset: IRowset = rowset.ok_or_else(windows::core::Error::empty)?.cast()?;
            let accessor: IAccessor = rowset.cast()?;

            // cada columna como texto UTF-16, con su largo y su estado
            let bindings: Vec<DBBINDING> = (0..COLUMNS)
                .map(|i| {
                    let base = i * std::mem::size_of::<Cell>();
                    DBBINDING {
                        iOrdinal: i + 1,
                        obStatus: base + std::mem::offset_of!(Cell, status),
                        obLength: base + std::mem::offset_of!(Cell, len),
                        obValue: base + std::mem::offset_of!(Cell, value),
                        dwPart: (DBPART_VALUE.0 | DBPART_LENGTH.0 | DBPART_STATUS.0) as u32,
                        dwMemOwner: DBMEMOWNER_CLIENTOWNED.0 as u32,
                        eParamIO: DBPARAMIO_NOTPARAM.0 as u32,
                        cbMaxLen: CELL_CHARS * 2,
                        wType: DBTYPE_WSTR.0 as u16,
                        ..Default::default()
                    }
                })
                .collect();
            let mut handle = HACCESSOR::default();
            accessor.CreateAccessor(
                DBACCESSOR_ROWDATA.0 as u32,
                bindings.len(),
                bindings.as_ptr(),
                std::mem::size_of::<Row>(),
                &mut handle,
                None,
            )?;

            let mut hits = Vec::new();
            let mut row: Box<Row> = Box::new(std::mem::zeroed());
            const BATCH: usize = 32;
            let mut hrows = [0usize; BATCH];
            loop {
                let mut obtained = 0usize;
                // windows-rs recibe "HROW**" como un arreglo: cRows = su largo, y su primer elemento
                // apunta a nuestro arreglo de HROW
                let mut array = [hrows.as_mut_ptr(); BATCH];
                let r = rowset.GetNextRows(0, 0, &mut obtained, &mut array);
                for &h in &hrows[..obtained] {
                    if rowset.GetData(h, handle, &mut *row as *mut Row as *mut _).is_ok() {
                        let [url, name, kind] = &row.cells;
                        let path = url.text().and_then(|u| url_to_path(&u));
                        if let (Some(path), Some(name)) = (path, name.text().filter(|n| !n.is_empty())) {
                            let is_dir = kind.text().is_some_and(|k| k.eq_ignore_ascii_case("directory"));
                            hits.push(FileHit { path, name, is_dir });
                        }
                    }
                }
                if obtained > 0 {
                    let _ = rowset.ReleaseRows(obtained, hrows.as_ptr(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
                }
                if r.is_err() || obtained < BATCH {
                    break;
                }
            }
            let _ = accessor.ReleaseAccessor(handle, None);
            hits.retain(|h| !is_noise(h));
            Ok(hits)
        }
    }
}

type Latest = Arc<Mutex<Option<(u64, Vec<FileHit>)>>>;

pub struct FileSearch {
    tx: Sender<(u64, String)>,
    latest: Latest,
}

impl FileSearch {
    /// `notify` se llama (desde el hilo de búsqueda) cuando hay resultados nuevos.
    pub fn new(notify: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = channel::<(u64, String)>();
        let latest: Latest = Arc::default();
        let out = latest.clone();
        std::thread::spawn(move || worker(rx, out, notify));
        Self { tx, latest }
    }

    /// Pide buscar `text`; el resultado llega con el mismo `seq`.
    pub fn request(&self, seq: u64, text: &str) {
        let _ = self.tx.send((seq, text.to_string()));
    }

    pub fn take(&self) -> Option<(u64, Vec<FileHit>)> {
        self.latest.lock().unwrap().take()
    }
}

fn worker(rx: Receiver<(u64, String)>, out: Latest, notify: impl Fn()) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut index: Option<Index> = None;
    while let Ok(mut job) = rx.recv() {
        // solo importa el último pedido
        while let Ok(newer) = rx.try_recv() {
            job = newer;
        }
        let (seq, text) = job;
        let hits = match build_sql(&text) {
            None => Vec::new(),
            Some(sql) => {
                if index.is_none() {
                    match Index::open() {
                        Ok(i) => index = Some(i),
                        Err(e) => log::log(format!("índice de Windows Search no disponible: {e}")),
                    }
                }
                let started = Instant::now();
                match index.as_ref().map(|i| i.query(&sql)) {
                    Some(Ok(hits)) => {
                        if std::env::var_os("WINLIGHT_STATS").is_some() {
                            log::log(format!("archivos «{text}»: {} en {} ms", hits.len(), started.elapsed().as_millis()));
                        }
                        hits
                    }
                    Some(Err(e)) => {
                        log::log(format!("consulta al índice falló: {e}"));
                        index = None; // se reabre en la próxima
                        Vec::new()
                    }
                    None => Vec::new(),
                }
            }
        };
        *out.lock().unwrap() = Some((seq, hits));
        notify();
    }
}

/// Consulta en este hilo (COM inicializado), para el modo de prueba.
pub fn search_blocking(text: &str) -> Result<Vec<FileHit>> {
    match build_sql(text) {
        None => Ok(Vec::new()),
        Some(sql) => Index::open()?.query(&sql),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sql_uses_word_prefixes_and_escapes() {
        let sql = build_sql("informe 2024").unwrap();
        assert!(sql.contains(r#"CONTAINS(System.FileName, '"informe*" AND "2024*"')"#), "{sql}");
        // comillas y comodines del usuario no rompen la consulta
        let sql = build_sql("o'brien \"x\" a*").unwrap();
        assert!(sql.contains(r#"'"obrien*" AND "x*" AND "a*"'"#), "{sql}");
        assert_eq!(build_sql("a"), None);
        assert_eq!(build_sql("  '\"  "), None);
    }

    #[test]
    fn urls_become_real_paths() {
        assert_eq!(url_to_path("file:C:/Users/x/Desktop/a b.txt").as_deref(), Some(r"C:\Users\x\Desktop\a b.txt"));
        assert_eq!(url_to_path("file:///D:/Fotos").as_deref(), Some(r"D:\Fotos"));
        assert_eq!(url_to_path("file://server/share/a.txt").as_deref(), Some(r"\\server\share\a.txt"));
        assert_eq!(url_to_path("file:"), None);
        assert_eq!(url_to_path("mapi://algo"), None);
    }

    #[test]
    fn noise_is_filtered() {
        let dev = FileHit { path: r"C:\p\x\node_modules\a\README.md".into(), name: "README.md".into(), is_dir: false };
        assert!(is_noise(&dev));
        let hit = |path: &str, name: &str, is_dir| FileHit { path: path.into(), name: name.into(), is_dir };
        assert!(is_noise(&hit(r"C:\Users\x\Desktop\Code.lnk", "Code.lnk", false)));
        assert!(is_noise(&hit(r"C:\Users\x\AppData\Local\a.txt", "a.txt", false)));
        assert!(is_noise(&hit(r"C:\Users\x\Documents\~$informe.docx", "~$informe.docx", false)));
        assert!(!is_noise(&hit(r"C:\Users\x\Documents\informe.docx", "informe.docx", false)));
        assert!(!is_noise(&hit(r"C:\Users\x\Documents\Proyectos", "Proyectos", true)));
    }
}
