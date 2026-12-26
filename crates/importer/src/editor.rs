//! Данные редактора C3 из Steam-копии: палитра юнитов по нациям (как в
//! правой панели редактора оригинала), русские названия и прямоугольники
//! иконок в BMP-атласах GUI.
//!
//! Источники (все — файлы игры, читаются на месте):
//! - `data\scripts\lib\country.script` — секция членов наций в
//!   `_country_Init`: вызовы `_country_AddMember(sid, ..., категория,
//!   приоритет, ...)` под булевыми флагами наций; исполняется
//!   мини-интерпретатором [`crate::gsclang`] для каждой нации;
//! - `data\locale\ru\units.txt` / `gui.txt` / `misc.txt` — названия
//!   (cp1251, формат «@ключ / значение на следующей строке»);
//! - `data\hud\hud.mat` + `hud.tex` — материал → атлас и прямоугольник
//!   (иконки юнитов `icons.unit.<sid>`, зданий `icons.bld.<...>`, элементы
//!   панелей); картинки — `data\hud\textures\ui\*.bmp` ([`crate::bmp`]).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::gsclang::{Interp, UpgradeRecord, Value};

/// Нации в порядке cid (см. `_country_IDToBoolean` в country.script).
/// Один список на репозиторий — таблица `data`, чтобы cid импортёра и cid
/// ядра не разъезжались (от этого зависит [`editor_visible`]).
pub const COUNTRY_SIDS: [&str; data::nation::NUM_COUNTRIES] = data::nation::COUNTRY_SIDS;

/// Число категорий палитры (gc_country_editorplace_category_count).
pub const CATEGORY_COUNT: usize = 7;

/// Локализационные ключи заголовков категорий (`gui|placeunits.category.*`),
/// в порядке индексов категорий 0..6.
pub const CATEGORY_LOC_KEYS: [&str; CATEGORY_COUNT] = [
    "infantry",
    "cavalry",
    "diplomacy",
    "artillery",
    "ships",
    "buildings",
    "misc",
];

/// Юнит в палитре редактора.
#[derive(Debug, Clone)]
pub struct EditorEntry {
    pub sid: String,
    /// Русское название (units.txt), фолбэк — sid.
    pub name: String,
    pub priority: i64,
}

/// Нация с палитрой по категориям (порядок внутри категории — как в
/// оригинале: по убыванию приоритета, стабильно по порядку объявления).
#[derive(Debug, Clone)]
pub struct EditorNation {
    pub csid: String,
    pub cid: u8,
    /// Русское название (units.txt @csid).
    pub name: String,
    pub categories: Vec<Vec<EditorEntry>>,
}

/// Прямоугольник материала в BMP-атласе.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatRect {
    pub image: PathBuf,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// Вся статика редактора, собранная из файлов игры.
#[derive(Debug, Clone)]
pub struct EditorDb {
    /// Нации, видимые в редакторе: те, у кого `_country_IsCountryAvailable`
    /// поднял `bVisibleInEditor` при заданном наборе DLC
    /// (`country.script:4227-4279`), в порядке cid.
    pub nations: Vec<EditorNation>,
    /// Русские заголовки категорий (Пехота, Кавалерия, ...).
    pub category_names: [String; CATEGORY_COUNT],
    /// Материал GUI → атлас и прямоугольник (`icons.unit.*`, `icons.bld.*`,
    /// `icons.keycolor.*`, `resourcepanel.*`, `btn.*`, ...).
    pub materials: BTreeMap<String, MatRect>,
    /// Локализация: units (названия юнитов и наций).
    pub loc_units: BTreeMap<String, String>,
    /// Локализация: gui (подписи панелей).
    pub loc_gui: BTreeMap<String, String>,
    /// Локализация: misc (счётчик населения и пр.).
    pub loc_misc: BTreeMap<String, String>,
}

impl EditorDb {
    /// Иконка объекта по правилу оригинала `_misc_GetUnitIconNameByID`
    /// (misc.script:956-971): зданию — `icons.bld.<sid>`, а если такого
    /// материала нет, `icons.bld.<sid без 3-буквенного префикса нации>`;
    /// всем прочим — `icons.unit.<sid>` БЕЗ отсечения префикса.
    pub fn icon_material_name(&self, sid: &str, building: bool) -> Option<String> {
        if !building {
            let n = format!("icons.unit.{sid}");
            return self.materials.contains_key(&n).then_some(n);
        }
        let n = format!("icons.bld.{sid}");
        if self.materials.contains_key(&n) {
            return Some(n);
        }
        if sid.len() > 3 {
            let n = format!("icons.bld.{}", &sid[3..]);
            if self.materials.contains_key(&n) {
                return Some(n);
            }
        }
        None
    }

