//! Calculadora: `15*3+2`, `(1,5+2)^2`, `raiz(2)`, `20% * 150`, `2pi`, `5!`.
//!
//! Gramática (descenso recursivo):
//! ```text
//! expr    = term (("+" | "-") term)*
//! term    = unary (("*" | "/" | "mod") unary | unary-sin-operador)*   ← "2pi", "3(4+1)"
//! unary   = ("-" | "+") unary | power                             ← "-2^2" = -4, como en matemática
//! power   = postfix ("^" unary)?                                 ← a la derecha: 2^3^2 = 2^9; "2^-1"
//! postfix = primary ("%" | "!")*
//! primary = número | "(" expr ")" | constante | función "(" expr ")"
//! ```
//! Coma y punto valen como separador decimal (no hay separador de miles en la entrada). Ángulos en
//! radianes, como en el Mac.

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Op(char),
    Open,
    Close,
    Ident(usize, usize),
}

fn lex(s: &str) -> Option<(Vec<Tok>, Vec<char>)> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            ' ' | '\t' => i += 1,
            '0'..='9' | '.' | ',' => {
                let start = i;
                let mut seen_point = false;
                while i < chars.len() && (chars[i].is_ascii_digit() || ((chars[i] == '.' || chars[i] == ',') && !seen_point)) {
                    if chars[i] == '.' || chars[i] == ',' {
                        seen_point = true;
                    }
                    i += 1;
                }
                // un segundo separador seguido ("2..3", "1,5,2") no es un número
                if i < chars.len() && (chars[i] == '.' || chars[i] == ',') {
                    return None;
                }
                let text: String = chars[start..i].iter().map(|&c| if c == ',' { '.' } else { c }).collect();
                // notación científica: 1e5, 2,5e-3
                let mut text = text;
                if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                    let mut j = i + 1;
                    if j < chars.len() && (chars[j] == '+' || chars[j] == '-') {
                        j += 1;
                    }
                    if j < chars.len() && chars[j].is_ascii_digit() {
                        while j < chars.len() && chars[j].is_ascii_digit() {
                            j += 1;
                        }
                        text.extend(&chars[i..j]);
                        i = j;
                    }
                }
                out.push(Tok::Num(text.parse().ok()?));
            }
            '+' | '-' | '*' | '/' | '^' | '%' | '!' => {
                out.push(Tok::Op(c));
                i += 1;
            }
            '×' | 'x' if !matches!(out.last(), None | Some(Tok::Op(_)) | Some(Tok::Open)) && next_is_operand(&chars, i + 1) => {
                out.push(Tok::Op('*'));
                i += 1;
            }
            '÷' => {
                out.push(Tok::Op('/'));
                i += 1;
            }
            '(' => {
                out.push(Tok::Open);
                i += 1;
            }
            ')' => {
                out.push(Tok::Close);
                i += 1;
            }
            'π' => {
                out.push(Tok::Num(std::f64::consts::PI));
                i += 1;
            }
            c if c.is_alphabetic() => {
                let start = i;
                while i < chars.len() && chars[i].is_alphabetic() {
                    i += 1;
                }
                out.push(Tok::Ident(start, i));
            }
            _ => return None,
        }
    }
    Some((out, chars))
}

/// ¿Lo que sigue a una "x" es un operando? (para leer "3 x 4" como multiplicación sin romper "exp")
fn next_is_operand(chars: &[char], from: usize) -> bool {
    chars[from..].iter().find(|c| !c.is_whitespace()).is_some_and(|c| c.is_ascii_digit() || *c == '(' || *c == '.' || *c == ',')
}

struct Parser {
    toks: Vec<Tok>,
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<Tok> {
        self.toks.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.peek();
        self.pos += 1;
        t
    }

