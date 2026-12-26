//! Граф состояний анимации `.acl` и привязка «объект → состояние → клип `.aaf`».
//!
//! Спека — `docs/spec/acl-lod.md` §3, находки предыдущего кирпича —
//! `docs/design/nk16-anim-import.md`, свои — `docs/design/nk16b-anim-binding.md`.
//!
//! Цепочка целиком:
//!
//! ```text
//! data/objects/**/<sid>.prop : frameanimationproperty.FrameAnimationCyclesLibName
//!   → data/animations/acl/acl.lib : Name = <lib> → FileName = <файл>.acl
//!     → <файл>.acl : запись (From, Name) → items[i].AnimationName
//!       и параллельно
//! data/objects/**/<sid>.prop : actorproperty.LODActorName
//!   → data/actors/**/<актёр>.actor : Animations.LoadFromFile = <...>.aaf
//!     → диапазон кадров клипа с этим именем
//! ```
//!
//! Сверка идёт ПОПАРНО по этой цепочке (объект → свой `.acl` → свой `.aaf`), а
//! не по множествам имён: у пикинёра `infantry.acl` называет состояния трёх
//! оружий, а его `.aaf` знает клипы только одного — это норма оригинала
//! (спека §6 п.1), и видно её лишь на паре.
//!
//! float здесь разрешён: importer не входит в детерминированное ядро. Числа
//! `TrackPointMoveStep`/`TurnStep` держим СТРОКАМИ, как их написал автор
//! данных: интерпретация — забота ядра (`sim::classgen`), а сверке нужен
//! допуск ноль.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::actor::{self, NodeRef};
use crate::text::{self, resolve_game_path};
use crate::AnimCycle;

/// `Interval = 33` мс на кадр — умолчание всех актёров
/// (`data/actors/ref/refobj.actor:82`).
pub const DEFAULT_INTERVAL_MS: u32 = 33;

/// Предел длины цепочек `{refurl=…}`/`{refkey=…}` — страховка от кольца.
/// В игре максимум 3 прыжка (`walkfood → walk → idle → default`, спека §3.3).
const MAX_DEPTH: u32 = 8;

// ---- модель данных ---------------------------------------------------------

/// Действие записи `.acl` (спека §3.4): ровно три вида на весь корпус.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AclAction {
    /// Настройка «догонялки за путевой точкой» — движение и разворот.
    TrackPoint {
        move_step: String,
        turn_step: String,
        idle_name: String,
        mode: String,
    },
    /// Проиграть клип из `.aaf` `cycles` раз.
    Animation { clip: String, cycles: u32 },
    /// Вызвать именованное состояние машины состояний объекта — «удар молотка».
    ExecuteState { state: String },
}

impl AclAction {
    /// Имя клипа, если действие — проигрывание анимации.
    pub fn clip(&self) -> Option<&str> {
        match self {
            AclAction::Animation { clip, .. } => Some(clip.as_str()),
            _ => None,
        }
    }

    /// Имя состояния скрипта, если действие — вызов состояния.
    pub fn state(&self) -> Option<&str> {
        match self {
            AclAction::ExecuteState { state } => Some(state.as_str()),
            _ => None,
        }
    }
}

/// Блок `Options` записи (спека §3.8).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AclOptions {
    pub smooth: bool,
    pub random_frame: bool,
    pub random_cycle: bool,
    pub skip_actions: bool,
}

/// Запись `.acl` — переход «из состояния `from` в состояние `name`».
/// Ключ записи — пара (`from`, `name`), внутри файла она уникальна (спека §3.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AclEntry {
    pub from: String,
    pub name: String,
    pub cycles_list: bool,
    pub options: AclOptions,
    /// Параметры движения на весь переход (у одношаговых переходов, §3.5).
    pub global: Option<AclAction>,
    /// Действия по порядку.
    pub items: Vec<AclAction>,
}

impl AclEntry {
    /// Клипы записи в порядке проигрывания: `(имя, число повторов)`.
    pub fn clips(&self) -> Vec<(&str, u32)> {
        self.items
            .iter()
            .filter_map(|a| match a {
                AclAction::Animation { clip, cycles } => Some((clip.as_str(), *cycles)),
                _ => None,
            })
            .collect()
    }

    /// Событие записи: первый `actExecuteState` (`OnAclAnimationReached*`).
    pub fn event(&self) -> Option<&str> {
        self.items.iter().find_map(AclAction::state)
    }
}

/// Разобранный `.acl` со снятым наследованием (и файловым, и позаписным).
///
/// **Не для всех файлов `.acl` записи имеют смысл.** `refspeed.acl` — не
/// контроллер, а таблица из 32 пресетов скорости (`refspeed.acl:2-151`), и у
/// его узлов нет ни `Name`, ни `From`. Ключ записи — пара (`from`,`name`), а
/// значит все 32 пресета сливаются в ОДНУ пустую запись: `own` честно
/// показывает 32, `entries` — 1. Пользоваться им надо как целью `refkey`
/// (что и делает [`resolve_node`]), а не как списком переходов; объектами он
/// не назван ни разу, так что в привязке этот случай не всплывает.
#[derive(Debug, Clone, Default)]
pub struct AclFile {
    /// Имя файла в нижнем регистре с расширением: `infantry.acl`.
    pub name: String,
    /// База из `section.begin {refurl=…}` — 3 файла на всю игру (§3.3).
    pub base: Option<String>,
    /// Сколько записей объявлено в САМОМ файле (без унаследованных от базы):
    /// у трёх накладок это 3, у остальных совпадает с длиной `entries` —
    /// кроме `refspeed.acl`, где 32 против 1 (см. описание типа).
    pub own: usize,
    /// Записи: сначала унаследованные от базы, потом свои новые; свои
    /// перекрывают одноимённый ключ (`from`,`name`) на его месте (§7 п.6).
    /// У `refspeed.acl` тут одна пустая запись — это не переходы (см. выше).
    pub entries: Vec<AclEntry>,
}

impl AclFile {
    /// Запись по паре (`from`, `name`).
    pub fn entry(&self, from: &str, name: &str) -> Option<&AclEntry> {
        self.entries
            .iter()
            .find(|e| e.from.eq_ignore_ascii_case(from) && e.name.eq_ignore_ascii_case(name))
    }