    /// Иконка для палитры редактора, где вид объекта заранее не известен:
    /// `icons.unit.<sid>` → правило зданий. Точное правило оригинала —
    /// [`Self::icon_material_name`].
    pub fn icon_material(&self, sid: &str) -> Option<&MatRect> {
        self.icon_material_key(sid)
            .and_then(|n| self.materials.get(&n))
    }

    /// То же, но именем материала (клиенту нужен ключ кэша спрайтов).
    pub fn icon_material_key(&self, sid: &str) -> Option<String> {
        self.icon_material_name(sid, false)
            .or_else(|| self.icon_material_name(sid, true))
    }

    pub fn unit_name(&self, sid: &str) -> String {
        self.loc_units
            .get(sid)
            .cloned()
            .unwrap_or_else(|| sid.into())
    }
}

/// Декодер cp1251 → UTF-8 (русские локали и скрипты игры).
pub fn cp1251_to_string(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| match b {
            0x00..=0x7F => b as char,
            0xC0..=0xFF => char::from_u32(0x0410 + (b as u32 - 0xC0)).unwrap_or('?'),
            0xA8 => 'Ё',
            0xB8 => 'ё',
            0xB9 => '№',
            0xAB => '«',
            0xBB => '»',
            0x96 => '–',
            0x97 => '—',
            0x85 => '…',
            0x92 => '’',
            0x93 => '“',
            0x94 => '”',
            0xA0 => ' ',
            _ => '?',
        })
        .collect()
}

/// Разбор локали `.txt`: строки `@ключ`, значением служит следующая строка.
pub fn parse_locale_txt(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut pending: Option<String> = None;
    for line in text.lines() {
        let t = line.trim();
        if let Some(key) = t.strip_prefix('@') {
            if let Some(k) = pending.take() {
                out.insert(k, String::new());
            }
            pending = Some(key.trim().to_string());
        } else if let Some(k) = pending.take() {
            out.insert(k, t.to_string());
        }
    }
    if let Some(k) = pending {
        out.insert(k, String::new());
    }
    out
}

/// Таблица локали `data\locale\ru\<table>.txt` (units / gui / misc).
pub fn load_locale(game_dir: &Path, table: &str) -> Result<BTreeMap<String, String>> {
    let path = game_dir
        .join("data")
        .join("locale")
        .join("ru")
        .join(format!("{table}.txt"));
    let bytes = fs::read(&path).with_context(|| format!("чтение {}", path.display()))?;
    Ok(parse_locale_txt(&cp1251_to_string(&bytes)))
}

/// Прямоугольники GUI из общего разбора [`crate::hud`]. Битые материалы
/// (`btn.56x56.frame` и ещё 10, `docs/spec/hud.md` §3.3) сюда не попадают:
/// их координаты указывают в пустую область атласа.
fn load_materials(game_dir: &Path) -> Result<BTreeMap<String, MatRect>> {
    let atlas = crate::hud::load(game_dir)?;
    let mut out = BTreeMap::new();
    for (name, m) in &atlas.materials {
        if let Some(r) = m.rect().filter(|r| !r.broken) {
            out.insert(
                name.clone(),
                MatRect {
                    image: r.image.clone(),
                    x: r.x,
                    y: r.y,
                    w: r.w,
                    h: r.h,
                },
            );
        }
    }
    Ok(out)
}

/// Апгрейд нации: разрешённый sid и место объявления.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpgradeSid {
    pub sid: String,
    /// Поле `level` вызова `Add*` (у регистрации в приватном списке — нет).
    pub level: Option<i64>,
    /// Вызов был `_country_AddPrivateUpgrade` (sid уже добавлен раньше).
    pub private: bool,
    /// Строка в `data/scripts/lib/country.script` (1-based).
    pub line: u32,
}

/// Результат перечисления апгрейдов одной нации.
#[derive(Debug, Clone)]
pub struct UpgradeDb {
    /// Нация-образец, для которой раскрыто дерево.
    pub csid: String,
    /// Уникальные sid в порядке первого объявления.
    pub entries: Vec<UpgradeSid>,
    /// Сколько вызовов конструкторов не удалось разрешить.
    pub unresolved: usize,
    /// Диагностика интерпретатора (пропущенные ветки и т.п.), без повторов.
    pub notes: Vec<String>,
}

