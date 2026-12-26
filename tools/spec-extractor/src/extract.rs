//! Разбор мастер-`case objprop.sid of` из `lib/unit.script`.
//!
//! # Почему исполнение, а не «взять базовую ветку»
//!
//! Ветка мастер-case описывает СЕМЕЙСТВО юнитов (`'archer', 'archerdip',
//! 'archertur', …`), а различия внутри семейства задаются вложенными
//! ветвлениями. Их ровно три вида, и все три разрешимы по одному лишь sid:
//!
//! * `case nation of` — `nation` это ТРИ ПОСЛЕДНИХ СИМВОЛА sid, если он длиннее
//!   трёх (`unit.script:621-623`: `nation := SubStr(sid, StrLength(sid)-2, 3)`);
//! * `case objprop.sid of` — сам sid (`unit.script:605`);
//! * `if (bmercenary)` — фиксированный список из восьми sid
//!   (`unit.script:612-614`), плюс редкие `if (objprop.sid='bagpiper')`.
//!
//! Поэтому здесь исполнитель: тело ветки прогоняется ОТДЕЛЬНО НА КАЖДЫЙ sid
//! метки, с известными `sid`/`nation`/`bmercenary`, и вложенные `case`/`if`
//! выбирают ровно ту ветку, которую выбрал бы движок. Выход по-прежнему «одна
//! запись на sid» — национальная вариация это и есть отдельный sid.
//!
//! Что НЕ вычислилось (обращения к состоянию движка в условии) — пропускается
//! с пометкой в `notes`, молча не теряется. Политика для невычислимого `if`
//! оставлена прежней: then пропускается, else применяется как общий путь.

use crate::eval::{eval, parse_global_consts, Scope, Value};
use crate::lex::{tokenize, toks_text, Tok};
use anyhow::{bail, Context};
use data::{SpecDb, UnitSpec, WeaponSpec};
use std::collections::BTreeMap;
use std::path::Path;

/// sid наёмничьих вариантов: `unit.script:613-614` — единственное место, где
/// взводится `bmercenary` для прототипа (`StrExists(sid,'dip') and (sid=…)`).
pub const MERCENARY_SIDS: [&str; 8] = [
    "roundshierdip",
    "lightinfantrydip",
    "archerdip",
    "grenadierdip",
    "cossacksichdip",
    "dragoon18dip",
    "archerturdip",
    "lightcavalrydip",
];

/// Национальный суффикс sid: три последних символа, если sid длиннее трёх
/// (unit.script:621-623). Иначе — пустая строка (`var nation : String;`).
pub fn nation_of(sid: &str) -> &str {
    // По СИМВОЛАМ, а не по байтам: `SubStr` движка считает символы, и на
    // не-ASCII sid из мода резка по байтам дала бы панику посреди символа.
    // На штатном корпусе все 125 sid — ASCII, разницы нет.
    let mut it = sid.char_indices().rev();
    match (it.next(), it.next(), it.next(), it.next()) {
        (Some(_), Some(_), Some((i, _)), Some(_)) => &sid[i..],
        _ => "",
    }
}

/// Полный проход: файлы игры -> SpecDb.
pub fn extract_game(game_dir: &Path) -> anyhow::Result<SpecDb> {
    let scripts = game_dir.join("data").join("scripts");
    let unit = read_lossy(&scripts.join("lib").join("unit.script"))?;
    let global = read_lossy(&scripts.join("dmscript.global"))?;
    let mut db = extract_from_sources(&unit, &global)?;
    // Скорость хода и поворота живут не в скриптах, а в данных анимации
    // (`refspeed.acl` через `.prop` → `acl.lib` → `<юнит>.acl`) — см.
    // [`crate::acl`]. Без папки игры ключи `acl.*` просто не появятся.
    crate::acl::attach(&mut db, game_dir);
    // Темп удара при `pause = 0` тоже живёт в данных анимации: длина петли
    // `attackN` (кирпич N-K26) — см. [`crate::acl::attach_attack_cycles`].
    crate::acl::attach_attack_cycles(&mut db, game_dir);
    // Точки выхода и габарит корпуса — свойства ОБЪЕКТА из
    // `data/game/var/objcustom.cfg` ([`crate::objcustom`]): у юнитов
    // `ExitPoints` есть только у парома (аппарель, `:26628-26639`), а
    // `CustomAABB` — у девяти кораблей (кирпич N-K81b).
    let custom = crate::objcustom::read(game_dir);
    for (sid, spec) in db.units.iter_mut() {
        let Some(obj) = custom.get(sid.as_str()) else {
            continue;
        };
        if let Some(e) = &obj.exit {
            spec.exit_points = e.all.clone();
            if !e.exact {
                spec.notes
                    .push("ExitPoints: координата округлена до сотых".into());
            }
        }
        spec.custom_aabb = obj.custom_aabb;
    }
    Ok(db)
}