    /// Запись состояния: сначала «остаться в себе» (`from == name` — так
    /// устроены все петли `idle→idle`, `attackN→attackN`), иначе первый
    /// переход, ВЕДУЩИЙ в это состояние.
    pub fn state(&self, name: &str) -> Option<&AclEntry> {
        self.entry(name, name).or_else(|| {
            self.entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case(name))
        })
    }

    /// Имена всех состояний файла (цели переходов), без повторов.
    pub fn states(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for e in &self.entries {
            if !out.iter().any(|s| s.eq_ignore_ascii_case(&e.name)) {
                out.push(e.name.clone());
            }
        }
        out
    }
}

/// Разобранный корпус `.acl` игры: библиотека имён и все файлы.
#[derive(Debug, Clone, Default)]
pub struct AclDb {
    /// `acl.lib` в порядке файла: (`Name`, имя файла или пусто).
    /// `Name = pikeman` встречается дважды, `movearrow` — с пустым файлом.
    pub lib_entries: Vec<(String, String)>,
    /// Имя библиотеки → имя файла `.acl` (первое вхождение).
    pub lib_file: BTreeMap<String, String>,
    /// Имя файла (`infantry.acl`) → разобранный файл.
    pub files: BTreeMap<String, AclFile>,
    /// Файлы, которые не прочитались: путь и причина.
    pub failed: Vec<(PathBuf, String)>,
}

impl AclDb {
    /// Файл по имени библиотеки из `.prop`. None — библиотеки нет в `acl.lib`
    /// (дефект данных `framegun_death`, спека §6 п.2) или путь пуст
    /// (`movearrow`).
    pub fn file_of_lib(&self, lib: &str) -> Option<&AclFile> {
        let file = self.lib_file.get(&lib.to_ascii_lowercase())?;
        self.files.get(file)
    }
}

// ---- разбор ----------------------------------------------------------------

/// Плоский вид одного файла с атрибутами наследования.
struct Doc {
    values: Vec<(String, String)>,
    refs: BTreeMap<String, NodeRef>,
}

/// Прочитать весь корпус: `acl.lib` + все `.acl` под `data/animations`
/// (28 в `acl/` и 2 в `ref/`). Отсутствующие файлы не роняют разбор — они
/// уезжают в [`AclDb::failed`], чтобы один битый файл не спрятал остальные.
pub fn load(game_dir: &Path) -> AclDb {
    let anim = game_dir.join("data").join("animations");
    let mut db = AclDb::default();
    match fs::read_to_string(anim.join("acl").join("acl.lib")) {
        Ok(text) => {
            db.lib_entries = parse_lib(&text);
            for (name, file) in &db.lib_entries {
                db.lib_file.entry(name.clone()).or_insert(file.clone());
            }
        }
        Err(e) => db
            .failed
            .push((anim.join("acl").join("acl.lib"), e.to_string())),
    }

    let mut files = Vec::new();
    text::collect_files(&anim, "acl", &mut files);
    files.sort();
    let mut docs: BTreeMap<String, Doc> = BTreeMap::new();
    let mut bases: BTreeMap<String, Option<String>> = BTreeMap::new();
    for path in &files {
        let Some(name) = file_key(path) else { continue };
        match fs::read_to_string(path) {
            Ok(text) => {
                let (values, refs) = actor::flatten_full(&text);
                let base = refs
                    .iter()
                    .find(|(p, _)| p.is_empty())
                    .and_then(|(_, r)| r.refurl.as_deref())
                    .and_then(base_name);
                bases.insert(name.clone(), base);
                docs.insert(
                    name,
                    Doc {
                        values,
                        refs: refs
                            .into_iter()
                            .filter(|(p, _)| !p.is_empty())
                            .collect::<BTreeMap<_, _>>(),
                    },
                );
            }
            Err(e) => db.failed.push((path.clone(), e.to_string())),
        }
    }
    let names: Vec<String> = docs.keys().cloned().collect();
    for name in names {
        let entries = entries_of(&docs, &bases, &name, MAX_DEPTH);
        let own = docs.get(&name).map(|d| own_entries(&docs, &name, d).len());
        db.files.insert(
            name.clone(),
            AclFile {
                name: name.clone(),
                base: bases.get(&name).cloned().flatten(),
                own: own.unwrap_or(0),
                entries,
            },
        );
    }
    db
}

/// Имя файла в нижнем регистре с расширением — ключ всех таблиц.
fn file_key(path: &Path) -> Option<String> {
    Some(path.file_name()?.to_str()?.to_ascii_lowercase())
}

/// `.\data\animations\acl\hardhorse.acl` → `hardhorse.acl`.
fn base_name(raw: &str) -> Option<String> {
    let file = raw.trim().rsplit(['\\', '/']).next()?.to_ascii_lowercase();
    (!file.is_empty()).then_some(file)
}

/// `acl.lib` → пары (`Name`, имя файла). Пустой `FileName` (`movearrow`)
/// сохраняется пустой строкой: «объект без контроллера» — это данные, а не
/// отсутствие данных. Комментарии `//` (строки 369-370) пропускаются.
pub fn parse_lib(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut name: Option<String> = None;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("//") {
            continue;
        }
        let Some((key, value)) = t.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if key.eq_ignore_ascii_case("Name") {
            name = Some(value.to_ascii_lowercase());
        } else if key.eq_ignore_ascii_case("FileName") {
            if let Some(n) = name.take() {
                out.push((n, base_name(value).unwrap_or_default()));
            }
        }
    }
    out
}

/// Записи файла со снятым файловым наследованием: база, поверх неё свои.
fn entries_of(
    docs: &BTreeMap<String, Doc>,
    bases: &BTreeMap<String, Option<String>>,
    file: &str,
    depth: u32,
) -> Vec<AclEntry> {
    let Some(doc) = docs.get(file) else {
        return Vec::new();
    };
    let mut out: Vec<AclEntry> = match bases.get(file).cloned().flatten() {
        Some(base) if depth > 0 && base != file => entries_of(docs, bases, &base, depth - 1),
        _ => Vec::new(),
    };
    for entry in own_entries(docs, file, doc) {
        match out.iter().position(|e| {
            e.from.eq_ignore_ascii_case(&entry.from) && e.name.eq_ignore_ascii_case(&entry.name)
        }) {
            Some(i) => out[i] = entry,
            None => out.push(entry),
        }
    }
    out
}