/// Срез country.script: тело `_country_Init` от `begin` до секции
/// `// FIXED PRODUCE` (палитра целиком объявляется до неё).
fn member_section(script: &str) -> Result<&str> {
    let lower = script.to_ascii_lowercase();
    let proc_at = lower
        .find("procedure _country_init(")
        .context("country.script: нет procedure _country_Init")?;
    let begin_at = lower[proc_at..]
        .find("\nbegin")
        .map(|i| proc_at + i + "\nbegin".len())
        .context("country.script: нет begin после заголовка _country_Init")?;
    let end_at = script[begin_at..]
        .find("FIXED PRODUCE")
        .map(|i| begin_at + i)
        .unwrap_or_else(|| {
            lower[begin_at..]
                .find("procedure _country_initall")
                .map(|i| begin_at + i)
                .unwrap_or(script.len())
        });
    Ok(&script[begin_at..end_at])
}

/// Окружение интерпретатора для одной нации.
fn nation_env(csid: &str) -> BTreeMap<String, Value> {
    let mut env = BTreeMap::new();
    for sid in COUNTRY_SIDS {
        env.insert(sid.to_string(), Value::Bool(sid == csid));
    }
    env.insert("csid".into(), Value::Str(csid.into()));
    env.insert("bearlybird".into(), Value::Bool(true));
    env.insert("baddifnotexist".into(), Value::Bool(true));
    let cats: [(&str, i64); 8] = [
        ("none", -1),
        ("infantry", 0),
        ("cavalry", 1),
        ("diplomatic", 2),
        ("artillery", 3),
        ("ships", 4),
        ("buildings", 5),
        ("misc", 6),
    ];
    for (name, id) in cats {
        env.insert(
            format!("gc_country_editorplace_category_{name}"),
            Value::Int(id),
        );
    }
    // Роли ИИ `gc_ai_unit_*` (аргумент 6 `_country_AddMember`) — чтобы
    // экстрактор резолвил `airole` пары (нация, sid), а не отбрасывал его.
    for (name, id) in data::nation::ai_role::ALL {
        env.insert(format!("gc_ai_unit_{name}"), Value::Int(i64::from(id)));
    }
    env
}

/// Нация-образец, для которой раскрывается дерево апгрейдов.
///
/// Перечислять все 24 нации незачем: набор апгрейдов у них одинаковый по
/// составу (различия — цены через `_country_ModifyUpgrade` и отсутствие
/// отдельных веток), а в реестре это дало бы ~2300 записей вместо ~250.
pub const UPGRADE_SAMPLE_NATION: &str = "aus";

/// Диапазон строк процедуры: от заголовка до следующего объявления
/// верхнего уровня (`[начало, конец)`, индексы 0-based).
fn proc_lines(lines: &[&str], header: &str) -> Result<(usize, usize)> {
    let start = lines
        .iter()
        .position(|l| l.to_ascii_lowercase().starts_with(header))
        .with_context(|| format!("country.script: нет {header}"))?;
    let end = lines[start + 1..]
        .iter()
        .position(|l| {
            let low = l.to_ascii_lowercase();
            low.starts_with("procedure ") || low.starts_with("function ")
        })
        .map(|i| start + 1 + i)
        .unwrap_or(lines.len());
    Ok((start, end))
}

/// Срез country.script с деревом апгрейдов: процедуры `_country_Init`
/// (глобальные апгрейды) и `_country_InitUnitsUpgrades` (паки по юнитам),
/// первая вызывает вторую. Всё остальное заменено пустыми строками, чтобы
/// номера строк совпадали с исходным файлом.
fn upgrade_section(script: &str) -> Result<String> {
    let lines: Vec<&str> = script.lines().collect();
    let packs = proc_lines(&lines, "procedure _country_initunitsupgrades(")?;
    let init = proc_lines(&lines, "procedure _country_init(")?;
    let mut out = String::with_capacity(script.len());
    for (i, line) in lines.iter().enumerate() {
        if (i >= packs.0 && i < packs.1) || (i >= init.0 && i < init.1) {
            out.push_str(line);
        }
        out.push('\n');
    }
    Ok(out)
}

/// Апгрейды нации-образца (Австрия): дерево раскрывается исполнением
/// `_country_Init` мини-интерпретатором, sid собираются из вызовов
/// `_country_AddUpgrade`, `_country_AddUpgradeWithAccessControl` и
/// `_country_AddPrivateUpgrade`.
pub fn load_upgrade_sids(game_dir: &Path) -> Result<UpgradeDb> {
    load_upgrade_sids_for(game_dir, UPGRADE_SAMPLE_NATION)
}

