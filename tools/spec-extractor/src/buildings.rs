//! Извлечение спеков ЗДАНИЙ из `lib/unit.script`.
//!
//! Здания живут не в мастер-`case objprop.sid of` (там только юниты), а в трёх
//! блоках `if (bCheckBuilding) then begin … end` внутри той же процедуры
//! `_unit_InitBase` (unit.script:2106, 2333, 2534):
//!
//! * блок 1 — «общие» здания шести культурных наборов: `for i:=0 to 5 do`
//!   задаёт `commonsid` = eur/rus/tur/spa/ukr/por и булевы `commonrus` и т.п.,
//!   ветки — `case objprop.sid of commonsid+'mil' : …` (unit.script:2113-2141);
//! * блок 2 — «национальные» здания: `for i:=0 to gc_MaxCountryCount-1 do`,
//!   `_country_GetSIDByID(i, csid)`, ветки `csid+'cen'`, `csid+'hou'`, … с
//!   вложенным `case i of aus : … fra : …` для национальных отклонений
//!   (unit.script:2339-2371);
//! * блок 3 — сценарные объекты `mis*` (unit.script:2534-2587).
//!
//! Поэтому здесь — не «пропускающий» разбор ветки (как у юнитов в
//! [`crate::extract`]), а маленький интерпретатор: он РАСКРУЧИВАЕТ циклы,
//! вычисляет метки-выражения и выбирает ветки вложенных `case`/`if` по
//! известным значениям. Всё, что не вычислилось, попадает в
//! `BuildingSpec.notes` — молча не теряется.
//!
//! Одно намеренное отступление от буквального исполнения: переменная-флаг
//! `bCheckBuilding` («объект ещё не опознан») при ЧТЕНИИ всегда True, а записи
//! в неё игнорируются. Движок ею останавливает перебор на первом совпавшем
//! sid; нам нужно ровно обратное — обойти ВСЕ ветки и выдать спек каждому sid.
//!
//! # Ключ справочника — пара (нация, sid)
//!
//! `_unit_InitBase(incid, inid)` вызывается по разу на каждую нацию: sid
//! берётся из ростера этой нации (`gCountry[incid].members[inid]`,
//! unit.script:597), а сам `incid` тут же раскладывается в двадцать четыре
//! булевых флага `_country_IDToBoolean(incid, aus, fra, …, lit)`
//! (unit.script:2100-2101). Ветки зданий этими флагами пользуются — значит
//! одному sid могут отвечать разные наборы чисел. Поэтому раскрутка идёт
//! ДВАЖДЫ ПО ДВАДЦАТЬ ЧЕТЫРЕ: цикл по `cid`, внутри — обычный обход блоков с
//! уже связанными флагами нации.
//!
//! Отсюда же фильтр по ростеру: спек попадает в справочник, только если этот
//! sid действительно есть в `gCountry[cid].members`. Без фильтра справочник
//! наполняется «призраками» — sid, которые собираются конкатенацией меток, но
//! в игре не инициализируются ни разу: `misdip` (блок 2 при `incid = mis` не
//! исполняется вовсе, unit.script:2103), `ukrmil`, `porgol`, `spatow` (у этих
//! наций общее здание носит другой префикс, country.script:2836-2871).

use crate::eval::{eval, Scope, Value};
use crate::lex::{toks_text, Tok};
use anyhow::bail;
use data::{BuildingDb, BuildingSpec, WeaponSpec};
use std::collections::BTreeMap;

/// Флаг «объект ещё не опознан» — читается как True, записи игнорируются.
const CHECK_FLAG: &str = "bcheckbuilding";

/// sid наций по cid — те же константы, что объявлены в самом блоке 2
/// (unit.script:2339-2362: `const aus = 0; … const lit = 23;`) и что
/// раздаёт `_country_GetSIDByID` (country.script).
pub const COUNTRY_SIDS: [&str; 24] = [
    "aus", "fra", "eng", "spa", "rus", "ukr", "pol", "swe", "pru", "ven", "tur", "alg", "mis",
    "net", "den", "por", "pie", "sax", "bav", "hun", "swi", "sco", "tat", "lit",
];

/// Ограничитель раскрутки циклов — защита от `for` с вычисляемыми границами.
const MAX_LOOP: i64 = 64;

/// Накопитель спека одной ветки.
#[derive(Clone, Default)]
struct Builder {
    maxhp: Option<i64>,
    price: Option<Vec<i64>>,
    protection: Option<Vec<i64>>,
    material_can_kill: Option<Vec<i64>>,
    weapons: BTreeMap<i64, WeaponSpec>,
    buildtime: Option<i64>,
    costpercent: Option<i64>,
    score: Option<i64>,
    usage: Option<i64>,
    capture: bool,
    extra: BTreeMap<String, i64>,
    extra_named: BTreeMap<String, String>,
    notes: Vec<String>,
}

impl Builder {
    fn to_spec(&self, cid: u8, sid: &str) -> BuildingSpec {
        BuildingSpec {
            cid,
            sid: sid.to_string(),
            maxhp: self.maxhp.unwrap_or(0),
            price: self.price.clone().unwrap_or_default(),
            protection: self.protection.clone().unwrap_or_default(),
            material_can_kill: self.material_can_kill.clone().unwrap_or_default(),
            weapons: self.weapons.values().cloned().collect(),
            buildtime: self.buildtime.unwrap_or(-1),
            costpercent: self.costpercent.unwrap_or(-1),
            score: self.score.unwrap_or(-1),
            usage: self.usage.unwrap_or(-1),
            capture: self.capture,
            mask: Vec::new(),
            // точки выхода и ручные точки строителя живут в objcustom.cfg,
            // не в скриптах — их подставляет [`crate::extract_buildings`]
            exit_point: None,
            exit_point_prev: None,
            exit_points: Vec::new(),
            builder_points: Vec::new(),
            resource_point: None,
            // `DefaultRollAngle` — свойство `.prop`, не скрипта; подставляет
            // [`crate::extract_buildings`] через [`crate::props::roll_for`].
            roll_deg: 0,
            // Короб коллизии — тоже свойство `.prop`; подставляет
            // [`crate::extract_buildings`] через [`crate::props::aabb_for`].
            aabb: None,
            extra: self.extra.clone(),
            extra_named: self.extra_named.clone(),
            notes: self.notes.clone(),
        }
    }

