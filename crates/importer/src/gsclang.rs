//! Мини-интерпретатор подмножества скриптового языка GSC (Pascal-подобного),
//! достаточного для двух секций `lib\country.script`:
//! - секция членов наций в `_country_Init` (вызовы `_country_AddMember`);
//! - дерево апгрейдов: `_country_Init` + `_country_InitUnitsUpgrades`
//!   (вызовы `_country_AddUpgrade`, `_country_AddUpgradeWithAccessControl`,
//!   `_country_AddPrivateUpgrade`).
//!
//! Поддержано: `var`/`const`/`type`-объявления, присваивания (в т.ч. в
//! элемент массива), `if`, `case`, `for ... to ... do`, блоки `begin..end`,
//! объявление и вызов процедур (включая вложенные и параметры `var` с
//! обратной записью), строковая конкатенация и целая арифметика.
//!
//! Чего интерпретатор НЕ делает и делать не должен:
//! - вещественные литералы разбираются, но значения не считаются (`Unknown`):
//!   ни одно нужное нам решение от них не зависит;
//! - обращения к полям движка (`country.upgrade[i].bindividual`) читаются как
//!   `Unknown`, а записи в них отбрасываются — это состояние движка, не наше;
//! - неизвестная функция в выражении даёт `Unknown`, условие с `Unknown`
//!   считается ложным и попадает в `notes`.
//!
//! Эмулируются ровно два внешних вызова, без которых нация не выбирается:
//! `_country_GetIDBySID` (sid → cid) и `_country_IDToBoolean`
//! (cid → 24 булевых флага), плюс `IntToStr` — им собираются sid апгрейдов.

use std::collections::BTreeMap;

use anyhow::{bail, Result};

use crate::editor::COUNTRY_SIDS;

/// Значение переменной интерпретатора.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Str(String),
    /// Массив: разреженный, индексы — как в скрипте.
    Arr(BTreeMap<i64, Value>),
    /// Неизвестное (необъявленная переменная, вызов функции, чужой тип).
    Unknown,
}

/// Зафиксированный вызов `_country_AddMember` с категорией палитры редактора.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberCall {
    pub sid: String,
    /// Индекс категории `gc_country_editorplace_category_*` (0..6).
    pub category: i64,
    pub priority: i64,
    /// Аргумент 6 — `airole` (`gc_ai_unit_*`, dmscript.global:341-398): роль
    /// объекта для ИИ. СВОЙСТВО ПАРЫ (нация, sid): одному sid в разных нациях
    /// отвечает разная роль (`pikemantur` — `infantry17` у Турции,
    /// `uniq_inf17` у Алжира, `country.script:2670/2675`). `None`, если
    /// аргумент не вычислился (константа `gc_ai_unit_*` не задана в окружении).
    pub airole: Option<i64>,
}

/// Зафиксированный вызов конструктора апгрейда.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpgradeCall {
    /// Разрешённый sid (`ausaca.12`, `ausbar.pikeman.1.3`, ...).
    pub sid: String,
    /// Поле `level` (у `_country_AddPrivateUpgrade` его нет).
    pub level: Option<i64>,
    /// Вызов был `_country_AddPrivateUpgrade` (регистрация в приватном списке).
    pub private: bool,
    /// Строка объявления в country.script (1-based).
    pub line: u32,
}

/// `gc_upgrade_maxarrparam2count` (dmscript.global:789) — сколько sid целей
/// влезает в один апгрейд.
pub const MAX_SARRPARAM2: usize = 20;
/// `gc_country_maxaccesscontrolreqs` (dmscript.global:711).
pub const MAX_REQS: usize = 8;

/// Запись `gCountry[cid].upgrade[i]` (`TCountryUpgrade`,
/// dmscript.global:1828-1853) — то, что собрал `_country_SetUpgrade`
/// (country.script:619-650) и доправили `_country_ModifyUpgrade`,
/// `_country_AddUpgradeSArrParam2MemberIfExists` и присваивания
/// `bindividual := True`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpgradeRecord {
    /// Полный sid (`country.upgrade[i].id`).
    pub sid: String,
    /// Панель-владелец: префикс sid до первой точки (country.script:661-667).
    pub place: String,
    pub level: i64,
    pub tooltiptype: i64,
    /// `gc_upg_type_*` (dmscript.global:737-764).
    pub itype: i64,
    pub value: i64,
    pub enabled: bool,
    /// `time` в КАДРАХ, как в вызове (в записи оригинала он уже секунды:
    /// `_misc_FramesToTime`, country.script:632).
    pub time_frames: i64,
    pub x: i64,
    pub y: i64,
    /// `price[gc_resource_type_*]` без слота `none`: food, wood, stone, gold,
    /// iron, coal (country.script:626-631).
    pub price: [i64; 6],
    /// `bindividual` (country.script:3872 и соседние).
    pub individual: bool,
    /// `iarrparam1[0..2]` — `gc_obj_weapon_kind_*` (dmscript.global:279-288).
    pub weapon_kinds: [i64; 3],
    /// `sarrparam2[0..19]` — sid целей; у `priceperc` слоты 13..18 держат
    /// проценты по ресурсам (country.script:3513). Пустые слоты сохранены:
    /// позиция значима.
    pub targets: Vec<String>,
    /// `accesscontrol[..].req[0..7]` — требования (country.script:702-709).
    pub reqs: Vec<String>,
    /// Строка последнего конструктора в country.script (1-based).
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Str(String),
    Int(i64),
    /// Вещественный литерал: текст сохранён, значение не вычисляется.
    Real(String),
    Sym(&'static str),
}

/// Аргумент вызова: значение плюс имя переменной, если аргумент — она сама
/// (нужно для параметров `var` и для `_country_IDToBoolean`).
#[derive(Debug, Clone)]
struct Arg {
    value: Value,
    lvalue: Option<String>,
}

#[derive(Debug, Clone)]
struct Param {
    name: String,
    by_ref: bool,
}

#[derive(Debug, Clone)]
struct Proc {
    params: Vec<Param>,
    start: usize,
    end: usize,
}

const MAX_DEPTH: usize = 24;
const MAX_STEPS: u64 = 40_000_000;
const MAX_LOOP: i64 = 100_000;

