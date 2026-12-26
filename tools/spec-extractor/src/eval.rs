//! Вычислитель константных выражений диалекта: рациональная арифметика
//! (никаких float), `shl/shr/or/and/div/mod`, `floor(...)`, ссылки на константы.
//! Всё, что не вычисляется (обращения к состоянию объекта, вызовы функций
//! движка), возвращает Err — вызывающий сохраняет сырой текст.

use crate::lex::{norm, tokenize, Tok};
use std::collections::BTreeMap;

/// Значение константы/выражения.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// Рациональное число num/den (den > 0, несократимая).
    Num(i128, i128),
    Bool(bool),
    Str(String),
}

impl Value {
    pub fn int(n: i128) -> Value {
        Value::Num(n, 1)
    }

    /// Целое значение, если дробь сводится к целому.
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Value::Num(n, 1) => i64::try_from(*n).ok(),
            _ => None,
        }
    }

    /// Точное десятичное представление дроби; если не завершается —
    /// вид "num/den".
    pub fn render(&self) -> String {
        match self {
            Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
            Value::Str(s) => s.clone(),
            Value::Num(n, 1) => format!("{n}"),
            Value::Num(n, d) => {
                let neg = *n < 0;
                let mut int = n.abs() / d;
                let mut rem = n.abs() % d;
                let mut frac = String::new();
                for _ in 0..12 {
                    if rem == 0 {
                        break;
                    }
                    rem *= 10;
                    frac.push(char::from(b'0' + (rem / d) as u8));
                    rem %= d;
                }
                if rem != 0 {
                    return format!("{n}/{d}");
                }
                if frac.is_empty() {
                    frac.push('0');
                }
                if neg {
                    int = -int;
                    if int == 0 {
                        return format!("-0.{frac}");
                    }
                }
                format!("{int}.{frac}")
            }
        }
    }
}

/// Таблицы имён: глобальные константы + локальный слой (ветка case).
pub struct Scope<'a> {
    pub consts: &'a BTreeMap<String, Value>,
    pub locals: &'a BTreeMap<String, Value>,
}

impl Scope<'_> {
    fn lookup(&self, name: &str) -> Option<&Value> {
        let key = name.to_ascii_lowercase();
        self.locals.get(&key).or_else(|| self.consts.get(&key))
    }
}

pub fn eval(toks: &[Tok], scope: &Scope) -> Result<Value, String> {
    let mut p = Ev {
        t: toks,
        i: 0,
        scope,
    };
    let v = p.rel_expr()?;
    if p.i != p.t.len() {
        return Err(format!("лишние токены с позиции {}", p.i));
    }
    Ok(v)
}

struct Ev<'a> {
    t: &'a [Tok],
    i: usize,
    scope: &'a Scope<'a>,
}

