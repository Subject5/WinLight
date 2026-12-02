//! Fuentes de resultados y cómo se arma la lista, en secciones como el Spotlight del Mac:
//!
//! ```text
//! Calculadora       (si lo escrito es una cuenta)
//! Mejor resultado   (lo mejor puntuado entre apps y páginas de Configuración)
//! Aplicaciones      (hasta 4 más)
//! Configuración     (hasta 2 más)
//! Web               ("Abrir sitio" si parece una dirección, y "Buscar en la web" siempre)
//! ```

pub mod calc;
pub mod settings;
pub mod usage;
pub mod web;

use crate::apps::AppEntry;
use crate::search::{Query, score};
use crate::ui::{Action, Icon, Item};
use usage::Usage;

/// Glifos de Segoe Fluent Icons.
pub mod glyph {
    pub const CALCULATOR: u16 = 0xE8EF;
    pub const SETTINGS: u16 = 0xE713;
    pub const GLOBE: u16 = 0xE774;
    pub const SEARCH: u16 = 0xE721;
}

const MAX_APPS: usize = 4;
const MAX_SETTINGS: usize = 2;

/// Clave estable de una acción, para recordar el uso (las copias de la calculadora no se recuerdan).
pub fn usage_key(action: &Action) -> Option<String> {
    match action {
        Action::App(id) => Some(format!("app:{id}")),
        Action::Open(uri) if uri.starts_with("ms-settings:") || uri.starts_with("windowsdefender:") => {
            Some(format!("set:{uri}"))
        }
        _ => None,
    }
}

pub struct Context<'a> {
    pub apps: &'a [AppEntry],
    pub usage: &'a Usage,
    pub separators: calc::Separators,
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

    // apps y páginas de Configuración compiten por el "mejor resultado"
    let mut candidates: Vec<(u32, Item)> = Vec::new();
    for app in ctx.apps {
        if let Some(s) = score(&q, &app.key) {
            let action = Action::App(app.id.clone());
            let bonus = usage_key(&action).map_or(0, |k| ctx.usage.bonus(typed, &k));
            candidates.push((
                s + bonus,
                Item { title: app.name.clone(), subtitle: "Aplicación".into(), action, icon: Icon::App, section: "Aplicaciones" },
            ));
        }
    }
    for (s, page) in settings::matches(&q) {
        let action = Action::Open(page.uri.to_string());
        let bonus = usage_key(&action).map_or(0, |k| ctx.usage.bonus(typed, &k));
        candidates.push((
            s + bonus,
            Item {
                title: page.name.to_string(),
                subtitle: "Configuración".into(),
                action,
                icon: Icon::Glyph(glyph::SETTINGS),
                section: "Configuración",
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
    let (apps, pages): (Vec<Item>, Vec<Item>) = rest.partition(|i| i.section == "Aplicaciones");
    out.extend(apps.into_iter().take(MAX_APPS));
    out.extend(pages.into_iter().take(MAX_SETTINGS));

    if let Some(url) = web::as_url(typed) {
        out.push(Item {
            title: format!("Abrir {typed}"),
            subtitle: "Sitio web".into(),
            action: Action::Open(url),
            icon: Icon::Glyph(glyph::GLOBE),
            section: "Web",
        });
    }
    out.push(Item {
        title: format!("Buscar «{typed}» en la web"),
        subtitle: web::ENGINE_NAME.into(),
        action: Action::Open(web::search_url(typed)),
        icon: Icon::Glyph(glyph::SEARCH),
        section: "Web",
    });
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
        Context { apps, usage, separators: calc::Separators { decimal: ',', thousands: '.' } }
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
        assert_eq!(r.iter().filter(|i| i.section == "Aplicaciones").count(), MAX_APPS);
        assert!(r.iter().filter(|i| i.section == "Configuración").count() <= MAX_SETTINGS);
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
