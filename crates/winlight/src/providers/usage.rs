//! Lo que se abre más sube en la lista, y lo que se eligió para una búsqueda vuelve a salir primero
//! con esa misma búsqueda (como el Mac: si con "c" abriste Chrome, la próxima vez "c" lo trae arriba).
//!
//! Se guarda en `%LOCALAPPDATA%\WinLight\uso.txt`, una línea por dato:
//! `n<TAB>veces<TAB>clave` y `q<TAB>búsqueda<TAB>clave`.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::search::fold;

#[derive(Default)]
pub struct Usage {
    counts: HashMap<String, u32>,
    picks: HashMap<String, String>,
    path: Option<PathBuf>,
}

fn clean(s: &str) -> String {
    s.replace(['\t', '\r', '\n'], " ")
}

impl Usage {
    /// Lee el archivo de uso (si no existe, empieza vacío).
    pub fn load() -> Self {
        let path = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("WinLight").join("uso.txt"));
        let mut u = Self { path: path.clone(), ..Self::default() };
        if let Some(text) = path.and_then(|p| std::fs::read_to_string(p).ok()) {
            u.parse(&text);
        }
        u
    }

    fn parse(&mut self, text: &str) {
        for line in text.lines() {
            let mut parts = line.splitn(3, '\t');
            match (parts.next(), parts.next(), parts.next()) {
                (Some("n"), Some(n), Some(key)) => {
                    if let Ok(n) = n.parse() {
                        self.counts.insert(key.to_string(), n);
                    }
                }
                (Some("q"), Some(q), Some(key)) => {
                    self.picks.insert(q.to_string(), key.to_string());
                }
                _ => {}
            }
        }
    }

    fn serialize(&self) -> String {
        let mut out = String::new();
        for (key, n) in &self.counts {
            out.push_str(&format!("n\t{n}\t{}\n", clean(key)));
        }
        for (q, key) in &self.picks {
            out.push_str(&format!("q\t{}\t{}\n", clean(q), clean(key)));
        }
        out
    }

    /// Se abrió `key` buscando `query`.
    pub fn record(&mut self, query: &str, key: &str) {
        // la clave se limpia desde ya: así es igual en memoria y en el archivo
        let key = clean(key);
        *self.counts.entry(key.clone()).or_default() += 1;
        let q = clean(&fold(query.trim()));
        if !q.is_empty() {
            self.picks.insert(q, key);
        }
        if let Some(path) = &self.path {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(path, self.serialize());
        }
    }

    /// Puntos extra para `key` con esta búsqueda. Lo elegido antes con la misma búsqueda pasa
    /// adelante de todo; el uso frecuente suma poco (menos que la diferencia entre "empieza el nombre"
    /// y "empieza una palabra"), para no tapar una coincidencia claramente mejor.
    pub fn bonus(&self, query: &str, key: &str) -> u32 {
        let key = clean(key);
        let picked = self.picks.get(&clean(&fold(query.trim()))).is_some_and(|k| *k == key);
        let count = self.counts.get(&key).copied().unwrap_or(0);
        let frequent = ((count as f32).sqrt() * 15.0).min(80.0) as u32;
        if picked { 500 + frequent } else { frequent }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_choice_for_the_same_query() {
        let mut u = Usage::default();
        u.record("C", "app:chrome");
        assert!(u.bonus("c", "app:chrome") >= 500);
        assert!(u.bonus("c", "app:calc") < 100);
        assert!(u.bonus("ch", "app:chrome") < 100);
    }

    #[test]
    fn frequency_is_capped() {
        let mut u = Usage::default();
        for _ in 0..1000 {
            u.record("", "app:x");
        }
        assert!(u.bonus("algo", "app:x") <= 80);
    }

    #[test]
    fn survives_a_round_trip() {
        let mut u = Usage::default();
        u.record("vs", "app:code\tcon tab");
        let mut v = Usage::default();
        v.parse(&u.serialize());
        assert!(v.bonus("vs", "app:code\tcon tab") >= 500);
        assert_eq!(v.bonus("vs", "app:code\tcon tab"), u.bonus("vs", "app:code\tcon tab"));
    }
}