fn lex(src: &str) -> Result<(Vec<Tok>, Vec<u32>)> {
    let b: Vec<char> = src.chars().collect();
    // Начала строк — для перевода позиции токена в номер строки.
    let mut line_starts = vec![0usize];
    for (i, c) in b.iter().enumerate() {
        if *c == '\n' {
            line_starts.push(i + 1);
        }
    }
    let line_of = |i: usize| -> u32 { line_starts.partition_point(|&s| s <= i) as u32 };

    let mut out = Vec::new();
    let mut lines = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let start = i;
        match c {
            c if c.is_whitespace() => {
                i += 1;
                continue;
            }
            '/' if b.get(i + 1) == Some(&'/') => {
                while i < b.len() && b[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            '{' => {
                while i < b.len() && b[i] != '}' {
                    i += 1;
                }
                i += 1;
                continue;
            }
            '\'' => {
                let mut s = String::new();
                i += 1;
                loop {
                    match b.get(i) {
                        Some('\'') if b.get(i + 1) == Some(&'\'') => {
                            s.push('\'');
                            i += 2;
                        }
                        Some('\'') => {
                            i += 1;
                            break;
                        }
                        Some(&ch) => {
                            s.push(ch);
                            i += 1;
                        }
                        None => bail!("незакрытая строка в скрипте"),
                    }
                }
                out.push(Tok::Str(s));
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == '_' || b[i] == '.') {
                    i += 1;
                }
                let ident: String = b[start..i].iter().collect();
                out.push(Tok::Ident(ident.to_ascii_lowercase()));
            }
            c if c.is_ascii_digit() => {
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                let is_real = b.get(i) == Some(&'.')
                    && b.get(i + 1).map(|c| c.is_ascii_digit()).unwrap_or(false);
                if is_real {
                    i += 1;
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                    out.push(Tok::Real(b[start..i].iter().collect()));
                } else {
                    let n: String = b[start..i].iter().collect();
                    out.push(Tok::Int(n.parse()?));
                }
            }
            ':' if b.get(i + 1) == Some(&'=') => {
                out.push(Tok::Sym(":="));
                i += 2;
            }
            '<' if b.get(i + 1) == Some(&'>') => {
                out.push(Tok::Sym("<>"));
                i += 2;
            }
            '<' if b.get(i + 1) == Some(&'=') => {
                out.push(Tok::Sym("<="));
                i += 2;
            }
            '>' if b.get(i + 1) == Some(&'=') => {
                out.push(Tok::Sym(">="));
                i += 2;
            }
            '.' if b.get(i + 1) == Some(&'.') => {
                out.push(Tok::Sym(".."));
                i += 2;
            }
            '(' | ')' | ',' | ';' | ':' | '+' | '-' | '*' | '=' | '<' | '>' | '[' | ']' | '.' => {
                out.push(Tok::Sym(match c {
                    '(' => "(",
                    ')' => ")",
                    ',' => ",",
                    ';' => ";",
                    ':' => ":",
                    '+' => "+",
                    '-' => "-",
                    '*' => "*",
                    '=' => "=",
                    '<' => "<",
                    '>' => ">",
                    '[' => "[",
                    ']' => "]",
                    _ => ".",
                }));
                i += 1;
            }
            other => bail!("неожиданный символ {other:?} в скрипте"),
        }
        lines.push(line_of(start));
    }
    Ok((out, lines))
}

/// Интерпретатор одного прогона (окружение конкретной нации).
pub struct Interp {
    toks: Vec<Tok>,
    tlines: Vec<u32>,
    pos: usize,
    /// Базовая область видимости (пресеты окружения и глобалы скрипта).
    pub env: BTreeMap<String, Value>,
    /// Кадры вызовов; поиск имени идёт сверху вниз, затем в `env`.
    frames: Vec<BTreeMap<String, Value>>,
    procs: BTreeMap<String, Proc>,
    pub members: Vec<MemberCall>,
    /// sid ВСЕХ `_country_AddMember` в порядке вызова — ростер нации для
    /// `_country_IsCountryMember` (country.script:341-352). Отличается от
    /// [`Interp::members`] тем, что держит и записи с категорией `none`.
    pub member_sids: Vec<String>,
    pub upgrades: Vec<UpgradeCall>,
    /// `gCountry[cid].upgrade[0..]` — таблица апгрейдов нации, индекс = слот
    /// оригинала (`_country_GetUpgradeIndexByUpgradeID`, country.script:376-401).
    pub upgrade_table: Vec<UpgradeRecord>,
    /// sid → слот в [`Interp::upgrade_table`].
    upgrade_slots: BTreeMap<String, usize>,
    /// `gCountry[cid].upgradelinks[i][0..1]` (country.script:717-718).
    pub upgrade_links: Vec<[String; 2]>,
    /// `gCountry[cid].upgradeprivate[..]` (country.script:751).
    pub upgrade_private: Vec<String>,
    /// Сколько вызовов конструкторов апгрейдов не удалось разрешить.
    pub unresolved_upgrades: usize,
    /// Констатации пропусков (неразобранные sid и т.п.) — для диагностики.
    pub notes: Vec<String>,
    depth: usize,
    steps: u64,
}

impl Interp {
    pub fn new(src: &str, env: BTreeMap<String, Value>) -> Result<Self> {
        let (toks, tlines) = lex(src)?;
        Ok(Interp {
            toks,
            tlines,
            pos: 0,
            env,
            frames: Vec::new(),
            procs: BTreeMap::new(),
            members: Vec::new(),
            member_sids: Vec::new(),
            upgrades: Vec::new(),
            upgrade_table: Vec::new(),
            upgrade_slots: BTreeMap::new(),
            upgrade_links: Vec::new(),
            upgrade_private: Vec::new(),
            unresolved_upgrades: 0,
            notes: Vec::new(),
            depth: 0,
            steps: 0,
        })
    }

    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn next_tok(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn line(&self) -> u32 {
        self.tlines
            .get(self.pos.min(self.tlines.len().saturating_sub(1)))
            .copied()
            .unwrap_or(0)
    }

    fn eat_sym(&mut self, s: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Sym(x)) if *x == s) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect_sym(&mut self, s: &str) -> Result<()> {
        if self.eat_sym(s) {
            Ok(())
        } else {
            bail!(
                "строка {}: ожидался {s:?}, найден {:?}",
                self.line(),
                self.peek()
            )
        }
    }

    fn is_ident(&self, kw: &str) -> bool {
        matches!(self.peek(), Some(Tok::Ident(x)) if x == kw)
    }

    fn eat_ident(&mut self, kw: &str) -> bool {
        if self.is_ident(kw) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect_kw(&mut self, kw: &str) -> Result<()> {
        if self.eat_ident(kw) {
            Ok(())
        } else {
            bail!(
                "строка {}: ожидалось {kw:?}, найден {:?}",
                self.line(),
                self.peek()
            )
        }
    }

    fn note(&mut self, text: String) {
        if self.notes.len() < 10_000 {
            self.notes.push(text);
        }
    }

    // ---- области видимости ------------------------------------------------

    fn get(&self, name: &str) -> Value {
        for f in self.frames.iter().rev() {
            if let Some(v) = f.get(name) {
                return v.clone();
            }
        }
        self.env.get(name).cloned().unwrap_or(Value::Unknown)
    }

    fn known(&self, name: &str) -> bool {
        for f in self.frames.iter().rev() {
            if f.contains_key(name) {
                return true;
            }
        }
        self.env.contains_key(name)
    }

    /// Присваивание: пишем в ближайшую область, где имя объявлено, иначе — в базовую.
    fn set(&mut self, name: &str, v: Value) {
        for f in self.frames.iter_mut().rev() {
            if f.contains_key(name) {
                f.insert(name.to_string(), v);
                return;
            }
        }
        self.env.insert(name.to_string(), v);
    }

    /// Объявление: всегда в текущую область.
    fn declare(&mut self, name: &str, v: Value) {
        match self.frames.last_mut() {
            Some(f) => {
                f.insert(name.to_string(), v);
            }
            None => {
                self.env.insert(name.to_string(), v);
            }
        }
    }

    fn declared_here(&self, name: &str) -> bool {
        match self.frames.last() {
            Some(f) => f.contains_key(name),
            None => self.env.contains_key(name),
        }
    }

    /// Поля записи `name.<...>`, видимые сейчас (для копирования аргумента-записи).
    fn prefix_bindings(&self, name: &str) -> Vec<(String, Value)> {
        let pref = format!("{name}.");
        let mut out: BTreeMap<String, Value> = BTreeMap::new();
        let scopes = std::iter::once(&self.env).chain(self.frames.iter());
        for scope in scopes {
            for (k, v) in scope {
                if let Some(sub) = k.strip_prefix(&pref) {
                    out.insert(sub.to_string(), v.clone());
                }
            }
        }
        out.into_iter().collect()
    }

    fn step(&mut self) -> Result<()> {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            bail!("превышен лимит шагов интерпретатора");
        }
        Ok(())
    }

    // ---- операторы ---------------------------------------------------------

    /// Исполнение последовательности операторов до конца токенов.
    pub fn run(&mut self) -> Result<()> {
        while self.peek().is_some() {
            self.stmt(true)?;
        }
        Ok(())
    }