/// Собственные записи файла: узлы верхнего уровня секции.
fn own_entries(docs: &BTreeMap<String, Doc>, file: &str, doc: &Doc) -> Vec<AclEntry> {
    let mut roots: Vec<String> = Vec::new();
    let mut push_root = |path: &str| {
        let root = top_level(path);
        if !root.is_empty() && !roots.iter().any(|r| r == root) {
            roots.push(root.to_string());
        }
    };
    for (p, _) in &doc.values {
        push_root(p);
    }
    for p in doc.refs.keys() {
        push_root(p);
    }
    roots
        .into_iter()
        .map(|root| entry_from(&resolve_node(docs, file, &root, MAX_DEPTH)))
        .collect()
}

/// Верхний сегмент пути: `[0].items[1].action` → `[0]`, `walk.name` → `walk`.
fn top_level(path: &str) -> &str {
    let end = path
        .char_indices()
        .find(|&(i, c)| c == '.' || (c == '[' && i > 0))
        .map(|(i, _)| i)
        .unwrap_or(path.len());
    &path[..end]
}

/// Плоский вид одного узла со снятым наследованием: ключи ОТНОСИТЕЛЬНЫЕ.
///
/// Порядок наложения: база узла (`{refurl;refkey}`) → базы вложенных узлов
/// (`global {refurl=refspeed.acl}`) → собственные значения. Ровно поэтому
/// `items[0].AnimationName = workfood` (`peasant.acl:2145`) ложится на
/// `items[0]` шаблона `refunit.acl:.default`, откуда приходит `Action`.
fn resolve_node(
    docs: &BTreeMap<String, Doc>,
    file: &str,
    path: &str,
    depth: u32,
) -> BTreeMap<String, String> {
    let mut map: BTreeMap<String, String> = BTreeMap::new();
    let Some(doc) = docs.get(file) else {
        return map;
    };
    if depth == 0 {
        return map;
    }
    if let Some(r) = doc.refs.get(path) {
        let (tfile, tpath) = target_of(file, r);
        if !(tfile == file && tpath == path) {
            map = resolve_node(docs, &tfile, &tpath, depth - 1);
        }
    }
    // Вложенные узлы со своей ссылкой — в порядке от внешних к внутренним.
    let mut nested: Vec<(&String, &NodeRef)> = doc
        .refs
        .iter()
        .filter(|(p, _)| is_strict_descendant(path, p))
        .collect();
    nested.sort_by_key(|(p, _)| p.len());
    for (npath, r) in nested {
        let (tfile, tpath) = target_of(file, r);
        if tfile == file && tpath == *npath {
            continue;
        }
        let sub = resolve_node(docs, &tfile, &tpath, depth - 1);
        let prefix = relative(path, npath);
        for (k, v) in sub {
            map.insert(format!("{prefix}.{k}"), v);
        }
    }
    for (p, v) in &doc.values {
        if is_descendant(path, p) {
            map.insert(relative(path, p), v.clone());
        }
    }
    map
}

/// Куда ведёт `{refurl=…; refkey=…}`: (файл, путь узла).
/// Нет `refurl` — ссылка внутрь своего файла (`refunit.acl:39`).
fn target_of(file: &str, r: &NodeRef) -> (String, String) {
    let tfile = r
        .refurl
        .as_deref()
        .and_then(base_name)
        .unwrap_or_else(|| file.to_string());
    let tpath = r
        .refkey
        .as_deref()
        .unwrap_or("")
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    (tfile, tpath)
}

fn is_descendant(parent: &str, path: &str) -> bool {
    if parent.is_empty() {
        return true;
    }
    path.len() > parent.len()
        && path.starts_with(parent)
        && matches!(path.as_bytes()[parent.len()], b'.' | b'[')
}

fn is_strict_descendant(parent: &str, path: &str) -> bool {
    path != parent && is_descendant(parent, path)
}

fn relative(parent: &str, path: &str) -> String {
    if parent.is_empty() {
        return path.to_string();
    }
    path[parent.len()..].trim_start_matches('.').to_string()
}

/// Плоский узел → запись `.acl`.
fn entry_from(map: &BTreeMap<String, String>) -> AclEntry {
    let get = |k: &str| map.get(k).map(String::as_str).unwrap_or("").to_string();
    let flag = |k: &str| map.get(k).is_some_and(|v| v.eq_ignore_ascii_case("True"));
    let mut items: Vec<(u32, AclAction)> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    for key in map.keys() {
        let Some(rest) = key.strip_prefix("items[") else {
            continue;
        };
        let Some(close) = rest.find(']') else {
            continue;
        };
        let Ok(idx) = rest[..close].parse::<u32>() else {
            continue;
        };
        if !indices.contains(&idx) {
            indices.push(idx);
        }
    }
    indices.sort_unstable();
    for idx in indices {
        if let Some(a) = action_from(map, &format!("items[{idx}]")) {
            items.push((idx, a));
        }
    }
    AclEntry {
        from: get("from"),
        name: get("name"),
        cycles_list: flag("cycleslist"),
        options: AclOptions {
            smooth: flag("options.acosmoothanimation"),
            random_frame: flag("options.acorandomframe"),
            random_cycle: flag("options.acorandomcycle"),
            skip_actions: flag("options.acoskipactions"),
        },
        global: action_from(map, "global"),
        items: items.into_iter().map(|(_, a)| a).collect(),
    }
}

/// Действие по префиксу пути (`global`, `items[0]`).
///
/// Вид действия берётся из `Action`, а если его нет (у наследников
/// `refspeed.acl` блок `global` состоит из одних чисел) — по составу ключей.
fn action_from(map: &BTreeMap<String, String>, prefix: &str) -> Option<AclAction> {
    let at = |k: &str| map.get(&format!("{prefix}.{k}")).map(String::as_str);
    let kind = at("action").unwrap_or("").to_ascii_lowercase();
    let has = |k: &str| at(k).is_some();
    let is_track = kind == "acttrackpoint"
        || (kind.is_empty() && (has("trackpointmovestep") || has("trackpointmode")));
    if is_track {
        return Some(AclAction::TrackPoint {
            move_step: at("trackpointmovestep").unwrap_or("").to_string(),
            turn_step: at("trackpointturnstep").unwrap_or("").to_string(),
            idle_name: at("trackpointidlename").unwrap_or("").to_string(),
            mode: at("trackpointmode").unwrap_or("").to_string(),
        });
    }
    if kind == "actexecutestate" || (kind.is_empty() && has("executestatename")) {
        return Some(AclAction::ExecuteState {
            state: at("executestatename").unwrap_or("").to_string(),
        });
    }
    if kind == "actanimation" || (kind.is_empty() && has("animationname")) {
        return Some(AclAction::Animation {
            clip: at("animationname").unwrap_or("").to_string(),
            cycles: at("numbercycle")
                .and_then(|v| v.trim().parse::<u32>().ok())
                .unwrap_or(1),
        });
    }
    None
}

