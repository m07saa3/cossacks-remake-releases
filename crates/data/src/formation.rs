//! Строи: фигурные маски `data/game/var/formations.cfg` и раздача строёв по
//! юнитам (`country.script:2251-2567`).
//!
//! Спека — `docs/spec/formations.md`, разбор порта — `docs/design/
//! ya5-formations.md`. Здесь три вещи:
//!
//! 1. **сами маски** — [`CATALOG`], 149 записей в порядке файла. Таблица
//!    сгенерирована `spec-extractor --formations-rs` и лежит в git
//!    ([`super::formation_table`]): ядру нельзя ни I/O, ни разбора текста, а
//!    `extracted/` в git не идёт — без таблицы голдены не воспроизводились бы
//!    на машине без Steam-копии;
//! 2. **кто какие маски получает** — [`OFFICERS`], транскрипция вызовов
//!    `AddOfficersFormation*` строка-в-строку с номерами строк оригинала;
//! 3. **выбор маски по числу юнитов** — [`pick`], правило
//!    `showunitcontrol.inc:1563-1570`.
//!
//! Маска НЕ масштабируется: под отряд подбирается ГОТОВАЯ маска из списка,
//! а не растягивается одна. Все числа целые — ни одного float здесь нет и
//! быть не может (правило ядра, CLAUDE.md).

use serde::{Deserialize, Serialize};
use std::path::Path;

// ---- ограничения оригинала --------------------------------------------------

/// `gc_formation_maxcount` (dmscript.global:166): больше — `ErrorLog`, и
/// массив строёв остаётся пустым целиком (`init.script:11-14`).
pub const MAX_FORMATIONS: usize = 160;
/// `gc_formation_maskmaxwidth` (dmscript.global:167).
pub const MASK_MAX_WIDTH: usize = 54;
/// `gc_formation_maskmaxheight` (dmscript.global:168).
pub const MASK_MAX_HEIGHT: usize = 24;
/// `gc_country_maxformationcount` (dmscript.global:718) — типов строя у
/// офицера ровно три (кнопки `rank`/`column`/`square`).
pub const NUM_FORMATION_TYPES: usize = 3;
/// `gc_country_maxofficersformationmask` (dmscript.global:720).
pub const MAX_MASKS_PER_TYPE: usize = 50;
/// `gc_country_maxformationunitcount` (dmscript.global:719) — размер массива
/// `units[]` у ОДНОЙ нации. Списки [`OFFICERS`] здесь длиннее (у `officer18`
/// девятнадцать кандидатов), потому что это перечисление ВСЕХ наций сразу:
/// оригинал добавляет только членов ростера (`_country_IsCountryMember`,
/// `country.script:2384-2403`) и ругается в `ErrorLog`, если у конкретной
/// нации набралось больше двенадцати.
pub const MAX_UNITS_PER_OFFICER: usize = 12;

/// Место рядового в маске (`init.script:58`).
pub const CELL_UNIT: char = '*';
/// Место офицера или барабанщика (`init.script:67`). В `countunits` НЕ
/// входит: вместимость строя — это число `*`.
pub const CELL_OFFICER: char = 'O';

// ---- разбор маски -----------------------------------------------------------

/// Ширина маски = длина самой длинной строки (`init.script:52-54`, `76`).
/// Строки разной длины допустимы: недостающие ячейки остаются пустыми.
pub fn mask_width<S: AsRef<str>>(mask: &[S]) -> u32 {
    mask.iter()
        .map(|r| r.as_ref().chars().count() as u32)
        .max()
        .unwrap_or(0)
}

/// Высота = число строк (`init.script:77`).
pub fn mask_height<S: AsRef<str>>(mask: &[S]) -> u32 {
    mask.len() as u32
}

/// Клетки символа `ch` в порядке МАСКИ: строки сверху вниз, в строке слева
/// направо (`init.script:56-75`). Строка 0 — ПЕРЕДНЯЯ шеренга
/// (`writemove.inc:88`: смещение назад растёт с номером строки).
pub fn mask_cells<S: AsRef<str>>(mask: &[S], ch: char) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    for (row, line) in mask.iter().enumerate() {
        for (col, c) in line.as_ref().chars().enumerate() {
            if c == ch {
                out.push((row as u32, col as u32));
            }
        }
    }
    out
}

/// Порядок ЗАПОЛНЕНИЯ клеток: с ЗАДНЕЙ шеренги вперёд, слева направо
/// (`_player_SetSquadFormation`, `player.script:824-825`:
/// `for i := rows-1 downto 0 do for j := 0 to cols-1`). Неполный отряд
/// поэтому оставляет пустыми ПЕРЕДНИЕ ряды маски.
pub fn mask_fill_order<S: AsRef<str>>(mask: &[S], ch: char) -> Vec<(u32, u32)> {
    let mut out = mask_cells(mask, ch);
    out.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    out
}

fn mask_count<S: AsRef<str>>(mask: &[S], ch: char) -> u32 {
    mask.iter()
        .map(|r| r.as_ref().chars().filter(|c| *c == ch).count() as u32)
        .sum()
}

/// Может ли строй войти в режим «удержание» (`progress.inc:162`): hold-бонусы
/// должны быть положительными И отличаться от обычных. У всей кавалерии
/// (1/1/1/1), у `*NB` и у артиллерии (0/0/0/0) условие ложно, поэтому в hold
/// они не входят НИКОГДА.
pub fn can_hold(bonus: &[i32; 4]) -> bool {
    (bonus[2] > 0 || bonus[3] > 0) && (bonus[2] != bonus[0] || bonus[3] != bonus[1])
}

// ---- запись каталога --------------------------------------------------------

/// Строй в том виде, в каком он живёт в игре (`TFormation`,
/// dmscript.global:1955-1969). Статические строки: таблица зашита в
/// исполняемый файл, копий и разбора в рантайме нет.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormationDef {
    /// `id` записи файла (`init.script:42`); поиск строя идёт только по нему.
    pub sid: &'static str,
    /// `symmetry` (`init.script:43`) — разрешено ли зеркалить сетку при
    /// развороте вместо полной пересборки (`squad.script:485-507`).
    pub symmetry: i32,
    /// `[bonusdamage, bonusshield, bonusdamagehold, bonusshieldhold]`
    /// (`init.script:44-47`) — ПЛОСКИЕ целые слагаемые к урону и защите
    /// (`miscext2.script:354`, `431`), не проценты. Бывают отрицательными
    /// (`TRI_OLD`: −10 и −19, formations.cfg:1179-1182).
    pub bonus: [i32; 4],
    /// Строки маски сверху вниз; строка 0 — передняя шеренга.
    pub mask: &'static [&'static str],
}

impl FormationDef {
    /// `gFormation[i].width` (`init.script:76`).
    pub fn width(&self) -> u32 {
        mask_width(self.mask)
    }