    fn put_int(&mut self, key: &str, v: i64) {
        self.extra_named.remove(key);
        self.extra.insert(key.to_string(), v);
    }

    fn put_named(&mut self, key: &str, v: String) {
        self.extra.remove(key);
        self.extra_named.insert(key.to_string(), v);
    }
}

/// Интерпретатор блоков зданий; один проход = одна нация.
struct Interp<'a> {
    t: &'a [Tok],
    i: usize,
    consts: &'a BTreeMap<String, Value>,
    /// Нация текущего прохода (`incid` оригинала).
    cid: u8,
    /// Готовые спеки прохода: sid -> накопитель на момент выхода из ветки.
    out: BTreeMap<String, BuildingSpec>,
}

/// Область видимости интерпретатора: собственные переменные + константы файла.
type Locals = BTreeMap<String, Value>;

impl Interp<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }

    fn eat_semis(&mut self) {
        while matches!(self.peek(), Some(t) if t.is_sym(";")) {
            self.i += 1;
        }
    }

    fn eval_in(&self, locals: &Locals, toks: &[Tok]) -> Result<Value, String> {
        eval(
            toks,
            &Scope {
                consts: self.consts,
                locals,
            },
        )
    }

    /// Один оператор. `b = None` — структурный пропуск (мы вне ветки sid).
    fn stmt(&mut self, locals: &mut Locals, b: Option<&mut Builder>) -> anyhow::Result<()> {
        let Some(tok) = self.peek().cloned() else {
            bail!("EOF вместо оператора");
        };
        if tok.is_kw("begin") {
            self.i += 1;
            let mut b = b;
            loop {
                self.eat_semis();
                match self.peek() {
                    None => bail!("незакрытый begin"),
                    Some(t) if t.is_kw("end") => {
                        self.i += 1;
                        return Ok(());
                    }
                    _ => self.stmt(locals, b.as_deref_mut())?,
                }
            }
        }
        if tok.is_kw("case") {
            self.i += 1;
            return self.case_stmt(locals, b);
        }
        if tok.is_kw("if") {
            self.i += 1;
            let cond = self.capture_until_kw("then")?;
            let value = self.eval_in(locals, &cond);
            // Условие вычислилось — исполняем нужную ветку целиком; нет —
            // then пропускаем, else применяем (политика [`crate::extract`]).
            let take_then = match &value {
                Ok(Value::Bool(v)) => Some(*v),
                _ => None,
            };
            let mut b = b;
            match take_then {
                Some(true) => self.stmt(locals, b.as_deref_mut())?,
                Some(false) => self.stmt(&mut locals.clone(), None)?,
                None => self.stmt(&mut locals.clone(), None)?,
            }
            if matches!(self.peek(), Some(t) if t.is_kw("else")) {
                self.i += 1;
                match take_then {
                    Some(true) => self.stmt(&mut locals.clone(), None)?,
                    _ => self.stmt(locals, b.as_deref_mut())?,
                }
            }
            if take_then.is_none() {
                if let Some(b) = b {
                    b.notes.push(format!(
                        "if ({}): условие не вычислено, then-ветка пропущена",
                        toks_text(&cond)
                    ));
                }
            }
            return Ok(());
        }
        if tok.is_kw("for") {
            self.i += 1;
            return self.for_stmt(locals, b);
        }
        if tok.is_kw("while") || tok.is_kw("repeat") {
            // В блоках зданий не встречается; пропускаем структурно.
            self.i += 1;
            if tok.is_kw("while") {
                let _ = self.capture_until_kw("do")?;
                self.stmt(&mut locals.clone(), None)?;
            } else {
                loop {
                    self.eat_semis();
                    match self.peek() {
                        None => bail!("незакрытый repeat"),
                        Some(t) if t.is_kw("until") => {
                            self.i += 1;
                            break;
                        }
                        _ => self.stmt(&mut locals.clone(), None)?,
                    }
                }
                let _ = self.capture_value();
            }
            if let Some(b) = b {
                b.notes.push("цикл while/repeat пропущен".into());
            }
            return Ok(());
        }
        if tok.is_kw("var") || tok.is_kw("const") {
            self.i += 1;
            return self.decl(locals, tok.is_kw("var"));
        }
        if tok.is_kw("break") || tok.is_kw("continue") || tok.is_kw("exit") {
            // Раскрутка идёт ради ПЕРЕЧИСЛЕНИЯ веток, а не ради исполнения:
            // выход из цикла игнорируем (иначе потеряли бы часть sid).
            self.i += 1;
            return Ok(());
        }
        if let Tok::Ident(name) = &tok {
            let name = name.clone();
            if matches!(self.t.get(self.i + 1), Some(t) if t.is_sym("(")) {
                self.i += 2;
                let args = self.call_args()?;
                self.handle_call(locals, b, &name, &args);
                return Ok(());
            }
            return self.assign(locals, b);
        }
        self.i += 1;
        Ok(())
    }

    /// `for name := A to B do <stmt>` — раскрутка с новым слоем локалей на
    /// итерацию (объявления внутри тела не текут между итерациями).
    fn for_stmt(&mut self, locals: &mut Locals, b: Option<&mut Builder>) -> anyhow::Result<()> {
        let head = self.capture_until_kw("do")?;
        let body_start = self.i;
        let var = match head.first() {
            Some(Tok::Ident(n)) => n.to_ascii_lowercase(),
            _ => bail!("for без переменной цикла"),
        };
        let to_at = head.iter().position(|t| t.is_kw("to"));
        let bounds = to_at.and_then(|k| {
            let lo = self.eval_in(locals, &head[2..k]).ok()?.as_int()?;
            let hi = self.eval_in(locals, &head[k + 1..]).ok()?.as_int()?;
            Some((lo, hi))
        });
        let Some((lo, hi)) = bounds.filter(|(lo, hi)| *hi >= *lo && hi - lo < MAX_LOOP) else {
            self.stmt(&mut locals.clone(), None)?;
            if let Some(b) = b {
                b.notes
                    .push(format!("for ({}): границы не вычислены", toks_text(&head)));
            }
            return Ok(());
        };
        // b здесь всегда None: ветку sid раскрывает только case внутри тела.
        debug_assert!(b.is_none() || lo > hi, "for внутри ветки sid не ожидается");
        let mut end = self.i;
        for k in lo..=hi {
            self.i = body_start;
            let mut iter_locals = locals.clone();
            iter_locals.insert(var.clone(), Value::int(k as i128));
            self.stmt(&mut iter_locals, None)?;
            end = self.i;
        }
        self.i = end;
        Ok(())
    }

    /// `var a, b : Type [= expr];` / `const name = expr;`
    /// Boolean без инициализатора считается False — в оригинале эти флаги
    /// (`commoneur`, `commonrus`, …) взводятся только явным присваиванием.
    fn decl(&mut self, locals: &mut Locals, is_var: bool) -> anyhow::Result<()> {
        let start = self.i;
        while !matches!(self.peek(), None | Some(Tok::Sym(";"))) {
            self.i += 1;
        }
        let decl = self.t[start..self.i].to_vec();
        let mut names: Vec<String> = Vec::new();
        let mut k = 0usize;
        while k < decl.len() {
            match &decl[k] {
                Tok::Ident(n) => names.push(n.to_ascii_lowercase()),
                _ => break,
            }
            k += 1;
            if matches!(decl.get(k), Some(t) if t.is_sym(",")) {
                k += 1;
                continue;
            }
            break;
        }
        if names.is_empty() {
            return Ok(());
        }
        // const: `name = expr`; var: `names : Type [= expr]`
        let eq_at = decl.iter().position(|t| t.is_sym("="));
        if let Some(eq) = eq_at {
            if let Ok(v) = self.eval_in(locals, &decl[eq + 1..]) {
                for n in &names {
                    locals.insert(n.clone(), v.clone());
                }
                return Ok(());
            }
        }
        if is_var {
            let boolean = decl.iter().any(|t| t.is_kw("Boolean"));
            for n in &names {
                if boolean {
                    locals.insert(n.clone(), Value::Bool(false));
                } else {
                    locals.remove(n);
                }
            }
        }
        Ok(())
    }

    /// `case <expr> of <метки> : <stmt>; … [else <stmt>] end;`
    ///
    /// Селектор `objprop.sid` — раздача веток по sid: каждая метка даёт спек.
    /// Вычислимый селектор — исполняется ровно совпавшая ветка.
    fn case_stmt(&mut self, locals: &mut Locals, b: Option<&mut Builder>) -> anyhow::Result<()> {
        let sel_toks = self.capture_until_kw("of")?;
        let sel = self.eval_in(locals, &sel_toks).ok();
        // Раздача веток по sid — только пока sid НЕ известен. Внутри ветки он
        // связан (см. [`Interp::case_stmt`] ниже), и вложенный
        // `case objprop.sid of` (шахты, unit.script:2318-2322) исполняется как
        // обычный case: срабатывает ровно совпавшая ветка, её эффекты идут в
        // накопитель внешней ветки. Без этого вложенный case заводил СВОЙ
        // накопитель и затирал уже собранный спек (баг `tools.spec-extractor-mines`).
        let by_sid = sel.is_none()
            && sel_toks.len() == 3
            && sel_toks[0].is_kw("objprop")
            && sel_toks[1].is_sym(".")
            && sel_toks[2].is_kw("sid");
        let mut b = b;
        let mut matched = false;
        loop {
            self.eat_semis();
            let Some(tok) = self.peek().cloned() else {
                bail!("EOF внутри case");
            };
            if tok.is_kw("end") {
                self.i += 1;
                return Ok(());
            }
            if tok.is_kw("else") {
                self.i += 1;
                // else срабатывает, только если ни одна метка не совпала
                let take = !by_sid && !matched;
                if take {
                    self.stmt(locals, b.as_deref_mut())?;
                } else {
                    self.stmt(&mut locals.clone(), None)?;
                }
                continue;
            }
            // метки ветки
            let labels = self.case_labels(locals)?;
            let body_at = self.i;
            if by_sid {
                // Ветка sid: своё исполнение и свой накопитель на каждую
                // метку-строку (метки одной ветки описывают разные объекты).
                let lost = labels.iter().filter(|l| l.is_none()).count();
                let mut end: Option<usize> = None;
                for label in &labels {
                    let Some(Value::Str(sid)) = label else {
                        continue;
                    };
                    self.i = body_at;
                    let mut nb = Builder::default();
                    if lost > 0 {
                        nb.notes
                            .push(format!("{lost} метк(и) ветки не вычислены — sid потеряны"));
                    }
                    // Движок входит в ветку с уже известным sid объекта
                    // (unit.script:605-606), и ветки этим пользуются:
                    // `if (objprop.sid=commonsid+'sga')` (unit.script:2279) и
                    // вложенный `case objprop.sid of` у шахт (:2318).
                    self.stmt(&mut sid_locals(locals, sid), Some(&mut nb))?;
                    end = Some(self.i);
                    self.out.insert(sid.clone(), nb.to_spec(self.cid, sid));
                }
                // Позиция за телом ветки от тела не зависит: `stmt` съедает
                // ровно один оператор независимо от выбранной внутри ветки.
                match end {
                    Some(e) => self.i = e,
                    // Ни одна метка не вычислилась — пройти тело всё равно надо.
                    None => {
                        self.i = body_at;
                        self.stmt(&mut locals.clone(), None)?;
                    }
                }
                continue;
            }
            let hit = !matched
                && sel
                    .as_ref()
                    .is_some_and(|s| labels.iter().any(|l| l.as_ref() == Some(s)));
            if hit {
                matched = true;
                self.stmt(locals, b.as_deref_mut())?;
            } else {
                self.stmt(&mut locals.clone(), None)?;
            }
        }
    }

    /// Метки ветки case до `:` — вычисленные значения (None — не вычислилось).
    fn case_labels(&mut self, locals: &Locals) -> anyhow::Result<Vec<Option<Value>>> {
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
                bail!("пустая метка case");
            }
            out.push(self.eval_in(locals, &self.t[start..self.i]).ok());
            match self.peek() {
                Some(t) if t.is_sym(",") => self.i += 1,
                Some(t) if t.is_sym(":") => {
                    self.i += 1;
                    return Ok(out);
                }
                _ => bail!("ожидались ',' или ':' в метке case"),
            }
        }
    }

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
        bail!("незакрытый список аргументов")
    }

    /// Целый аргумент; при неудаче -1 («не менять») и пометка.
    fn arg_int(&self, locals: &Locals, b: &mut Builder, f: &str, k: usize, toks: &[Tok]) -> i64 {
        match self.eval_in(locals, toks).ok().and_then(|v| v.as_int()) {
            Some(n) => n,
            None => {
                b.notes.push(format!(
                    "{f}: аргумент #{k} не вычислен: {}",
                    toks_text(toks)
                ));
                -1
            }
        }
    }

    fn handle_call(
        &mut self,
        locals: &mut Locals,
        b: Option<&mut Builder>,
        name: &str,
        args: &[Vec<Tok>],
    ) {
        let lname = name.to_ascii_lowercase();
        // `_country_GetSIDByID(i, csid)` — out-параметр: связываем csid.
        if lname == "_country_getsidbyid" && args.len() == 2 {
            let id = self.eval_in(locals, &args[0]).ok().and_then(|v| v.as_int());
            if let (Some(id), Some(Tok::Ident(out))) = (id, args[1].first()) {
                if let Some(sid) = COUNTRY_SIDS.get(id as usize) {
                    locals.insert(out.to_ascii_lowercase(), Value::Str((*sid).into()));
                }
            }
            return;
        }
        let Some(b) = b else { return };
        let ints = |me: &Self, b: &mut Builder, range: std::ops::Range<usize>| -> Vec<i64> {
            range
                .map(|k| me.arg_int(locals, b, name, k, &args[k]))
                .collect()
        };
        match lname.as_str() {
            // (objprop, bcapture, score, usage)
            "setobjbuildingbasesettings" if args.len() == 4 => {
                if let Ok(Value::Bool(v)) = self.eval_in(locals, &args[1]) {
                    b.capture = v;
                }
                let v = ints(self, b, 2..4);
                if v[0] != -1 {
                    b.score = Some(v[0]);
                }
                if v[1] != -1 {
                    b.usage = Some(v[1]);
                }
            }
            // (objprop, objbase, maxhp, buildtime, costpercent)
            "setobjbuildingproperties" if args.len() == 5 => {
                let v = ints(self, b, 2..5);
                if v[0] != -1 {
                    b.maxhp = Some(v[0]);
                }
                if v[1] != -1 {
                    b.buildtime = Some(v[1]);
                }
                if v[2] != -1 {
                    // costpercent = 0 движок трактует как 100 (unit.script:483)
                    b.costpercent = Some(if v[2] == 0 { 100 } else { v[2] });
                }
            }
            // (objprop, objbase, maxhp, buildtime, costpercent, bcapture,
            //  score, usage, food, wood, stone, gold, iron, coal)
            "setobjbuildingextproperties" if args.len() == 14 => {
                if let Ok(Value::Bool(v)) = self.eval_in(locals, &args[5]) {
                    b.capture = v;
                }
                let v = ints(self, b, 2..14);
                if v[0] != -1 {
                    b.maxhp = Some(v[0]);
                }
                if v[1] != -1 {
                    b.buildtime = Some(v[1]);
                }
                if v[2] != -1 {
                    b.costpercent = Some(if v[2] == 0 { 100 } else { v[2] });
                }
                if v[4] != -1 {
                    b.score = Some(v[4]);
                }
                if v[5] != -1 {
                    b.usage = Some(v[5]);
                }
                b.price = Some(v[6..12].to_vec());
            }
            "setobjbaseprice" if args.len() == 7 => b.price = Some(ints(self, b, 1..7)),
            "setobjbaseprotection" if args.len() == 7 => b.protection = Some(ints(self, b, 1..7)),
            "setobjbasematerialcankill" if args.len() == 7 => {
                b.material_can_kill = Some(ints(self, b, 1..7))
            }
            // (objprop, objbase, index, damage, pause, radiusmin, radiusmax,
            //  detectradiusmin, detectradiusmax, kind, bSearchMinAttackRadius)
            "setobjbaseweapon" if args.len() == 11 => {
                let v = ints(self, b, 2..9);
                let kind = match args[9].as_slice() {
                    [Tok::Ident(id)] if id.eq_ignore_ascii_case("default") => None,
                    [Tok::Ident(id)] => Some(id.clone()),
                    other => self.eval_in(locals, other).ok().map(|x| x.render()),
                };
                let flag = matches!(self.eval_in(locals, &args[10]), Ok(Value::Bool(true)));
                let w = b.weapons.entry(v[0]).or_insert_with(|| WeaponSpec {
                    args: vec![-1; 7],
                    kind: String::new(),
                    flag: false,
                });
                for (slot, val) in w.args.iter_mut().zip(&v) {
                    if *val != -1 {
                        *slot = *val;
                    }
                }
                w.args[0] = v[0];
                if let Some(k) = kind {
                    w.kind = k;
                }
                w.flag = flag;
            }
            // (objprop, objbase, searchradius, buildtime, vision, score)
            "setobjbasesearchbuildvisionscore" if args.len() == 6 => {
                for (key, k) in ["searchradius", "buildtime_frames", "vision", "score"]
                    .into_iter()
                    .zip(2..6)
                {
                    match self.eval_in(locals, &args[k]).ok().and_then(|v| v.as_int()) {
                        Some(-1) | None => {}
                        Some(n) => b.put_int(key, n),
                    }
                }
            }
            _ => b.notes.push(format!("вызов {name}(…) пропущен")),
        }
    }

    /// Присваивание. `objprop.*` / `objbase.*` идут в спек, остальное — в
    /// локали (кроме флага перебора, см. док модуля).
    fn assign(&mut self, locals: &mut Locals, b: Option<&mut Builder>) -> anyhow::Result<()> {
        let mut segments: Vec<String> = Vec::new();
        let root = match self.peek() {
            Some(Tok::Ident(s)) => {
                let r = s.to_ascii_lowercase();
                self.i += 1;
                r
            }
            _ => bail!("ожидался путь присваивания"),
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
                        _ => bail!("ожидалось имя поля"),
                    }
                }
                Some(t) if t.is_sym("[") => {
                    self.i += 1;
                    let start = self.i;
                    let mut depth = 0i32;
                    while let Some(t) = self.peek() {
                        if depth == 0 && t.is_sym("]") {
                            break;
                        }
                        if t.is_sym("(") || t.is_sym("[") {
                            depth += 1;
                        } else if t.is_sym(")") || t.is_sym("]") {
                            depth -= 1;
                        }
                        self.i += 1;
                    }
                    let idx_toks = self.t[start..self.i].to_vec();
                    self.i += 1; // ']'
                    let idx = match self
                        .eval_in(locals, &idx_toks)
                        .ok()
                        .and_then(|v| v.as_int())
                    {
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
                _ => bail!("ожидалось ':=' в присваивании"),
            }
        }
        let value = self.capture_value();
        let evaled = self.eval_in(locals, &value);
        if root != "objprop" && root != "objbase" {
            if segments.is_empty() && root != CHECK_FLAG {
                match evaled {
                    Ok(v) => {
                        locals.insert(root, v);
                    }
                    Err(_) => {
                        locals.remove(&root);
                    }
                }
            }
            return Ok(());
        }
        let Some(b) = b else { return Ok(()) };
        let key = segments.join(".");
        if root == "objbase" && key == "maxhp" {
            match evaled.as_ref().ok().and_then(|v| v.as_int()) {
                Some(n) => b.maxhp = Some(n),
                None => b.put_named("maxhp", toks_text(&value)),
            }
            return Ok(());
        }
        match evaled {
            Ok(Value::Bool(v)) => b.put_int(&key, i64::from(v)),
            Ok(v) => match v.as_int() {
                Some(n) => b.put_int(&key, n),
                None => b.put_named(&key, v.render()),
            },
            // `_misc_PixelsToTiles(<целое>)` — конверсия движка; храним пиксели.
            Err(_) => match pixels_arg(&value)
                .and_then(|inner| self.eval_in(locals, inner).ok())
                .and_then(|v| v.as_int())
            {
                Some(px) => b.put_int(&format!("{key}_px"), px),
                None => b.put_named(&key, toks_text(&value)),
            },
        }
        Ok(())
    }
}