// ---- привязка объекта ------------------------------------------------------

/// Шаг проигрывания состояния: клип с разрешёнными кадрами `.aaf`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayStep {
    pub clip: String,
    /// Кадры источника, включительно (`.aaf`); None — клипа с таким именем в
    /// библиотеке объекта нет (норма оригинала, спека §6 п.1).
    pub range: Option<(u32, u32)>,
    pub cycles: u32,
}

impl PlayStep {
    /// Кадров с учётом повторов; клипа нет — ноль.
    pub fn frames(&self) -> u32 {
        match self.range {
            Some((s, e)) => (e - s + 1) * self.cycles,
            None => 0,
        }
    }
}

/// Схема момента удара (спека §3.6 плюс схема D, найденная здесь).
///
/// Схему задаёт ПОРЯДОК действий записи вокруг `actExecuteState`, и от неё
/// зависит, какой кадр объявляется моментом события.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitScheme {
    /// A — событие перед клипом: урон в нулевой кадр клипа.
    BeforeClip,
    /// B — событие МЕЖДУ клипами: клип расщеплён на `…before`/`…after`, урон
    /// приходится на первый кадр половинки `after` (татарин, лучник, бросок
    /// гранаты гренадёра).
    Split,
    /// C — событие перед клипом плюс «доигровка» (`attackpause0` офицера).
    BeforeClipWithTail,
    /// D — событие ПОСЛЕ клипов, дальше клипов нет: работа крестьянина
    /// (`workfood`/`workwood`/`workstone`/`construct`, `peasant.acl:2145-2147`,
    /// `:2252`) и два состояния шара (`balloon.acl:48,78`). Событие приходит на
    /// ПОСЛЕДНИЙ кадр предшествующего клипа.
    AfterClip,
}

/// Момент, в который движок вызывает состояние скрипта (`OnAclAnimationReached*`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HitMoment {
    pub scheme: HitScheme,
    /// Имя вызываемого состояния (`OnAclAnimationReachedAttack`, `…Work`, …).
    pub state: String,
    /// Клип, на кадре которого приходит удар.
    pub clip: String,
    /// Номер кадра источника; None — клипа нет в `.aaf` объекта.
    /// Для схем A/B/C это ПЕРВЫЙ кадр клипа, для схемы D — ПОСЛЕДНИЙ.
    pub frame: Option<u32>,
}

/// Цикл атаки одного слота оружия: сколько кадров играет состояние `attackN`
/// и с каким тактом актёра.
///
/// Зачем: у большинства рукопашных стволов `pause = 0` (третий аргумент
/// `SetObjBaseWeapon`), и тогда движок НЕ ставит паузу вовсе —
/// `_unit_ApplyAttackPause` обнуляет `attackdelay` (`lib/unit.script:10758-10759`,
/// `:10786-10789`), а темп ударов задаёт цикл анимации: петля
/// `attackN -> attackN` в `.acl` состоит из
/// `actExecuteState(OnAclAnimationReachedAttack)`, ОДНОГО проигрывания клипа
/// и `actExecuteState(...AttackEnd)` (`animations/acl/infantry.acl:1732-1765`),
/// то есть ровно один удар на цикл.
///
/// Кадры считаются ВКЛЮЧИТЕЛЬНО (`end - start + 1`), как в самих скриптах
/// игры: `frames := 1+ef-sf` в закомментированном блоке
/// `lib/unit.script:10763-10780` (блок отключён фигурными скобками — это
/// свидетельство о единицах измерения, а не о работающей ветке).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttackCycle {
    /// Имя состояния (`attack0`/`attack1`/`attack2`).
    pub state: String,
    /// Кадров на весь цикл, с учётом повторов и «доигровки» (схема C).
    pub frames: u32,
    /// Такт актёра, мс на кадр (`Interval`).
    pub interval_ms: u32,
    /// Схема момента удара, если у записи он есть.
    pub scheme: Option<HitScheme>,
}

/// Замах перед ПЕРВЫМ ударом: переход в состояние `attackN` из состояния вне
/// атаки ([`ObjectAnim::attack_windup`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttackWindup {
    /// Состояние-цель (`attack0`/`attack1`/`attack2`).
    pub state: String,
    /// Состояние-источник записи (`idle` либо `walk`).
    pub from: String,
    /// Кадров замаха; ноль — клипа нет в `.aaf` либо переход сам бьёт.
    pub frames: u32,
    /// Такт актёра, мс на кадр (`Interval`).
    pub interval_ms: u32,
    /// Есть ли в переходе `actExecuteState` — то есть бьёт ли он сам.
    pub hits: bool,
}

/// СМЕНА СТВОЛА В БОЮ: переход `<состояние со стволом M>` → `attack{N}`, M ≠ N
/// ([`ObjectAnim::weapon_swap`], кирпич N-K90).
///
/// Запись `.acl` ищется по ПАРЕ (откуда, куда), и пара со сменой ЦИФРЫ ствола
/// — своя, с клипом `trans{M}{N}`: `Name = attack0, From = idle1` играет
/// `trans10` (`animations/acl/infantry.acl:848-881`), `From = attack1` — тот
/// же `trans10` (`:1078-1111`). `actExecuteState` в этих записях нет, поэтому
/// время клипа проходит БЕЗ ударов — это и есть цена смены ствола.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeaponSwap {
    /// Состояние-цель (`attack{N}`).
    pub state: String,
    /// Состояние-источник найденной записи (`idle{M}`, `walk{M}`, `attack{M}`).
    pub from: String,
    /// Клип перехода (`trans{M}{N}`); пусто — запись без клипов.
    pub clip: String,
    /// Кадров перехода; ноль — клипа нет в `.aaf` объекта (норма оригинала,
    /// спека `weapon-swap.md` §5 п.8).
    pub frames: u32,
    /// Такт актёра, мс на кадр (`Interval`).
    pub interval_ms: u32,
    /// Есть ли в записи `actExecuteState` — то есть бьёт ли переход сам.
    pub hits: bool,
}