    /// `gFormation[i].height` (`init.script:77`).
    pub fn height(&self) -> u32 {
        mask_height(self.mask)
    }

    /// `gFormation[i].countunits` — ВМЕСТИМОСТЬ строя, число `*`
    /// (`init.script:62`). Клетки офицеров сверх неё.
    pub fn count_units(&self) -> u32 {
        mask_count(self.mask, CELL_UNIT)
    }

    /// `gFormation[i].countofficers` (`init.script:71`).
    pub fn count_officers(&self) -> u32 {
        mask_count(self.mask, CELL_OFFICER)
    }

    /// Клетки рядовых в порядке заполнения (с задней шеренги).
    pub fn fill_order(&self) -> Vec<(u32, u32)> {
        mask_fill_order(self.mask, CELL_UNIT)
    }

    /// Клетки офицера и барабанщика в том же порядке обхода: первую занимает
    /// офицер, вторую — барабанщик (`player.script:845-858`).
    pub fn officer_cells(&self) -> Vec<(u32, u32)> {
        mask_fill_order(self.mask, CELL_OFFICER)
    }

    /// Символ ячейки маски; вне маски (строка короче остальных, выход за
    /// границы) — `None`, то есть пусто (`init.script:52-54`).
    pub fn cell(&self, row: u32, col: u32) -> Option<char> {
        self.mask
            .get(row as usize)?
            .chars()
            .nth(col as usize)
            .filter(|c| *c == CELL_UNIT || *c == CELL_OFFICER)
    }

    /// `gFormation[i].mask[row, col]` — место рядового (`init.script:63`).
    pub fn is_unit_cell(&self, row: u32, col: u32) -> bool {
        self.cell(row, col) == Some(CELL_UNIT)
    }

    /// `gFormation[i].maskOfficers[row, col]` (`init.script:72`).
    pub fn is_officer_cell(&self, row: u32, col: u32) -> bool {
        self.cell(row, col) == Some(CELL_OFFICER)
    }

    /// `_squad_IsRowUsed` (`squad.script:149-164`): есть ли в строке маски хоть
    /// одно место рядового. Пустые строки (`LINE15` строки 0, 1, 3) уплотнение
    /// пропускает, поэтому переднее «поле» маски сохраняется всегда.
    pub fn is_row_used(&self, row: u32) -> bool {
        (0..self.width()).any(|c| self.is_unit_cell(row, c))
    }

    /// `_squad_GetFormationRowUnitsCount` (`squad.script:185-197`) — сколько
    /// мест рядовых в строке маски.
    pub fn row_unit_count(&self, row: u32) -> u32 {
        (0..self.width())
            .filter(|c| self.is_unit_cell(row, *c))
            .count() as u32
    }

    /// Условие `squad.script:489-506`: у каждой пары зеркальных столбцов
    /// `j` и `cols-1-j` одинаковое число мест рядовых. Вместе с `symmetry > 0`
    /// это единственный случай, когда разворот кругом ЗЕРКАЛИТ сетку вместо
    /// полной пересборки по позициям.
    pub fn columns_balanced(&self) -> bool {
        let cols = self.width() as i32;
        let rows = self.height();
        let count = |j: i32| {
            (0..rows)
                .filter(|i| self.is_unit_cell(*i, j as u32))
                .count()
        };
        // `for j := 0 to (cols-2) div 2` — деление Паскаля усекает к нулю,
        // поэтому при cols = 1 цикл всё равно делает один проход (столбец сам
        // с собой), а при cols = 0 не делает ни одного.
        let last = if cols >= 2 { (cols - 2) / 2 } else { cols - 1 };
        (0..=last).all(|j| count(j) == count(cols - 1 - j))
    }

    /// [`can_hold`] для этой маски.
    pub fn can_hold(&self) -> bool {
        can_hold(&self.bonus)
    }
}

/// Все 149 записей файла в порядке объявления (= индекс `gFormation[i]`).
pub const CATALOG: &[FormationDef] = super::formation_table::TABLE;

/// `_misc_GetFormationIndexBySID` (`misc.script:1755-1767`): индекс строя по
/// имени. Регистр учитывается — в оригинале сравнение строк точное.
pub fn index_of(sid: &str) -> Option<u16> {
    CATALOG.iter().position(|f| f.sid == sid).map(|i| i as u16)
}

/// Строй по индексу каталога.
pub fn get(index: u16) -> Option<&'static FormationDef> {
    CATALOG.get(index as usize)
}

/// Выбор маски по числу юнитов (`showunitcontrol.inc:1563-1570`,
/// `onshortcut.inc:60-72`): берётся ПОСЛЕДНЯЯ маска списка, чья вместимость
/// не больше `count`. Списки идут от малой маски к большой, `break` в
/// оригинале нет. Меньше самой малой — строй не собрать вовсе (кнопка
/// выключена, `showunitcontrol.inc:1670-1686`), поэтому `None`.
pub fn pick(masks: &[&str], count: u32) -> Option<u16> {
    let mut found = None;
    for sid in masks {
        let Some(ind) = index_of(sid) else { continue };
        let units = CATALOG[ind as usize].count_units();
        if units > 0 && count >= units {
            found = Some(ind);
        }
    }
    found
}

// ---- кто какие строи получает (country.script:2251-2567) --------------------

/// Наборы масок пехоты (`country.script:2404-2406`, они же `2436-2438`):
/// три типа строя, каждый — шесть размеров от 15 до 400.
pub const INF_LINE: &[&str] = &[
    "LINE15", "LINE36", "LINE72", "LINE120", "LINE196", "LINE400",
];
pub const INF_SQUARE: &[&str] = &[
    "SQUARE15",
    "SQUARE36",
    "SQUARE72",
    "SQUARE120",
    "SQUARE196",
    "SQUARE400",
];
pub const INF_KARE: &[&str] = &[
    "KARE15", "KARE36", "KARE72", "KARE120", "KARE196", "KARE400",
];

/// «Дипломатические» копии без бонусов (`country.script:2468-2470`): маски
/// побитово те же, все четыре бонуса нулевые.
pub const INF_LINE_NB: &[&str] = &[
    "LINE15NB",
    "LINE36NB",
    "LINE72NB",
    "LINE120NB",
    "LINE196NB",
    "LINE400NB",
];
pub const INF_SQUARE_NB: &[&str] = &[
    "SQUARE15NB",
    "SQUARE36NB",
    "SQUARE72NB",
    "SQUARE120NB",
    "SQUARE196NB",
    "SQUARE400NB",
];
pub const INF_KARE_NB: &[&str] = &[
    "KARE15NB",
    "KARE36NB",
    "KARE72NB",
    "KARE120NB",
    "KARE196NB",
    "KARE400NB",
];