    fn ident(&self, a: usize, b: usize) -> String {
        crate::search::fold(&self.chars[a..b].iter().collect::<String>())
    }

    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        while let Some(Tok::Op(op @ ('+' | '-'))) = self.peek() {
            self.pos += 1;
            let r = self.term()?;
            v = if op == '+' { v + r } else { v - r };
        }
        Some(v)
    }

    fn term(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        loop {
            match self.peek() {
                Some(Tok::Op(op @ ('*' | '/'))) => {
                    self.pos += 1;
                    let r = self.unary()?;
                    v = if op == '*' { v * r } else { v / r };
                }
                Some(Tok::Ident(a, b)) if self.ident(a, b) == "mod" => {
                    self.pos += 1;
                    let r = self.unary()?;
                    v %= r;
                }
                // multiplicación implícita: 2pi, 3(4+1), 2 raiz(9); no entre dos números ("2 3")
                Some(Tok::Open | Tok::Ident(..)) => v *= self.unary()?,
                _ => return Some(v),
            }
        }
    }

    fn power(&mut self) -> Option<f64> {
        let base = self.postfix()?;
        if let Some(Tok::Op('^')) = self.peek() {
            self.pos += 1;
            let exp = self.unary()?;
            return Some(base.powf(exp));
        }
        Some(base)
    }

    fn unary(&mut self) -> Option<f64> {
        match self.peek() {
            Some(Tok::Op('-')) => {
                self.pos += 1;
                Some(-self.unary()?)
            }
            Some(Tok::Op('+')) => {
                self.pos += 1;
                self.unary()
            }
            _ => self.power(),
        }
    }

    fn postfix(&mut self) -> Option<f64> {
        let mut v = self.primary()?;
        loop {
            match self.peek() {
                Some(Tok::Op('%')) => {
                    self.pos += 1;
                    v /= 100.0;
                }
                Some(Tok::Op('!')) => {
                    self.pos += 1;
                    v = factorial(v)?;
                }
                _ => return Some(v),
            }
        }
    }

    fn primary(&mut self) -> Option<f64> {
        match self.next()? {
            Tok::Num(n) => Some(n),
            Tok::Open => {
                let v = self.expr()?;
                // se perdona el último ")" sin cerrar: "(1+2" mientras se escribe
                if let Some(Tok::Close) = self.peek() {
                    self.pos += 1;
                }
                Some(v)
            }
            Tok::Ident(a, b) => {
                let name = self.ident(a, b);
                match name.as_str() {
                    "pi" => return Some(std::f64::consts::PI),
                    "e" => return Some(std::f64::consts::E),
                    _ => {}
                }
                let f: fn(f64) -> f64 = match name.as_str() {
                    "sqrt" | "raiz" => f64::sqrt,
                    "sin" | "sen" => f64::sin,
                    "cos" => f64::cos,
                    "tan" => f64::tan,
                    "asin" | "asen" => f64::asin,
                    "acos" => f64::acos,
                    "atan" => f64::atan,
                    "ln" => f64::ln,
                    "log" => f64::log10,
                    "abs" => f64::abs,
                    "exp" => f64::exp,
                    _ => return None,
                };
                let arg = self.unary()?;
                Some(f(arg))
            }
            _ => None,
        }
    }
}

fn factorial(v: f64) -> Option<f64> {
    if v < 0.0 || v.fract() != 0.0 || v > 170.0 {
        return None;
    }
    Some((1..=v as u64).fold(1.0, |acc, k| acc * k as f64))
}

/// Evalúa `text` si parece una cuenta. `None` si no es una expresión (o el resultado no es un número
/// finito). Un número solo ("2024") o una palabra sola ("pi") no cuentan como cuenta, salvo que
/// empiecen con "=".
pub fn evaluate(text: &str) -> Option<f64> {
    let t = text.trim();
    let (forced, t) = match t.strip_prefix('=') {
        Some(rest) => (true, rest.trim()),
        None => (false, t),
    };
    if t.is_empty() {
        return None;
    }
    let (toks, chars) = lex(t)?;
    let has_digit = t.chars().any(|c| c.is_ascii_digit());
    let has_operation = toks.iter().any(|t| matches!(t, Tok::Op(_) | Tok::Open | Tok::Ident(..)));
    if !forced && !(has_digit && has_operation) {
        return None;
    }
    let mut p = Parser { toks, chars, pos: 0 };
    let v = p.expr()?;
    if p.pos != p.toks.len() || !v.is_finite() {
        return None;
    }
    Some(v)
}

/// Separadores del sistema (decimal y miles), p. ej. (',', '.') en español.
#[derive(Clone, Copy, Debug)]
pub struct Separators {
    pub decimal: char,
    pub thousands: char,
}