/// Проигрывание одного состояния конкретным объектом.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatePlay {
    pub from: String,
    pub state: String,
    pub steps: Vec<PlayStep>,
    pub hit: Option<HitMoment>,
    pub interval_ms: u32,
}

impl StatePlay {
    /// Кадров на весь переход.
    pub fn frames(&self) -> u32 {
        self.steps.iter().map(PlayStep::frames).sum()
    }

    /// Длительность в миллисекундах: кадры × `Interval` актёра.
    pub fn duration_ms(&self) -> u32 {
        self.frames() * self.interval_ms
    }

    /// Клипы, которых нет в `.aaf` объекта (недостижимые состояния оригинала).
    pub fn missing(&self) -> Vec<&str> {
        self.steps
            .iter()
            .filter(|s| s.range.is_none())
            .map(|s| s.clip.as_str())
            .collect()
    }
}

/// Объект со связанными анимациями: контроллер `.acl` и библиотека клипов `.aaf`.
#[derive(Debug, Clone)]
pub struct ObjectAnim {
    pub sid: String,
    /// `FrameAnimationCyclesLibName`; None — контроллера нет, играется
    /// `DefaultFrameAnimationName` (спека §3.1).
    pub acl_lib: Option<String>,
    /// Имя файла `.acl` (`infantry.acl`); None — библиотеки нет в `acl.lib`.
    pub acl_file: Option<String>,
    /// Имя `.aaf` без расширения (`pikeman`); None — актёр без анимаций.
    pub aaf_lib: Option<String>,
    /// `DefaultFrameAnimationName` из `.prop` — клип для объектов без ACL.
    pub default_clip: Option<String>,
    /// `Interval` актёра, мс на кадр.
    pub interval_ms: u32,
    /// Клипы `.aaf` в порядке файла.
    pub cycles: Vec<AnimCycle>,
    /// Записи `.acl` со снятым наследованием.
    pub entries: Vec<AclEntry>,
}

impl ObjectAnim {
    /// Клип по имени — НАИВНЫЙ поиск, ровно как «взять цикл по имени
    /// состояния». Для гренадёра `clip("attack2")` вернёт заглушку 153…154:
    /// бросок лежит в половинках, играть состояние надо через [`Self::play`]
    /// (`docs/design/nk16-anim-import.md` §3 п.2).
    pub fn clip(&self, name: &str) -> Option<&AnimCycle> {
        self.cycles
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
    }