/// То же для произвольной нации (`aus`, `tur`, ...).
pub fn load_upgrade_sids_for(game_dir: &Path, csid: &str) -> Result<UpgradeDb> {
    let script_path = game_dir
        .join("data")
        .join("scripts")
        .join("lib")
        .join("country.script");
    let script = cp1251_to_string(
        &fs::read(&script_path).with_context(|| format!("чтение {}", script_path.display()))?,
    );
    let section = upgrade_section(&script)?;
    let mut interp = Interp::new(&section, nation_env(csid))
        .with_context(|| format!("лексер дерева апгрейдов ({csid})"))?;
    interp
        .run()
        .with_context(|| format!("объявления дерева апгрейдов ({csid})"))?;
    interp
        .call_toplevel("_country_init")
        .with_context(|| format!("исполнение _country_Init ({csid})"))?;

    let mut seen = std::collections::BTreeSet::new();
    let mut entries = Vec::new();
    for u in &interp.upgrades {
        if !seen.insert(u.sid.clone()) {
            continue;
        }
        entries.push(UpgradeSid {
            sid: u.sid.clone(),
            level: u.level,
            private: u.private,
            line: u.line,
        });
    }
    let mut notes = interp.notes.clone();
    notes.sort();
    notes.dedup();
    Ok(UpgradeDb {
        csid: csid.to_string(),
        entries,
        unresolved: interp.unresolved_upgrades,
        notes,
    })
}

/// Целые константы `gc_*` из `data/scripts/dmscript.global`.
///
/// Без них дерево апгрейдов не раскрывается: `gc_upg_type_*`,
/// `gc_obj_weapon_kind_*` и `gc_upg_tooltiptype_*` — это ТИП И ЭФФЕКТ
/// апгрейда (`AddUpgradePack`, country.script:882-919), а `gc_MaxUnitsArr`
/// (dmscript.global:138) — граница циклов, которыми заполняются списки целей
/// `garr_*` (country.script:3141-3430). Файл — список `ИМЯ = число;` внутри
/// `section.begin`; выражения (`a+b`, `1 shl n`) пропускаются: ни одна нужная
/// нам константа так не задана.
fn global_consts(game_dir: &Path) -> Result<BTreeMap<String, Value>> {
    let path = game_dir
        .join("data")
        .join("scripts")
        .join("dmscript.global");
    let text =
        cp1251_to_string(&fs::read(&path).with_context(|| format!("чтение {}", path.display()))?);
    let mut out = BTreeMap::new();
    for line in text.lines() {
        let line = line.split("//").next().unwrap_or("").trim();
        let Some((name, rest)) = line.split_once('=') else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let value = rest.trim().trim_end_matches(';').trim();
        let Ok(n) = value.parse::<i64>() else {
            continue;
        };
        out.insert(name.to_ascii_lowercase(), Value::Int(n));
    }
    Ok(out)
}

/// Полная таблица апгрейдов одной нации — то, что в оригинале лежит в
/// `gCountry[cid]` (`dmscript.global:1883-1910`).
#[derive(Debug, Clone)]
pub struct NationUpgrades {
    pub csid: String,
    pub cid: u8,
    /// `gCountry[cid].upgrade[..]`; слот 0 — пустышка `null`
    /// (country.script:3431), она сохранена: индексация оригинала значима.
    pub upgrades: Vec<UpgradeRecord>,
    /// `upgradelinks[i]` — пары «выполнен → включается»; записи с пустым
    /// концом оставлены как есть (обрыв цепочки, country.script:3748).
    pub links: Vec<[String; 2]>,
    /// `upgradeprivate[..]` — список sid, поведения не задаёт (спека §4.3).
    pub private: Vec<String>,
    /// Диагностика интерпретатора без повторов.
    pub notes: Vec<String>,
    /// Сколько конструкторов не разрешилось.
    pub unresolved: usize,
}

impl NationUpgrades {
    /// Панели построек: префикс sid → список sid в порядке объявления
    /// (`upgradeplace`, country.script:661-667).
    pub fn places(&self) -> Vec<(String, Vec<String>)> {
        let mut out: Vec<(String, Vec<String>)> = Vec::new();
        for u in self.upgrades.iter().skip(1) {
            match out.iter_mut().find(|(p, _)| *p == u.place) {
                Some((_, list)) => list.push(u.sid.clone()),
                None => out.push((u.place.clone(), vec![u.sid.clone()])),
            }
        }
        out
    }
}