impl Ev<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }

    fn num2(v: Value) -> Result<(i128, i128), String> {
        match v {
            Value::Num(n, d) => Ok((n, d)),
            other => Err(format!("не число: {other:?}")),
        }
    }

    fn int2(v: Value) -> Result<i128, String> {
        match v {
            Value::Num(n, 1) => Ok(n),
            other => Err(format!("не целое: {other:?}")),
        }
    }

    /// Сравнение — самый низкий приоритет диалекта: в Pascal `and`/`or`
    /// связывают КРЕПЧЕ, поэтому в скриптах пишут `(a='x') and (b)`.
    /// Нужен для веток вида `if (objprop.sid='bagpiper') then`
    /// (unit.script:1124) и `if (score<>-1)`.
    fn rel_expr(&mut self) -> Result<Value, String> {
        let lhs = self.or_expr()?;
        let op = match self.peek() {
            Some(t) if t.is_sym("=") => "=",
            Some(t) if t.is_sym("<>") => "<>",
            Some(t) if t.is_sym("<=") => "<=",
            Some(t) if t.is_sym(">=") => ">=",
            Some(t) if t.is_sym("<") => "<",
            Some(t) if t.is_sym(">") => ">",
            _ => return Ok(lhs),
        };
        self.i += 1;
        let rhs = self.or_expr()?;
        // Ordering: строки — лексикографически, числа — перекрёстным
        // умножением (знаменатели положительны), Boolean — False < True.
        let ord = match (&lhs, &rhs) {
            (Value::Str(a), Value::Str(b)) => a.cmp(b),
            (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
            (Value::Num(an, ad), Value::Num(bn, bd)) => (an * bd).cmp(&(bn * ad)),
            _ => {
                return Err(format!(
                    "сравнение разнородных значений: {lhs:?} {op} {rhs:?}"
                ))
            }
        };
        Ok(Value::Bool(match op {
            "=" => ord.is_eq(),
            "<>" => ord.is_ne(),
            "<=" => ord.is_le(),
            ">=" => ord.is_ge(),
            "<" => ord.is_lt(),
            _ => ord.is_gt(),
        }))
    }

    fn or_expr(&mut self) -> Result<Value, String> {
        let mut acc = self.shift_expr()?;
        loop {
            let op = match self.peek() {
                Some(t) if t.is_kw("or") => "or",
                Some(t) if t.is_kw("and") => "and",
                Some(t) if t.is_kw("xor") => "xor",
                _ => break,
            };
            self.i += 1;
            let rhs = self.shift_expr()?;
            // Диалект использует or/and/xor и как битовые (маски), и как
            // логические (`if (commonrus) and (bmercenary)`): пара Bool —
            // логическая операция, пара целых — битовая.
            acc = match (acc, rhs) {
                (Value::Bool(a), Value::Bool(b)) => Value::Bool(match op {
                    "or" => a || b,
                    "and" => a && b,
                    _ => a ^ b,
                }),
                (a, b) => {
                    let (a, b) = (Self::int2(a)?, Self::int2(b)?);
                    Value::int(match op {
                        "or" => a | b,
                        "and" => a & b,
                        _ => a ^ b,
                    })
                }
            };
        }
        Ok(acc)
    }

    fn shift_expr(&mut self) -> Result<Value, String> {
        let mut acc = self.add_expr()?;
        loop {
            let left = match self.peek() {
                Some(t) if t.is_kw("shl") => true,
                Some(t) if t.is_kw("shr") => false,
                _ => break,
            };
            self.i += 1;
            let rhs = self.add_expr()?;
            let (a, b) = (Self::int2(acc)?, Self::int2(rhs)?);
            if !(0..=100).contains(&b) {
                return Err(format!("сдвиг на {b}"));
            }
            acc = Value::int(if left { a << b } else { a >> b });
        }
        Ok(acc)
    }

    fn add_expr(&mut self) -> Result<Value, String> {
        let mut acc = self.mul_expr()?;
        loop {
            let plus = match self.peek() {
                Some(t) if t.is_sym("+") => true,
                Some(t) if t.is_sym("-") => false,
                _ => break,
            };
            self.i += 1;
            let rhs = self.mul_expr()?;
            // Конкатенация строк: `csid+'cen'` — так собираются sid зданий
            // (unit.script:2370 и далее).
            if let (Value::Str(a), Value::Str(b)) = (&acc, &rhs) {
                if !plus {
                    return Err("вычитание строк".into());
                }
                acc = Value::Str(format!("{a}{b}"));
                continue;
            }
            let (an, ad) = Self::num2(acc)?;
            let (bn, bd) = Self::num2(rhs)?;
            let n = if plus {
                an * bd + bn * ad
            } else {
                an * bd - bn * ad
            };
            let (n, d) = norm(n, ad * bd);
            acc = Value::Num(n, d);
        }
        Ok(acc)
    }

    fn mul_expr(&mut self) -> Result<Value, String> {
        let mut acc = self.unary()?;
        loop {
            let op = match self.peek() {
                Some(t) if t.is_sym("*") => "*",
                Some(t) if t.is_sym("/") => "/",
                Some(t) if t.is_kw("div") => "div",
                Some(t) if t.is_kw("mod") => "mod",
                _ => break,
            };
            self.i += 1;
            let rhs = self.unary()?;
            match op {
                "*" => {
                    let (an, ad) = Self::num2(acc)?;
                    let (bn, bd) = Self::num2(rhs)?;
                    let (n, d) = norm(an * bn, ad * bd);
                    acc = Value::Num(n, d);
                }
                "/" => {
                    let (an, ad) = Self::num2(acc)?;
                    let (bn, bd) = Self::num2(rhs)?;
                    if bn == 0 {
                        return Err("деление на ноль".into());
                    }
                    let (n, d) = norm(an * bd, ad * bn);
                    acc = Value::Num(n, d);
                }
                "div" => {
                    let (a, b) = (Self::int2(acc)?, Self::int2(rhs)?);
                    if b == 0 {
                        return Err("div на ноль".into());
                    }
                    acc = Value::int(a / b);
                }
                _ => {
                    let (a, b) = (Self::int2(acc)?, Self::int2(rhs)?);
                    if b == 0 {
                        return Err("mod на ноль".into());
                    }
                    acc = Value::int(a % b);
                }
            }
        }
        Ok(acc)
    }

    fn unary(&mut self) -> Result<Value, String> {
        match self.peek() {
            Some(t) if t.is_sym("-") => {
                self.i += 1;
                let (n, d) = Self::num2(self.unary()?)?;
                Ok(Value::Num(-n, d))
            }
            Some(t) if t.is_sym("+") => {
                self.i += 1;
                self.unary()
            }
            Some(t) if t.is_kw("not") => {
                self.i += 1;
                match self.unary()? {
                    Value::Bool(b) => Ok(Value::Bool(!b)),
                    other => Err(format!("not от не-Boolean: {other:?}")),
                }
            }
            _ => self.atom(),
        }
    }

    fn atom(&mut self) -> Result<Value, String> {
        let tok = self.peek().ok_or("пустое выражение")?.clone();
        match tok {
            Tok::Num(n, d) => {
                self.i += 1;
                Ok(Value::Num(n, d))
            }
            Tok::Str(s) => {
                self.i += 1;
                Ok(Value::Str(s))
            }
            Tok::Sym("(") => {
                self.i += 1;
                let v = self.rel_expr()?;
                match self.peek() {
                    Some(t) if t.is_sym(")") => {
                        self.i += 1;
                        Ok(v)
                    }
                    _ => Err("ожидалась ')'".into()),
                }
            }
            Tok::Ident(ref name) => {
                let name = name.clone();
                self.i += 1;
                if tok.is_kw("true") {
                    return Ok(Value::Bool(true));
                }
                if tok.is_kw("false") {
                    return Ok(Value::Bool(false));
                }
                // floor(expr) / trunc(expr)
                let is_call = matches!(self.peek(), Some(t) if t.is_sym("("));
                if is_call {
                    if tok.is_kw("floor") || tok.is_kw("trunc") {
                        self.i += 1; // '('
                        let v = self.rel_expr()?;
                        match self.peek() {
                            Some(t) if t.is_sym(")") => self.i += 1,
                            _ => return Err("ожидалась ')' после floor".into()),
                        }
                        let (n, d) = Self::num2(v)?;
                        return Ok(Value::int(n.div_euclid(d)));
                    }
                    return Err(format!("вызов функции {name}(...) не вычисляется"));
                }
                // Ссылка на поле объекта (`objprop.sid`): вычисляется только
                // если вызывающий положил путь целиком в таблицу имён —
                // так исполнителю юнитов известен `objprop.sid` ветки
                // (unit.script:605-606). Остальное — состояние движка, Err.
                if matches!(self.peek(), Some(t) if t.is_sym(".")) {
                    let mut path = name.to_ascii_lowercase();
                    loop {
                        if matches!(self.peek(), Some(t) if t.is_sym(".")) {
                            let Some(Tok::Ident(seg)) = self.t.get(self.i + 1) else {
                                break;
                            };
                            path.push('.');
                            path.push_str(&seg.to_ascii_lowercase());
                            self.i += 2;
                            continue;
                        }
                        // Индекс в пути: `objprop.weapon[0].attmask`. Ключ
                        // собирается ровно так же, как его собирает `assign`
                        // (`weapon[0].attmask`), иначе самоссылку в правой
                        // части `X := X or (…)` было бы не найти.
                        if matches!(self.peek(), Some(t) if t.is_sym("[")) {
                            self.i += 1;
                            let start = self.i;
                            let mut depth = 0i32;
                            while let Some(t) = self.peek() {
                                if depth == 0 && t.is_sym("]") {
                                    break;
                                }
                                if t.is_sym("[") || t.is_sym("(") {
                                    depth += 1;
                                } else if t.is_sym("]") || t.is_sym(")") {
                                    depth -= 1;
                                }
                                self.i += 1;
                            }
                            let idx_toks = self.t[start..self.i].to_vec();
                            if !matches!(self.peek(), Some(t) if t.is_sym("]")) {
                                return Err(format!("незакрытый индекс в пути {path}"));
                            }
                            self.i += 1;
                            let idx = eval(&idx_toks, self.scope)
                                .ok()
                                .and_then(|v| v.as_int())
                                .ok_or_else(|| format!("индекс в пути {path} не вычислен"))?;
                            path.push_str(&format!("[{idx}]"));
                            continue;
                        }
                        break;
                    }
                    // вызов после пути — точно не константа
                    if matches!(self.peek(), Some(t) if t.is_sym("(")) {
                        return Err(format!("обращение к полю {path}… не вычисляется"));
                    }
                    return self
                        .scope
                        .lookup(&path)
                        .cloned()
                        .ok_or(format!("обращение к полю {path} не вычисляется"));
                }
                self.scope
                    .lookup(&name)
                    .cloned()
                    .ok_or(format!("неизвестное имя {name}"))
            }
            other => Err(format!("неожиданный токен {other:?}")),
        }
    }
}