/// Скрипты в CP1251 (русские комментарии) — читаем с lossy-декодированием:
/// мусор остаётся только внутри комментариев и выбрасывается лексером.
pub(crate) fn read_lossy(path: &Path) -> anyhow::Result<String> {
    let bytes =
        std::fs::read(path).with_context(|| format!("чтение скрипта: {}", path.display()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Разбор из строк (для тестов без файлов игры).
pub fn extract_from_sources(unit_script: &str, dmscript_global: &str) -> anyhow::Result<SpecDb> {
    let mut consts = parse_global_consts(dmscript_global);
    let toks = tokenize(unit_script);
    let case_start =
        find_master_case(&toks).context("не найден 'case objprop.sid of' в unit.script")?;
    collect_inline_consts(&toks[..case_start], &mut consts);
    let mut p = Parser {
        t: &toks,
        i: case_start,
        consts: &consts,
    };
    p.master_case()
}

/// Индекс токена сразу после первого `case objprop.sid of`.
pub(crate) fn find_master_case(toks: &[Tok]) -> Option<usize> {
    toks.windows(5)
        .position(|w| {
            w[0].is_kw("case")
                && w[1].is_kw("objprop")
                && w[2].is_sym(".")
                && w[3].is_kw("sid")
                && w[4].is_kw("of")
        })
        .map(|i| i + 5)
}

/// Локальные константы файла до мастер-case: `const default = -1;` и т.п.
pub(crate) fn collect_inline_consts(toks: &[Tok], table: &mut BTreeMap<String, Value>) {
    let mut i = 0;
    while i + 3 < toks.len() {
        if toks[i].is_kw("const") {
            if let (Tok::Ident(name), true) = (&toks[i + 1], toks[i + 2].is_sym("=")) {
                let start = i + 3;
                let mut j = start;
                while j < toks.len() && !toks[j].is_sym(";") {
                    j += 1;
                }
                let locals = BTreeMap::new();
                let scope = Scope {
                    consts: table,
                    locals: &locals,
                };
                if let Ok(v) = eval(&toks[start..j], &scope) {
                    table.insert(name.to_ascii_lowercase(), v);
                }
                i = j;
                continue;
            }
        }
        i += 1;
    }
}

/// Накопитель спека одного sid.
#[derive(Clone, Default)]
struct Builder {
    maxhp: Option<i64>,
    price: Option<Vec<i64>>,
    protection: Option<Vec<i64>>,
    material_can_kill: Option<Vec<i64>>,
    weapons: BTreeMap<i64, WeaponSpec>,
    extra: BTreeMap<String, i64>,
    extra_named: BTreeMap<String, String>,
    notes: Vec<String>,
    locals: BTreeMap<String, Value>,
}

impl Builder {
    /// Накопитель с именами, известными движку на входе в ветку:
    /// `sid`, `nation`, `bmercenary` и путь `objprop.sid`/`objbase.sid`
    /// (unit.script:605-623).
    fn for_sid(sid: &str) -> Builder {
        let mut b = Builder::default();
        let sid_v = Value::Str(sid.to_string());
        b.locals.insert("sid".into(), sid_v.clone());
        b.locals.insert("objprop.sid".into(), sid_v.clone());
        b.locals.insert("objbase.sid".into(), sid_v);
        b.locals.insert(
            "nation".into(),
            Value::Str(nation_of(sid).to_ascii_lowercase()),
        );
        b.locals.insert(
            "bmercenary".into(),
            Value::Bool(MERCENARY_SIDS.contains(&sid)),
        );
        b
    }

    fn to_spec(&self, sid: &str) -> UnitSpec {
        let mut extra = self.extra.clone();
        // aiforce по умолчанию 0. `TObjProp.Create` его НЕ задаёт (в отличие от
        // `airole := gc_ai_unit_none`, classes.script:3656-3668), а мастер-`case`
        // присваивает лишь части юнитов. Пять «нулей без присваивания» —
        // `mortar` (usage supermortar), `dragoonpol`, `dragoon18net`,
        // `dragoon18pie`, `lightcavalry` — и все корабли/здания/`field`/`unitbox`
        // это ФАКТ оригинала, а не пропуск разведки (спека ai-army.md §6.2,
        // тест §12.15). Делаем его явным, чтобы `myForce`/`enForce` считались
        // от нуля, а не от отсутствующего ключа.
        extra.entry("aiforce".to_string()).or_insert(0);
        UnitSpec {
            sid: sid.to_string(),
            maxhp: self.maxhp.unwrap_or(0),
            price: self.price.clone().unwrap_or_default(),
            protection: self.protection.clone().unwrap_or_default(),
            material_can_kill: self.material_can_kill.clone().unwrap_or_default(),
            weapons: self.weapons.values().cloned().collect(),
            extra,
            extra_named: self.extra_named.clone(),
            notes: self.notes.clone(),
            // Из `objcustom.cfg`, а не из скрипта — заполняет [`extract_game`].
            exit_points: Vec::new(),
            custom_aabb: None,
        }
    }

    /// Кладёт целое в extra, вытесняя строковый дубль (и наоборот).
    fn put_int(&mut self, key: &str, v: i64) {
        self.extra_named.remove(key);
        self.extra.insert(key.to_string(), v);
    }

    fn put_named(&mut self, key: &str, v: String) {
        self.extra.remove(key);
        self.extra_named.insert(key.to_string(), v);
    }
}

struct Parser<'a> {
    t: &'a [Tok],
    i: usize,
    consts: &'a BTreeMap<String, Value>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }

    fn eat_semis(&mut self) {
        while matches!(self.peek(), Some(t) if t.is_sym(";")) {
            self.i += 1;
        }
    }

    /// Окно токенов вокруг текущей позиции — для сообщений об ошибках.
    fn window(&self) -> String {
        let lo = self.i.saturating_sub(4);
        let hi = (self.i + 8).min(self.t.len());
        toks_text(&self.t[lo..hi])
    }

    fn eval_in(&self, b: &Builder, toks: &[Tok]) -> Result<Value, String> {
        let scope = Scope {
            consts: self.consts,
            locals: &b.locals,
        };
        eval(toks, &scope)
    }

    /// Пропуск оператора без записи в спек (ветка, которую движок не выбрал).
    /// Локали клонируются: объявления невыбранной ветки не текут наружу.
    fn skip_stmt(&mut self, b: &Builder) -> anyhow::Result<()> {
        let mut scratch = b.clone();
        self.stmt(&mut scratch, false)
    }

    /// Главный цикл: ветки мастер-case до закрывающего `end`.
    fn master_case(&mut self) -> anyhow::Result<SpecDb> {
        let mut db = SpecDb::default();
        loop {
            self.eat_semis();
            let Some(tok) = self.peek() else {
                bail!("EOF внутри мастер-case");
            };
            if tok.is_kw("end") {
                self.i += 1;
                break;
            }
            if tok.is_kw("else") {
                // else-клауза case: юнит не найден — к спекам не относится
                self.i += 1;
                loop {
                    self.eat_semis();
                    match self.peek() {
                        None => bail!("EOF в else-клаузе мастер-case"),
                        Some(t) if t.is_kw("end") => break,
                        _ => self.stmt(&mut Builder::default(), false)?,
                    }
                }
                continue;
            }
            // метки ветки: 'sid1', 'sid2', ... :
            let mut sids: Vec<String> = Vec::new();
            loop {
                match self.peek() {
                    Some(Tok::Str(s)) => {
                        sids.push(s.clone());
                        self.i += 1;
                    }
                    _ => bail!("ожидался sid-литерал в метке ветки: …{}…", self.window()),
                }
                match self.peek() {
                    Some(t) if t.is_sym(",") => self.i += 1,
                    Some(t) if t.is_sym(":") => {
                        self.i += 1;
                        break;
                    }
                    _ => bail!("ожидались ',' или ':' после метки: …{}…", self.window()),
                }
            }
            // Тело ветки исполняется отдельно на каждый sid: вложенные
            // ветвления по nation/sid/bmercenary разные, а начало общее.
            let body_at = self.i;
            for sid in &sids {
                self.i = body_at;
                let mut b = Builder::for_sid(sid);
                self.stmt(&mut b, true)?;
                db.units.insert(sid.clone(), b.to_spec(sid));
            }
        }
        Ok(db)
    }

    /// Один оператор. apply=false — структурный пропуск (без записи в спек).
    fn stmt(&mut self, b: &mut Builder, apply: bool) -> anyhow::Result<()> {
        let Some(tok) = self.peek() else {
            bail!("EOF вместо оператора");
        };
        if tok.is_kw("begin") {
            self.i += 1;
            loop {
                self.eat_semis();
                match self.peek() {
                    None => bail!("незакрытый begin"),
                    Some(t) if t.is_kw("end") => {
                        self.i += 1;
                        return Ok(());
                    }
                    _ => self.stmt(b, apply)?,
                }
            }
        }
        if tok.is_kw("case") {
            self.i += 1;
            return self.case_stmt(b, apply);
        }
        if tok.is_kw("if") {
            self.i += 1;
            let cond = self.capture_until_kw("then")?;
            let take = match self.eval_in(b, &cond) {
                Ok(Value::Bool(v)) => Some(v),
                _ => None,
            };
            if take == Some(true) {
                self.stmt(b, apply)?;
            } else {
                self.skip_stmt(b)?;
            }
            let mut has_else = false;
            if matches!(self.peek(), Some(t) if t.is_kw("else")) {
                self.i += 1;
                has_else = true;
                if take == Some(true) {
                    self.skip_stmt(b)?;
                } else {
                    // условие ложно — else и есть путь движка; условие не
                    // вычислилось — else берём как общий путь (см. док модуля)
                    self.stmt(b, apply)?;
                }
            }
            if apply && take.is_none() {
                b.notes.push(format!(
                    "if ({}): условие не вычислено, then-ветка пропущена{}",
                    toks_text(&cond),
                    if has_else {
                        ", else применён"
                    } else {
                        ""
                    }
                ));
            }
            return Ok(());
        }
        if tok.is_kw("var") {
            // `var weapInd : Integer = 1;` -> локальная константа ветки
            self.i += 1;
            let start = self.i;
            while !matches!(self.peek(), None | Some(Tok::Sym(";"))) {
                self.i += 1;
            }
            let decl = &self.t[start..self.i];
            if decl.len() >= 4 && decl[1].is_sym(":") && decl[3].is_sym("=") {
                if let Tok::Ident(name) = &decl[0] {
                    let name = name.to_ascii_lowercase();
                    match self.eval_in(b, &decl[4..]) {
                        Ok(v) => {
                            b.locals.insert(name, v);
                        }
                        // объявление без вычислимого значения обязано СТЕРЕТЬ
                        // прежнее: иначе переменная внешней ветки протекла бы
                        Err(_) => {
                            b.locals.remove(&name);
                        }
                    }
                }
            }
            return Ok(());
        }
        if tok.is_kw("const") {
            self.i += 1;
            let start = self.i;
            while !matches!(self.peek(), None | Some(Tok::Sym(";"))) {
                self.i += 1;
            }
            let decl = &self.t[start..self.i];
            if decl.len() >= 3 && decl[1].is_sym("=") {
                if let Tok::Ident(name) = &decl[0] {
                    if let Ok(v) = self.eval_in(b, &decl[2..]) {
                        b.locals.insert(name.to_ascii_lowercase(), v);
                    }
                }
            }
            return Ok(());
        }
        if tok.is_kw("break") {
            self.i += 1;
            return Ok(());
        }
        if tok.is_kw("for") || tok.is_kw("while") {
            let kw = if tok.is_kw("for") { "for" } else { "while" };
            self.i += 1;
            let _head = self.capture_until_kw("do")?;
            self.skip_stmt(b)?;
            if apply {
                b.notes.push(format!("{kw}-цикл пропущен"));
            }
            return Ok(());
        }
        if tok.is_kw("repeat") {
            self.i += 1;
            loop {
                self.eat_semis();
                match self.peek() {
                    None => bail!("незакрытый repeat"),
                    Some(t) if t.is_kw("until") => {
                        self.i += 1;
                        break;
                    }
                    _ => self.skip_stmt(b)?,
                }
            }
            let _cond = self.capture_value();
            if apply {
                b.notes.push("repeat-цикл пропущен".into());
            }
            return Ok(());
        }
        if let Tok::Ident(name) = tok {
            let name = name.clone();
            if matches!(self.t.get(self.i + 1), Some(t) if t.is_sym("(")) {
                // вызов процедуры
                self.i += 2;
                let args = self.call_args()?;
                if apply {
                    self.handle_call(b, &name, &args);
                }
                return Ok(());
            }
            // присваивание path := value
            return self.assign(b, apply);
        }
        // незнакомый одиночный токен — съесть, чтобы не зациклиться
        self.i += 1;
        Ok(())
    }

    /// `case <expr> of <метки> : <stmt>; … [else <stmt>] end;`
    ///
    /// Селектор вычислим (`nation`, `objprop.sid`) — исполняется ровно
    /// совпавшая ветка, как в движке. Не вычислим — всё тело пропускается с
    /// пометкой (метки перечисляются, чтобы вариации были видны).
    fn case_stmt(&mut self, b: &mut Builder, apply: bool) -> anyhow::Result<()> {
        let sel_toks = self.capture_until_kw("of")?;
        let Ok(sel) = self.eval_in(b, &sel_toks) else {
            let labels = self.skip_case_body()?;
            if apply {
                let mut shown: Vec<String> = labels.iter().take(10).cloned().collect();
                if labels.len() > 10 {
                    shown.push("…".into());
                }
                b.notes.push(format!(
                    "case ({}) пропущен — селектор не вычислен, вариации для: {}",
                    toks_text(&sel_toks),
                    shown.join(", ")
                ));
            }
            return Ok(());
        };
        let mut matched = false;
        loop {
            self.eat_semis();
            let Some(tok) = self.peek() else {
                bail!("EOF внутри case");
            };
            if tok.is_kw("end") {
                self.i += 1;
                return Ok(());
            }
            if tok.is_kw("else") {
                self.i += 1;
                if matched {
                    self.skip_stmt(b)?;
                } else {
                    matched = true;
                    self.stmt(b, apply)?;
                }
                continue;
            }
            let labels = self.case_labels(b)?;
            let hit = !matched && labels.iter().any(|l| l.as_ref() == Some(&sel));
            if hit {
                matched = true;
                self.stmt(b, apply)?;
            } else {
                self.skip_stmt(b)?;
            }
        }
    }

    /// Метки ветки case до `:` — вычисленные значения (None — не вычислилось).
    fn case_labels(&mut self, b: &Builder) -> anyhow::Result<Vec<Option<Value>>> {
        let mut out = Vec::new();
        loop {
            let start = self.i;
            let mut depth = 0i32;
            while let Some(t) = self.peek() {
                if depth == 0 && (t.is_sym(",") || t.is_sym(":")) {
                    break;
                }
                if t.is_sym("(") || t.is_sym("[") {
                    depth += 1;
                } else if t.is_sym(")") || t.is_sym("]") {
                    depth -= 1;
                }
                self.i += 1;
            }
            if start == self.i {
                bail!("пустая метка case: …{}…", self.window());
            }
            out.push(self.eval_in(b, &self.t[start..self.i]).ok());
            match self.peek() {
                Some(t) if t.is_sym(",") => self.i += 1,
                Some(t) if t.is_sym(":") => {
                    self.i += 1;
                    return Ok(out);
                }
                _ => bail!("ожидались ',' или ':' в метке case: …{}…", self.window()),
            }
        }
    }

    /// Токены до ключевого слова `kw` (само слово съедается, не возвращается).
    fn capture_until_kw(&mut self, kw: &str) -> anyhow::Result<Vec<Tok>> {
        let start = self.i;
        while let Some(t) = self.peek() {
            if t.is_kw(kw) {
                let out = self.t[start..self.i].to_vec();
                self.i += 1;
                return Ok(out);
            }
            self.i += 1;
        }
        bail!("не найдено ключевое слово '{kw}'")
    }

    /// Структурный пропуск тела case после `of` до его `end`.
    /// Возвращает строковые метки верхнего уровня (для пометки).
    fn skip_case_body(&mut self) -> anyhow::Result<Vec<String>> {
        let mut depth = 0usize;
        let mut labels = Vec::new();
        while let Some(t) = self.peek() {
            if t.is_kw("begin") || t.is_kw("case") {
                depth += 1;
            } else if t.is_kw("end") {
                if depth == 0 {
                    self.i += 1;
                    return Ok(labels);
                }
                depth -= 1;
            } else if depth == 0 {
                if let Tok::Str(s) = t {
                    labels.push(format!("'{s}'"));
                }
            }
            self.i += 1;
        }
        bail!("незакрытый вложенный case")
    }

    /// Токены значения до `;` / `else` / `end` на нулевой глубине скобок
    /// (терминатор не съедается).
    fn capture_value(&mut self) -> Vec<Tok> {
        let start = self.i;
        let mut depth = 0i32;
        while let Some(t) = self.peek() {
            if depth == 0 && (t.is_sym(";") || t.is_kw("else") || t.is_kw("end")) {
                break;
            }
            if t.is_sym("(") || t.is_sym("[") {
                depth += 1;
            } else if t.is_sym(")") || t.is_sym("]") {
                depth -= 1;
            }
            self.i += 1;
        }
        self.t[start..self.i].to_vec()
    }

    /// Аргументы вызова: группы токенов между запятыми верхнего уровня;
    /// закрывающая `)` съедается.
    fn call_args(&mut self) -> anyhow::Result<Vec<Vec<Tok>>> {
        let mut groups: Vec<Vec<Tok>> = Vec::new();
        let mut cur: Vec<Tok> = Vec::new();
        let mut depth = 0i32;
        while let Some(t) = self.peek() {
            if depth == 0 && t.is_sym(")") {
                self.i += 1;
                if !cur.is_empty() || !groups.is_empty() {
                    groups.push(cur);
                }
                return Ok(groups);
            }
            if depth == 0 && t.is_sym(",") {
                groups.push(std::mem::take(&mut cur));
                self.i += 1;
                continue;
            }
            if t.is_sym("(") || t.is_sym("[") {
                depth += 1;
            } else if t.is_sym(")") || t.is_sym("]") {
                depth -= 1;
            }
            cur.push(t.clone());
            self.i += 1;
        }
        bail!("незакрытый список аргументов: …{}…", self.window())
    }

    /// Целочисленный аргумент вызова; при неудаче -1 и пометка.
    fn arg_int(&self, b: &mut Builder, fname: &str, idx: usize, toks: &[Tok]) -> i64 {
        match self.eval_in(b, toks).and_then(|v| {
            v.as_int()
                .ok_or_else(|| format!("нецелое значение {}", v.render()))
        }) {
            Ok(n) => n,
            Err(e) => {
                b.notes.push(format!(
                    "{fname}: аргумент #{idx} не вычислен ({}): {e}",
                    toks_text(toks)
                ));
                -1
            }
        }
    }

    fn handle_call(&self, b: &mut Builder, name: &str, args: &[Vec<Tok>]) {
        let expect = |b: &mut Builder, n: usize| -> bool {
            if args.len() == n {
                true
            } else {
                b.notes.push(format!(
                    "{name}: ожидалось {n} аргументов, найдено {}",
                    args.len()
                ));
                false
            }
        };
        match name.to_ascii_lowercase().as_str() {
            // (objprop, objbase, index, damage, pause, radiusmin, radiusmax,
            //  detectradiusmin, detectradiusmax, kind, bSearchMinAttackRadius)
            "setobjbaseweapon" => {
                if !expect(b, 11) {
                    return;
                }
                let ints: Vec<i64> = (2..9).map(|k| self.arg_int(b, name, k, &args[k])).collect();
                let index = ints[0];
                // kind: имя константы оставляем строкой; default/-1 = «не менять»
                let kind: Option<String> = match args[9].as_slice() {
                    [Tok::Ident(id)] if id.eq_ignore_ascii_case("default") => None,
                    [Tok::Ident(id)] => Some(id.clone()),
                    other => match self.eval_in(b, other) {
                        Ok(v) if v.as_int() == Some(-1) => None,
                        Ok(v) => Some(v.render()),
                        Err(_) => Some(toks_text(other)),
                    },
                };
                let flag: Option<bool> = match self.eval_in(b, &args[10]) {
                    Ok(Value::Bool(v)) => Some(v),
                    _ => {
                        b.notes.push(format!(
                            "{name}: bSearchMinAttackRadius не вычислен: {}",
                            toks_text(&args[10])
                        ));
                        None
                    }
                };
                let w = b.weapons.entry(index).or_insert_with(|| WeaponSpec {
                    args: vec![-1; 7],
                    kind: String::new(),
                    flag: false,
                });
                for (slot, v) in w.args.iter_mut().zip(&ints) {
                    if *v != -1 {
                        *slot = *v;
                    }
                }
                w.args[0] = index;
                if let Some(k) = kind {
                    w.kind = k;
                }
                if let Some(f) = flag {
                    w.flag = f;
                }
            }
            // (objbase, food, wood, stone, gold, iron, coal)
            "setobjbaseprice" => {
                if !expect(b, 7) {
                    return;
                }
                let vals = (1..7).map(|k| self.arg_int(b, name, k, &args[k])).collect();
                b.price = Some(vals);
            }
            // (objbase, pike, sword, bullet, cannister, arrow, cannonball)
            "setobjbaseprotection" => {
                if !expect(b, 7) {
                    return;
                }
                let vals = (1..7).map(|k| self.arg_int(b, name, k, &args[k])).collect();
                b.protection = Some(vals);
            }
            // (objprop, material, ck0, ck1, ck2, ck3, ck4)
            "setobjbasematerialcankill" => {
                if !expect(b, 7) {
                    return;
                }
                let vals = (1..7).map(|k| self.arg_int(b, name, k, &args[k])).collect();
                b.material_can_kill = Some(vals);
            }
            // (objprop, objbase, searchradius, buildtime, vision, score); -1 = «не менять»
            "setobjbasesearchbuildvisionscore" => {
                if !expect(b, 6) {
                    return;
                }
                for (key, k) in ["searchradius", "buildtime", "vision", "score"]
                    .into_iter()
                    .zip(2..6)
                {
                    match self.eval_in(b, &args[k]) {
                        Ok(v) if v.as_int() == Some(-1) => {}
                        Ok(v) => match v.as_int() {
                            Some(n) => b.put_int(key, n),
                            None => b.put_named(key, v.render()),
                        },
                        Err(_) => b.put_named(key, toks_text(&args[k])),
                    }
                }
            }
            _ => b
                .notes
                .push(format!("вызов {name}(…) пропущен (не спековый)")),
        }
    }

    /// Присваивание `objprop.x[индекс].y := значение;`.
    fn assign(&mut self, b: &mut Builder, apply: bool) -> anyhow::Result<()> {
        // путь
        let mut segments: Vec<String> = Vec::new();
        let root = match self.peek() {
            Some(Tok::Ident(s)) => {
                let root = s.clone();
                self.i += 1;
                root
            }
            _ => bail!("ожидался путь присваивания: …{}…", self.window()),
        };
        loop {
            match self.peek() {
                Some(t) if t.is_sym(".") => {
                    self.i += 1;
                    match self.peek() {
                        Some(Tok::Ident(s)) => {
                            segments.push(s.to_ascii_lowercase());
                            self.i += 1;
                        }
                        _ => bail!("ожидалось имя поля: …{}…", self.window()),
                    }
                }
                Some(t) if t.is_sym("[") => {
                    self.i += 1;
                    let idx_toks = self.capture_index()?;
                    let idx = match self.eval_in(b, &idx_toks).ok().and_then(|v| v.as_int()) {
                        Some(n) => n.to_string(),
                        None => toks_text(&idx_toks),
                    };
                    let last = segments.pop().unwrap_or_default();
                    segments.push(format!("{last}[{idx}]"));
                }
                Some(t) if t.is_sym(":=") => {
                    self.i += 1;
                    break;
                }
                _ => bail!("ожидалось ':=' в присваивании: …{}…", self.window()),
            }
        }
        let value = self.capture_value();
        if !apply {
            return Ok(());
        }
        let root_l = root.to_ascii_lowercase();
        if root_l != "objprop" && root_l != "objbase" {
            // локальная переменная (weapInd и т.п.)
            if segments.is_empty() {
                match self.eval_in(b, &value) {
                    Ok(v) => {
                        b.locals.insert(root_l, v);
                    }
                    Err(_) => {
                        b.locals.remove(&root_l);
                    }
                }
            }
            return Ok(());
        }
        let key = segments.join(".");
        // Самоссылка `objprop.X := objprop.X or (…)`: цепочка накапливает
        // маску, и без подстановки уже накопленного значения каждая строка
        // затирала бы предыдущую (`attmask` мушкетёра XVIII приезжал одним
        // битом вместо двух — `weapon-slots.md` §8.3, дефект D4).
        //
        // Подставляется РОВНО ключ левой части (в обоих написаниях корня) и
        // ничего больше: чужие поля в правой части как были невычислимыми, так
        // и остаются. Значение по умолчанию — 0, потому что `gObjProp`
        // обнуляется перед `_unit_InitBase` (player.script:160, 194); в
        // разбираемом мастер-`case` самоссылка встречается только у `attmask`
        // (unit.script:944-945, 1008-1010, 1238-1240, 1676-1678, 1941-1942).
        let self_paths = [format!("objprop.{key}"), format!("objbase.{key}")];
        let prev = b.extra.get(&key).copied().unwrap_or(0);
        for p in &self_paths {
            b.locals.insert(p.clone(), Value::int(i128::from(prev)));
        }
        let evaled = self.eval_in(b, &value);
        for p in &self_paths {
            b.locals.remove(p);
        }
        if root_l == "objbase" && key == "maxhp" {
            match evaled.as_ref().ok().and_then(|v| v.as_int()) {
                Some(n) => {
                    b.maxhp = Some(n);
                    return Ok(());
                }
                None => {
                    b.put_named("maxhp", toks_text(&value));
                    return Ok(());
                }
            }
        }
        match evaled {
            Ok(Value::Bool(v)) => b.put_int(&key, i64::from(v)),
            Ok(v) => match v.as_int() {
                Some(n) => b.put_int(&key, n),
                None => b.put_named(&key, v.render()),
            },
            // `_misc_PixelsToTiles(expr)` — конверсия движка px -> тайлы;
            // сам аргумент в пикселях целый и точный: кладём его как
            // `<key>_px` (radius -> radius_px и т.п.), конверсия в тайлы —
            // забота потребителя (sim::classgen, fixed-point).
            Err(_) => match self.eval_pixels(b, &value) {
                Some(px) => b.put_int(&format!("{key}_px"), px),
                None => b.put_named(&key, toks_text(&value)),
            },
        }
        Ok(())
    }

    /// Значение вида `_misc_PixelsToTiles(<целое конст-выражение>)` -> px.
    fn eval_pixels(&self, b: &Builder, toks: &[Tok]) -> Option<i64> {
        match toks {
            [Tok::Ident(f), open, inner @ .., close]
                if f.eq_ignore_ascii_case("_misc_pixelstotiles")
                    && open.is_sym("(")
                    && close.is_sym(")") =>
            {
                self.eval_in(b, inner).ok()?.as_int()
            }
            _ => None,
        }
    }

    /// Токены индекса до закрывающей `]` (съедается).
    fn capture_index(&mut self) -> anyhow::Result<Vec<Tok>> {
        let start = self.i;
        let mut depth = 0i32;
        while let Some(t) = self.peek() {
            if depth == 0 && t.is_sym("]") {
                let out = self.t[start..self.i].to_vec();
                self.i += 1;
                return Ok(out);
            }
            if t.is_sym("(") || t.is_sym("[") {
                depth += 1;
            } else if t.is_sym(")") || t.is_sym("]") {
                depth -= 1;
            }
            self.i += 1;
        }
        bail!("незакрытый индекс '['")
    }
}
