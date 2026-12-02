//! Fuentes de resultados y cómo se arma la lista, en secciones como el Spotlight del Mac:
//!
//! ```text
//! Calculadora       (si lo escrito es una cuenta)
//! Mejor resultado   (lo mejor puntuado entre apps, archivos, carpetas y páginas de Configuración)
//! Aplicaciones      ┐
//! Documentos        │ el resto de las filas se reparte por turnos entre estas secciones,
//! Carpetas          │ con un tope por sección (ver `CAPS`)
//! Configuración     ┘
//! Web               ("Abrir sitio" si parece una dirección, y "Buscar en la web" siempre)
//! ```

pub mod calc;
pub mod settings;
pub mod usage;
pub mod web;

use crate::apps::AppEntry;
use crate::files::FileHit;
use crate::search::{Key, Query, score};
use crate::ui::{Action, Icon, Item};
use usage::Usage;

/// Glifos de Segoe Fluent Icons.
pub mod glyph {
    pub const CALCULATOR: u16 = 0xE8EF;
    pub const SETTINGS: u16 = 0xE713;
    pub const GLOBE: u16 = 0xE774;
    pub const SEARCH: u16 = 0xE721;
}

const APPS: &str = "Aplicaciones";
const DOCS: &str = "Documentos";
const FOLDERS: &str = "Carpetas";
const SETTINGS: &str = "Configuración";
/// Secciones que se reparten las filas, en el orden en que se muestran, con su tope.
const CAPS: [(&str, usize); 4] = [(APPS, 4), (DOCS, 3), (FOLDERS, 2), (SETTINGS, 2)];
/// Un archivo empata con una app o una página: gana la app (es lo que más se busca).
const FILE_PENALTY: u32 = 40;

/// Clave estable de una acción, para recordar el uso (las copias de la calculadora no se recuerdan).
pub fn usage_key(action: &Action) -> Option<String> {
    match action {
        Action::App(id) => Some(format!("app:{id}")),
        Action::Open(uri) if uri.starts_with("ms-settings:") || uri.starts_with("windowsdefender:") => {
            Some(format!("set:{uri}"))
        }
        Action::File(path) => Some(format!("file:{path}")),
        _ => None,
    }
}

pub struct Context<'a> {
    pub apps: &'a [AppEntry],
    /// Archivos y carpetas del índice para esta búsqueda (pueden llegar un poco después).
    pub files: &'a [FileHit],
    pub usage: &'a Usage,
    pub separators: calc::Separators,
    /// Cuántas filas caben (según el monitor; ver `ui::rows_that_fit`).
    pub max_rows: usize,
}

/// Carpeta que contiene `path`, para el subtítulo ("en Descargas").
fn parent_name(path: &str) -> &str {
    let parent = path.rsplit_once('\\').map_or("", |(p, _)| p);
    parent.rsplit_once('\\').map_or(parent, |(_, name)| name)
}