/// Разбирает первую секцию `dmscript.global` (константы: `имя = выражение;`).
/// Несколько проходов — константы могут ссылаться друг на друга.
pub fn parse_global_consts(src: &str) -> BTreeMap<String, Value> {
    let toks = tokenize(src);
    // границы первой section.begin .. section.end
    let mut defs: Vec<(String, Vec<Tok>)> = Vec::new();
    let mut i = 0;
    let mut in_section = false;
    while i < toks.len() {
        if toks[i].is_kw("section")
            && toks.get(i + 1).is_some_and(|t| t.is_sym("."))
            && toks.get(i + 2).is_some()
        {
            if toks[i + 2].is_kw("begin") && !in_section {
                in_section = true;
                i += 3;
                continue;
            }
            if toks[i + 2].is_kw("end") && in_section {
                break; // только первая секция — дальше регистры, не константы
            }
        }
        if in_section {
            if let (Tok::Ident(name), Some(eq)) = (&toks[i], toks.get(i + 1)) {
                if eq.is_sym("=") {
                    let start = i + 2;
                    let mut j = start;
                    while j < toks.len() && !toks[j].is_sym(";") {
                        j += 1;
                    }
                    defs.push((name.to_ascii_lowercase(), toks[start..j].to_vec()));
                    i = j + 1;
                    continue;
                }
            }
        }
        i += 1;
    }

    let mut table: BTreeMap<String, Value> = BTreeMap::new();
    let locals = BTreeMap::new();
    // до 4 проходов достаточно: в файле ссылки только назад и на 1-2 уровня вперёд
    for _ in 0..4 {
        let mut progress = false;
        for (name, body) in &defs {
            if table.contains_key(name) {
                continue;
            }
            let scope = Scope {
                consts: &table,
                locals: &locals,
            };
            if let Ok(v) = eval(body, &scope) {
                table.insert(name.clone(), v);
                progress = true;
            }
        }
        if !progress {
            break;
        }
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(src: &str, consts: &BTreeMap<String, Value>) -> Result<Value, String> {
        let locals = BTreeMap::new();
        eval(
            &tokenize(src),
            &Scope {
                consts,
                locals: &locals,
            },
        )
    }

    #[test]
    fn arithmetic_and_rationals() {
        let c = BTreeMap::new();
        assert_eq!(ev("5*32", &c).unwrap(), Value::int(160));
        assert_eq!(ev("200+30", &c).unwrap(), Value::int(230));
        assert_eq!(ev("1 shl 4", &c).unwrap(), Value::int(16));
        assert_eq!(ev("(1 shl 1) or (1 shl 3)", &c).unwrap(), Value::int(10));
        assert_eq!(ev("5.5*32", &c).unwrap(), Value::int(176));
        assert_eq!(ev("floor(30*1.5)", &c).unwrap(), Value::int(45));
        assert_eq!(ev("-1", &c).unwrap(), Value::int(-1));
        assert_eq!(ev("1.25", &c).unwrap().render(), "1.25");
    }

    /// Строковая конкатенация (метки веток зданий: `csid+'cen'`) и
    /// логические or/and/not поверх Boolean.
    #[test]
    fn strings_and_booleans() {
        let mut c = BTreeMap::new();
        c.insert("csid".into(), Value::Str("pol".into()));
        c.insert("commonrus".into(), Value::Bool(false));
        assert_eq!(ev("csid+'cen'", &c).unwrap(), Value::Str("polcen".into()));
        assert_eq!(ev("not commonrus", &c).unwrap(), Value::Bool(true));
        assert_eq!(
            ev("commonrus or (not commonrus)", &c).unwrap(),
            Value::Bool(true)
        );
        assert_eq!(
            ev("commonrus and (not commonrus)", &c).unwrap(),
            Value::Bool(false)
        );
        // битовые or/and на целых не сломались
        assert_eq!(ev("(1 shl 1) or (1 shl 3)", &c).unwrap(), Value::int(10));
    }

    /// Сравнения — приоритет ниже `and`/`or`, как в Pascal: `(a='x') and b`.
    #[test]
    fn relational_operators() {
        let mut c = BTreeMap::new();
        c.insert("objprop.sid".into(), Value::Str("bagpiper".into()));
        c.insert("bmercenary".into(), Value::Bool(true));
        assert_eq!(ev("objprop.sid='bagpiper'", &c).unwrap(), Value::Bool(true));
        assert_eq!(ev("objprop.sid='drummer'", &c).unwrap(), Value::Bool(false));
        assert_eq!(ev("objprop.sid<>'drummer'", &c).unwrap(), Value::Bool(true));
        assert_eq!(
            ev("(objprop.sid='bagpiper') and (bmercenary)", &c).unwrap(),
            Value::Bool(true)
        );
        assert_eq!(ev("5<>-1", &c).unwrap(), Value::Bool(true));
        assert_eq!(ev("1.5>1", &c).unwrap(), Value::Bool(true));
        assert_eq!(ev("3<=3", &c).unwrap(), Value::Bool(true));
        // разнородные операнды сравнивать нечем
        assert!(ev("5='x'", &c).is_err());
    }

    /// Путь `objprop.sid` вычисляется, только если вызывающий его объявил;
    /// прочие поля движка остаются невычислимыми.
    #[test]
    fn dotted_path_lookup() {
        let mut c = BTreeMap::new();
        c.insert("objprop.sid".into(), Value::Str("pikemanpol".into()));
        assert_eq!(
            ev("objprop.sid", &c).unwrap(),
            Value::Str("pikemanpol".into())
        );
        assert!(ev("objprop.vision", &c).is_err());
        // Путь с индексом собирается в тот же ключ, что и слева от `:=`
        // (`assign`), — на этом держится накопление `attmask`
        // (unit.script:944-945).
        assert!(ev("objprop.weapon[0].attmask", &c).is_err());
        c.insert("objprop.weapon[0].attmask".into(), Value::int(2));
        assert_eq!(
            ev("objprop.weapon[0].attmask or (1 shl 6)", &c).unwrap(),
            Value::int(66)
        );
        // Индекс, который не вычисляется (переменная цикла), — по-прежнему Err.
        assert!(ev("objprop.weapon[i].attmask", &c).is_err());
    }

    #[test]
    fn unresolvable_gives_err() {
        let c = BTreeMap::new();
        assert!(ev("objprop.weapon", &c).is_err());
        assert!(ev("_misc_PixelsToTiles(32)", &c).is_err());
        assert!(ev("gc_unknown_const", &c).is_err());
    }

    #[test]
    fn global_consts_first_section_only() {
        let src = "// constants\nsection.begin\n  gc_a = 2;\n  gc_b = gc_a*3; // ссылка\n  gc_s = 'text';\n  gc_f = 0.5*gc_a;\nsection.end\nsection.begin\n  reg = Integer\nsection.end\n";
        let t = parse_global_consts(src);
        assert_eq!(t.get("gc_a"), Some(&Value::int(2)));
        assert_eq!(t.get("gc_b"), Some(&Value::int(6)));
        assert_eq!(t.get("gc_s"), Some(&Value::Str("text".into())));
        assert_eq!(t.get("gc_f"), Some(&Value::int(1)));
        assert!(!t.contains_key("reg"));
    }
}