/// Полное дерево апгрейдов нации: исполняется тот же срез country.script,
/// что и в [`load_upgrade_sids_for`], но собираются ВСЕ поля записи, а не
/// только sid.
pub fn load_upgrades_for(game_dir: &Path, csid: &str) -> Result<NationUpgrades> {
    let script_path = game_dir
        .join("data")
        .join("scripts")
        .join("lib")
        .join("country.script");
    let script = cp1251_to_string(
        &fs::read(&script_path).with_context(|| format!("чтение {}", script_path.display()))?,
    );
    let section = upgrade_section(&script)?;
    let mut env = nation_env(csid);
    env.extend(global_consts(game_dir)?);
    let mut interp =
        Interp::new(&section, env).with_context(|| format!("лексер дерева апгрейдов ({csid})"))?;
    interp
        .run()
        .with_context(|| format!("объявления дерева апгрейдов ({csid})"))?;
    interp
        .call_toplevel("_country_init")
        .with_context(|| format!("исполнение _country_Init ({csid})"))?;
    let mut notes = interp.notes.clone();
    notes.sort();
    notes.dedup();
    Ok(NationUpgrades {
        csid: csid.to_string(),
        cid: COUNTRY_SIDS
            .iter()
            .position(|c| *c == csid)
            .unwrap_or_default() as u8,
        upgrades: interp.upgrade_table,
        links: interp.upgrade_links,
        private: interp.upgrade_private,
        notes,
        unresolved: interp.unresolved_upgrades,
    })
}

/// Видна ли нация в палитре редактора при наборе DLC `dlcs`: выходной
/// `bVisibleInEditor` процедуры `_country_IsCountryAvailable`
/// (`country.script:4227-4279`), а не список исключений.
///
/// В оригинале флаг поднимается двумя путями: сценарная `mis` получает его
/// напрямую (`country.script:4235-4236`), всем остальным — только вместе с
/// `bPlayable` (`country.script:4272-4276`). Поэтому DLC-гейт `bPlayable`
/// протекает и в редактор: у Шотландии условие `and`, а не `or`
/// (`country.script:4265`), и без `exp1` она пропадает и из списка редактора.
/// Разбор ветвей — [`data::nation::availability`].
fn editor_visible(cid: u8, dlcs: u8) -> bool {
    data::nation::availability(cid, dlcs).visible_in_editor
}

/// Сборка всей базы редактора из папки игры для набора DLC `dlcs`: список
/// наций фильтруется [`editor_visible`].
pub fn load_editor_db_for_dlcs(game_dir: &Path, dlcs: u8) -> Result<EditorDb> {
    let script_path = game_dir
        .join("data")
        .join("scripts")
        .join("lib")
        .join("country.script");
    let script = cp1251_to_string(
        &fs::read(&script_path).with_context(|| format!("чтение {}", script_path.display()))?,
    );
    let section = member_section(&script)?;

    let loc_units = load_locale(game_dir, "units")?;
    let loc_gui = load_locale(game_dir, "gui")?;
    let loc_misc = load_locale(game_dir, "misc")?;

    let mut nations = Vec::new();
    for (cid, csid) in COUNTRY_SIDS.iter().enumerate() {
        let cid = cid as u8;
        if !editor_visible(cid, dlcs) {
            continue;
        }
        let mut interp = Interp::new(section, nation_env(csid))
            .with_context(|| format!("лексер country.script ({csid})"))?;
        interp
            .run()
            .with_context(|| format!("интерпретация членов нации {csid}"))?;
        for note in &interp.notes {
            log_note(csid, note);
        }
        let mut categories: Vec<Vec<EditorEntry>> = vec![Vec::new(); CATEGORY_COUNT];
        for m in &interp.members {
            let cat = m.category as usize;
            if cat < CATEGORY_COUNT {
                categories[cat].push(EditorEntry {
                    sid: m.sid.clone(),
                    name: loc_units
                        .get(&m.sid)
                        .cloned()
                        .unwrap_or_else(|| m.sid.clone()),
                    priority: m.priority,
                });
            }
        }
        // Порядок оригинала: приоритет по убыванию, внутри — порядок объявления.
        for cat in &mut categories {
            cat.sort_by_key(|e| -e.priority);
        }
        nations.push(EditorNation {
            csid: csid.to_string(),
            cid,
            name: loc_units
                .get(*csid)
                .cloned()
                .unwrap_or_else(|| csid.to_string()),
            categories,
        });
    }

    let category_names = CATEGORY_LOC_KEYS.map(|key| {
        loc_gui
            .get(&format!("placeunits.category.{key}"))
            .cloned()
            .unwrap_or_else(|| key.to_string())
    });

    Ok(EditorDb {
        nations,
        category_names,
        materials: load_materials(game_dir)?,
        loc_units,
        loc_gui,
        loc_misc,
    })
}

/// Сборка базы редактора для набора DLC клиента — сейчас всегда
/// `dlc::ALL` (`crates/client/src/lobby/state.rs`), как в оригинале при
/// полной установке.
pub fn load_editor_db(game_dir: &Path) -> Result<EditorDb> {
    load_editor_db_for_dlcs(game_dir, data::nation::dlc::ALL)
}

