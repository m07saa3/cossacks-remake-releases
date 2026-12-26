//! Токенизатор Pascal-подобного диалекта скриптов Cossacks 3.
//! Комментарии `{...}`, `//...` и `(*...*)` выбрасываются на этом уровне
//! (в т.ч. вида `210, {7}6, 40` посреди аргументов).

/// Токен. Числа храним рационально (num/den, den>0) — float в проекте запрещён.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tok {
    Ident(String),
    Num(i128, i128),
    Str(String),
    Sym(&'static str),
}

impl Tok {
    /// Ключевое слово? (Pascal регистронезависим.)
    pub fn is_kw(&self, kw: &str) -> bool {
        matches!(self, Tok::Ident(s) if s.eq_ignore_ascii_case(kw))
    }

    pub fn is_sym(&self, sym: &str) -> bool {
        matches!(self, Tok::Sym(s) if *s == sym)
    }

    /// Текст токена для восстановления «сырых» выражений.
    pub fn text(&self) -> String {
        match self {
            Tok::Ident(s) => s.clone(),
            Tok::Num(n, d) => {
                if *d == 1 {
                    format!("{n}")
                } else {
                    format!("{n}/{d}")
                }
            }
            Tok::Str(s) => format!("'{s}'"),
            Tok::Sym(s) => (*s).to_string(),
        }
    }
}

fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a.abs().max(1)
}

/// Нормализованная дробь.
pub fn norm(num: i128, den: i128) -> (i128, i128) {
    let (num, den) = if den < 0 { (-num, -den) } else { (num, den) };
    let g = gcd(num, den);
    (num / g, den / g)
}

/// Разбирает исходник в поток токенов, молча пропуская незнакомые символы
/// (мусор от lossy-декодирования CP1251 живёт только в комментариях).
pub fn tokenize(src: &str) -> Vec<Tok> {
    let ch: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < ch.len() {
        let c = ch[i];
        // пробелы
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        // комментарии
        if c == '{' {
            while i < ch.len() && ch[i] != '}' {
                i += 1;
            }
            i += 1; // '}'
            continue;
        }
        if c == '/' && ch.get(i + 1) == Some(&'/') {
            while i < ch.len() && ch[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '(' && ch.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < ch.len() && !(ch[i] == '*' && ch[i + 1] == ')') {
                i += 1;
            }
            i = (i + 2).min(ch.len());
            continue;
        }
        // строки: 'abc', удвоенная '' — экранированная кавычка
        if c == '\'' {
            i += 1;
            let mut s = String::new();
            while i < ch.len() {
                if ch[i] == '\'' {
                    if ch.get(i + 1) == Some(&'\'') {
                        s.push('\'');
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                s.push(ch[i]);
                i += 1;
            }
            out.push(Tok::Str(s));
            continue;
        }
        // идентификаторы
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < ch.len() && (ch[i].is_ascii_alphanumeric() || ch[i] == '_') {
                i += 1;
            }
            out.push(Tok::Ident(ch[start..i].iter().collect()));
            continue;
        }
        // числа: 123 или 123.45 (десятичная точка -> дробь)
        if c.is_ascii_digit() {
            let mut num: i128 = 0;
            while i < ch.len() && ch[i].is_ascii_digit() {
                num = num * 10 + (ch[i] as i128 - '0' as i128);
                i += 1;
            }
            // точка перед цифрой — дробная часть; ".." и ".ident" не трогаем
            if ch.get(i) == Some(&'.') && ch.get(i + 1).is_some_and(|d| d.is_ascii_digit()) {
                i += 1;
                let mut den: i128 = 1;
                while i < ch.len() && ch[i].is_ascii_digit() {
                    num = num * 10 + (ch[i] as i128 - '0' as i128);
                    den *= 10;
                    i += 1;
                }
                let (n, d) = norm(num, den);
                out.push(Tok::Num(n, d));
            } else {
                out.push(Tok::Num(num, 1));
            }
            continue;
        }
        // символы (сначала двухсимвольные)
        let two: Option<&'static str> = match (c, ch.get(i + 1)) {
            (':', Some('=')) => Some(":="),
            ('<', Some('=')) => Some("<="),
            ('>', Some('=')) => Some(">="),
            ('<', Some('>')) => Some("<>"),
            _ => None,
        };
        if let Some(sym) = two {
            out.push(Tok::Sym(sym));
            i += 2;
            continue;
        }
        let one: Option<&'static str> = match c {
            ':' => Some(":"),
            ';' => Some(";"),
            ',' => Some(","),
            '.' => Some("."),
            '(' => Some("("),
            ')' => Some(")"),
            '[' => Some("["),
            ']' => Some("]"),
            '+' => Some("+"),
            '-' => Some("-"),
            '*' => Some("*"),
            '/' => Some("/"),
            '=' => Some("="),
            '<' => Some("<"),
            '>' => Some(">"),
            _ => None,
        };
        if let Some(sym) = one {
            out.push(Tok::Sym(sym));
        }
        i += 1;
    }
    out
}

/// Восстанавливает читабельный текст из токенов (для extra_named и пометок).
pub fn toks_text(toks: &[Tok]) -> String {
    let mut s = String::new();
    for (i, t) in toks.iter().enumerate() {
        let text = t.text();
        if i > 0 {
            let prev = toks[i - 1].text();
            let no_before = matches!(text.as_str(), ")" | "]" | "," | ";" | "." | "[");
            let no_after = matches!(prev.as_str(), "(" | "[" | ".");
            // '(' сразу после идентификатора — вызов функции, без пробела
            let call_paren = text == "(" && matches!(toks[i - 1], Tok::Ident(_));
            if !no_before && !no_after && !call_paren {
                s.push(' ');
            }
        }
        s.push_str(&text);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_comments_incl_inline_brace() {
        let toks = tokenize("SetObjBaseProtection(objbase, 3, 2, 4, 210, {7}6, 40); // хвост");
        let nums: Vec<i128> = toks
            .iter()
            .filter_map(|t| match t {
                Tok::Num(n, 1) => Some(*n),
                _ => None,
            })
            .collect();
        assert_eq!(nums, vec![3, 2, 4, 210, 6, 40]);
    }

    #[test]
    fn decimal_becomes_fraction() {
        let toks = tokenize("x := 1.25;");
        assert!(toks.contains(&Tok::Num(5, 4)));
    }

    #[test]
    fn string_with_escaped_quote() {
        let toks = tokenize("s := 'it''s';");
        assert!(toks.contains(&Tok::Str("it's".into())));
    }

    #[test]
    fn assign_symbol_vs_colon() {
        let toks = tokenize("'a' : begin x := 1; end;");
        assert!(toks.iter().any(|t| t.is_sym(":")));
        assert!(toks.iter().any(|t| t.is_sym(":=")));
    }
}