/// Локали ветки sid: копия внешних плюс имена, которые движок знает на входе
/// в ветку (`objprop.sid` / `objbase.sid`, unit.script:605-606). Ветки зданий
/// читают их напрямую: `if (objprop.sid=commonsid+'sga')` (unit.script:2279),
/// `if (objprop.sid='ukrwga')` (:2302) и `case objprop.sid of` у шахт (:2318).
fn sid_locals(outer: &Locals, sid: &str) -> Locals {
    let mut l = outer.clone();
    let v = Value::Str(sid.to_string());
    l.insert("objprop.sid".into(), v.clone());
    l.insert("objbase.sid".into(), v);
    l
}

/// Аргумент `_misc_PixelsToTiles(...)`, если значение имеет такой вид.
fn pixels_arg(toks: &[Tok]) -> Option<&[Tok]> {
    match toks {
        [Tok::Ident(f), open, inner @ .., close]
            if f.eq_ignore_ascii_case("_misc_pixelstotiles")
                && open.is_sym("(")
                && close.is_sym(")") =>
        {
            Some(inner)
        }
        _ => None,
    }
}

/// Индексы блоков `if (bCheckBuilding) then` верхнего уровня: позиция
/// оператора-тела (после `then`). Вложенные блоки не попадают — их
/// раскрывает интерпретатор внутри тела внешнего.
fn building_blocks(toks: &[Tok]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 5 < toks.len() {
        let head = toks[i].is_kw("if")
            && toks[i + 1].is_sym("(")
            && toks[i + 2].is_kw(CHECK_FLAG)
            && toks[i + 3].is_sym(")")
            && toks[i + 4].is_kw("then");
        if !head {
            i += 1;
            continue;
        }
        let body = i + 5;
        out.push(body);
        i = skip_stmt(toks, body);
    }
    out
}