    /// Вызов процедуры верхнего уровня без аргументов: параметры остаются
    /// несвязанными и разрешаются из базового окружения.
    pub fn call_toplevel(&mut self, name: &str) -> Result<()> {
        let Some(p) = self.procs.get(&name.to_ascii_lowercase()).cloned() else {
            bail!("процедура {name} не объявлена в срезе скрипта");
        };
        self.frames.push(BTreeMap::new());
        let save = self.pos;
        let r = self.run_range(p.start, p.end, true);
        self.pos = save;
        self.frames.pop();
        r
    }

    fn run_range(&mut self, start: usize, end: usize, exec: bool) -> Result<()> {
        self.pos = start;
        while self.pos < end && self.peek().is_some() {
            self.stmt(exec)?;
        }
        Ok(())
    }

    /// Один оператор. `exec` — исполнять ли (не взятая ветка разбирается,
    /// но не исполняется).
    fn stmt(&mut self, exec: bool) -> Result<()> {
        self.step()?;
        match self.peek().cloned() {
            None => Ok(()),
            Some(Tok::Sym(";")) => {
                self.pos += 1;
                Ok(())
            }
            Some(Tok::Ident(id)) => match id.as_str() {
                "var" | "const" => self.decl(exec),
                "type" => self.type_decl(),
                "if" => self.if_stmt(exec),
                "case" => self.case_stmt(exec),
                "for" => self.for_stmt(exec),
                "begin" => self.block(exec),
                "procedure" | "function" => self.proc_decl(exec),
                // Страховка для срезанного текста: одиночный `end` вне блока.
                "end" => {
                    self.pos += 1;
                    self.eat_sym(";");
                    Ok(())
                }
                _ => self.assign_or_call(exec),
            },
            Some(t) => bail!("строка {}: неожиданный токен {t:?}", self.line()),
        }
    }

    fn block(&mut self, exec: bool) -> Result<()> {
        self.expect_kw("begin")?;
        while !self.eat_ident("end") {
            // Конец текста внутри блока допустим: секции нарочно срезаются.
            if self.peek().is_none() {
                return Ok(());
            }
            self.stmt(exec)?;
        }
        self.eat_sym(";");
        Ok(())
    }

