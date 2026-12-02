//! Búsqueda en la web y abrir direcciones ("github.com" → https://github.com).

/// Buscador para "Buscar en la web". Por ahora fijo; se podrá elegir en la configuración (M5).
pub const ENGINE_NAME: &str = "Google";
const ENGINE_URL: &str = "https://www.google.com/search?q=";

/// Codifica para un parámetro de URL (UTF-8, por porcentajes; los espacios como "+").
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn search_url(query: &str) -> String {
    format!("{ENGINE_URL}{}", encode(query.trim()))
}

/// Si lo escrito parece una dirección web, la URL para abrirla.
pub fn as_url(text: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() || t.contains(char::is_whitespace) {
        return None;
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Some(t.to_string());
    }
    // nombre.dominio con un dominio de 2+ letras: "github.com", "www.bcn.cl/leychile"
    let host = t.split(['/', '?', '#']).next()?;
    let (name, tld) = host.rsplit_once('.')?;
    let tld = tld.split(':').next()?;
    let valid_name = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '.');
    let valid_tld = tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic());
    (valid_name && valid_tld).then(|| format!("https://{t}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_utf8_and_spaces() {
        assert_eq!(encode("año 2026"), "a%C3%B1o+2026");
        assert_eq!(encode("c++ & rust?"), "c%2B%2B+%26+rust%3F");
    }

    #[test]
    fn detects_addresses() {
        assert_eq!(as_url("github.com").as_deref(), Some("https://github.com"));
        assert_eq!(as_url("www.bcn.cl/leychile").as_deref(), Some("https://www.bcn.cl/leychile"));
        assert_eq!(as_url("https://x.org/a b"), None);
        assert_eq!(as_url("http://localhost:8080").as_deref(), Some("http://localhost:8080"));
        for s in ["notepad", "1.5", "visual studio", "v1.2", "archivo.7z"] {
            assert_eq!(as_url(s), None, "{s:?}");
        }
    }
}