/// Конец оператора, начинающегося в позиции `at` (для пропуска вложенных
/// блоков): для `begin`/`case` — по балансу до парного `end`.
fn skip_stmt(toks: &[Tok], at: usize) -> usize {
    let mut i = at;
    if !matches!(toks.get(i), Some(t) if t.is_kw("begin") || t.is_kw("case")) {
        while i < toks.len() && !toks[i].is_sym(";") {
            i += 1;
        }
        return i + 1;
    }
    let mut depth = 0usize;
    while i < toks.len() {
        if toks[i].is_kw("begin") || toks[i].is_kw("case") {
            depth += 1;
        } else if toks[i].is_kw("end") {
            depth -= 1;
            if depth == 0 {
                return i + 1;
            }
        }
        i += 1;
    }
    i
}

/// Флаги наций, которые `_country_IDToBoolean(incid, …)` взводит на входе в
/// `_unit_InitBase` (unit.script:2100-2101): ровно один True — тот, чей `cid`.
/// Порядок аргументов совпадает с [`COUNTRY_SIDS`], поэтому имя флага и есть
/// sid нации.
fn nation_flags(cid: u8) -> Locals {
    let mut l: Locals = BTreeMap::new();
    for (i, sid) in COUNTRY_SIDS.iter().enumerate() {
        l.insert((*sid).to_string(), Value::Bool(i as u8 == cid));
    }
    l
}