    /// `var a, b : Type;` / `var a : Type = expr;` / `const a = expr;`
    fn decl(&mut self, exec: bool) -> Result<()> {
        let is_const = self.eat_ident("const");
        if !is_const {
            self.expect_kw("var")?;
        }
        let mut names = Vec::new();
        loop {
            match self.next_tok() {
                Some(Tok::Ident(n)) => names.push(n),
                other => bail!("объявление: ожидалось имя, найден {other:?}"),
            }
            if !self.eat_sym(",") {
                break;
            }
        }
        if self.eat_sym(":") {
            // Тип: всё до `=` или `;` на нулевой глубине скобок
            // (`Integer`, `array [0..5] of String`, ...).
            let mut depth = 0i32;
            loop {
                match self.peek() {
                    None => break,
                    Some(Tok::Sym("[")) => depth += 1,
                    Some(Tok::Sym("]")) => depth -= 1,
                    Some(Tok::Sym("=")) | Some(Tok::Sym(";")) if depth == 0 => break,
                    _ => {}
                }
                self.pos += 1;
            }
        }
        let init = if self.eat_sym("=") {
            Some(self.expr()?)
        } else {
            None
        };
        self.eat_sym(";");
        if exec {
            for n in names {
                match &init {
                    // Инициализатор из невычислимого вызова движка
                    // (`country.sid`) не должен затенять уже известное имя:
                    // так `csid` внутри _country_InitUnitsUpgrades остаётся
                    // нацией прогона.
                    Some(Value::Unknown) if self.known(&n) => {}
                    Some(v) => self.declare(&n, v.clone()),
                    // Объявление без инициализатора ВНУТРИ процедуры — это
                    // новая пустая переменная, даже если имя уже занято:
                    // блоки `begin..end` у нас общего кадра, а в Pascal
                    // `var req0 : String;` в каждом блоке своя. Без сброса
                    // мельничный `req0` (country.script:3461) утекал бы в
                    // требование шара (`:3618`), где у Украины и Шотландии
                    // требования нет вовсе.
                    //
                    // В БАЗОВОЙ области сброса нет: там живут пресеты
                    // окружения (нация, `bAddIfNotExist`), и объявление в
                    // срезанном тексте не должно их гасить.
                    None => {
                        if !self.frames.is_empty() || !self.declared_here(&n) {
                            self.declare(&n, Value::Unknown);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// `type T = class ... end;` — только пропуск: поля создаются присваиванием.
    fn type_decl(&mut self) -> Result<()> {
        self.expect_kw("type")?;
        let mut depth = 0i32;
        loop {
            match self.next_tok() {
                None => break,
                Some(Tok::Ident(id)) if id == "class" || id == "record" => depth += 1,
                Some(Tok::Ident(id)) if id == "end" => {
                    depth -= 1;
                    if depth <= 0 {
                        self.eat_sym(";");
                        break;
                    }
                }
                Some(Tok::Sym(";")) if depth == 0 => break,
                _ => {}
            }
        }
        Ok(())
    }

    fn if_stmt(&mut self, exec: bool) -> Result<()> {
        self.expect_kw("if")?;
        let line = self.line();
        let cond = self.expr()?;
        self.expect_kw("then")?;
        let taken = matches!(cond, Value::Bool(true));
        if exec && cond == Value::Unknown {
            self.note(format!(
                "строка {line}: условие if не вычислилось — ветка пропущена"
            ));
        }
        self.stmt(exec && taken)?;
        if self.eat_ident("else") {
            self.stmt(exec && !taken)?;
        }
        Ok(())
    }

    /// `case expr of L1, L2 : stmt; ... else stmt; end;`
    fn case_stmt(&mut self, exec: bool) -> Result<()> {
        self.expect_kw("case")?;
        let line = self.line();
        let subject = self.expr()?;
        self.expect_kw("of")?;
        if exec && subject == Value::Unknown {
            self.note(format!(
                "строка {line}: выражение case не вычислилось — все ветки пропущены"
            ));
        }
        let mut matched = false;
        loop {
            if self.peek().is_none() {
                return Ok(());
            }
            if self.eat_ident("end") {
                self.eat_sym(";");
                break;
            }
            if self.eat_ident("else") {
                let take = exec && !matched;
                self.stmt(take)?;
                self.eat_sym(";");
                continue;
            }
            let mut hit = false;
            loop {
                let label = self.expr()?;
                if label != Value::Unknown && label == subject {
                    hit = true;
                }
                if !self.eat_sym(",") {
                    break;
                }
            }
            self.expect_sym(":")?;
            let take = exec && hit && !matched;
            if take {
                matched = true;
            }
            self.stmt(take)?;
            self.eat_sym(";");
        }
        Ok(())
    }

    /// `for i := a to b do stmt;`
    fn for_stmt(&mut self, exec: bool) -> Result<()> {
        self.expect_kw("for")?;
        let line = self.line();
        let name = match self.next_tok() {
            Some(Tok::Ident(n)) => n,
            other => bail!("for: ожидалась переменная цикла, найден {other:?}"),
        };
        self.expect_sym(":=")?;
        let from = self.expr()?;
        self.expect_kw("to")?;
        let to = self.expr()?;
        self.expect_kw("do")?;
        let body = self.pos;
        let range = match (&from, &to) {
            (Value::Int(a), Value::Int(b)) if exec => Some((*a, *b)),
            _ => None,
        };
        match range {
            Some((a, b)) if b >= a && b - a < MAX_LOOP => {
                for v in a..=b {
                    self.set(&name, Value::Int(v));
                    self.pos = body;
                    self.stmt(true)?;
                }
                Ok(())
            }
            Some((a, b)) if b < a => {
                // Пустой диапазон: тело только разбираем.
                self.pos = body;
                self.stmt(false)
            }
            Some(_) => {
                self.note(format!(
                    "строка {line}: слишком длинный for — тело пропущено"
                ));
                self.pos = body;
                self.stmt(false)
            }
            None => {
                if exec {
                    self.note(format!(
                        "строка {line}: границы for не вычислились — тело пропущено"
                    ));
                }
                self.pos = body;
                self.stmt(false)
            }
        }
    }

    /// Объявление процедуры/функции: заголовок разбирается, тело
    /// запоминается диапазоном токенов и разбирается вхолостую.
    fn proc_decl(&mut self, exec: bool) -> Result<()> {
        self.pos += 1; // procedure | function
        let name = match self.next_tok() {
            Some(Tok::Ident(n)) => n,
            other => bail!("объявление процедуры: ожидалось имя, найден {other:?}"),
        };
        let mut params = Vec::new();
        if self.eat_sym("(") {
            loop {
                if self.eat_sym(")") {
                    break;
                }
                let by_ref = self.eat_ident("var");
                if !by_ref {
                    let _ = self.eat_ident("const");
                }
                let mut group = Vec::new();
                loop {
                    match self.next_tok() {
                        Some(Tok::Ident(n)) => group.push(n),
                        other => bail!("параметры {name}: ожидалось имя, найден {other:?}"),
                    }
                    if !self.eat_sym(",") {
                        break;
                    }
                }
                // тип параметра — до `;` или `)`
                if self.eat_sym(":") {
                    while !matches!(
                        self.peek(),
                        Some(Tok::Sym(";")) | Some(Tok::Sym(")")) | None
                    ) {
                        self.pos += 1;
                    }
                }
                for n in group {
                    params.push(Param { name: n, by_ref });
                }
                if self.eat_sym(")") {
                    break;
                }
                self.expect_sym(";")?;
            }
        }
        if self.eat_sym(":") {
            let _ = self.next_tok(); // тип результата
        }
        self.eat_sym(";");
        let start = self.pos;
        // Тело: объявления (если есть) и блок `begin..end;`.
        loop {
            let is_begin = self.is_ident("begin");
            self.stmt(false)?;
            if is_begin || self.peek().is_none() {
                break;
            }
        }
        let end = self.pos;
        if exec {
            self.procs.insert(name, Proc { params, start, end });
        }
        Ok(())
    }

    /// `имя[i] := expr;`, `имя.поле := expr;` или `имя(аргументы);`
    fn assign_or_call(&mut self, exec: bool) -> Result<()> {
        let line = self.line();
        let name = match self.next_tok() {
            Some(Tok::Ident(n)) => n,
            other => bail!("ожидался идентификатор, найден {other:?}"),
        };
        if self.eat_sym("(") {
            let args = self.parse_args()?;
            self.eat_sym(";");
            self.call(&name, args, exec, line)?;
            return Ok(());
        }
        // Путь до цели: [i], [i, j], [i][j], .поле — в любом порядке.
        let mut idx_all: Vec<Value> = Vec::new();
        let mut fields: Vec<String> = Vec::new();
        loop {
            if self.eat_sym("[") {
                loop {
                    idx_all.push(self.expr()?);
                    if !self.eat_sym(",") {
                        break;
                    }
                }
                self.expect_sym("]")?;
            } else if self.eat_sym(".") {
                match self.next_tok() {
                    Some(Tok::Ident(f)) => fields.push(f),
                    _ => fields.push(String::new()),
                }
            } else {
                break;
            }
        }
        // Цель вида `имя` или `имя[i]` — обычная переменная интерпретатора.
        let plain = fields.is_empty() && idx_all.len() <= 1;
        let index: Option<Value> = if plain {
            idx_all.first().cloned()
        } else {
            None
        };
        if self.eat_sym(":=") {
            let v = self.expr()?;
            self.eat_sym(";");
            if exec && !plain {
                self.assign_country_field(&name, &idx_all, &fields, &v);
            }
            if exec && plain {
                match index {
                    None => self.set(&name, v),
                    // Запись в элемент массива; чужие поля (`country.*`)
                    // сюда не попадают — они отсеяны `plain`.
                    Some(Value::Int(i)) => {
                        let mut arr = match self.get(&name) {
                            Value::Arr(a) => a,
                            _ => BTreeMap::new(),
                        };
                        arr.insert(i, v);
                        self.set(&name, Value::Arr(arr));
                    }
                    Some(_) => {}
                }
            }
            return Ok(());
        }
        // Одиночный вызов без скобок (`_country_InitAll;`) — уже съеден.
        self.eat_sym(";");
        Ok(())
    }

    fn parse_args(&mut self) -> Result<Vec<Arg>> {
        let mut args = Vec::new();
        if self.eat_sym(")") {
            return Ok(args);
        }
        loop {
            let start = self.pos;
            let value = self.expr()?;
            let lvalue = match (self.pos - start, self.toks.get(start)) {
                (1, Some(Tok::Ident(n))) => Some(n.clone()),
                _ => None,
            };
            args.push(Arg { value, lvalue });
            if self.eat_sym(")") {
                break;
            }
            // Запятая между аргументами в скриптах игры иногда пропущена:
            // `country.script:1018` — `True, 1 1300, 325` вместо `1, 1300`.
            // Движок оригинала это переваривает, значит переваривает и импортёр:
            // упасть на опечатке автора игры = потерять разбор всего файла.
            if !self.eat_sym(",") {
                let line = self.line();
                self.note(format!(
                    "строка {line}: пропущена запятая между аргументами — принято как разделитель"
                ));
            }
            // Страховка от вечного цикла: аргумент, не съевший ни одного токена,
            // означает мусор в потоке, а не терпимую опечатку.
            if self.pos == start {
                bail!(
                    "строка {}: аргумент не разобран, поток {:?}",
                    self.line(),
                    self.peek()
                );
            }
        }
        Ok(args)
    }

    // ---- вызовы ------------------------------------------------------------

    fn call(&mut self, name: &str, args: Vec<Arg>, exec: bool, line: u32) -> Result<()> {
        if !exec {
            return Ok(());
        }
        match name {
            "_country_addmember" => {
                self.add_member(&args);
                return Ok(());
            }
            "_country_addupgrade" | "_country_addupgradewithaccesscontrol" => {
                self.add_upgrade(&args, false, line);
                return Ok(());
            }
            "_country_addprivateupgrade" => {
                self.add_upgrade(&args, true, line);
                return Ok(());
            }
            "_country_modifyupgrade" => {
                self.modify_upgrade(&args);
                return Ok(());
            }
            "_country_addupgradesarrparam2memberifexists" => {
                self.add_sarrparam2(&args);
                return Ok(());
            }
            "_country_addupgradelink" => {
                self.add_upgrade_link(&args);
                return Ok(());
            }
            "_country_addupgradelinkrange" => {
                self.add_upgrade_link_range(&args);
                return Ok(());
            }
            "_country_idtoboolean" => {
                self.id_to_boolean(&args);
                return Ok(());
            }
            _ => {}
        }
        let Some(p) = self.procs.get(name).cloned() else {
            return Ok(());
        };
        self.invoke(&p, &args)
    }

    fn invoke(&mut self, p: &Proc, args: &[Arg]) -> Result<()> {
        if self.depth >= MAX_DEPTH {
            self.note("превышена глубина вызовов — процедура пропущена".into());
            return Ok(());
        }
        let mut frame = BTreeMap::new();
        for (i, param) in p.params.iter().enumerate() {
            let Some(a) = args.get(i) else { break };
            frame.insert(param.name.clone(), a.value.clone());
            if let Some(lv) = &a.lvalue {
                for (k, v) in self.prefix_bindings(lv) {
                    frame.insert(format!("{}.{}", param.name, k), v);
                }
            }
        }
        self.frames.push(frame);
        self.depth += 1;
        let save = self.pos;
        let r = self.run_range(p.start, p.end, true);
        self.pos = save;
        self.depth -= 1;
        let frame = self.frames.pop().unwrap_or_default();
        r?;
        // Обратная запись параметров `var`.
        for (i, param) in p.params.iter().enumerate() {
            if !param.by_ref {
                continue;
            }
            let Some(a) = args.get(i) else { break };
            let Some(lv) = a.lvalue.clone() else { continue };
            if let Some(v) = frame.get(&param.name) {
                self.set(&lv, v.clone());
            }
            let pref = format!("{}.", param.name);
            for (k, v) in &frame {
                if let Some(sub) = k.strip_prefix(&pref) {
                    self.set(&format!("{lv}.{sub}"), v.clone());
                }
            }
        }
        Ok(())
    }

    fn add_member(&mut self, args: &[Arg]) {
        // (country, sid, ind, enabled, category, priority, airole)
        let (Some(sid), Some(cat), Some(prio)) = (args.get(1), args.get(4), args.get(5)) else {
            self.note(format!("AddMember: мало аргументов: {args:?}"));
            return;
        };
        let Value::Str(sid) = &sid.value else {
            self.note(format!("AddMember: sid не строка: {:?}", sid.value));
            return;
        };
        let Value::Int(cat) = cat.value else {
            self.note(format!("AddMember {sid}: категория не число"));
            return;
        };
        let Value::Int(prio) = prio.value else {
            self.note(format!("AddMember {sid}: приоритет не число"));
            return;
        };
        // Аргумент 6 — airole. Раньше отбрасывался; теперь захватывается как
        // целое, если резолвится (константы `gc_ai_unit_*` заданы в окружении).
        let airole = match args.get(6).map(|a| &a.value) {
            Some(Value::Int(n)) => Some(*n),
            _ => None,
        };
        // Ростер нации целиком: `_country_IsCountryMember` смотрит
        // `country.members`, куда попадают и записи с категорией `none`.
        if !self.member_sids.iter().any(|m| m == sid) {
            self.member_sids.push(sid.clone());
        }
        if cat >= 0 {
            self.members.push(MemberCall {
                sid: sid.clone(),
                category: cat,
                priority: prio,
                airole,
            });
        }
    }

    /// `_country_AddUpgrade(country, upgid, level, ...)`,
    /// `_country_AddUpgradeWithAccessControl(country, upgid, level, ...)`,
    /// `_country_AddPrivateUpgrade(country, sid, ind)`.
    fn add_upgrade(&mut self, args: &[Arg], private: bool, line: u32) {
        let Some(sid) = args.get(1) else {
            self.unresolved_upgrades += 1;
            self.note(format!("строка {line}: AddUpgrade без аргументов"));
            return;
        };
        let Value::Str(sid) = &sid.value else {
            self.unresolved_upgrades += 1;
            self.note(format!(
                "строка {line}: sid апгрейда не вычислился: {:?}",
                sid.value
            ));
            return;
        };
        if sid.is_empty() {
            self.unresolved_upgrades += 1;
            self.note(format!("строка {line}: пустой sid апгрейда"));
            return;
        }
        let level = match args.get(2).map(|a| &a.value) {
            Some(Value::Int(n)) if !private => Some(*n),
            _ => None,
        };
        let sid = sid.clone();
        self.upgrades.push(UpgradeCall {
            sid: sid.clone(),
            level,
            private,
            line,
        });
        if private {
            // `country.upgradeprivate[ind] := sid; ind := ind+1`
            // (country.script:749-753); индекс приходит из
            // `_country_GetPrivateUpgradeIndexBySID` — либо занятый этим sid
            // слот, либо первый пустой, то есть список без повторов.
            if !self.upgrade_private.contains(&sid) {
                self.upgrade_private.push(sid);
            }
            return;
        }
        self.fill_upgrade(&sid, args, line);
    }

    /// Тело `_country_AddUpgrade` (country.script:654-670) плюс блок
    /// требований `_country_AddUpgradeWithAccessControl` (:694-711).
    fn fill_upgrade(&mut self, sid: &str, args: &[Arg], line: u32) {
        // `bAddIfNotExist = False` и незнакомый sid → индекс -1, вызов
        // не делает ничего и НЕ двигает `ind` (country.script:656-669).
        let add_if_not_exist = matches!(args.get(17).map(|a| &a.value), Some(Value::Bool(true)));
        let known = self.upgrade_slots.contains_key(sid);
        if !known && !add_if_not_exist {
            self.note(format!(
                "строка {line}: {sid} — bAddIfNotExist=False и слота нет, вызов пропущен"
            ));
            return;
        }
        let slot = match self.upgrade_slots.get(sid) {
            Some(i) => *i,
            None => {
                let i = self.upgrade_table.len();
                self.upgrade_table.push(UpgradeRecord::default());
                self.upgrade_slots.insert(sid.to_string(), i);
                i
            }
        };
        // Требования: `accessind` объявляется заново на каждый вызов, поэтому
        // req пишутся с нулевого слота и ПЕРЕЗАПИСЫВАЮТ прежние
        // (country.script:698-709).
        let mut reqs: Vec<String> = std::mem::take(&mut self.upgrade_table[slot].reqs);
        let mut w = 0usize;
        for i in 0..MAX_REQS {
            let Some(Value::Str(r)) = args.get(32 + i).map(|a| &a.value) else {
                continue;
            };
            if r.is_empty() {
                continue;
            }
            if w < reqs.len() {
                reqs[w] = r.clone();
            } else {
                reqs.push(r.clone());
            }
            w += 1;
        }
        // `_country_SetUpgrade` пишет ТОЛЬКО слоты 0..9 (country.script:640-649):
        // хвост 10..19 доливают `_country_AddUpgradeSArrParam2MemberIfExists` и
        // прямые присваивания процентов, и повторный `Add*` его НЕ сбрасывает.
        let mut targets = std::mem::take(&mut self.upgrade_table[slot].targets);
        targets.resize(MAX_SARRPARAM2, String::new());
        for (i, cell) in targets.iter_mut().take(10).enumerate() {
            *cell = match args.get(21 + i).map(|a| &a.value) {
                Some(Value::Str(s)) => s.clone(),
                _ => String::new(),
            };
        }
        let price = [11usize, 12, 13, 14, 15, 16].map(|i| int_arg(args, i));
        // `_country_SetUpgrade` перезаписывает запись ЦЕЛИКОМ, в том числе
        // `bindividual := False` (country.script:636) — на этом построено
        // доопределение уровней 4-6 (спека §4.1).
        self.upgrade_table[slot] = UpgradeRecord {
            sid: sid.to_string(),
            place: sid.split('.').next().unwrap_or(sid).to_string(),
            level: int_arg(args, 2),
            tooltiptype: int_arg(args, 3),
            itype: int_arg(args, 4),
            value: int_arg(args, 5),
            enabled: matches!(args.get(6).map(|a| &a.value), Some(Value::Bool(true))),
            time_frames: int_arg(args, 7),
            x: int_arg(args, 8),
            y: int_arg(args, 9),
            price,
            individual: false,
            weapon_kinds: [18usize, 19, 20].map(|i| int_arg(args, i)),
            targets,
            reqs,
            line,
        };
        self.bump_counter(args, 10);
    }

    /// `_country_ModifyUpgrade(country, upgind, value, food..coal)`
    /// (country.script:599-615): `-1` = «не менять», `0` = «обнулить».
    fn modify_upgrade(&mut self, args: &[Arg]) {
        let Some(Value::Int(ind)) = args.get(1).map(|a| &a.value) else {
            self.note("ModifyUpgrade: индекс не вычислился".into());
            return;
        };
        let Ok(ind) = usize::try_from(*ind) else {
            return;
        };
        let Some(rec) = self.upgrade_table.get_mut(ind) else {
            return;
        };
        if let Some(Value::Int(v)) = args.get(2).map(|a| &a.value) {
            if *v != -1 {
                rec.value = *v;
            }
        }
        for k in 0..6 {
            if let Some(Value::Int(v)) = args.get(3 + k).map(|a| &a.value) {
                if *v != -1 {
                    rec.price[k] = *v;
                }
            }
        }
    }

    /// `_country_AddUpgradeSArrParam2MemberIfExists(country, upgind, sid)`
    /// (country.script:674-690): sid попадает в первый свободный слот, только
    /// если он член нации.
    fn add_sarrparam2(&mut self, args: &[Arg]) {
        let (Some(Value::Int(ind)), Some(Value::Str(sid))) =
            (args.get(1).map(|a| &a.value), args.get(2).map(|a| &a.value))
        else {
            return;
        };
        if sid.is_empty() || !self.member_sids.iter().any(|m| m == sid) {
            return;
        }
        let sid = sid.clone();
        let Ok(ind) = usize::try_from(*ind) else {
            return;
        };
        let Some(rec) = self.upgrade_table.get_mut(ind) else {
            return;
        };
        if let Some(slot) = rec.targets.iter_mut().find(|s| s.is_empty()) {
            *slot = sid;
        }
    }

    /// `_country_AddUpgradeLink(country, upgid1, upgid2, ind)`
    /// (country.script:715-720).
    fn add_upgrade_link(&mut self, args: &[Arg]) {
        let (Some(Value::Str(a)), Some(Value::Str(b))) =
            (args.get(1).map(|a| &a.value), args.get(2).map(|a| &a.value))
        else {
            self.note("AddUpgradeLink: sid не вычислился".into());
            return;
        };
        let (a, b) = (a.clone(), b.clone());
        let ind = match args.get(3).map(|x| &x.value) {
            Some(Value::Int(n)) => usize::try_from(*n).unwrap_or(self.upgrade_links.len()),
            _ => self.upgrade_links.len(),
        };
        while self.upgrade_links.len() <= ind {
            self.upgrade_links.push([String::new(), String::new()]);
        }
        self.upgrade_links[ind] = [a, b];
        self.bump_counter(args, 3);
    }

    /// `_country_AddUpgradeLinkRange(country, basis, minLevel, maxLevel, ind)`
    /// (country.script:724-729): пары `basis+i → basis+(i+1)`.
    ///
    /// Эмулируется, а не исполняется: срез скрипта содержит только
    /// `_country_Init` и `_country_InitUnitsUpgrades`, тела библиотечных
    /// процедур в него не входят.
    fn add_upgrade_link_range(&mut self, args: &[Arg]) {
        let Some(Value::Str(basis)) = args.get(1).map(|a| &a.value) else {
            self.note("AddUpgradeLinkRange: основа sid не вычислилась".into());
            return;
        };
        let basis = basis.clone();
        let (min, max) = (int_arg(args, 2), int_arg(args, 3));
        let mut ind = match args.get(4).map(|a| &a.value) {
            Some(Value::Int(n)) => *n,
            _ => 0,
        };
        for i in min..max {
            let (a, b) = (format!("{basis}{i}"), format!("{basis}{}", i + 1));
            let Ok(slot) = usize::try_from(ind) else {
                return;
            };
            while self.upgrade_links.len() <= slot {
                self.upgrade_links.push([String::new(), String::new()]);
            }
            self.upgrade_links[slot] = [a, b];
            ind += 1;
        }
        if let Some(lv) = args.get(4).and_then(|a| a.lvalue.clone()) {
            self.set(&lv, Value::Int(ind));
        }
    }

    /// `ind := ind+1` для параметра-счётчика: неинициализированная переменная
    /// скрипта — ноль (объявление `var ind : Integer;` без значения).
    fn bump_counter(&mut self, args: &[Arg], pos: usize) {
        let Some(a) = args.get(pos) else { return };
        let Some(lv) = a.lvalue.clone() else { return };
        let cur = match &a.value {
            Value::Int(n) => *n,
            _ => 0,
        };
        self.set(&lv, Value::Int(cur + 1));
    }

    /// Записи в поля записи нации, которые нам нужны. Всё прочее в
    /// `country.*` — состояние движка и отбрасывается, как и раньше.
    ///
    /// * `country.upgrade[ind-1].bindividual := True` (country.script:3872,
    ///   3904-3912, 3937, 3944, 3952, 3961, 3970);
    /// * `country.upgrade[ind-1].sarrparam2[N] := '-85'` — ПРОЦЕНТЫ
    ///   удешевления у `gc_upg_type_priceperc`: они лежат не в `value`, а в
    ///   хвостовых слотах списка целей, по слоту на ресурс
    ///   (`gc_upgrade_maxarrparam2count-gc_ResCount+<res>-1` = `12+res`,
    ///   country.script:3513, 3670-3671, 3759-3777, 3810-3828; читает
    ///   player.script:1833-1843). Без этой ветки удешевление артиллерии и
    ///   `aca.7`/`aca.32` было бы нулевым;
    /// * `country.upgradelinks[i][j] := ''` — обрыв цепочки уровней
    ///   (артиллерия: country.script:3748-3755, 3800-3807; драгун,
    ///   хайлендер, королевский мушкетёр: :1665, :1914, :1979).
    fn assign_country_field(&mut self, name: &str, idx: &[Value], fields: &[String], v: &Value) {
        match (name, idx, fields.len()) {
            ("country.upgrade", [Value::Int(i), Value::Int(slot)], 1)
                if fields[0] == "sarrparam2" =>
            {
                let Value::Str(s) = v else { return };
                let (Ok(i), Ok(slot)) = (usize::try_from(*i), usize::try_from(*slot)) else {
                    return;
                };
                let s = s.clone();
                if let Some(rec) = self.upgrade_table.get_mut(i) {
                    if let Some(cell) = rec.targets.get_mut(slot) {
                        *cell = s;
                    }
                }
            }
            ("country.upgrade", [Value::Int(i)], 1) if fields[0] == "bindividual" => {
                let (Ok(i), Some(b)) = (usize::try_from(*i), bool_of(v)) else {
                    return;
                };
                if let Some(rec) = self.upgrade_table.get_mut(i) {
                    rec.individual = b;
                }
            }
            ("country.upgradelinks", [Value::Int(i), Value::Int(j)], 0) => {
                let Value::Str(s) = v else { return };
                let (Ok(i), Ok(j)) = (usize::try_from(*i), usize::try_from(*j)) else {
                    return;
                };
                if let Some(pair) = self.upgrade_links.get_mut(i) {
                    if let Some(slot) = pair.get_mut(j) {
                        *slot = s.clone();
                    }
                }
            }
            _ => {}
        }
    }

    /// `gCountry[cid].upgradelinks[i][j]` для чтения из выражения.
    fn link_at(&self, i: i64, j: i64) -> String {
        let (Ok(i), Ok(j)) = (usize::try_from(i), usize::try_from(j)) else {
            return String::new();
        };
        self.upgrade_links
            .get(i)
            .and_then(|p| p.get(j))
            .cloned()
            .unwrap_or_default()
    }

    /// `_country_IDToBoolean(cid, aus, fra, ..., lit)` — раскладка cid по флагам.
    fn id_to_boolean(&mut self, args: &[Arg]) {
        let Some(Value::Int(cid)) = args.first().map(|a| a.value.clone()) else {
            self.note("IDToBoolean: cid не число".into());
            return;
        };
        for (i, a) in args.iter().skip(1).enumerate() {
            let Some(name) = a.lvalue.clone() else {
                continue;
            };
            self.set(&name, Value::Bool(i as i64 == cid));
        }
    }

    /// Вызов в выражении: эмулируемые функции, иначе `Unknown`.
    fn call_expr(&mut self, name: &str, args: &[Arg]) -> Value {
        match name {
            "inttostr" => match args.first().map(|a| &a.value) {
                Some(Value::Int(n)) => Value::Str(n.to_string()),
                _ => Value::Unknown,
            },
            "strtoint" => match args.first().map(|a| &a.value) {
                Some(Value::Str(s)) => s.parse().map(Value::Int).unwrap_or(Value::Unknown),
                _ => Value::Unknown,
            },
            // `StrExists(строка, подстрока)` — движковая функция поиска
            // подстроки; ею обрываются цепочки уровней
            // (country.script:1664, 1913).
            "strexists" => match (
                args.first().map(|a| &a.value),
                args.get(1).map(|a| &a.value),
            ) {
                (Some(Value::Str(hay)), Some(Value::Str(needle))) => {
                    Value::Bool(!needle.is_empty() && hay.contains(needle.as_str()))
                }
                _ => Value::Unknown,
            },
            // `_country_IsCountryMember(cid, sid)` (country.script:341-352):
            // есть ли sid в ростере нации. Ростер собран `_country_AddMember`
            // в этом же прогоне.
            "_country_iscountrymember" => match args.get(1).map(|a| &a.value) {
                Some(Value::Str(s)) => Value::Bool(self.member_sids.iter().any(|m| m == s)),
                _ => Value::Unknown,
            },
            // `_country_IsCountryUpgrade` (country.script:420-423): слот > 0.
            "_country_iscountryupgrade" => match args.get(1).map(|a| &a.value) {
                Some(Value::Str(s)) => {
                    Value::Bool(self.upgrade_slots.get(s).is_some_and(|i| *i > 0))
                }
                _ => Value::Unknown,
            },
            "_country_getidbysid" => match args.first().map(|a| &a.value) {
                Some(Value::Str(s)) => Value::Int(
                    COUNTRY_SIDS
                        .iter()
                        .position(|c| *c == s.as_str())
                        .map(|i| i as i64)
                        .unwrap_or(-1),
                ),
                _ => Value::Unknown,
            },
            _ => Value::Unknown,
        }
    }

    // ---- выражения ---------------------------------------------------------

    /// Выражение: `or`-уровень.
    fn expr(&mut self) -> Result<Value> {
        let mut v = self.and_expr()?;
        while self.eat_ident("or") {
            let r = self.and_expr()?;
            v = match (bool_of(&v), bool_of(&r)) {
                (Some(a), Some(b)) => Value::Bool(a || b),
                _ => Value::Unknown,
            };
        }
        Ok(v)
    }

    fn and_expr(&mut self) -> Result<Value> {
        let mut v = self.cmp_expr()?;
        while self.eat_ident("and") {
            let r = self.cmp_expr()?;
            v = match (bool_of(&v), bool_of(&r)) {
                (Some(a), Some(b)) => Value::Bool(a && b),
                _ => Value::Unknown,
            };
        }
        Ok(v)
    }

    fn cmp_expr(&mut self) -> Result<Value> {
        let v = self.add_expr()?;
        let op = match self.peek() {
            Some(Tok::Sym(s)) if matches!(*s, "=" | "<>" | "<" | ">" | "<=" | ">=") => *s,
            _ => return Ok(v),
        };
        self.pos += 1;
        let r = self.add_expr()?;
        Ok(match (v, r, op) {
            (Value::Int(a), Value::Int(b), op) => Value::Bool(match op {
                "=" => a == b,
                "<>" => a != b,
                "<" => a < b,
                ">" => a > b,
                "<=" => a <= b,
                _ => a >= b,
            }),
            (Value::Str(a), Value::Str(b), "=") => Value::Bool(a == b),
            (Value::Str(a), Value::Str(b), "<>") => Value::Bool(a != b),
            _ => Value::Unknown,
        })
    }

    /// Сложение: числа и строковая конкатенация.
    fn add_expr(&mut self) -> Result<Value> {
        let mut v = self.mul_expr()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Sym("+")) => "+",
                Some(Tok::Sym("-")) => "-",
                _ => break,
            };
            self.pos += 1;
            let r = self.mul_expr()?;
            v = match (v, r, op) {
                (Value::Str(a), Value::Str(b), "+") => Value::Str(a + &b),
                (Value::Int(a), Value::Int(b), "+") => Value::Int(a + b),
                (Value::Int(a), Value::Int(b), "-") => Value::Int(a - b),
                _ => Value::Unknown,
            };
        }
        Ok(v)
    }

    fn mul_expr(&mut self) -> Result<Value> {
        let mut v = self.unary()?;
        while self.eat_sym("*") {
            let r = self.unary()?;
            v = match (v, r) {
                (Value::Int(a), Value::Int(b)) => Value::Int(a * b),
                _ => Value::Unknown,
            };
        }
        Ok(v)
    }

    fn unary(&mut self) -> Result<Value> {
        if self.eat_ident("not") {
            let v = self.unary()?;
            return Ok(match bool_of(&v) {
                Some(b) => Value::Bool(!b),
                None => Value::Unknown,
            });
        }
        if self.eat_sym("-") {
            let v = self.unary()?;
            return Ok(match v {
                Value::Int(n) => Value::Int(-n),
                _ => Value::Unknown,
            });
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Value> {
        match self.next_tok() {
            Some(Tok::Sym("(")) => {
                let v = self.expr()?;
                self.expect_sym(")")?;
                Ok(v)
            }
            Some(Tok::Str(s)) => Ok(Value::Str(s)),
            Some(Tok::Int(n)) => Ok(Value::Int(n)),
            Some(Tok::Real(_)) => Ok(Value::Unknown),
            Some(Tok::Ident(id)) => {
                match id.as_str() {
                    "true" => return Ok(Value::Bool(true)),
                    "false" => return Ok(Value::Bool(false)),
                    "nil" => return Ok(Value::Unknown),
                    _ => {}
                }
                if self.eat_sym("(") {
                    let args = self.parse_args()?;
                    return Ok(self.call_expr(&id, &args));
                }
                // Чтение таблицы связей уровней: `country.upgradelinks[i, 0]`
                // и `[i][0]` (country.script:1664, 1913, 1978).
                if id == "country.upgradelinks" {
                    let mut idx = Vec::new();
                    while self.eat_sym("[") {
                        loop {
                            idx.push(self.expr()?);
                            if !self.eat_sym(",") {
                                break;
                            }
                        }
                        self.expect_sym("]")?;
                    }
                    return Ok(match (idx.first(), idx.get(1)) {
                        (Some(Value::Int(i)), Some(Value::Int(j))) => {
                            Value::Str(self.link_at(*i, *j))
                        }
                        _ => Value::Unknown,
                    });
                }
                let mut v = self.get(&id);
                // Суффиксы: индексы и поля.
                loop {
                    if self.eat_sym("[") {
                        let mut idx = Vec::new();
                        loop {
                            idx.push(self.expr()?);
                            if !self.eat_sym(",") {
                                break;
                            }
                        }
                        self.expect_sym("]")?;
                        v = match (&v, idx.first()) {
                            (Value::Arr(a), Some(Value::Int(i))) if idx.len() == 1 => {
                                a.get(i).cloned().unwrap_or(Value::Unknown)
                            }
                            _ => Value::Unknown,
                        };
                    } else if matches!(self.peek(), Some(Tok::Sym("."))) {
                        self.pos += 1;
                        let _ = self.next_tok();
                        v = Value::Unknown;
                    } else {
                        break;
                    }
                }
                Ok(v)
            }
            other => bail!("выражение: неожиданный токен {other:?}"),
        }
    }
}

/// Целый аргумент вызова; всё, что не разрешилось в число, — ноль (в
/// оригинале это неинициализированная переменная скрипта).
fn int_arg(args: &[Arg], i: usize) -> i64 {
    match args.get(i).map(|a| &a.value) {
        Some(Value::Int(n)) => *n,
        _ => 0,
    }
}

fn bool_of(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    }

    const SNIPPET: &str = r#"
        var commonName : String;
        if (rus) or (ukr) then
        commonName := 'rus'
        else
        if (tur) then
        commonName := 'tur'
        else
        commonName := 'eur';
        if (pol) then _country_AddMember(country, 'pikemanpol', ind, True, gc_country_editorplace_category_infantry, 31, gc_ai_unit_infantry17);
        if (aus) then
        begin
           _country_AddMember(country, 'pikeman', ind, True, gc_country_editorplace_category_infantry, 31, gc_ai_unit_infantry17);
           _country_AddMember(country, 'roundshier', ind, True, gc_country_editorplace_category_infantry, 30, gc_ai_unit_uniq_inf17);
        end;
        _country_AddMember(country, commonName+'mil', ind, True, gc_country_editorplace_category_buildings, 31, gc_ai_unit_mill);
        _country_AddMember(country, 'euriro', ind, True, gc_country_editorplace_category_none, 0, gc_ai_unit_mineiron);
    "#;

    fn base_env(flag: &str) -> BTreeMap<String, Value> {
        let mut e = env(&[
            ("gc_country_editorplace_category_infantry", Value::Int(0)),
            ("gc_country_editorplace_category_buildings", Value::Int(5)),
            ("gc_country_editorplace_category_none", Value::Int(-1)),
        ]);
        e.insert(flag.into(), Value::Bool(true));
        for f in ["aus", "fra", "rus", "ukr", "tur", "pol"] {
            e.entry(f.into()).or_insert(Value::Bool(false));
        }
        e
    }

    #[test]
    fn aus_gets_two_pikemen_and_eur_mill() {
        let mut it = Interp::new(SNIPPET, base_env("aus")).unwrap();
        it.run().unwrap();
        let sids: Vec<&str> = it.members.iter().map(|m| m.sid.as_str()).collect();
        assert_eq!(sids, ["pikeman", "roundshier", "eurmil"]);
        assert_eq!(it.members[1].priority, 30);
        assert_eq!(it.members[2].category, 5);
        assert!(it.notes.is_empty(), "{:?}", it.notes);
    }

    #[test]
    fn rus_common_name_and_none_category_skipped() {
        let mut it = Interp::new(SNIPPET, base_env("rus")).unwrap();
        it.run().unwrap();
        let sids: Vec<&str> = it.members.iter().map(|m| m.sid.as_str()).collect();
        // 'euriro' с категорией none в палитру не попадает
        assert_eq!(sids, ["rusmil"]);
    }

    /// Аргумент 6 (`airole`) захватывается и зависит от ПАРЫ (нация, sid):
    /// `pikemantur` — `infantry17` у Турции, `uniq_inf17` у Алжира
    /// (country.script:2670/2675, спека `ai-army.md` §6.1, тест §12.16).
    #[test]
    fn airole_is_captured_per_nation() {
        const SNIP: &str = r#"
            if (tur) then _country_AddMember(country, 'pikemantur', ind, True, gc_country_editorplace_category_infantry, 30, gc_ai_unit_infantry17);
            if (alg) then _country_AddMember(country, 'pikemantur', ind, True, gc_country_editorplace_category_infantry, 30, gc_ai_unit_uniq_inf17);
        "#;
        let base = |nat: &str| {
            env(&[
                ("gc_country_editorplace_category_infantry", Value::Int(0)),
                ("gc_ai_unit_infantry17", Value::Int(23)),
                ("gc_ai_unit_uniq_inf17", Value::Int(44)),
                ("tur", Value::Bool(nat == "tur")),
                ("alg", Value::Bool(nat == "alg")),
            ])
        };
        let mut tur = Interp::new(SNIP, base("tur")).unwrap();
        tur.run().unwrap();
        assert_eq!(tur.members.len(), 1);
        assert_eq!(tur.members[0].sid, "pikemantur");
        assert_eq!(tur.members[0].airole, Some(23), "Турция: infantry17");

        let mut alg = Interp::new(SNIP, base("alg")).unwrap();
        alg.run().unwrap();
        assert_eq!(alg.members[0].airole, Some(44), "Алжир: uniq_inf17");
    }

    #[test]
    fn else_chain_picks_tur() {
        let mut it = Interp::new(SNIPPET, base_env("tur")).unwrap();
        it.run().unwrap();
        assert_eq!(it.members[0].sid, "turmil");
    }

    /// Полный набор конструкций дерева апгрейдов в миниатюре: вложенная
    /// процедура с параметром-записью и `var`-счётчиком, `case`, `for`,
    /// `IntToStr`, конкатенация sid.
    #[test]
    fn upgrade_pack_shape() {
        const SRC: &str = r#"
        procedure _init(var country : TCountry; var csid : String);
        begin
           var cid : Integer = _country_GetIDBySID(csid);
           const _aus = 0;
           const _tur = 10;
           var aus, fra, eng, spa, rus, ukr, pol, swe, pru, ven, tur, alg, mis, net, den, por, pie, sax, bav, hun, swi, sco, tat, lit : Boolean;
           _country_IDToBoolean(cid, aus, fra, eng, spa, rus, ukr, pol, swe, pru, ven, tur, alg, mis, net, den, por, pie, sax, bav, hun, swi, sco, tat, lit);
           type TUpgStruct = class
              place, member : String;
              value : array [0..5] of Integer;
           end;
           procedure SetPack(var s : TUpgStruct; var place, member : String; v0, v1, v2 : Integer);
           begin
              s.place := place;
              s.member := member;
              s.value[0] := v0; s.value[1] := v1; s.value[2] := v2;
           end;
           procedure AddPack(var country : TCountry; s : TUpgStruct; var ind : Integer);
           begin
              var j : Integer;
              for j:=0 to 2 do
              begin
                 if (s.value[j]<>0) then
                 _country_AddUpgradeWithAccessControl(country, s.place+'.'+s.member+'.1.'+IntToStr(j+1), j+2, 0, 0, s.value[j], (j=0), 500, 0, 1, ind, 0, 0, 0, 0, 0, 0, True, 0, 0, 0, s.member, '');
              end;
           end;
           var upgstruct : TUpgStruct;
           var upgplace, member : String;
           var ind : Integer;
           upgplace := csid+'bar';
           case cid of
              _aus : member := 'pikeman';
              _tur : member := 'pikemantur';
              else
              member := '';
           end;
           if (member<>'') then
           begin
              case cid of
                 _aus : SetPack(upgstruct, upgplace, member, 1, 2, 0);
                 _tur : SetPack(upgstruct, upgplace, member, 1, 2, 3);
              end;
              AddPack(country, upgstruct, ind);
           end;
           _country_AddUpgrade(country, csid+'aca'+'.1', 1, 0, 0, 40, True, 500, 0, 0, ind, 0, 200, 0, 325, 0, 0, True, 0, 0, 0, '');
        end;
        "#;
        let mut it = Interp::new(SRC, env(&[("csid", Value::Str("aus".into()))])).unwrap();
        it.run().unwrap();
        it.call_toplevel("_init").unwrap();
        let sids: Vec<&str> = it.upgrades.iter().map(|u| u.sid.as_str()).collect();
        assert_eq!(
            sids,
            ["ausbar.pikeman.1.1", "ausbar.pikeman.1.2", "ausaca.1"]
        );
        assert_eq!(it.upgrades[0].level, Some(2));
        assert_eq!(it.upgrades[1].level, Some(3));
        assert_eq!(it.unresolved_upgrades, 0);

        let mut it = Interp::new(SRC, env(&[("csid", Value::Str("tur".into()))])).unwrap();
        it.run().unwrap();
        it.call_toplevel("_init").unwrap();
        let sids: Vec<&str> = it.upgrades.iter().map(|u| u.sid.as_str()).collect();
        assert_eq!(
            sids,
            [
                "turbar.pikemantur.1.1",
                "turbar.pikemantur.1.2",
                "turbar.pikemantur.1.3",
                "turaca.1",
            ]
        );
    }
}