    /// Запись состояния (петля `from == name`, иначе первый переход в него).
    pub fn entry(&self, state: &str) -> Option<&AclEntry> {
        let loops = self
            .entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(state) && e.from.eq_ignore_ascii_case(state));
        loops.or_else(|| {
            self.entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case(state))
        })
    }

    /// Все состояния контроллера объекта.
    pub fn states(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for e in &self.entries {
            if !out.iter().any(|s| s.eq_ignore_ascii_case(&e.name)) {
                out.push(e.name.clone());
            }
        }
        out
    }

    /// Что именно проиграет объект в состоянии `state`: клипы с кадрами и
    /// момент удара. None — такого состояния у контроллера нет.
    pub fn play(&self, state: &str) -> Option<StatePlay> {
        let entry = self.entry(state)?;
        Some(self.play_entry(entry))
    }

    /// Цикл атаки слота оружия `weapon_index` — длина петли `attackN`.
    ///
    /// Номер слота выбирает состояние: `gc_statetag_weapon_0 → attack0`,
    /// `_1 → attack1`, `_2 → attack2`
    /// (`units/unit.inc/ontagstates.inc:323-325`). Берётся ПЕТЛЯ состояния
    /// (`from == name`, [`Self::entry`]) — переход `idle → attack0` играет
    /// замах `prepare0` и повторяется не он (`infantry.acl:408-441`).
    ///
    /// None — состояния у контроллера нет либо клипа нет в `.aaf` объекта
    /// (кадров ноль): у оригинала это норма, темп такого ствола из данных
    /// анимации не выводится.
    pub fn attack_cycle(&self, weapon_index: u32) -> Option<AttackCycle> {
        let state = match weapon_index {
            0 => "attack0",
            1 => "attack1",
            2 => "attack2",
            _ => return None,
        };
        let play = self.play(state)?;
        let frames = play.frames();
        (frames > 0).then(|| AttackCycle {
            state: state.to_string(),
            frames,
            interval_ms: play.interval_ms,
            scheme: play.hit.as_ref().map(|h| h.scheme),
        })
    }

    /// ЗАМАХ перед первым ударом: переход `idle → attackN` (кирпич N-K30).
    ///
    /// В отличие от петли `attackN → attackN`, эта запись НЕ содержит ни
    /// одного `actExecuteState` — она только проигрывает клип `prepare{N}`
    /// (`animations/acl/infantry.acl:408-441`, `Name = attack0`,
    /// `From = idle`; та же начинка у записи `From = walk`, `:595-627`).
    /// Значит удара в ней нет, и первому удару предшествует замах длиной в
    /// клип: у пикинёра `prepare0` = 135..144 (`animations/aaf/pikeman.aaf:7`),
    /// то есть 10 кадров.
    ///
    /// Если запись перехода ВСЁ ЖЕ содержит событие (у части контроллеров
    /// вход в атаку сразу бьёт), замах равен нулю: удар приходит внутри
    /// самого перехода.
    ///
    /// None — перехода `idle → attackN` у контроллера нет вовсе (проверяется и
    /// `walk → attackN` — у пехоты обе записи одинаковы). Кадры равны нулю,
    /// когда клипа `prepare{N}` нет в `.aaf` объекта.
    pub fn attack_windup(&self, weapon_index: u32) -> Option<AttackWindup> {
        let state = match weapon_index {
            0 => "attack0",
            1 => "attack1",
            2 => "attack2",
            _ => return None,
        };
        let play = self
            .play_from("idle", state)
            .or_else(|| self.play_from("walk", state))?;
        Some(AttackWindup {
            state: state.to_string(),
            from: play.from.clone(),
            frames: if play.hit.is_some() { 0 } else { play.frames() },
            interval_ms: play.interval_ms,
            hits: play.hit.is_some(),
        })
    }

    /// ЦЕНА СМЕНЫ СТВОЛА: переход из состояния со стволом `from_slot` в
    /// `attack{to_slot}` (кирпич N-K90, спека `weapon-swap.md` §3.3, §4.1).
    ///
    /// Запись ищется по ПАРЕ, ровно как её ищет движок
    /// (`GameObjectMySwitchToTreeAnimationCyclesBlend`,
    /// `ontagstates.inc:355`; прямое чтение таблицы `matrix[from][to]`,
    /// `cossacks.exe:0x0086e828`): сначала `idle{M} → attack{N}`
    /// (`infantry.acl:848` для 1→0), затем `walk{M}` (`:1868`), затем
    /// `attack{M}` (`:1078`). Клип у всех трёх один и тот же — `trans{M}{N}`.
    ///
    /// `from_slot == to_slot` → None БЕЗ поиска: пары «оружие N уже в руках»
    /// в `.acl` нет вовсе, вход идёт прямо в петлю (инвариант кирпича N-K31).
    /// None и когда записи нет в контроллере (`cannon`, `galley`, `yacht` —
    /// у них `trans*` нет ни одного, спека §5 п.10).
    ///
    /// Кадры равны нулю, если клипа нет в `.aaf` объекта (спека §5 п.8).
    pub fn weapon_swap(&self, from_slot: u32, to_slot: u32) -> Option<WeaponSwap> {
        let state = match to_slot {
            0 => "attack0",
            1 => "attack1",
            2 => "attack2",
            _ => return None,
        };
        if from_slot == to_slot || from_slot > 2 {
            return None;
        }
        let play = ["idle", "walk", "attack"]
            .into_iter()
            .find_map(|p| self.play_from(&format!("{p}{from_slot}"), state))?;
        Some(WeaponSwap {
            state: state.to_string(),
            from: play.from.clone(),
            clip: play
                .steps
                .first()
                .map(|s| s.clip.clone())
                .unwrap_or_default(),
            frames: if play.hit.is_some() { 0 } else { play.frames() },
            interval_ms: play.interval_ms,
            hits: play.hit.is_some(),
        })
    }

    /// То же для конкретного перехода (`from` → `name`).
    pub fn play_from(&self, from: &str, state: &str) -> Option<StatePlay> {
        let entry = self
            .entries
            .iter()
            .find(|e| e.from.eq_ignore_ascii_case(from) && e.name.eq_ignore_ascii_case(state))?;
        Some(self.play_entry(entry))
    }

    fn play_entry(&self, entry: &AclEntry) -> StatePlay {
        let steps: Vec<PlayStep> = entry
            .clips()
            .into_iter()
            .map(|(clip, cycles)| PlayStep {
                clip: clip.to_string(),
                range: self.clip(clip).map(|c| (c.start, c.end)),
                cycles,
            })
            .collect();
        StatePlay {
            from: entry.from.clone(),
            state: entry.name.clone(),
            hit: self.hit_of(entry, &steps),
            steps,
            interval_ms: self.interval_ms,
        }
    }

    /// Момент удара по ПОРЯДКУ действий записи (спека §3.6 + схема D).
    ///
    /// Различаются четыре расклада вокруг первого `actExecuteState`:
    ///
    /// | клипы до | клипы после | схема | кадр события |
    /// |---|---|---|---|
    /// | нет | один | A `BeforeClip` | первый кадр этого клипа |
    /// | нет | два и больше | C `BeforeClipWithTail` | первый кадр первого |
    /// | есть | есть | B `Split` | первый кадр первого клипа ПОСЛЕ события |
    /// | есть | нет | D `AfterClip` | ПОСЛЕДНИЙ кадр клипа до события |
    ///
    /// **Допущение схемы D** (в файлах игры не написано, взято из замера):
    /// событие приходит на последний кадр клипа, а не на «конец + 1». Опора —
    /// уже измеренный оригинал в нашем ядре, `crates/sim/src/construction.rs:50-75`:
    /// период удара молотком равен ДЛИНЕ цикла `construct` (13 кадров 186..198,
    /// `peaaus.aaf:17`) на такт актёра 33 мс = 0.429 с, живой замер
    /// 0.4290 ± 0.0008 с. То есть между двумя ударами проходит ровно цикл, и
    /// удар садится на его последний кадр; «конец + 1» дал бы 14 кадров и
    /// 0.462 с — мимо замера на 7 %.
    fn hit_of(&self, entry: &AclEntry, steps: &[PlayStep]) -> Option<HitMoment> {
        let pos = entry.items.iter().position(|a| a.state().is_some())?;
        let state = entry.items[pos].state().unwrap_or("").to_string();
        let before: Vec<&str> = entry.items[..pos]
            .iter()
            .filter_map(AclAction::clip)
            .collect();
        let after: Vec<&str> = entry.items[pos + 1..]
            .iter()
            .filter_map(AclAction::clip)
            .collect();
        let (scheme, clip) = match (before.last(), after.first()) {
            (Some(_), Some(next)) => (HitScheme::Split, (*next).to_string()),
            (Some(prev), None) => (HitScheme::AfterClip, (*prev).to_string()),
            (None, Some(next)) if after.len() > 1 => {
                (HitScheme::BeforeClipWithTail, (*next).to_string())
            }
            (None, Some(next)) => (HitScheme::BeforeClip, (*next).to_string()),
            // Событие без единого клипа в записи (`pfx.acl:24-27` — вызов
            // состояния, которого в скриптах нет): момента у него нет.
            (None, None) => return None,
        };
        let frame = steps
            .iter()
            .find(|s| s.clip.eq_ignore_ascii_case(&clip))
            .and_then(|s| {
                s.range.map(|(start, end)| match scheme {
                    HitScheme::AfterClip => end,
                    _ => start,
                })
            });
        Some(HitMoment {
            scheme,
            state,
            clip,
            frame,
        })
    }
}

/// Привязка анимаций ко всем объектам игры: индексы `.prop`/`.actor`, корпус
/// `.acl` и все библиотеки клипов. Строится один раз, дальше — запросы.
#[derive(Debug, Clone)]
pub struct AnimBinder {
    game_dir: PathBuf,
    pub acl: AclDb,
    /// sid → путь `.prop` (все `data/objects/**`).
    props: BTreeMap<String, PathBuf>,
    /// имя актёра → путь `.actor`.
    actors: BTreeMap<String, PathBuf>,
    /// имя `.aaf` без расширения → клипы.
    aaf: BTreeMap<String, Vec<AnimCycle>>,
}