/// Разбор блоков зданий из токенов `unit.script` ОДНОЙ нацией: флаги
/// `aus…lit` связаны по `cid`. Возврат — sid → спек этой нации, без фильтра
/// по ростеру (фильтрует [`extract`]).
pub fn extract_for_nation(
    toks: &[Tok],
    consts: &BTreeMap<String, Value>,
    cid: u8,
) -> anyhow::Result<BTreeMap<String, BuildingSpec>> {
    let mut interp = Interp {
        t: toks,
        i: 0,
        consts,
        cid,
        out: BTreeMap::new(),
    };
    for start in building_blocks(toks) {
        interp.i = start;
        let mut locals: Locals = nation_flags(cid);
        // Флаг перебора: читается как True (см. док модуля).
        locals.insert(CHECK_FLAG.into(), Value::Bool(true));
        interp.stmt(&mut locals, None)?;
    }
    Ok(interp.out)
}

/// Разбор всех блоков зданий: по проходу на каждую нацию, ключ — (`cid`,
/// `sid`). `is_member(cid, sid)` — «есть ли объект в ростере нации»
/// (`gCountry[cid].members`); без него в справочник попадают призраки,
/// см. док модуля.
pub fn extract_with(
    toks: &[Tok],
    consts: &BTreeMap<String, Value>,
    is_member: impl Fn(u8, &str) -> bool,
) -> anyhow::Result<BuildingDb> {
    let mut out: BTreeMap<(u8, String), BuildingSpec> = BTreeMap::new();
    for cid in 0..COUNTRY_SIDS.len() as u8 {
        for (sid, spec) in extract_for_nation(toks, consts, cid)? {
            if is_member(cid, &sid) {
                out.insert((cid, sid), spec);
            }
        }
    }
    Ok(BuildingDb {
        buildings: out,
        ..BuildingDb::default()
    })
}

