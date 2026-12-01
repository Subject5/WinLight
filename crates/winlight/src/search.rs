//! Coincidencia y puntuación de resultados. Sin mayúsculas ni tildes ("configuracion" encuentra
//! "Configuración"), por comienzo de palabra ("code" → "Visual Studio Code"), por iniciales
//! ("vsc" → "Visual Studio Code", "ps" → "PowerShell") y, como último recurso, letras en orden.

/// Minúscula y sin tildes, carácter a carácter.
fn fold_char(c: char) -> impl Iterator<Item = char> {
    c.to_lowercase().map(|c| match c {
        'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => 'a',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        c => c,
    })
}

pub fn fold(s: &str) -> String {
    s.chars().flat_map(fold_char).collect()
}

/// Nombre preparado para buscar: texto normalizado y dónde empieza cada palabra.
#[derive(Clone, Debug)]
pub struct Key {
    chars: Vec<char>,
    starts: Vec<usize>,
}

impl Key {
    pub fn new(name: &str) -> Self {
        let mut chars = Vec::with_capacity(name.len());
        let mut starts = Vec::new();
        let mut prev: Option<char> = None;
        for c in name.chars() {
            let boundary = c.is_alphanumeric()
                && match prev {
                    None => true,
                    Some(p) => !p.is_alphanumeric() || (p.is_lowercase() && c.is_uppercase()) || (p.is_alphabetic() != c.is_alphabetic()),
                };
            if boundary {
                starts.push(chars.len());
            }
            chars.extend(fold_char(c));
            prev = Some(c);
        }
        Self { chars, starts }
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }
}

/// Lo que escribió el usuario, normalizado.
pub struct Query {
    chars: Vec<char>,
    words: Vec<Vec<char>>,
}

impl Query {
    pub fn new(text: &str) -> Self {
        let folded = fold(text.trim());
        Self {
            chars: folded.chars().collect(),
            words: folded.split_whitespace().map(|w| w.chars().collect()).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }
}

fn starts_with(hay: &[char], at: usize, needle: &[char]) -> bool {
    hay.len() >= at + needle.len() && hay[at..at + needle.len()] == *needle
}

fn find(hay: &[char], needle: &[char]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| hay[i..i + needle.len()] == *needle)
}

/// Puntuación (más alto = mejor) o `None` si no coincide.
pub fn score(q: &Query, k: &Key) -> Option<u32> {
    if q.is_empty() {
        return None;
    }
    let name = &k.chars;
    let query = &q.chars;
    if name == query {
        return Some(1000);
    }
    if starts_with(name, 0, query) {
        return Some(900);
    }
    // una sola palabra que empieza una palabra del nombre
    if q.words.len() == 1 {
        if let Some(i) = k.starts.iter().position(|&s| starts_with(name, s, query)) {
            return Some(800 - (i as u32).min(10) * 10);
        }
    } else {
        // varias palabras: cada una empieza alguna palabra del nombre, en orden
        let mut from = 0;
        let all = q.words.iter().all(|w| match k.starts[from..].iter().position(|&s| starts_with(name, s, w)) {
            Some(p) => {
                from += p + 1;
                true
            }
            None => false,
        });
        if all {
            return Some(760);
        }
    }
    // iniciales: cada letra de la búsqueda es el comienzo de una palabra, en orden
    if query.len() >= 2 && !query.contains(&' ') {
        let mut it = k.starts.iter();
        if query.iter().all(|c| it.by_ref().any(|&s| name[s] == *c)) {
            return Some(700);
        }
    }
    if let Some(pos) = find(name, query) {
        return Some(600 - (pos as u32).min(100));
    }
    // letras en orden con pocos huecos ("ntpd" → Notepad), empezando en el comienzo de una palabra.
    // Estricto a propósito: "code" no debe traer "Sound Recorder" (re-co-r-d-e-r).
    let letters: Vec<char> = query.iter().copied().filter(|c| *c != ' ').collect();
    if letters.len() >= 3 {
        for &start in k.starts.iter().filter(|&&s| name[s] == letters[0]) {
            let mut gaps = 0usize;
            let mut pos = start + 1;
            let ok = letters[1..].iter().all(|c| match name[pos..].iter().position(|n| n == c) {
                Some(found) => {
                    gaps += found;
                    pos += found + 1;
                    true
                }
                None => false,
            });
            if ok && gaps <= letters.len() {
                return Some(300 - gaps as u32 * 10);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(q: &str, name: &str) -> Option<u32> {
        score(&Query::new(q), &Key::new(name))
    }

    #[test]
    fn ignores_case_and_accents() {
        assert_eq!(s("configuracion", "Configuración"), Some(1000));
        assert_eq!(s("CALC", "Calculadora"), Some(900));
    }

    #[test]
    fn word_prefix_and_initials() {
        assert!(s("code", "Visual Studio Code").unwrap() >= 700);
        assert_eq!(s("vsc", "Visual Studio Code"), Some(700));
        assert_eq!(s("ps", "PowerShell"), Some(700));
        assert_eq!(s("stu cod", "Visual Studio Code"), Some(760));
        // las palabras tienen que ir en orden
        assert_eq!(s("cod stu", "Visual Studio Code"), None);
    }

    #[test]
    fn ranking_order() {
        // empezar el nombre gana a empezar una palabra interior (OneNote: "Note" es palabra por la mayúscula)
        assert!(s("note", "Notepad").unwrap() > s("note", "OneNote").unwrap());
        // empezar una palabra gana a estar en medio de una
        assert!(s("shell", "Windows Shell").unwrap() > s("shell", "Myshellapp").unwrap());
    }

    #[test]
    fn fuzzy_is_strict() {
        assert!(s("ntpd", "Notepad").is_some());
        assert!(s("code", "Sound Recorder").is_none());
        assert!(s("code", "Diagnóstico de memoria de Windows").is_none());
        assert!(s("xz", "Notepad").is_none());
        assert!(s("zzz", "Notepad").is_none());
    }

    #[test]
    fn empty_query_matches_nothing() {
        assert_eq!(s("   ", "Notepad"), None);
    }
}