impl AnimBinder {
    pub fn load(game_dir: &Path) -> Self {
        let mut props = BTreeMap::new();
        let mut files = Vec::new();
        text::collect_files(&game_dir.join("data").join("objects"), "prop", &mut files);
        files.sort();
        for p in files {
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                props.entry(stem.to_ascii_lowercase()).or_insert(p);
            }
        }
        let mut actors = BTreeMap::new();
        let mut files = Vec::new();
        text::collect_files(&game_dir.join("data").join("actors"), "actor", &mut files);
        files.sort();
        for p in files {
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                actors.entry(stem.to_ascii_lowercase()).or_insert(p);
            }
        }
        AnimBinder {
            game_dir: game_dir.to_path_buf(),
            acl: load(game_dir),
            props,
            actors,
            aaf: crate::load_all_anim_cycles(game_dir).libs,
        }
    }

    /// Все sid, у которых есть `.prop` (порядок детерминирован).
    pub fn sids(&self) -> Vec<&str> {
        self.props.keys().map(String::as_str).collect()
    }

    /// Собрать привязку объекта. None — `.prop` не найден.
    pub fn object(&self, sid: &str) -> Option<ObjectAnim> {
        let path = self.props.get(&sid.to_ascii_lowercase())?;
        let prop = actor::flatten_prop_with_refurl(&self.game_dir, path);
        // Пустое значение `FrameAnimationCyclesLibName` = «контроллера нет»
        // (`actor::get` пустые значения не отдаёт).
        let acl_lib = actor::get(&prop, "FrameAnimationCyclesLibName").map(str::to_ascii_lowercase);
        let acl_file = acl_lib
            .as_deref()
            .and_then(|l| self.acl.lib_file.get(l))
            .filter(|f| !f.is_empty())
            .cloned();
        let entries = acl_file
            .as_deref()
            .and_then(|f| self.acl.files.get(f))
            .map(|f| f.entries.clone())
            .unwrap_or_default();
        let actor_name = actor::get(&prop, "LODActorName")
            .unwrap_or(sid)
            .to_ascii_lowercase();
        let mut aaf_lib = None;
        let mut interval_ms = DEFAULT_INTERVAL_MS;
        if let Some(actor_path) = self.actors.get(&actor_name) {
            let (rel, interval) = self.actor_anim(actor_path, MAX_DEPTH);
            if let Some(i) = interval {
                interval_ms = i;
            }
            aaf_lib = rel
                .as_deref()
                .filter(|r| !r.trim().is_empty())
                .and_then(|r| {
                    resolve_game_path(&self.game_dir, r)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .map(str::to_ascii_lowercase)
                });
        }
        let cycles = aaf_lib
            .as_deref()
            .and_then(|n| self.aaf.get(n))
            .cloned()
            .unwrap_or_default();
        Some(ObjectAnim {
            sid: sid.to_ascii_lowercase(),
            acl_lib,
            acl_file,
            aaf_lib,
            default_clip: actor::get(&prop, "DefaultFrameAnimationName").map(str::to_string),
            interval_ms,
            cycles,
            entries,
        })
    }

    /// `Animations.LoadFromFile` и `Interval` актёра с разворотом
    /// `section.begin {refurl=…refunit.actor}` (у актёров юнитов оба ключа
    /// приходят из шаблона `refobj.actor:82`).
    fn actor_anim(&self, path: &Path, depth: u32) -> (Option<String>, Option<u32>) {
        let Ok(text) = fs::read_to_string(path) else {
            return (None, None);
        };
        let (values, refs) = actor::flatten_full(&text);
        let anim = actor::get(&values, "Animations.LoadFromFile").map(str::to_string);
        let interval = actor::get(&values, "Interval").and_then(|v| v.trim().parse::<u32>().ok());
        if (anim.is_some() && interval.is_some()) || depth == 0 {
            return (anim, interval);
        }
        let base = refs
            .iter()
            .find(|(p, _)| p.is_empty())
            .and_then(|(_, r)| r.refurl.as_deref())
            .map(|r| resolve_game_path(&self.game_dir, r));
        match base {
            Some(b) if b != path => {
                let (banim, bint) = self.actor_anim(&b, depth - 1);
                (anim.or(banim), interval.or(bint))
            }
            _ => (anim, interval),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn docs_of(
        files: &[(&str, &str)],
    ) -> (BTreeMap<String, Doc>, BTreeMap<String, Option<String>>) {
        let mut docs = BTreeMap::new();
        let mut bases = BTreeMap::new();
        for (name, text) in files {
            let (values, refs) = actor::flatten_full(text);
            let base = refs
                .iter()
                .find(|(p, _)| p.is_empty())
                .and_then(|(_, r)| r.refurl.as_deref())
                .and_then(base_name);
            bases.insert((*name).to_string(), base);
            docs.insert(
                (*name).to_string(),
                Doc {
                    values,
                    refs: refs.into_iter().filter(|(p, _)| !p.is_empty()).collect(),
                },
            );
        }
        (docs, bases)
    }

    const REFUNIT: &str = r#"section.begin
   default : struct.begin
      Name =
      From =
      CyclesList = False
      global : struct.begin
         Action = actTrackPoint
         TrackPointMoveStep = 0
         TrackPointTurnStep = 10
         TrackPointMode = mmNone
      struct.end
      Options : struct.begin
         acoSmoothAnimation = True
         acoRandomFrame = False
         acoRandomCycle = False
         acoSkipActions = True
      struct.end
      items : struct.begin
         [0] : struct.begin
            Action = actAnimation
            AnimationName =
            NumberCycle = 1
         struct.end
      struct.end
   struct.end
   idle : struct.begin {refkey=.default}
      Name = idle
      From = idle
      items[0].AnimationName = idle
   struct.end
   walk : struct.begin {refkey=.idle}
      Name = walk
      From = walk
      global : struct.begin
         TrackPointMoveStep = 0.03
         TrackPointMode = mmDoTrackOnce
         TrackPointIdleName = idle
      struct.end
      items[0].AnimationName = walk
   struct.end
section.end
"#;

    const REFSPEED: &str = r#"section.begin
   peasantwalk : struct.begin
      TrackPointMoveStep = 0.0375
      TrackPointTurnStep = 11.125
   struct.end
section.end
"#;

    /// Цепочка `refkey` глубиной 3 (спека §8 п.3): `walkfood` в `peasant.acl`
    /// → `refunit.acl:.walk` → `.idle` → `.default`. Клип берётся из точечного
    /// переопределения, `Action` и `Options` — из шаблона, шаги — из пресета.
    #[test]
    fn refkey_chain_of_depth_three() {
        const PEASANT: &str = r#"section.begin
   [*] : struct.begin {refurl=.\data\animations\ref\refunit.acl; refkey=.walk}
      From = walkfood
      Name = walkfood
      global : struct.begin {refurl=.\data\animations\ref\refspeed.acl; refkey=.peasantwalk}
      struct.end
      items[0].AnimationName = walkfood
   struct.end
section.end
"#;
        let (docs, bases) = docs_of(&[
            ("peasant.acl", PEASANT),
            ("refunit.acl", REFUNIT),
            ("refspeed.acl", REFSPEED),
        ]);
        let entries = entries_of(&docs, &bases, "peasant.acl", MAX_DEPTH);
        assert_eq!(entries.len(), 1);
        let e = &entries[0];
        assert_eq!(e.from, "walkfood");
        assert_eq!(e.name, "walkfood");
        assert_eq!(e.clips(), vec![("walkfood", 1)]);
        assert!(e.options.smooth, "acoSmoothAnimation пришёл из шаблона");
        assert_eq!(
            e.global,
            Some(AclAction::TrackPoint {
                move_step: "0.0375".into(),
                turn_step: "11.125".into(),
                idle_name: "idle".into(),
                mode: "mmDoTrackOnce".into(),
            }),
            "шаги — из пресета refspeed, режим и idle — из refunit.acl:.walk"
        );
    }

    /// Точечное переопределение `items[N].Ключ` ложится на элемент шаблона:
    /// у `workfood` вид действия (`actAnimation`) приходит из `.default`, а
    /// второй элемент заводится целиком своим (`peasant.acl:2145-2147`).
    #[test]
    fn dotted_items_override_template() {
        const PEASANT: &str = r#"section.begin
   [*] : struct.begin {refurl=.\data\animations\ref\refunit.acl; refkey=.default}
      From = workfood
      Name = workfood
      items[0].AnimationName = workfood
      items[1].Action = actExecuteState
      items[1].ExecuteStateName= OnAclAnimationReachedWork
   struct.end
section.end
"#;
        let (docs, bases) = docs_of(&[("peasant.acl", PEASANT), ("refunit.acl", REFUNIT)]);
        let e = &entries_of(&docs, &bases, "peasant.acl", MAX_DEPTH)[0];
        assert_eq!(
            e.items,
            vec![
                AclAction::Animation {
                    clip: "workfood".into(),
                    cycles: 1
                },
                AclAction::ExecuteState {
                    state: "OnAclAnimationReachedWork".into()
                },
            ]
        );
        assert_eq!(e.event(), Some("OnAclAnimationReachedWork"));
    }

    /// Файловое наследование: запись накладки перекрывает базовую ПО КЛЮЧУ
    /// (`from`,`name`), новые ключи дописываются (спека §3.3, §7 п.6).
    #[test]
    fn file_inheritance_replaces_by_key() {
        const BASE: &str = r#"section.begin
   [*] : struct.begin
      From = attack2
      Name = attack2
      items[*] : struct.begin
         Action = actAnimation
         AnimationName = attack2
         NumberCycle = 1
      struct.end
   struct.end
   [*] : struct.begin
      From = idle
      Name = idle
      items[*] : struct.begin
         Action = actAnimation
         AnimationName = idle
         NumberCycle = 1
      struct.end
   struct.end
section.end
"#;
        const OVERLAY: &str = r#"section.begin {refurl=.\data\animations\acl\infantry.acl}
   [*] : struct.begin
      From = attack2
      Name = attack2
      items : struct.begin
         [*] : struct.begin
            Action = actAnimation
            AnimationName = attack2before
            NumberCycle = 1
         struct.end
         [*] : struct.begin
            Action = actExecuteState
            ExecuteStateName = OnAclAnimationReachedAttack
         struct.end
         [*] : struct.begin
            Action = actAnimation
            AnimationName = attack2after
            NumberCycle = 1
         struct.end
      struct.end
   struct.end
   [*] : struct.begin
      From = walk0
      Name = walk2
      items[*] : struct.begin
         Action = actAnimation
         AnimationName = trans02
         NumberCycle = 1
      struct.end
   struct.end
section.end
"#;
        let (docs, bases) = docs_of(&[("infantry.acl", BASE), ("infantrygrenadier.acl", OVERLAY)]);
        let entries = entries_of(&docs, &bases, "infantrygrenadier.acl", MAX_DEPTH);
        assert_eq!(entries.len(), 3, "2 базовых + 1 новый ключ");
        let attack = entries
            .iter()
            .find(|e| e.name == "attack2")
            .expect("attack2");
        assert_eq!(
            attack.clips(),
            vec![("attack2before", 1), ("attack2after", 1)],
            "накладка перекрыла базовый цельный клип"
        );
        assert!(entries.iter().any(|e| e.name == "walk2"));
        assert!(entries.iter().any(|e| e.name == "idle"));
    }

    /// Кольцо `{refurl=…}` не вешает разбор.
    #[test]
    fn ref_cycle_terminates() {
        const A: &str = "section.begin {refurl=.\\b.acl}\n   [*] : struct.begin\n      Name = idle\n      From = idle\n   struct.end\nsection.end\n";
        const B: &str = "section.begin {refurl=.\\a.acl}\n   [*] : struct.begin\n      Name = walk\n      From = walk\n   struct.end\nsection.end\n";
        let (docs, bases) = docs_of(&[("a.acl", A), ("b.acl", B)]);
        let entries = entries_of(&docs, &bases, "a.acl", MAX_DEPTH);
        assert!(entries.iter().any(|e| e.name == "idle"));
    }

    #[test]
    fn lib_keeps_empty_filename() {
        let text = "section.begin\n   Name = pikeman\n   FileName = .\\data\\animations\\acl\\infantry.acl\nsection.end\nsection.begin\n   Name = movearrow\n   FileName = \nsection.end\n";
        assert_eq!(
            parse_lib(text),
            vec![
                ("pikeman".to_string(), "infantry.acl".to_string()),
                ("movearrow".to_string(), String::new()),
            ]
        );
    }
}