pub fn results(text: &str, ctx: &Context) -> Vec<Item> {
    let q = Query::new(text);
    if q.is_empty() {
        return Vec::new();
    }
    let typed = text.trim();
    let mut out = Vec::new();

    if let Some(v) = calc::evaluate(typed) {
        out.push(Item {
            title: calc::format(v, ctx.separators, true),
            subtitle: format!("= {}", typed.trim_start_matches('=').trim()),
            action: Action::Copy(calc::format(v, ctx.separators, false)),
            icon: Icon::Glyph(glyph::CALCULATOR),
            section: "Calculadora",
        });
    }

    // todo lo demás compite por el "mejor resultado"
    let mut candidates: Vec<(u32, Item)> = Vec::new();
    let with_usage = |s: u32, action: &Action| s + usage_key(action).map_or(0, |k| ctx.usage.bonus(typed, &k));
    for app in ctx.apps {
        if let Some(s) = score(&q, &app.key) {
            let action = Action::App(app.id.clone());
            candidates.push((
                with_usage(s, &action),
                Item {
                    title: app.name.clone(),
                    subtitle: "Aplicación".into(),
                    icon: Icon::Shell(format!("shell:AppsFolder\\{}", app.id)),
                    action,
                    section: APPS,
                },
            ));
        }
    }
    for (s, page) in settings::matches(&q) {
        let action = Action::Open(page.uri.to_string());
        candidates.push((
            with_usage(s, &action),
            Item {
                title: page.name.to_string(),
                subtitle: "Configuración".into(),
                action,
                icon: Icon::Glyph(glyph::SETTINGS),
                section: SETTINGS,
            },
        ));
    }
    let n = ctx.files.len() as u32;
    for (i, hit) in ctx.files.iter().enumerate() {
        // el índice ya filtró por palabras; aquí manda el mismo puntaje que para las apps (lo que no
        // coincide de verdad con lo escrito se descarta), y los más recientes (llegan primero) suman un poco
        let Some(s) = score(&q, &Key::new(&hit.name)) else { continue };
        let recent = (n - i as u32) / 4;
        let action = Action::File(hit.path.clone());
        let parent = parent_name(&hit.path);
        candidates.push((
            with_usage(s.saturating_sub(FILE_PENALTY) + recent, &action),
            Item {
                title: hit.name.clone(),
                subtitle: if hit.is_dir { format!("Carpeta en {parent}") } else { format!("en {parent}") },
                icon: Icon::Shell(hit.path.clone()),
                action,
                section: if hit.is_dir { FOLDERS } else { DOCS },
            },
        ));
    }
    candidates.sort_by(|a, b| {
        b.0.cmp(&a.0).then(a.1.title.chars().count().cmp(&b.1.title.chars().count())).then_with(|| a.1.title.cmp(&b.1.title))
    });
    let mut rest = candidates.into_iter().map(|(_, item)| item);
    if let Some(mut top) = rest.next() {
        top.section = "Mejor resultado";
        out.push(top);
    }

    let mut web = Vec::new();
    if let Some(url) = web::as_url(typed) {
        web.push(Item {
            title: format!("Abrir {typed}"),
            subtitle: "Sitio web".into(),
            action: Action::Open(url),
            icon: Icon::Glyph(glyph::GLOBE),
            section: "Web",
        });
    }
    web.push(Item {
        title: format!("Buscar «{typed}» en la web"),
        subtitle: web::ENGINE_NAME.into(),
        action: Action::Open(web::search_url(typed)),
        icon: Icon::Glyph(glyph::SEARCH),
        section: "Web",
    });

    // las filas que quedan se reparten por turnos (una por sección por vuelta), así ninguna sección
    // se queda con todo el espacio
    let mut pools: Vec<Vec<Item>> = CAPS.iter().map(|_| Vec::new()).collect();
    for item in rest {
        if let Some(k) = CAPS.iter().position(|(name, _)| *name == item.section) {
            pools[k].push(item);
        }
    }
    let mut budget = ctx.max_rows.saturating_sub(out.len() + web.len());
    let mut take = [0usize; CAPS.len()];
    while budget > 0 {
        let mut progressed = false;
        for (k, (_, cap)) in CAPS.iter().enumerate() {
            if budget > 0 && take[k] < (*cap).min(pools[k].len()) {
                take[k] += 1;
                budget -= 1;
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }
    for (pool, n) in pools.into_iter().zip(take) {
        out.extend(pool.into_iter().take(n));
    }
    out.extend(web);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::Key;

    fn app(name: &str) -> AppEntry {
        AppEntry { name: name.into(), id: format!("id.{name}"), key: Key::new(name) }
    }

    fn ctx<'a>(apps: &'a [AppEntry], usage: &'a Usage) -> Context<'a> {
        with_files(apps, &[], usage, 10)
    }

    fn with_files<'a>(apps: &'a [AppEntry], files: &'a [FileHit], usage: &'a Usage, max_rows: usize) -> Context<'a> {
        Context { apps, files, usage, separators: calc::Separators { decimal: ',', thousands: '.' }, max_rows }
    }

    fn file(path: &str, is_dir: bool) -> FileHit {
        FileHit { path: path.into(), name: path.rsplit('\\').next().unwrap().into(), is_dir }
    }

    #[test]
    fn files_and_folders_get_their_sections() {
        let usage = Usage::default();
        let apps = [app("Notas")];
        let files = [
            file(r"C:\u\Docs\informe final.docx", false),
            file(r"C:\u\Informes", true),
            file(r"C:\u\identity_ready.py", false),
        ];
        let r = results("inf", &with_files(&apps, &files, &usage, 10));
        let t = titles(&r);
        let section_of = |name: &str| t.iter().find(|(_, n)| *n == name).map(|(s, _)| *s);
        assert!(matches!(section_of("informe final.docx"), Some("Documentos" | "Mejor resultado")), "{t:?}");
        assert!(matches!(section_of("Informes"), Some("Carpetas" | "Mejor resultado")), "{t:?}");
        let doc = r.iter().find(|i| i.title == "informe final.docx").unwrap();
        assert_eq!(doc.subtitle, "en Docs");
        assert!(matches!(&doc.action, Action::File(p) if p.ends_with("informe final.docx")));
        // lo que el índice trajo pero no coincide con lo escrito se descarta
        let r = results("readme", &with_files(&[], &files, &usage, 10));
        assert!(r.iter().all(|i| i.title != "identity_ready.py"));
    }

    #[test]
    fn rows_are_shared_fairly_within_the_budget() {
        let usage = Usage::default();
        let apps: Vec<AppEntry> = (0..8).map(|i| app(&format!("Proyecto app {i}"))).collect();
        let files: Vec<FileHit> = (0..8).map(|i| file(&format!(r"C:\u\proyecto {i}.txt"), false)).collect();
        let r = results("proyecto", &with_files(&apps, &files, &usage, 6));
        assert!(r.len() <= 6, "{:?}", titles(&r));
        assert!(r.iter().any(|i| i.section == "Aplicaciones"));
        assert!(r.iter().any(|i| i.section == "Documentos"));
        assert_eq!(r.last().unwrap().section, "Web");
    }

    fn titles(items: &[Item]) -> Vec<(&str, &str)> {
        items.iter().map(|i| (i.section, i.title.as_str())).collect()
    }

    #[test]
    fn calculation_comes_first_and_web_last() {
        let usage = Usage::default();
        let r = results("1500*3", &ctx(&[], &usage));
        assert_eq!(r[0].title, "4.500");
        assert!(matches!(&r[0].action, Action::Copy(v) if v == "4500"));
        assert_eq!(r.last().unwrap().section, "Web");
    }

    #[test]
    fn sections_are_contiguous_and_capped() {
        let usage = Usage::default();
        let apps: Vec<AppEntry> = (0..10).map(|i| app(&format!("Configurador {i}"))).collect();
        let r = results("config", &ctx(&apps, &usage));
        let t = titles(&r);
        assert_eq!(t[0].0, "Mejor resultado");
        assert_eq!(r.iter().filter(|i| i.section == "Aplicaciones").count(), CAPS[0].1);
        assert!(r.iter().filter(|i| i.section == "Configuración").count() <= CAPS[3].1);
        // cada sección aparece en un solo bloque
        let mut seen: Vec<&str> = Vec::new();
        for (section, _) in &t {
            if seen.last() != Some(section) {
                assert!(!seen.contains(section), "sección partida: {section}");
                seen.push(section);
            }
        }
    }

    #[test]
    fn remembered_choice_becomes_the_best_result() {
        let apps = [app("Calculadora"), app("Chrome")];
        let mut usage = Usage::default();
        // empatan ("c" empieza ambos nombres): gana el más corto
        assert_eq!(results("c", &ctx(&apps, &usage))[0].title, "Chrome");
        usage.record("c", &usage_key(&Action::App("id.Calculadora".into())).unwrap());
        assert_eq!(results("c", &ctx(&apps, &usage))[0].title, "Calculadora");
        // lo recordado es para esa búsqueda, no para otras
        assert_eq!(results("ch", &ctx(&apps, &usage))[0].title, "Chrome");
    }

    #[test]
    fn settings_and_addresses() {
        let usage = Usage::default();
        let r = results("modo oscuro", &ctx(&[], &usage));
        assert_eq!(titles(&r)[0], ("Mejor resultado", "Colores"));
        let r = results("github.com", &ctx(&[], &usage));
        assert!(r.iter().any(|i| matches!(&i.action, Action::Open(u) if u == "https://github.com")));
    }
}