/// Кавалерия, `itype = 0` (`country.script:2497-2499`): три размера 40/90/160.
pub const CAV_PRUS: &[&str] = &["PRUS3", "PRUS2", "PRUS"];
pub const CAV_TRI: &[&str] = &["TRI3", "TRI2", "TRI"];
pub const CAV_SHER: &[&str] = &["SHER3", "SHER2", "SHER"];
/// Кавалерия, `itype <> 0` (`country.script:2503-2505`). Маски и бонусы
/// ПОБИТОВО те же, что у основных, поэтому `itype` в шиппящихся данных ни на
/// что не влияет — проверяется тестом `cavalry_duplicate_masks_are_identical`.
pub const CAV_PRUS0: &[&str] = &["PRUS03", "PRUS02", "PRUS0"];
pub const CAV_TRI0: &[&str] = &["TRI03", "TRI02", "TRI0"];
pub const CAV_SHER0: &[&str] = &["SHER03", "SHER02", "SHER0"];

/// Артиллерия: гаубица и органка (`country.script:2562`, `2566`).
pub const ART_HOWITZER: &[&str] = &[
    "LINE2", "LINE3", "LINE4", "LINE5", "LINE6", "LINE7", "LINE8", "LINE9", "LINE10",
];
/// Мортира (`country.script:2563`). `LINEMORB7` вмещает шесть, а не семь —
/// «семи мортир» в строю не бывает (`docs/spec/formations.md` §4.5).
pub const ART_MORTAR: &[&str] = &[
    "LINEMORB2",
    "LINEMORB3",
    "LINEMORB4",
    "LINEMORB5",
    "LINEMORB6",
    "LINEMORB7",
    "LINEMORB8",
    "LINEMORB9",
    "LINEMORB10",
    "LINEMORB11",
    "LINEMORB12",
    "LINEMORB13",
    "LINEMORB14",
    "LINEMORB15",
    "LINEMORB16",
    "LINEMORB17",
    "LINEMORB18",
    "LINEMORB19",
    "LINEMORB20",
];
/// Пушка и рамная пушка (`country.script:2564-2565`), 41 маска.
pub const ART_CANNON: &[&str] = &[
    "LINE2PUS",
    "LINE3PUS",
    "LINE4PUS",
    "LINE5PUS",
    "LINE6PUS",
    "LINE7PUS",
    "LINE8PUS",
    "LINE9PUS",
    "LINE10PUS",
    "LINE11PUS",
    "LINE12PUS",
    "LINE13PUS",
    "LINE14PUS",
    "LINE15PUS",
    "LINE16PUS",
    "LINE17PUS",
    "LINE18PUS",
    "LINE19PUS",
    "LINE20PUS",
    "LINE21PUS",
    "LINE22PUS",
    "LINE23PUS",
    "LINE24PUS",
    "LINE25PUS",
    "LINE26PUS",
    "LINE27PUS",
    "LINE28PUS",
    "LINE29PUS",
    "LINE30PUS",
    "LINE31PUS",
    "LINE32PUS",
    "LINE33PUS",
    "LINE34PUS",
    "LINE35PUS",
    "LINE36PUS",
    "LINE37PUS",
    "LINE38PUS",
    "LINE39PUS",
    "LINE40PUS",
    "LINE100PUS",
];

/// Род войск: от него зависит и набор масок, и шаг сетки
/// (радиус 10 px против 15 px, `docs/spec/formations.md` §6.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Branch {
    Infantry,
    Cavalry,
    Artillery,
}

/// Одна запись `gCountry[cid].officers[ind]` (dmscript.global:1871-1880):
/// офицер, барабанщик, типы рядовых и три типа строя со списками масок.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OfficerFormations {
    /// `officersid`. У «безофицерских» записей равен самому рядовому.
    pub officer: &'static str,
    /// `drummersid`. Без барабанщика рядом отряд не собирается вовсе
    /// (`unit.script:6290-6291`).
    pub drummer: &'static str,
    /// `units[0..11]` — какие рядовые собираются вокруг этого офицера.
    pub units: &'static [&'static str],
    /// `formations[0..2]`: слоты кнопок `rank`/`column`/`square`
    /// (`onshortcut.inc:409-433`). У артиллерии живёт только слот 0
    /// (`showunitcontrol.inc:1548`, `1600`), остальные пусты.
    pub masks: [&'static [&'static str]; NUM_FORMATION_TYPES],
    pub branch: Branch,
    /// Запись добавляется только этой нации (`country.script:2514-2517`);
    /// `None` — всем, у кого офицер и барабанщик есть в ростере.
    pub only_nation: Option<&'static str>,
}

const NO_MASKS: &[&str] = &[];

/// Пехота с настоящим офицером и барабанщиком (`AddOfficersFormationInfExt`,
/// `country.script:2360-2409`). Списки рядовых — `country.script:2523-2528`.
const fn inf(
    officer: &'static str,
    drummer: &'static str,
    units: &'static [&'static str],
) -> OfficerFormations {
    OfficerFormations {
        officer,
        drummer,
        units,
        masks: [INF_LINE, INF_SQUARE, INF_KARE],
        branch: Branch::Infantry,
        only_nation: None,
    }
}