/// Texto del resultado: hasta 10 decimales sin ceros sobrantes, con separador de miles si se pide.
pub fn format(v: f64, sep: Separators, grouping: bool) -> String {
    let v = if v == 0.0 { 0.0 } else { v }; // sin "-0"
    let abs = v.abs();
    if abs != 0.0 && !(1e-6..1e15).contains(&abs) {
        let s = format!("{v:.6e}");
        let (mantissa, exp) = s.split_once('e').unwrap_or((&s, "0"));
        let mantissa = mantissa.trim_end_matches('0').trim_end_matches('.');
        return format!("{}e{exp}", mantissa.replace('.', &sep.decimal.to_string()));
    }
    let s = format!("{v:.10}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    let (int, frac) = s.split_once('.').unwrap_or((s, ""));
    let (sign, digits) = int.strip_prefix('-').map_or(("", int), |d| ("-", d));
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if grouping && i > 0 && (digits.len() - i) % 3 == 0 {
            grouped.push(sep.thousands);
        }
        grouped.push(c);
    }
    if frac.is_empty() { format!("{sign}{grouped}") } else { format!("{sign}{grouped}{}{frac}", sep.decimal) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(s: &str) -> f64 {
        evaluate(s).unwrap_or_else(|| panic!("no evaluó: {s}"))
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn precedence_and_parentheses() {
        assert_eq!(ev("15*3+2"), 47.0);
        assert_eq!(ev("2+3*4"), 14.0);
        assert_eq!(ev("(2+3)*4"), 20.0);
        assert_eq!(ev("2^3^2"), 512.0); // a la derecha
        assert_eq!(ev("-2^2"), -4.0);
        assert_eq!(ev("2^-1"), 0.5);
        assert_eq!(ev("2*-3"), -6.0);
        assert_eq!(ev("10/4"), 2.5);
        assert_eq!(ev("7 mod 3"), 1.0);
    }

    #[test]
    fn decimal_comma_and_point() {
        assert_eq!(ev("1,5+2"), 3.5);
        assert_eq!(ev("1.5+2"), 3.5);
        assert_eq!(ev("2,5e3*2"), 5000.0);
    }

    #[test]
    fn percent_factorial_and_symbols() {
        assert_eq!(ev("20% * 150"), 30.0);
        assert_eq!(ev("5!"), 120.0);
        assert_eq!(ev("6 × 7"), 42.0);
        assert_eq!(ev("3 x 4"), 12.0);
        assert_eq!(ev("9 ÷ 3"), 3.0);
    }

    #[test]
    fn functions_constants_and_implicit_multiplication() {
        assert!(close(ev("raiz(2)"), 2f64.sqrt()));
        assert!(close(ev("sqrt 16 + 1"), 5.0));
        assert!(close(ev("2pi"), 2.0 * std::f64::consts::PI));
        assert!(close(ev("3(4+1)"), 15.0));
        assert!(close(ev("sen(0)+cos(0)"), 1.0));
        assert!(close(ev("log(1000)"), 3.0));
        assert!(close(ev("=pi"), std::f64::consts::PI));
    }

    #[test]
    fn tolerant_while_typing() {
        assert_eq!(ev("(1+2"), 3.0);
    }

    #[test]
    fn not_a_calculation() {
        for s in ["", "2024", "pi", "notepad", "visual studio code", "1+", "*3", "2..3", "1/0", "exp", "excel 2016", "2 3", "10:30"] {
            assert_eq!(evaluate(s), None, "{s:?} no debería ser una cuenta");
        }
    }

    #[test]
    fn formatting() {
        let es = Separators { decimal: ',', thousands: '.' };
        let en = Separators { decimal: '.', thousands: ',' };
        assert_eq!(format(3.5, es, true), "3,5");
        assert_eq!(format(1234567.0, es, true), "1.234.567");
        assert_eq!(format(1234567.0, en, true), "1,234,567");
        assert_eq!(format(1234567.0, es, false), "1234567");
        assert_eq!(format(-1234.5, es, true), "-1.234,5");
        assert_eq!(format(0.1 + 0.2, es, true), "0,3");
        assert_eq!(format(1.0 / 3.0, en, false), "0.3333333333");
        assert_eq!(format(1e20, en, false), "1e20");
        assert_eq!(format(-0.0, en, false), "0");
    }
}