fn log_note(csid: &str, note: &str) {
    eprintln!("editor-db [{csid}]: {note}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::find_game_dir;

    #[test]
    fn locale_parse_shape() {
        let txt = "\t@aus\nАвстрия\n\t@pol\nПольша\n\t@empty\n\t@last\nконец\n";
        let map = parse_locale_txt(txt);
        assert_eq!(map.get("aus").map(String::as_str), Some("Австрия"));
        assert_eq!(map.get("pol").map(String::as_str), Some("Польша"));
        assert_eq!(map.get("empty").map(String::as_str), Some(""));
        assert_eq!(map.get("last").map(String::as_str), Some("конец"));
    }

    #[test]
    fn cp1251_basics() {
        assert_eq!(
            cp1251_to_string(&[0xCF, 0xEE, 0xEB, 0xFC, 0xF8, 0xE0]),
            "Польша"
        );
    }

    /// Полная запись апгрейда: числа сверяются со спекой `upgrades.md`
    /// §7 и §8.5 (планка data, допуск ноль).
    #[test]
    fn upgrade_records_from_real_game() {
        let Ok(dir) = crate::find_game_dir(None) else {
            eprintln!("upgrade_records_from_real_game: игра не найдена, тест пропущен");
            return;
        };
        let db = load_upgrades_for(&dir, "aus").expect("дерево апгрейдов Австрии");
        eprintln!(
            "aus: записей {}, связей {}, приватных {}, неразрешённых {}",
            db.upgrades.len(),
            db.links.len(),
            db.private.len(),
            db.unresolved
        );
        let by = |sid: &str| {
            db.upgrades
                .iter()
                .find(|u| u.sid == sid)
                .unwrap_or_else(|| panic!("нет апгрейда {sid}"))
        };
        // §7.1 ратуша: XVIII век, 300 кадров, 2,2, 30000 еды / 5000 золота /
        // 2000 железа / 2000 угля (country.script:3438).
        let cen = by("auscen.1");
        assert_eq!(cen.price, [30000, 0, 0, 5000, 2000, 2000]);
        assert_eq!((cen.time_frames, cen.x, cen.y, cen.level), (300, 2, 2, 1));
        // §7.2 мельница (country.script:3454, 3466).
        assert_eq!(by("eurmil.1").price, [750, 0, 0, 250, 0, 0]);
        assert_eq!(by("eurmil.1").value, 140);
        assert_eq!(by("eurmil.2").price, [25600, 0, 0, 3350, 2000, 0]);
        assert!(!by("eurmil.2").enabled, "второй уровень мельницы выключен");
        // §7.3 академия (country.script:3474, 3530, 3627).
        assert_eq!(by("ausaca.1").price, [0, 200, 0, 325, 0, 0]);
        assert_eq!(by("ausaca.10").value, -7500000);
        assert_eq!(by("ausaca.26").time_frames, 1000);
        // §8.5 образец пака: ausbar.pikeman.
        let pike: Vec<(i64, [i64; 6], bool)> = (1..=6)
            .map(|n| {
                let u = by(&format!("ausbar.pikeman.1.{n}"));
                (u.value, u.price, u.enabled)
            })
            .collect();
        assert_eq!(
            pike,
            [
                (1, [200, 0, 0, 50, 0, 0], true),
                (2, [1300, 0, 0, 300, 0, 0], false),
                (2, [3600, 0, 0, 450, 0, 0], false),
                (1, [7200, 0, 0, 1850, 0, 0], false),
                (2, [16030, 0, 0, 2000, 0, 0], false),
                (2, [15000, 0, 0, 1875, 0, 0], false),
            ]
        );
        assert_eq!(by("ausbar.pikeman.1.1").targets[0], "pikeman");
        assert_eq!(by("ausbar.pikeman.1.1").reqs, ["ausbla"]);
        // §7.6 шахта: индивидуальный апгрейд.
        assert!(by("eurgol.1").individual);
        assert_eq!(by("eurgol.1").value, 5);
        assert_eq!(by("eurgol.6").price, [50200, 0, 0, 25950, 0, 0]);
        // §7.5 артиллерия: цепочка обрывается на третьем уровне.
        for n in &db.notes {
            eprintln!("note: {n}");
        }
        let live: Vec<&[String; 2]> = db
            .links
            .iter()
            .filter(|l| l[0].starts_with("ausart.cannon.1.") && !l[1].is_empty())
            .collect();
        assert_eq!(live.len(), 2, "живых связей у ausart.cannon.1: {live:?}");
        // Цепочка юнитского пака (спека §8.2, country.script:921-922).
        assert!(db
            .links
            .iter()
            .any(|l| l[0] == "ausbar.pikeman.1.1" && l[1] == "ausbar.pikeman.1.2"));
        // Обрыв цепочки драгуна (country.script:1664-1665): связь есть, но
        // ведёт в пустоту.
        let dr = db
            .links
            .iter()
            .find(|l| l[0] == "aussta.dragoon.1.3")
            .expect("связь aussta.dragoon.1.3");
        assert_eq!(dr[1], "", "четвёртый уровень драгуна отключён");
    }

    /// Перечисление апгрейдов Австрии на реальной Steam-копии.
    ///
    /// Опорные точки — §7 `docs/spec/upgrades.md`: ратуша, мельница, академия,
    /// кузница, артиллерия, шахты, башня, ворота, паром, порт и юнитские паки
    /// (`ausbar.pikeman.*` выписан в §8.5 целиком).
    #[test]
    fn upgrade_sids_from_real_game() {
        let Ok(dir) = find_game_dir(None) else {
            eprintln!("upgrade_sids_from_real_game: игра не найдена, тест пропущен");
            return;
        };
        let db = load_upgrade_sids(&dir).expect("перечисление апгрейдов");
        assert_eq!(db.csid, "aus");
        let sids: Vec<&str> = db.entries.iter().map(|e| e.sid.as_str()).collect();
        eprintln!(
            "апгрейдов Австрии: {} (неразрешённых вызовов: {})",
            sids.len(),
            db.unresolved
        );
        // Потолок массива оригинала — gc_country_maxupgradecount = 320
        // (dmscript.global:709), глобальных по §7 около 96.
        assert!(
            (150..320).contains(&sids.len()),
            "неправдоподобное число апгрейдов: {}",
            sids.len()
        );
        assert_eq!(db.unresolved, 0, "неразрешённые sid: {:?}", db.notes);

        for expected in [
            "null",                // пустышка, country.script:3431
            "auscen.1",            // XVIII век, :3438
            "eurmil.1",            // мельница, :3454
            "eurmil.2",            // :3466
            "ausaca.1",            // академия, :3474
            "ausaca.36",           // :3709
            "ausbla.1",            // кузница, :3714
            "ausbla.6",            // :3738
            "ausart.cannon.1.1",   // артиллерия, :3758
            "ausart.howitzer.2.6", // :3844
            "eurgol.1",            // шахты, :3871
            "eurcoa.6",            // :3881
            "eurtow.5",            // башня, :3911
            "ukrwwa.1",            // ворота, :3943
            "eurswa.1",            // :3969
            "ferry.1",             // паром, :3936
            "eurpor.1",            // порт, :3993
            "ausbar.pikeman.1.1",  // пак пикинёров, §8.5
            "ausbar.pikeman.2.6",  // верхний уровень, :2108
            "ausbar.roundshier.1.6",
            "ausba2.pikeman18.1.1",
            "aussta.reiter.1.1",
        ] {
            assert!(sids.contains(&expected), "нет апгрейда {expected}");
        }

        // Уровни: пак юнита нумеруется level = n+1 (§8.1).
        let lvl = |sid: &str| {
            db.entries
                .iter()
                .find(|e| e.sid == sid)
                .and_then(|e| e.level)
        };
        assert_eq!(lvl("ausbar.pikeman.1.1"), Some(2));
        assert_eq!(lvl("ausbar.pikeman.1.6"), Some(7));
        assert_eq!(lvl("ausaca.1"), Some(1));

        // Ссылка на строку объявления должна вести в country.script.
        let aca1 = db.entries.iter().find(|e| e.sid == "ausaca.1").unwrap();
        assert_eq!(aca1.line, 3474, "строка объявления ausaca.1");

        // Чужих наций в наборе быть не должно.
        for e in &db.entries {
            assert!(
                !e.sid.starts_with("fra") && !e.sid.starts_with("tur"),
                "чужая нация: {}",
                e.sid
            );
        }
    }

    /// Список наций редактора выводится из `_country_IsCountryAvailable`
    /// (`country.script:4227-4279`), а не из списка исключений: при полном
    /// наборе DLC это 22 нации (24 минус сценарные tat/lit, которых нет в
    /// `case` — `country.script:4244-4270`), а без `exp1` из редактора
    /// уходит Шотландия: её `bPlayable` требует DLC через `and`
    /// (`country.script:4265`), а `bVisibleInEditor` поднимается только
    /// вместе с `bPlayable` (`country.script:4272-4276`).
    #[test]
    fn editor_nations_follow_dlc_from_real_game() {
        let Ok(dir) = find_game_dir(None) else {
            eprintln!("editor_nations_follow_dlc_from_real_game: игра не найдена, тест пропущен");
            return;
        };
        use data::nation::dlc;

        let all = load_editor_db_for_dlcs(&dir, dlc::ALL).expect("EditorDb при dlc::ALL");
        let sids: Vec<&str> = all.nations.iter().map(|n| n.csid.as_str()).collect();
        assert_eq!(sids.len(), 22, "нации при dlc::ALL: {sids:?}");
        assert!(!sids.contains(&"tat"), "tat в редакторе: {sids:?}");
        assert!(!sids.contains(&"lit"), "lit в редакторе: {sids:?}");
        assert!(sids.contains(&"sco"), "sco нет при dlc::ALL: {sids:?}");
        // Сценарная mis видна в редакторе, хотя играть за неё нельзя
        // (country.script:4235-4236).
        assert!(sids.contains(&"mis"), "mis нет при dlc::ALL: {sids:?}");
        // Порядок — по возрастанию cid.
        assert!(all.nations.windows(2).all(|w| w[0].cid < w[1].cid));
        for n in &all.nations {
            assert_eq!(COUNTRY_SIDS[usize::from(n.cid)], n.csid, "cid {} ", n.cid);
        }

        let no_exp1 = load_editor_db_for_dlcs(&dir, dlc::ALL & !dlc::EXP1).expect("EditorDb");
        let no_sids: Vec<&str> = no_exp1.nations.iter().map(|n| n.csid.as_str()).collect();
        assert!(!no_sids.contains(&"sco"), "sco без exp1: {no_sids:?}");
        assert_eq!(no_sids.len(), 21, "нации без exp1: {no_sids:?}");
        // Прочие DLC-нации (dlc2/dlc3/dlc4) в живой игре доступны всегда —
        // ветка `or (not _net_IsReplay)` (country.script:4247, 4253, 4259).
        for sid in ["sax", "bav", "por", "hun", "pie", "swi"] {
            assert!(
                no_sids.contains(&sid),
                "{sid} пропала без exp1: {no_sids:?}"
            );
        }
    }

    /// Интеграционный тест на реальной Steam-копии; без неё — тихий выход.
    #[test]
    fn editor_db_from_real_game() {
        let Ok(dir) = find_game_dir(None) else {
            eprintln!("editor_db_from_real_game: игра не найдена, тест пропущен");
            return;
        };
        let db = load_editor_db(&dir).expect("сборка EditorDb");
        assert!(db.nations.len() >= 20, "наций: {}", db.nations.len());

        let pol = db.nations.iter().find(|n| n.csid == "pol").expect("pol");
        assert_eq!(pol.name, "Польша");
        let inf: Vec<&str> = pol.categories[0].iter().map(|e| e.sid.as_str()).collect();
        assert!(inf.contains(&"pikemanpol"), "пехота Польши: {inf:?}");
        assert!(inf.contains(&"musketeerpol"), "пехота Польши: {inf:?}");
        let cav: Vec<&str> = pol.categories[1].iter().map(|e| e.sid.as_str()).collect();
        assert!(cav.contains(&"wingedhussar"), "кавалерия Польши: {cav:?}");
        // приоритеты по убыванию
        for cat in &pol.categories {
            assert!(cat.windows(2).all(|w| w[0].priority >= w[1].priority));
        }

        assert_eq!(db.category_names[0], "Пехота");
        assert_eq!(db.category_names[5], "Здания");

        // иконка пикинёра есть и лежит в атласе юнитов
        let icon = db.icon_material("pikeman").expect("icons.unit.pikeman");
        assert_eq!((icon.w, icon.h), (46, 46));
        let img = crate::bmp::decode_bmp(&std::fs::read(&icon.image).unwrap()).unwrap();
        assert!(img.width >= 1024 && img.height >= 512);
        let cut = img.crop(icon.x, icon.y, icon.w, icon.h);
        assert_eq!((cut.width, cut.height), (46, 46));

        // здания через фолбэк со срезом префикса нации: polbar → icons.bld.bar
        let bld: Vec<&str> = pol.categories[5].iter().map(|e| e.sid.as_str()).collect();
        assert!(!bld.is_empty(), "здания Польши пусты");
        let with_icons = bld.iter().filter(|s| db.icon_material(s).is_some()).count();
        assert!(
            with_icons * 2 >= bld.len(),
            "иконок у зданий Польши слишком мало: {with_icons}/{}",
            bld.len()
        );
    }
}