/// Пехота без офицера: `officersid = drummersid = units[0] = сам рядовой`
/// (`AddOfficersFormationInfNoOfficersExt`, `country.script:2410-2441`).
/// «Барабанщиком» служит второй такой же юнит рядом, клетки `O` он не
/// занимает — `_unit_IsOfficer`/`_unit_IsDrummer` для него ложны.
const fn inf_self(unit: &'static str, units: &'static [&'static str]) -> OfficerFormations {
    OfficerFormations {
        officer: unit,
        drummer: unit,
        units,
        masks: [INF_LINE, INF_SQUARE, INF_KARE],
        branch: Branch::Infantry,
        only_nation: None,
    }
}

/// То же, но маски `*NB` без бонусов (`AddOfficersFormationInfNoOfficersExtDip`,
/// `country.script:2442-2473`).
const fn inf_self_dip(unit: &'static str, units: &'static [&'static str]) -> OfficerFormations {
    OfficerFormations {
        officer: unit,
        drummer: unit,
        units,
        masks: [INF_LINE_NB, INF_SQUARE_NB, INF_KARE_NB],
        branch: Branch::Infantry,
        only_nation: None,
    }
}

/// Кавалерия (`AddOfficersFormationCavExt`, `country.script:2474-2510`):
/// `officersid = drummersid = units[0] = сам кавалерист`.
const fn cav(unit: &'static str, units: &'static [&'static str], itype: u8) -> OfficerFormations {
    OfficerFormations {
        officer: unit,
        drummer: unit,
        units,
        masks: if itype == 0 {
            [CAV_PRUS, CAV_TRI, CAV_SHER]
        } else {
            [CAV_PRUS0, CAV_TRI0, CAV_SHER0]
        },
        branch: Branch::Cavalry,
        only_nation: None,
    }
}

const fn art(
    unit: &'static str,
    units: &'static [&'static str],
    masks: &'static [&'static str],
) -> OfficerFormations {
    OfficerFormations {
        officer: unit,
        drummer: unit,
        units,
        masks: [masks, NO_MASKS, NO_MASKS],
        branch: Branch::Artillery,
        only_nation: None,
    }
}

// Списки рядовых пехотных офицеров (country.script:2523-2528). Порядок
// сохранён: он же порядок `units[i]`.
const U_OFFICER: &[&str] = &[
    "pikeman",
    "pikemanpol",
    "roundshier",
    "musketeer",
    "musketeeraus",
    "musketeerpol",
    "musketeerspa",
    "grenadierdip",
    "roundshierdip",
    "musketeernet",
    "gauduk",
    "pikemanpor",
    "pikemanspa",
    "pikemanswi",
];
const U_OFFICER_RUS: &[&str] = &["pikemanrus", "strelet", "grenadierdip", "roundshierdip"];
const U_OFFICER_TUR: &[&str] = &[
    "pikemantur",
    "lightinfantry",
    "archer",
    "archertur",
    "jannisary",
    "grenadierdip",
    "roundshierdip",
];
const U_OFFICER_18: &[&str] = &[
    "pikeman18",
    "pikeman18swe",
    "pandur",
    "chasseur",
    "highlander",
    "musketeer18",
    "musketeer18pru",
    "grenadier",
    "musketeer18den",
    "grenadierden",
    "grenadierpru",
    "musketeer18bav",
    "grenadierbav",
    "musketeer18sax",
    "grenadiersax",
    "grenadierhun",
    "pandurhun",
    "jagerpor",
    "jagerswi",
];
/// Тот же список без последних четырёх (`country.script:2527`).
const U_OFFICER_18_BAGPIPER: &[&str] = &[
    "pikeman18",
    "pikeman18swe",
    "pandur",
    "chasseur",
    "highlander",
    "musketeer18",
    "musketeer18pru",
    "grenadier",
    "musketeer18den",
    "grenadierden",
    "grenadierpru",
    "musketeer18bav",
    "grenadierbav",
    "musketeer18sax",
    "grenadiersax",
];
const U_OFFICER_SCO: &[&str] = &[
    "pikemansco",
    "musketeersco",
    "grenadierdip",
    "roundshierdip",
];

/// `AddOfficersFormationInfNoOfficersExt` для записи, которую получает ровно
/// одна нация (`country.script:2514-2517`).
const fn inf_self_nation(
    unit: &'static str,
    units: &'static [&'static str],
    nation: &'static str,
) -> OfficerFormations {
    OfficerFormations {
        officer: unit,
        drummer: unit,
        units,
        masks: [INF_LINE, INF_SQUARE, INF_KARE],
        branch: Branch::Infantry,
        only_nation: Some(nation),
    }
}

/// Все записи `_country_InitOfficerFormations` в порядке вызова
/// (`country.script:2512-2566`). Порядок важен: `_country_GetOfficersIndexBy
/// OfficerSID` возвращает ПЕРВУЮ запись с этим офицером
/// (`country.script:2233-2247`).
pub const OFFICERS: &[OfficerFormations] = &[
    // country.script:2515-2516 — только Украина.
    inf_self_nation("roundshierdip", &["roundshierdip"], "ukr"),
    inf_self_nation("grenadierdip", &["grenadierdip"], "ukr"),
    // country.script:2523-2528. Испании `pikeman` не достаётся (:2520-2521),
    // но это отсев по ростеру нации, а не отдельная запись.
    inf("officer", "drummer", U_OFFICER),
    inf("officerrus", "drummerrus", U_OFFICER_RUS),
    inf("officertur", "drummertur", U_OFFICER_TUR),
    inf("officer18", "drummer18", U_OFFICER_18),
    inf("officer18", "bagpiper", U_OFFICER_18_BAGPIPER),
    inf("officersco", "bagpiper", U_OFFICER_SCO),
    // country.script:2529-2534.
    inf_self("serdiuk", &["serdiuk"]),
    inf_self_dip("archerdip", &["archerdip"]),
    inf_self_dip("lightinfantrydip", &["lightinfantrydip"]),
    inf_self_dip("archerturdip", &["archerturdip"]),
    inf_self("archersco", &["archersco"]),
    inf_self("swordsmansco", &["swordsmansco"]),
    // country.script:2536-2560 — ровно 24 кавалерийских типа.
    cav("reiter", &["reiter"], 0),
    cav("reiterswe", &["reiterswe"], 0),
    cav("guardcavalrysax", &["guardcavalrysax"], 0),
    cav("vityaz", &["vityaz"], 0),
    cav("spakh", &["spakh"], 1),
    cav("mameluke", &["mameluke"], 1),
    cav("reiterpol", &["reiterpol"], 1),
    cav("hetman", &["hetman"], 1),
    cav("cossackregister", &["cossackregister"], 1),
    cav("cossackdon", &["cossackdon"], 1),
    cav("cuirassier", &["cuirassier"], 0),
    cav("dragoon", &["dragoon"], 1),
    cav("dragoon18", &["dragoon18"], 1),
    cav("dragoon18fra", &["dragoon18fra"], 1),
    cav("kingmusketeer", &["kingmusketeer"], 1),
    cav("dragoonpol", &["dragoonpol"], 1),
    cav("dragoon18net", &["dragoon18net"], 1),
    cav("dragoon18pie", &["dragoon18pie"], 1),
    cav("lancersco", &["lancersco"], 1),
    cav("sipahi", &["sipahi"], 0),
    cav("lightcavalry", &["lightcavalry"], 1),
    cav("dragoon18dip", &["dragoon18dip"], 1),
    cav("lightcavalrydip", &["lightcavalrydip"], 1),
    cav("wingedhussar", &["wingedhussar"], 1),
    // country.script:2562-2566.
    art("howitzer", &["howitzer"], ART_HOWITZER),
    art("mortar", &["mortar"], ART_MORTAR),
    art("cannon", &["cannon"], ART_CANNON),
    art("framegun", &["framegun"], ART_CANNON),
    art("multicannon", &["multicannon"], ART_HOWITZER),
];

/// Запись по паре «офицер + барабанщик» — так её задаёт состав отряда.
///
/// Оригинал ищет по ОДНОМУ офицеру (`_country_GetOfficersIndexByOfficerSID`,
/// `country.script:2233-2247`) внутри ростера нации: у `officer18` записей
/// две, и какая из них живая, решает наличие `drummer18` в нации: у АНГЛИИ его
/// нет (`country.script:2739` не перечисляет `eng`, а `officer18` и `bagpiper`
/// перечислены — `:2736`, `:2738`), поэтому там работает пара с волынщиком.
/// Мы ростер нации здесь не знаем, поэтому берём пару целиком — результат тот
/// же, а ошибиться нацией нельзя. Расхождение записано в
/// `docs/design/ya5-formations.md` §8. Путь МИРА двусмысленность решает
/// честно, по ростеру — [`entry_by_officer`].
pub fn entry(officer: &str, drummer: &str) -> Option<&'static OfficerFormations> {
    OFFICERS
        .iter()
        .find(|e| e.officer == officer && e.drummer == drummer)
}