/// То же с настоящим справочником наций ([`data::nation`]).
pub fn extract(toks: &[Tok], consts: &BTreeMap<String, Value>) -> anyhow::Result<BuildingDb> {
    let rosters: Vec<data::nation::Nation> = data::nation::all();
    extract_with(toks, consts, |cid, sid| {
        rosters.get(cid as usize).is_some_and(|n| n.is_member(sid))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::parse_global_consts;
    use crate::lex::tokenize;

    /// Разбор ОДНОЙ нацией (cid = 0, `aus`) — как было до ключа (нация, sid):
    /// фикстуры ниже проверяют интерпретатор, а не национальную развилку.
    fn one_nation(src: &str, c: &BTreeMap<String, Value>) -> BTreeMap<String, BuildingSpec> {
        extract_for_nation(&tokenize(src), c, 0).unwrap()
    }

    fn consts() -> BTreeMap<String, Value> {
        parse_global_consts(
            "section.begin\n gc_MaxCountryCount = 24;\n gc_obj_usage_mill = 7;\n \
             gc_resource_type_food = 1;\nsection.end\n",
        )
    }

    /// Блок 1: раскрутка `for`, метки `commonsid+'mil'`, ветка `if (commonrus)`.
    #[test]
    fn common_loop_unrolls_and_applies_nation_branch() {
        let src = "
        if (bCheckBuilding) then
        begin
           var i : Integer;
           for i:=0 to 1 do
           begin
              var commonrus : Boolean;
              var commonsid : String;
              case i of
                 0 : commonsid := 'eur';
                 1 : begin
                    commonsid := 'rus';
                    commonrus := True;
                 end;
              end;
              case objprop.sid of
                 commonsid+'mil' : begin
                    SetObjBuildingBaseSettings(objprop, False, 20, gc_obj_usage_mill);
                    SetObjBuildingProperties(objprop, objbase, 20000, 300, 200);
                    SetObjBasePrice(objbase, 0, 30, 150, 0, 0, 0);
                    objprop.resourcebase[gc_resource_type_food] := True;
                    if (commonrus) then
                    begin
                       SetObjBuildingProperties(objprop, objbase, 15000, default, default);
                       SetObjBasePrice(objbase, 0, 210, 0, 0, 0, 0);
                    end;
                 end;
              end;
           end;
        end;";
        let mut c = consts();
        c.insert("default".into(), Value::int(-1));
        let db = one_nation(src, &c);
        let eur = db.get("eurmil").expect("eurmil");
        assert_eq!(eur.maxhp, 20000);
        assert_eq!(eur.price, vec![0, 30, 150, 0, 0, 0]);
        assert_eq!(eur.buildtime, 300);
        assert_eq!(eur.costpercent, 200);
        assert_eq!(eur.usage, 7);
        assert!(!eur.capture);
        assert_eq!(eur.extra.get("resourcebase[1]"), Some(&1));
        let rus = db.get("rusmil").expect("rusmil");
        assert_eq!(rus.maxhp, 15000, "ветка commonrus обязана применяться");
        assert_eq!(rus.price, vec![0, 210, 0, 0, 0, 0]);
        assert_eq!(rus.buildtime, 300, "default(-1) не должен затирать");
    }

    /// Блок 2: `_country_GetSIDByID`, метки `csid+'cen'`, вложенный `case i of`.
    #[test]
    fn nation_loop_applies_per_country_override() {
        let src = "
        if (bCheckBuilding) then
        begin
           var i : Integer;
           for i:=0 to 4 do
           begin
              const aus = 0;
              const fra = 1;
              var csid : String;
              _country_GetSIDByID(i, csid);
              if (bCheckBuilding) then
              begin
                 bCheckBuilding := False;
                 case objprop.sid of
                    csid+'cen' : begin
                       SetObjBuildingExtProperties(objprop, objbase, 4000, 500, 300, True, 1000, 5, 0, 700, 700, 0, 0, 0);
                       objprop.farm := 100;
                       case i of
                          aus : SetObjBuildingExtProperties(objprop, objbase, default, 150, default, True, default, default, 0, 700, 700, 0, 0, 0);
                          fra : SetObjBuildingExtProperties(objprop, objbase, 4500, default, default, True, default, default, 0, 700, 700, 0, 0, 0);
                       end;
                    end;
                 end;
              end;
           end;
        end;";
        let mut c = consts();
        c.insert("default".into(), Value::int(-1));
        let db = one_nation(src, &c);
        let sids: Vec<&str> = db.keys().map(String::as_str).collect();
        assert_eq!(sids, vec!["auscen", "engcen", "fracen", "ruscen", "spacen"]);
        let aus = &db["auscen"];
        assert_eq!((aus.maxhp, aus.buildtime), (4000, 150));
        assert!(aus.capture);
        assert_eq!(aus.score, 1000);
        assert_eq!(aus.usage, 5);
        assert_eq!(aus.extra.get("farm"), Some(&100));
        let fra = &db["fracen"];
        assert_eq!((fra.maxhp, fra.buildtime), (4500, 500));
        let eng = &db["engcen"];
        assert_eq!(
            (eng.maxhp, eng.buildtime),
            (4000, 500),
            "нация без ветки берёт базовые значения"
        );
    }

    /// Вложенный `case objprop.sid of` внутри ветки sid — шахты
    /// (unit.script:2311-2323). Он обязан дописывать в накопитель ВНЕШНЕЙ
    /// ветки, а не заводить свой: иначе спек шахты теряет всё, кроме
    /// `produce` (баг `tools.spec-extractor-mines`).
    #[test]
    fn nested_sid_case_keeps_outer_branch_values() {
        let src = "
        if (bCheckBuilding) then
        begin
           var i : Integer;
           for i:=0 to 1 do
           begin
              var commonsid : String;
              case i of
                 0 : commonsid := 'eur';
                 1 : commonsid := 'rus';
              end;
              case objprop.sid of
                 commonsid+'gol', commonsid+'iro' : begin
                    SetObjBuildingBaseSettings(objprop, True, 500, gc_obj_usage_mine);
                    SetObjBuildingProperties(objprop, objbase, 2500, 300, 0);
                    SetObjBasePrice(objbase, 0, 100, 100, 0, 0, 0);
                    objprop.peasantabsorber := 5;
                    case objprop.sid of
                       commonsid+'gol' : objprop.produce[gc_resource_type_gold] := 13;
                       commonsid+'iro' : objprop.produce[gc_resource_type_iron] := 13;
                    end;
                 end;
              end;
           end;
        end;";
        let mut c = consts();
        c.insert("gc_obj_usage_mine".into(), Value::int(7));
        c.insert("gc_resource_type_gold".into(), Value::int(4));
        c.insert("gc_resource_type_iron".into(), Value::int(5));
        c.insert("default".into(), Value::int(-1));
        let db = one_nation(src, &c);
        let sids: Vec<&str> = db.keys().map(String::as_str).collect();
        assert_eq!(sids, vec!["eurgol", "euriro", "rusgol", "rusiro"]);
        for sid in ["eurgol", "euriro", "rusgol", "rusiro"] {
            let b = &db[sid];
            assert_eq!(b.maxhp, 2500, "{sid}: maxhp");
            assert_eq!(b.buildtime, 300, "{sid}: buildtime");
            assert_eq!(b.costpercent, 100, "{sid}: costpercent 0 → 100");
            assert_eq!(b.usage, 7, "{sid}: usage");
            assert!(b.capture, "{sid}: bcapture");
            assert_eq!(b.price, vec![0, 100, 100, 0, 0, 0], "{sid}: price");
            assert_eq!(b.extra.get("peasantabsorber"), Some(&5), "{sid}");
        }
        // ветка вложенного case выбирается по sid, а не «все подряд»
        assert_eq!(db["eurgol"].extra.get("produce[4]"), Some(&13));
        assert_eq!(db["eurgol"].extra.get("produce[5]"), None);
        assert_eq!(db["euriro"].extra.get("produce[5]"), Some(&13));
        assert_eq!(db["euriro"].extra.get("produce[4]"), None);
    }

    /// Вложенный `if (objprop.sid = …)` внутри многометочной ветки — ворота
    /// `<common>sga` (unit.script:2279-2283): у стены `swa` эффектов нет, у
    /// ворот `sga` есть `bgate` и свой maxhp.
    #[test]
    fn nested_sid_if_applies_to_matching_label_only() {
        let src = "
        if (bCheckBuilding) then
        begin
           var commonsid : String = 'eur';
           case objprop.sid of
              commonsid+'swa', commonsid+'sga' : begin
                 SetObjBuildingProperties(objprop, objbase, 50000, 288, 0);
                 objprop.bwall := True;
                 if (objprop.sid=commonsid+'sga') then
                 begin
                    objprop.bgate := True;
                    objbase.maxhp := 32000;
                 end;
              end;
           end;
        end;";
        let db = one_nation(src, &consts());
        let swa = &db["eurswa"];
        assert_eq!(swa.maxhp, 50000);
        assert_eq!(swa.extra.get("bgate"), None);
        assert!(swa.notes.is_empty(), "условие обязано вычисляться");
        let sga = &db["eursga"];
        assert_eq!(sga.maxhp, 32000);
        assert_eq!(sga.extra.get("bgate"), Some(&1));
        assert_eq!(sga.buildtime, 288, "значения до вложенного if сохраняются");
    }

    /// Флаг `bCheckBuilding` не должен обрывать перебор: записи игнорируются.
    #[test]
    fn check_flag_writes_do_not_stop_enumeration() {
        let src = "
        if (bCheckBuilding) then
        begin
           var csid : String = 'mis';
           bCheckBuilding := False;
           case objprop.sid of
              'misblg', 'misblg2' : SetObjBuildingProperties(objprop, objbase, 10000, 4500, 300);
              'misyurt' : SetObjBuildingProperties(objprop, objbase, 10000, 100, 100);
           end;
        end;";
        let db = one_nation(src, &consts());
        let sids: Vec<&str> = db.keys().map(String::as_str).collect();
        assert_eq!(sids, vec!["misblg", "misblg2", "misyurt"]);
        assert_eq!(db["misblg2"].buildtime, 4500);
    }

    // ---- ключ (нация, sid) ------------------------------------------------

    /// Флаг нации из `_country_IDToBoolean` выбирает ветку: один sid — два
    /// набора чисел. Фикстура повторяет `ukrwwa` (unit.script:2285-2296)
    /// в миниатюре: база 1500/18/10, у Украины 2500/26/12.
    #[test]
    fn nation_flag_gives_one_sid_two_number_sets() {
        let src = "
        if (bCheckBuilding) then
        begin
           case objprop.sid of
              'ukrwwa' : begin
                 SetObjBuildingProperties(objprop, objbase, 1500, 18, 0);
                 if (ukr) then
                 SetObjBuildingProperties(objprop, objbase, 2500, 26, 0);
                 SetObjBasePrice(objbase, 0, 10, 0, 0, 0, 0);
                 if (ukr) then
                 SetObjBasePrice(objbase, 0, 12, 0, 0, 0, 0);
              end;
           end;
        end;";
        let mut c = consts();
        c.insert("default".into(), Value::int(-1));
        // Ростер: деревянная стена есть у всех наций (country.script:2870).
        let db = extract_with(&tokenize(src), &c, |_, sid| sid == "ukrwwa").unwrap();
        assert_eq!(db.buildings.len(), 24, "запись на каждую нацию");
        let ukr = db.get(5, "ukrwwa").expect("ukrwwa у Украины");
        assert_eq!((ukr.maxhp, ukr.buildtime), (2500, 26));
        assert_eq!(ukr.price, vec![0, 12, 0, 0, 0, 0]);
        assert_eq!(ukr.cid, 5);
        for cid in [0u8, 4, 10, 21] {
            let other = db.get(cid, "ukrwwa").expect("ukrwwa у прочих");
            assert_eq!((other.maxhp, other.buildtime), (1500, 18), "cid {cid}");
            assert_eq!(other.price, vec![0, 10, 0, 0, 0, 0], "cid {cid}");
        }
        // Условие вычислилось — пометок «ветка пропущена» больше нет.
        assert!(db.buildings.values().all(|b| b.notes.is_empty()));
    }

    /// Фильтр по ростеру: sid, которого нет ни у одной нации, в справочник не
    /// попадает вовсе (призраки вроде `misdip`, см. док модуля).
    #[test]
    fn roster_filter_drops_phantom_sids() {
        let src = "
        if (bCheckBuilding) then
        begin
           case objprop.sid of
              'auscen' : SetObjBuildingProperties(objprop, objbase, 4000, 500, 300);
              'misdip' : SetObjBuildingProperties(objprop, objbase, 3000, 400, 200);
           end;
        end;";
        let c = consts();
        let db = extract_with(&tokenize(src), &c, |cid, sid| cid == 0 && sid == "auscen").unwrap();
        let keys: Vec<(u8, &str)> = db.buildings.keys().map(|(c, s)| (*c, s.as_str())).collect();
        assert_eq!(keys, vec![(0u8, "auscen")]);
        assert!(db.get(0, "misdip").is_none());
    }
}