/// Запись по ОДНОМУ офицеру — дословный `_country_GetOfficersIndexByOfficerSID`
/// (`data/scripts/lib/country.script:2236-2246`): цикл по `officers[i]`
/// страны, первое совпадение `officersid`, `break`. Это единственный путь
/// поиска в мире: `_unit_MakeSquadList` знает только хендл «офицера»
/// (`data/scripts/lib/unit.script:6286-6287`), барабанщика он потом БЕРЁТ из
/// найденной записи (`:6289`), а не ищет по нему.
///
/// Список страны собирается конструкторами под гейтом членства
/// (`_country_IsCountryMember(cid, officersid)` и то же для барабанщика —
/// `country.script:2368`; у «безофицерских» — `:2430`), поэтому запись, чьи
/// офицер или барабанщик не в ростере нации, в списке страны просто ОТСУТСТВУЕТ.
/// У нас [`OFFICERS`] — общий список всех наций, и разойтись он может ровно в
/// одном месте: `officer18` заведён дважды — с `drummer18` (`:2526`) и с
/// `bagpiper` (`:2527`). Вторая (с волынщиком) живёт у АНГЛИИ — и только у
/// неё: `officer18` и `bagpiper` члены нации (`country.script:2736`, `:2738`),
/// а `drummer18` нет (`:2739` не перечисляет `eng`). У Шотландии же нет
/// самого `officer18` (`:2736`), поэтому запись с `bagpiper` ей не достаётся.
/// Поэтому ростер нации поднимается ТОЛЬКО при неоднозначности — она одна на
/// весь корпус.
pub fn entry_by_officer(officer: &str, cid: u8) -> Option<&'static OfficerFormations> {
    let csid = crate::nation::COUNTRY_SIDS[usize::from(cid).min(crate::nation::NUM_COUNTRIES - 1)];
    let fits = move |e: &&'static OfficerFormations| {
        e.officer == officer && (e.only_nation.is_none() || e.only_nation == Some(csid))
    };
    let mut it = OFFICERS.iter().filter(fits);
    let first = it.next()?;
    if it.next().is_none() {
        return Some(first);
    }
    let nation = crate::nation::build(cid);
    OFFICERS
        .iter()
        .filter(fits)
        .find(|e| nation.is_member(e.officer) && nation.is_member(e.drummer))
        .or(Some(first))
}

/// Слот кнопки строя (`formations[0..2]`), в котором лежит маска `sid`, у этой
/// записи. Обратное к `formations[iformationtype].masks[]`
/// (`country.script:2404-2406`): панель кладёт в тег иконки имя КОНКРЕТНОЙ
/// маски (`eventunitcontrol.inc:393-397`), а тип строя из него восстанавливается
/// однозначно — одна маска в двух тройках не встречается (тест
/// `mask_identifies_its_officer_record`).
pub fn mask_slot(e: &OfficerFormations, sid: &str) -> Option<usize> {
    e.masks.iter().position(|m| m.contains(&sid))
}

/// Запись офицера, которой принадлежит маска `sid`.
///
/// Оригинал берёт запись по SID **типа офицера отряда**: `TSquad.fOfficerID`
/// -> `_country_GetOfficersIndexByOfficerSID` (`data/gui/menu.inc/onshortcut.inc:37`, `:39`).
/// `fOfficerID` мы не храним (у «безофицерского» отряда офицера нет вовсе, а
/// настоящий может быть убит), поэтому запись находится по маске, в которой
/// отряд стои́т сейчас. Набор масок от этого не меняется: тройки
/// `rank/column/square` раздаются записям целиком, и одна и та же маска в двух
/// разных тройках не встречается (`data/scripts/lib/country.script:2404-2406`, `2436-2438`,
/// `2468-2470`, `2497-2499`, `2503-2505`) — это проверяет тест
/// `mask_identifies_its_officer_record`.
///
/// Использовать у результата можно только [`OfficerFormations::masks`]:
/// `units` и `officer` принадлежат ПЕРВОЙ подходящей записи, а их у одной
/// тройки масок десятки.
pub fn entry_of_mask(sid: &str) -> Option<&'static OfficerFormations> {
    OFFICERS
        .iter()
        .find(|e| e.masks.iter().any(|m| m.contains(&sid)))
}

/// Может ли этот рядовой стоять в строю у этого офицера
/// (`units[]`, `unit.script:6221`: отряд однороден по типу юнита).
pub fn accepts(e: &OfficerFormations, soldier: &str) -> bool {
    e.units.contains(&soldier)
}

/// Есть ли у записи НАСТОЯЩИЕ офицер и барабанщик, то есть отдельные юниты с
/// флагами `bofficer`/`bdrummer` (`unit.script:1062-1130`).
///
/// У «безофицерских» записей `officersid = drummersid = units[0]`
/// (`AddOfficersFormationInfNoOfficersExt` — `country.script:2410-2441`,
/// `AddOfficersFormationCavExt` — `:2474-2510`, артиллерия — `:2253-2359`), и
/// для таких юнитов `_unit_IsOfficer`/`_unit_IsDrummer` ЛОЖНЫ
/// (`unit.script:377-395`). Оригинал на этом и разводит два случая:
/// `_unit_MakeSquadList` дописывает пару в список только под
/// `if _unit_IsOfficer/_unit_IsDrummer` (`unit.script:6303-6309`), а
/// `WriteSquadNew` обнуляет `officerHnd`/`drummerHnd` той же проверкой
/// (`writesquadnew.inc:47-56`). Итог: у конницы, артиллерии и «безофицерской»
/// пехоты командиров в отряде НЕТ ВОВСЕ, отряд — ровно `countunits` рядовых.
pub fn has_commanders(e: &OfficerFormations) -> bool {
    e.officer != e.drummer
}

/// Сколько юнитов состава реально претендует на клетки маски: у записи с
/// настоящими командирами — только рядовые (офицер и барабанщик идут в клетки
/// `O` сверх вместимости), у «безофицерской» — рядовые ВМЕСТЕ с парой, которую
/// интерфейс назначил «офицером» и «барабанщиком»: это обычные юниты того же
/// типа, и в оригинале они попадают в список поиска наравне со всеми
/// (`_unit_FindUnitsAndFillList` берёт и самого «офицера» — ветка `dist = 0`,
/// `unit.script:6224`). Отсюда «кавалерийский отряд — ровно 40 лошадей».
pub fn roster_size(e: &OfficerFormations, soldiers: u32) -> u32 {
    if has_commanders(e) {
        soldiers
    } else {
        soldiers.saturating_add(2)
    }
}

/// Есть ли у типа юнита строй ВООБЩЕ (то есть перечислен ли он в
/// `_country_InitOfficerFormations`). Лёгкой коннице класса `fasthorse`, кроме
/// `wingedhussar`, строй недоступен именно поэтому.
pub fn has_formations(sid: &str) -> bool {
    OFFICERS.iter().any(|e| e.units.contains(&sid))
}

// ---- сырая база экстрактора -------------------------------------------------

/// Запись `formations.cfg` в сыром виде — то, что пишет
/// `spec-extractor --formations` в `extracted/formations.ron`. Нужна для
/// сверки «таблица в git == файл игры» (`crates/data/tests/formations.rs`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormationRec {
    pub sid: String,
    pub symmetry: i32,
    pub bonus: [i32; 4],
    pub mask: Vec<String>,
}

impl FormationRec {
    pub fn width(&self) -> u32 {
        mask_width(&self.mask)
    }

    pub fn height(&self) -> u32 {
        mask_height(&self.mask)
    }

    pub fn count_units(&self) -> u32 {
        mask_count(&self.mask, CELL_UNIT)
    }

    pub fn count_officers(&self) -> u32 {
        mask_count(&self.mask, CELL_OFFICER)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FormationDb {
    pub formations: Vec<FormationRec>,
}

impl FormationDb {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        super::load_ron(path)
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        super::save_ron(self, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Каталог — это файл игры: 149 записей, ни одна не превышает лимитов
    /// движка (dmscript.global:166-168).
    #[test]
    fn catalog_matches_shipped_file() {
        assert_eq!(CATALOG.len(), 149, "в formations.cfg ровно 149 записей");
        assert!(CATALOG.len() <= MAX_FORMATIONS);
        for f in CATALOG {
            assert!(
                f.width() as usize <= MASK_MAX_WIDTH,
                "{}: ширина {} > {MASK_MAX_WIDTH}",
                f.sid,
                f.width()
            );
            assert!(
                f.height() as usize <= MASK_MAX_HEIGHT,
                "{}: высота {} > {MASK_MAX_HEIGHT}",
                f.sid,
                f.height()
            );
        }
        // Фактические максимумы файла (docs/spec/formations.md §3.4).
        assert_eq!(CATALOG.iter().map(|f| f.width()).max(), Some(50));
        assert_eq!(CATALOG.iter().map(|f| f.height()).max(), Some(22));
    }

    /// Разбор маски = `init.script:56-75`: `O` в вместимость не входит,
    /// пропуски считаются пустыми, координаты целые.
    #[test]
    fn kare36_geometry_matches_original() {
        let ind = index_of("KARE36").expect("KARE36 есть");
        let f = &CATALOG[ind as usize];
        assert_eq!((f.width(), f.height()), (10, 10));
        assert_eq!(f.count_units(), 36);
        assert_eq!(f.count_officers(), 2);
        assert_eq!(
            f.officer_cells(),
            vec![(6, 3), (6, 6)],
            "formations.cfg:997"
        );
        // Каре полое: в средних строках заняты только края.
        assert_eq!(f.mask[1], "*........*");
    }

    /// Строки маски: `_squad_IsRowUsed` отсеивает пустые (`LINE15` — три из
    /// пяти), `_squad_GetFormationRowUnitsCount` считает места рядовых
    /// (`squad.script:149-197`). На этих двух держится уплотнение сетки.
    #[test]
    fn mask_rows_are_measured_as_the_script_does() {
        let line15 = &CATALOG[index_of("LINE15").unwrap() as usize];
        let used: Vec<bool> = (0..line15.height())
            .map(|r| line15.is_row_used(r))
            .collect();
        assert_eq!(used, vec![false, false, true, false, false]);
        assert_eq!(line15.row_unit_count(2), 15);
        assert_eq!(line15.row_unit_count(4), 0, "строка офицеров — не шеренга");

        // Клин TRI3 — 4/8/12/16 (`docs/spec/formations.md` §4.3).
        let tri3 = &CATALOG[index_of("TRI3").unwrap() as usize];
        let rows: Vec<u32> = (0..tri3.height()).map(|r| tri3.row_unit_count(r)).collect();
        assert_eq!(rows, vec![4, 8, 12, 16]);

        // Артиллерия стоит через клетку и через две (`§4.5`).
        let gun = &CATALOG[index_of("LINE5PUS").unwrap() as usize];
        assert_eq!(gun.mask[0], "*.*.*.*.*");
        assert_eq!(gun.count_units(), 5);
        let howitzer = &CATALOG[index_of("LINE5").unwrap() as usize];
        assert_eq!(howitzer.mask[0], "*..*..*..*..*");
        assert_eq!(howitzer.count_units(), 5);
    }

    /// `symmetry` и симметрия столбцов вместе решают, зеркалить ли сетку при
    /// развороте кругом или пересобирать её по позициям
    /// (`squad.script:485-507`). Нулевой `symmetry` в шиппящемся файле стоит у
    /// одиночных и корабельных масок и у малых `SQUARE`/`KARE`
    /// (`docs/spec/formations.md` §14.5).
    #[test]
    fn asymmetric_masks_forbid_mirroring() {
        let zero: Vec<&str> = CATALOG
            .iter()
            .filter(|f| f.symmetry == 0)
            .map(|f| f.sid)
            .collect();
        assert_eq!(
            zero,
            vec![
                "none",
                "ALONE",
                "SHIPS12",
                "SHIPS5",
                "SHIPSN5",
                "SHIPS8",
                "SHIPS3",
                "PACK20",
                "SQUARE15",
                "KARE15",
                "SQUARE15NB",
                "KARE15NB"
            ],
            "symmetry = 0: одиночки, корабли, вьюк и малые SQUARE/KARE"
        );
        // Рабочие маски пехоты и кавалерии с `symmetry = 1` по столбцам
        // симметричны, поэтому разворот им зеркалится, а не пересобирается.
        for list in [INF_LINE, INF_SQUARE, INF_KARE, CAV_PRUS, CAV_TRI, CAV_SHER] {
            for sid in list {
                let f = &CATALOG[index_of(sid).expect(sid) as usize];
                if f.symmetry == 0 {
                    continue;
                }
                assert!(f.columns_balanced(), "{sid}: столбцы обязаны быть парными");
            }
        }
        // Кроме тех же малых SQUARE15/KARE15 — у них и symmetry нулевой, и
        // столбцы разные (`formations.cfg:1512-1515`, `1526-1529`).
        let sq15 = &CATALOG[index_of("SQUARE15").unwrap() as usize];
        assert!(!sq15.columns_balanced(), "`.****` — левый столбец пуст");
    }

    /// Пороговый набор пехоты и кавалерии (`docs/spec/formations.md` §11.1).
    #[test]
    fn mask_capacities_are_the_thresholds() {
        let caps = |list: &[&str]| -> Vec<u32> {
            list.iter()
                .map(|s| CATALOG[index_of(s).expect(s) as usize].count_units())
                .collect()
        };
        assert_eq!(caps(INF_LINE), vec![15, 36, 72, 120, 196, 400]);
        assert_eq!(caps(INF_SQUARE), vec![15, 36, 72, 120, 196, 400]);
        assert_eq!(caps(INF_KARE), vec![15, 36, 72, 120, 196, 400]);
        assert_eq!(caps(CAV_PRUS), vec![40, 90, 160]);
        assert_eq!(caps(CAV_TRI), vec![40, 90, 160]);
        assert_eq!(caps(CAV_SHER), vec![40, 90, 160]);
        assert_eq!(caps(ART_HOWITZER), vec![2, 3, 4, 5, 6, 7, 8, 9, 10]);
        // Мортир «семь» не бывает: LINEMORB7 вмещает шесть.
        assert_eq!(caps(ART_MORTAR)[4..6], [6, 6]);
    }

    /// Выбор маски: последняя, чья вместимость <= числа юнитов
    /// (`showunitcontrol.inc:1563-1570`).
    #[test]
    fn pick_takes_last_fitting_mask() {
        let sid = |n: u32| pick(CAV_PRUS, n).map(|i| CATALOG[i as usize].sid);
        assert_eq!(sid(39), None, "39 всадников — строй недоступен");
        assert_eq!(sid(40), Some("PRUS3"));
        assert_eq!(sid(89), Some("PRUS3"));
        assert_eq!(sid(90), Some("PRUS2"));
        assert_eq!(sid(159), Some("PRUS2"));
        assert_eq!(sid(160), Some("PRUS"));
        assert_eq!(sid(1000), Some("PRUS"), "больше самой большой — она же");

        let inf = |n: u32| pick(INF_LINE, n).map(|i| CATALOG[i as usize].sid);
        assert_eq!(inf(14), None);
        assert_eq!(inf(15), Some("LINE15"));
        assert_eq!(inf(35), Some("LINE15"));
        assert_eq!(inf(36), Some("LINE36"));
        assert_eq!(inf(399), Some("LINE196"));
        assert_eq!(inf(400), Some("LINE400"));
    }

    /// Бонусы пехоты: 2/2 → 7/7 у размеров до 196, 3/3 → 7/7 у 400
    /// (formations.cfg:824-827, 1864-1867).
    #[test]
    fn infantry_bonuses_are_flat_integers() {
        for list in [INF_LINE, INF_SQUARE, INF_KARE] {
            for sid in list {
                let f = &CATALOG[index_of(sid).expect(sid) as usize];
                let expect = if f.count_units() == 400 {
                    [3, 3, 7, 7]
                } else {
                    [2, 2, 7, 7]
                };
                assert_eq!(f.bonus, expect, "{sid}");
                assert!(f.can_hold(), "{sid}: пехота обязана входить в hold");
            }
        }
    }

    /// Кавалерия: бонусы 1/1/1/1, клеток офицера нет, hold недостижим
    /// (`progress.inc:162`).
    #[test]
    fn cavalry_bonuses_forbid_hold_mode() {
        for list in [CAV_PRUS, CAV_TRI, CAV_SHER, CAV_PRUS0, CAV_TRI0, CAV_SHER0] {
            for sid in list {
                let f = &CATALOG[index_of(sid).expect(sid) as usize];
                assert_eq!(f.bonus, [1, 1, 1, 1], "{sid}");
                assert_eq!(f.count_officers(), 0, "{sid}: клеток 'O' у конницы нет");
                assert!(!f.can_hold(), "{sid}: кавалерия в hold не входит НИКОГДА");
            }
        }
    }

    /// Дубликаты `*0` побитово равны основным — `itype` ни на что не влияет.
    #[test]
    fn cavalry_duplicate_masks_are_identical() {
        for (a, b) in [
            (CAV_PRUS, CAV_PRUS0),
            (CAV_TRI, CAV_TRI0),
            (CAV_SHER, CAV_SHER0),
        ] {
            for (x, y) in a.iter().zip(b.iter()) {
                let fx = &CATALOG[index_of(x).expect(x) as usize];
                let fy = &CATALOG[index_of(y).expect(y) as usize];
                assert_eq!(fx.mask, fy.mask, "{x} и {y}: маски обязаны совпадать");
                assert_eq!(fx.bonus, fy.bonus, "{x} и {y}: бонусы");
                assert_eq!(fx.symmetry, fy.symmetry, "{x} и {y}: symmetry");
            }
        }
    }

    /// `*NB` — те же маски с нулевыми бонусами (formations.cfg:1945-2306).
    #[test]
    fn diplomatic_copies_are_same_masks_without_bonuses() {
        for (a, b) in [
            (INF_LINE, INF_LINE_NB),
            (INF_SQUARE, INF_SQUARE_NB),
            (INF_KARE, INF_KARE_NB),
        ] {
            for (x, y) in a.iter().zip(b.iter()) {
                let fx = &CATALOG[index_of(x).expect(x) as usize];
                let fy = &CATALOG[index_of(y).expect(y) as usize];
                assert_eq!(fx.mask, fy.mask, "{x} и {y}");
                assert_eq!(fy.bonus, [0; 4], "{y}: бонусов нет");
                assert!(!fy.can_hold(), "{y}: без бонусов hold недостижим");
            }
        }
    }

    /// Ровно 24 кавалерийских типа получают строй (`country.script:2536-2560`),
    /// и из класса `fasthorse` в списке только крылатый гусар.
    #[test]
    fn exactly_24_cavalry_sids_have_formations() {
        let cav: Vec<&str> = OFFICERS
            .iter()
            .filter(|e| e.branch == Branch::Cavalry)
            .map(|e| e.officer)
            .collect();
        assert_eq!(cav.len(), 24, "кавалерийских записей ровно 24: {cav:?}");
        assert!(has_formations("wingedhussar"), "крылатый гусар строй имеет");
        for sid in [
            "croat",
            "hussar",
            "hussarpru",
            "cossacksich",
            "cossacksichdip",
            "hackapell",
            "raidersco",
            "hussarhun",
            "hussarswi",
        ] {
            assert!(!has_formations(sid), "{sid}: лёгкая конница строя не имеет");
        }
    }

    /// Все маски всех записей существуют в каталоге, и списки идут от малой
    /// к большой (иначе `pick` брал бы не ту).
    #[test]
    fn every_officer_mask_exists_and_lists_grow() {
        for e in OFFICERS {
            assert!(!e.units.is_empty(), "{}: список рядовых пуст", e.officer);
            for list in e.masks {
                assert!(list.len() <= MAX_MASKS_PER_TYPE, "{}", e.officer);
                let mut prev = 0;
                for sid in list {
                    let ind = index_of(sid).unwrap_or_else(|| panic!("нет маски {sid}"));
                    let units = CATALOG[ind as usize].count_units();
                    assert!(units >= prev, "{}: {sid} меньше предыдущей", e.officer);
                    prev = units;
                }
            }
            if e.branch == Branch::Artillery {
                assert!(e.masks[1].is_empty() && e.masks[2].is_empty());
            } else {
                assert!(e.masks.iter().all(|m| !m.is_empty()));
            }
        }
    }

    /// Пара «офицер + барабанщик» разводит две записи `officer18`.
    #[test]
    fn entry_is_resolved_by_officer_and_drummer() {
        let a = entry("officer18", "drummer18").expect("запись с барабанщиком");
        let b = entry("officer18", "bagpiper").expect("запись с волынщиком");
        assert_eq!(a.units.len(), 19, "country.script:2526");
        assert_eq!(
            b.units.len(),
            15,
            "country.script:2527 — без последних четырёх"
        );
        assert!(accepts(a, "jagerswi") && !accepts(b, "jagerswi"));
        assert!(entry("officer18", "drummer").is_none(), "чужая пара");

        let cav = entry("reiter", "reiter").expect("кавалерист сам себе офицер");
        assert_eq!(cav.branch, Branch::Cavalry);
        assert!(accepts(cav, "reiter"));
    }

    /// Поиск записи ПО ОДНОМУ ОФИЦЕРУ — так её находит мир
    /// (`_country_GetOfficersIndexByOfficerSID`, `country.script:2236-2246`:
    /// первое совпадение и `break`). Двусмысленность в корпусе ровно одна —
    /// `officer18` заведён с `drummer18` (`:2526`) и с `bagpiper` (`:2527`), —
    /// и решает её ростер нации: конструктор заводит запись только при
    /// `_country_IsCountryMember` обоих sid (`:2368`). У Австрии членами
    /// нации являются оба (`country.script:2736`, `:2739`), у Англии —
    /// `officer18` и `bagpiper`, но НЕ `drummer18` (`:2736`, `:2738`, `:2739`).
    #[test]
    fn officer_record_is_found_by_the_officer_sid_alone() {
        let aus = entry_by_officer("officer18", 0).expect("Австрия строит officer18");
        assert_eq!(
            aus.drummer, "drummer18",
            "первая запись, country.script:2526"
        );
        let eng = entry_by_officer("officer18", 2).expect("Англия строит officer18");
        assert_eq!(
            eng.drummer, "bagpiper",
            "у Англии drummer18 не член нации (country.script:2739), живёт :2527"
        );
        // Однозначные записи ростер не поднимают вовсе.
        assert_eq!(entry_by_officer("officer", 0).unwrap().drummer, "drummer");
        assert_eq!(
            entry_by_officer("reiter", 0).unwrap().branch,
            Branch::Cavalry
        );
        assert_eq!(
            entry_by_officer("cannon", 0).unwrap().branch,
            Branch::Artillery
        );
        // Запись одной нации чужой не достаётся (`country.script:2514-2517`).
        let ukr = crate::nation::COUNTRY_SIDS
            .iter()
            .position(|s| *s == "ukr")
            .unwrap() as u8;
        assert!(entry_by_officer("grenadierdip", ukr).is_some());
        assert!(entry_by_officer("grenadierdip", 0).is_none());
        assert!(
            entry_by_officer("pikeman", 0).is_none(),
            "рядовой не офицер"
        );
    }

    /// Слот тройки строёв по имени маски — им сборка отряда восстанавливает
    /// [`crate::formation::OfficerFormations::masks`]-слот из тега иконки.
    #[test]
    fn mask_slot_is_the_formation_type_index() {
        let inf = entry_by_officer("officer", 0).unwrap();
        assert_eq!(mask_slot(inf, "LINE36"), Some(0));
        assert_eq!(mask_slot(inf, "SQUARE36"), Some(1));
        assert_eq!(mask_slot(inf, "KARE36"), Some(2));
        assert_eq!(mask_slot(inf, "PRUS3"), None, "чужая тройка");
        let art = entry_by_officer("cannon", 0).unwrap();
        assert_eq!(mask_slot(art, "LINE2PUS"), Some(0));
        assert_eq!(
            art.masks[1].len() + art.masks[2].len(),
            0,
            "у артиллерии живёт только слот 0 (country.script:2258)"
        );
    }

    /// Настоящие командиры есть только у пехотных записей с отдельными
    /// классами офицера и барабанщика (`_unit_IsOfficer`/`_unit_IsDrummer`,
    /// `unit.script:377-395`). У конницы, артиллерии и «безофицерской» пехоты
    /// их нет, поэтому назначенная пара идёт В СЧЁТ вместимости маски:
    /// кавалерийский отряд — ровно 40 всадников (решение владельца
    /// 2026-08-14, `docs/port/tz-2026-08-14.md` §1, строка 7).
    #[test]
    fn only_real_officer_pairs_have_commanders() {
        let inf = entry("officer", "drummer").expect("пехотный офицер");
        assert!(has_commanders(inf));
        assert_eq!(roster_size(inf, 36), 36, "офицер и барабанщик сверх маски");

        for (o, d) in [
            ("reiter", "reiter"),       // кавалерия, country.script:2536
            ("serdiuk", "serdiuk"),     // пехота без офицера, :2529
            ("archerdip", "archerdip"), // она же с масками *NB, :2530
            ("cannon", "cannon"),       // артиллерия, :2564
        ] {
            let e = entry(o, d).unwrap_or_else(|| panic!("нет записи {o}"));
            assert!(!has_commanders(e), "{o}: командиров быть не должно");
            assert_eq!(roster_size(e, 38), 40, "{o}: пара идёт в состав");
        }

        // Проверка на весь справочник: командиры ровно у записей `inf(...)`.
        let with = OFFICERS.iter().filter(|e| has_commanders(e)).count();
        assert_eq!(with, 6, "шесть пехотных пар, country.script:2523-2528");
        assert!(
            OFFICERS
                .iter()
                .filter(|e| e.branch != Branch::Infantry)
                .all(|e| !has_commanders(e)),
            "ни у конницы, ни у артиллерии командиров нет"
        );
    }

    /// Маска однозначно указывает на свой набор `rank/column/square`. Это
    /// условие делает [`entry_of_mask`] равноценной заменой оригинальному
    /// поиску записи по SID офицера (`data/gui/menu.inc/onshortcut.inc:39`): какую бы из
    /// одинаково оснащённых записей мы ни нашли, тройка масок у неё та же.
    #[test]
    fn mask_identifies_its_officer_record() {
        let mut checked = 0;
        for e in OFFICERS {
            for list in e.masks {
                for sid in list.iter() {
                    let found = entry_of_mask(sid).unwrap_or_else(|| panic!("маска {sid}"));
                    assert_eq!(found.masks, e.masks, "маска {sid} в двух разных наборах");
                    checked += 1;
                }
            }
        }
        assert!(checked > 0, "справочник масок пуст");
        assert!(entry_of_mask("LINE36").is_some());
        assert!(entry_of_mask("НЕТ ТАКОЙ").is_none());
    }
}
