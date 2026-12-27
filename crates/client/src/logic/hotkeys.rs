//! Раскладка оригинала и гейт кнопок панели — чистая часть тракта хоткеев.
//!
//! Три вещи, которые здесь живут и нигде больше:
//!
//! 1. **Таблица `data/game/var/hotkeys.cfg` целиком** ([`HOTKEYS_CFG`], 55
//!    записей при лимите `gc_settings_maxhotkeycount = 64`,
//!    `dmscript.global:1666`). Она же — реестр покрытия: у записи, которую наш
//!    клиент исполняет, поле `ours` заполнено, у долга — `None`. Разбор нажатия
//!    ([`actions`]) идёт ПО ЭТОЙ ЖЕ таблице, поэтому «в таблице сделано, а в
//!    клиенте нет» невозможно по построению. Долг назван поимённо в
//!    [`MISSING`] — по строке на каждую запись с `ours = None`, с причиной и
//!    адресом (тест `debt_is_named_row_by_row` не даёт умолчать).
//! 2. **Гейт кнопок панели** ([`Buttons`]): ветки `unit`/`squad` обработчика
//!    оригинала работают, только если соответствующая кнопка панели ВИДИМА
//!    (`onshortcut.inc:349-350, 367-370, 410-412`), а видимость считается по
//!    составу выделения (`showunitcontrol.inc:1413-1421`). Без этого гейта
//!    хоткей срабатывает там, где в оригинале кнопки нет вовсе.
//! 3. **Разбор нажатия `G`** ([`guard_press`]): у оригинала на G висят ДВЕ
//!    записи (`unit|cancelguard` :104-107 и `unit|guard` :108-111), а решает
//!    не клавиша, а состояние выделения.
//! 4. **Зашитые шорткаты `RegisterShortcuts`** ([`BUILTINS`]): то, что
//!    оригинал регистрирует прямо в `registershortcuts.inc` (:9-182), а не
//!    читает из `hotkeys.cfg`, — со своим фильтром модификаторов и в ГОЛОВЕ
//!    списка движка. Сличаются той же машинкой ([`Shortcuts::tick`]), поэтому
//!    `Ctrl+Shift+F` туман не переключает, как и у оригинала (кирпич N-C84).
//!
//! Единицы и имена — как в файле игры: `Key = Ctrl+Alt+A` пишется ровно так,
//! префиксы модификаторов идут в порядке `Ctrl+`, `Shift+`, `Alt+`
//! (hotkeys.cfg:137, 154, 157, 200).

use crate::logic::UnitView;
use serde::{Deserialize, Serialize};
use sim::{formation::Branch, FormationKind, UnitId};
use std::borrow::Cow;
use std::collections::BTreeMap;

/// Клавиша раскладки — только буквы и знаки, встречающиеся в `hotkeys.cfg`.
///
/// Свой перечень, а не `bevy::KeyCode`, потому что модуль обязан остаться без
/// Bevy: раскладка проверяется тестами без окна и без рантайма.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    X,
    Z,
    /// `` ` `` — альтернатива `select|idlepeasants` и база `Ctrl+\``.
    Backquote,
    Space,
    Delete,
    Home,
    PageUp,
    PageDown,
    Minus,
    Equal,
    Sub,
    Add,
    Pause,
    Escape,
    F10,
    Digit0,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,
}

impl Key {
    /// Переопределяемая раскладка без встроенных клавиш. Для поиска
    /// клавиши по имени ([`Key::by_name`]).
    pub const ALL: [Key; 24] = [
        Key::A,
        Key::B,
        Key::C,
        Key::D,
        Key::E,
        Key::F,
        Key::G,
        Key::H,
        Key::I,
        Key::J,
        Key::K,
        Key::L,
        Key::M,
        Key::N,
        Key::O,
        Key::P,
        Key::Q,
        Key::R,
        Key::S,
        Key::T,
        Key::U,
        Key::X,
        Key::Z,
        Key::Backquote,
    ];

    /// Физическая клавиша из регистраций движка или таблицы hotkeys.cfg.
    pub fn by_name(name: &str) -> Option<Key> {
        match name {
            "Space" => Some(Self::Space),
            "Del" => Some(Self::Delete),
            "Home" => Some(Self::Home),
            "PGUP" => Some(Self::PageUp),
            "PGDN" => Some(Self::PageDown),
            "-" => Some(Self::Minus),
            "=" => Some(Self::Equal),
            "Sub" => Some(Self::Sub),
            "Add" => Some(Self::Add),
            "Pause" => Some(Self::Pause),
            "Escape" => Some(Self::Escape),
            "F10" => Some(Self::F10),
            "0" => Some(Self::Digit0),
            "1" => Some(Self::Digit1),
            "2" => Some(Self::Digit2),
            "3" => Some(Self::Digit3),
            "4" => Some(Self::Digit4),
            "5" => Some(Self::Digit5),
            "6" => Some(Self::Digit6),
            "7" => Some(Self::Digit7),
            "8" => Some(Self::Digit8),
            "9" => Some(Self::Digit9),
            _ => Self::ALL.into_iter().find(|k| k.name() == name),
        }
    }

    /// Имя клавиши так, как оно записано в `hotkeys.cfg`.
    pub fn name(self) -> &'static str {
        match self {
            Key::A => "A",
            Key::B => "B",
            Key::C => "C",
            Key::D => "D",
            Key::E => "E",
            Key::F => "F",
            Key::G => "G",
            Key::H => "H",
            Key::I => "I",
            Key::J => "J",
            Key::K => "K",
            Key::L => "L",
            Key::M => "M",
            Key::N => "N",
            Key::O => "O",
            Key::P => "P",
            Key::Q => "Q",
            Key::R => "R",
            Key::S => "S",
            Key::T => "T",
            Key::U => "U",
            Key::X => "X",
            Key::Z => "Z",
            Key::Backquote => "`",
            Key::Space => "Space",
            Key::Delete => "Del",
            Key::Home => "Home",
            Key::PageUp => "PGUP",
            Key::PageDown => "PGDN",
            Key::Minus => "-",
            Key::Equal => "=",
            Key::Sub => "Sub",
            Key::Add => "Add",
            Key::Pause => "Pause",
            Key::Escape => "Escape",
            Key::F10 => "F10",
            Key::Digit0 => "0",
            Key::Digit1 => "1",
            Key::Digit2 => "2",
            Key::Digit3 => "3",
            Key::Digit4 => "4",
            Key::Digit5 => "5",
            Key::Digit6 => "6",
            Key::Digit7 => "7",
            Key::Digit8 => "8",
            Key::Digit9 => "9",
        }
    }
}

/// Зажатые модификаторы в момент нажатия.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Mods {
    pub fn new(ctrl: bool, shift: bool, alt: bool) -> Self {
        Mods { ctrl, shift, alt }
    }

    /// Все три модификатора — фильтр `'Shift+Ctrl+Alt'` записей `hotkeys.cfg`
    /// (`registershortcuts.inc:217`).
    const ALL: Mods = Mods {
        ctrl: true,
        shift: true,
        alt: true,
    };

    /// `other` целиком входит в `self` (движковое `req == (req & cur)`,
    /// `cossacks.c:440713`).
    fn contains(self, other: Mods) -> bool {
        (!other.ctrl || self.ctrl) && (!other.shift || self.shift) && (!other.alt || self.alt)
    }

    /// Пересечение непусто (движковое `(forbidden & cur) != 0`, там же).
    fn intersects(self, other: Mods) -> bool {
        (self.ctrl && other.ctrl) || (self.shift && other.shift) || (self.alt && other.alt)
    }

    /// `self` без `other` (движковое `~req & filter`, `cossacks.c:440542`).
    fn without(self, other: Mods) -> Mods {
        Mods {
            ctrl: self.ctrl && !other.ctrl,
            shift: self.shift && !other.shift,
            alt: self.alt && !other.alt,
        }
    }
}

/// Что делает НАШ клиент по записи раскладки.
///
/// Это не «действие оригинала» (их 55), а список того, что у нас реализовано:
/// поле [`Entry::action`] держит имя действия игры, а `ours` — нашу ветку.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// `unit|attack` — РЕЖИМ атаки по земле (защёлка `gbool_gui_goinattackmode`,
    /// onshortcut.inc:309-312), а не удержание клавиши.
    Attack,
    /// `unit|standground` / `unit|nostandground` — `bstandground` объекта
    /// (`_unit_ListSetStandGround`, onshortcut.inc:392-393).
    StandGround(bool),
    /// `unit|enableattack` / `unit|disableattack` — `fSearchVictim`
    /// (`_unit_ListSetSearchEnemy`, onshortcut.inc:394-395).
    SearchEnemy(bool),
    /// `unit|guard` и `unit|cancelguard` — обе записи на `G`, разбор —
    /// [`guard_press`].
    Guard,
    /// `unit|stop` — `Ctrl+S` (hotkeys.cfg:136-139).
    Stop,
    UnloadAll,
    SelectShips,
    /// `unit|attackpoint` — ЗАЩЁЛКА режима обстрела точки
    /// (`gbool_gui_attackpointmode := True`, onshortcut.inc:316-322), клавиша
    /// `R` (hotkeys.cfg:120-123). Гейт входа в режим — [`can_attack_point`].
    AttackPoint,
    /// `squad|rank` / `squad|column` / `squad|square` — построение отряда.
    Form(FormationKind),
    /// `squad|fill` — ПОПОЛНИТЬ отряд (клавиша `F`, hotkeys.cfg:96-99; ветка
    /// onshortcut.inc:467-477). Гейт — кнопка `bsquadfill`
    /// ([`Buttons::squadfill`], showunitcontrol.inc:1420) и «выделенный отряд
    /// есть» (`_player_GetFirstSelectedSquad`, player.script:728-738).
    ///
    /// Парного `squad|disband` тут нет НЕ по забывчивости: у записи роспуска
    /// клавиша пуста (hotkeys.cfg:101), нажать её нельзя и в оригинале, и
    /// зовёт роспуск ТОЛЬКО кнопка панели — она и несёт
    /// [`crate::logic::orders::disband_command`] (кирпич N-C46).
    Fill,
    /// `squad|disband` — РАСПУСТИТЬ отряд (ветка `onshortcut.inc:478-497`).
    ///
    /// Запись файла живая, но БЕЗ клавиши (`Key = ` пусто, hotkeys.cfg:101):
    /// `registershortcuts.inc:214-215` регистрирует её под именем
    /// `nohotkey<i>` с типом `spiUp`, поэтому с клавиатуры она недостижима — и
    /// у оригинала, и у нас. Поднимает её ровно один источник: кнопка панели
    /// `squad|disband`, чей обработчик зовёт `EmulateGUIShortcut(action)`
    /// (`eventunitcontrol.inc:378-381`) — у нас это
    /// [`crate::input::FiredShortcuts::emulate`].
    Disband,
    /// `select|*unitsofsametype`: `all_map` — вся карта (`Ctrl+Z`), иначе кадр;
    /// `add` — добавлением к текущему выделению (`Shift`).
    SelectSameType {
        all_map: bool,
        add: bool,
    },
    /// `select|allunits` / `select|militaryunits` (без крестьян).
    SelectAll {
        military: bool,
    },
    /// `interface|minimap` — показать/скрыть миникарту (`Alt+M`).
    Minimap,
    /// `build|<маска>` — взять постройку В РУКУ (призрак под курсором,
    /// `_player_CreateConstructionDummyBySID`, onshortcut.inc:283).
    ///
    /// Полезная нагрузка — МАСКА файла (`%nat%cen`, `%com%mil`), а не класс:
    /// нация подставляется в момент нажатия ([`build_sid`]), потому что у
    /// каждой свои sid'ы построек. Гейт ветки — `bshowproduce` и «выбранный
    /// объект УМЕЕТ это строить» (onshortcut.inc:237, 255-270), то есть у нас
    /// «такая клетка есть в сетке панели».
    Build(&'static str),
    /// `select|allbuildings` — все свои здания (`_control_SelectAllUnits(True,
    /// False)`, control.script:26-73).
    SelectBuildings,
    /// `select|allpeasants` (`idle = false`, control.script:104-140) и
    /// `select|idlepeasants` (`idle = true`, :422-485).
    SelectPeasants {
        idle: bool,
    },
    /// `select|idlemines` — свои шахты с недобором рабочих
    /// (`_control_SelectIdleMines`, control.script:489-531).
    SelectIdleMines,
    /// `event|eventmainmenu|b…` — нажатие кнопки ГЛАВНОГО МЕНЮ (`Up = True`:
    /// действие идёт на ОТПУСКАНИИ клавиши, hotkeys.cfg:208-242).
    MainMenu(MenuItem),
    /// `Ctrl+F` — зашитый шорткат (`registershortcuts.inc:177`, не запись
    /// файла): инверсия `gbool_editor_fogofwar` (`onshortcut.inc:1186-1197`).
    /// Гейт ветки — спектатор, `bCheatNoFogOfWar` или редактор (`:1187`).
    FogOfWar,
    /// `P` — зашитый шорткат (`registershortcuts.inc:182`): свернуть или
    /// развернуть палитру расстановки, `gbool_editor_placeunitsmaximized`
    /// (`onshortcut.inc:856-864`); гейт — редактор или `bCheatPlaceUnits`
    /// (`:857`). На той же букве живёт и запись файла `build|%com%por`
    /// (hotkeys.cfg:67-70) — поднимаются ОБЕ.
    PlaceUnitsMaximize,
    /// SpaceD / Space — отдельные события на нажатие и отпускание.
    CenterSelection,
    ReleaseSpace,
    Pause,
    Speed(bool),
    Escape,
    F10,
    Demolish,
    Home {
        instant: bool,
    },
    PageUp,
    PageDown,
    FocusUp,
    FocusDown,
    Group(usize, GroupOp),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupOp {
    Recall,
    Replace,
    Append,
}

/// Кнопка главного меню, которую поднимает запись `event|eventmainmenu|b…`.
///
/// Кампания остаётся в [`MISSING`] до появления экрана кампании.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuItem {
    /// `bmultiplayer` — выбор сетевого действия.
    Multiplayer,
    /// `brandommap` — «Своя игра» (одиночная партия на случайной карте).
    RandomMap,
    LoadGame,
    LoadReplay,
    /// `bsettings` — «Настройки».
    Settings,
    /// `beditor` — «Редактор».
    Editor,
    /// `bexit` — «Выход».
    Exit,
}

/// Тип нажатия записи (`registershortcuts.inc:204-213`): `Repeat = True` →
/// `spiRepeat` (срабатывает, пока клавиша нажата), `Up = True` → `spiUp`,
/// иначе `spiDown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Down,
    Repeat,
    Up,
}

/// Строка `hotkeys.cfg`.
pub struct Entry {
    /// `Key` — как в файле; пусто, если действие есть, а клавиши нет
    /// (`nohotkey<i>`, registershortcuts.inc:214-215).
    pub key: &'static str,
    /// `AlternativeKey` — регистрируется отдельным шорткатом `<Action>|alt`
    /// (registershortcuts.inc:218-219); пусто, если её нет.
    pub alt: &'static str,
    /// `Action` — `категория|действие`.
    pub action: &'static str,
    /// Строки `hotkeys.cfg`.
    pub lines: &'static str,
    /// `Repeat`/`Up` записи.
    pub press: Press,
    /// Наша ветка; `None` — долг (клавиша не разбирается).
    pub ours: Option<Action>,
}

/// `data/game/var/hotkeys.cfg` целиком, в порядке файла.
///
/// Одна и та же буква висит на нескольких действиях — таких букв 11 (C :4/93/209,
/// L :12/133/229, E :20/113/224, S :24/89/219, R :28/121/214, N :56/60/64 —
/// три шахты, D :32/117, K :36/129, J :40/125, M :52/239, G :105/109;
/// сосчитано по файлу, у `P` запись одна :68): конфликт разруливает не
/// приоритет клавиш, а условия внутри
/// обработчиков — ветка `build` требует выбранного объекта, УМЕЮЩЕГО это
/// строить (`onshortcut.inc:237, 255-270`), ветки `unit`/`squad` — видимой
/// кнопки панели ([`Buttons`]), ветка `event` — открытого главного меню.
/// Поэтому [`actions`] отдаёт ВСЕ записи клавиши в порядке файла, а не первую
/// подошедшую: гасить лишнее — дело гейта ветки, ровно как у оригинала
/// (`RegisterShortcuts` вешает на одну клавишу столько шорткатов, сколько
/// записей, registershortcuts.inc:187-221).
pub const HOTKEYS_CFG: &[Entry] = &[
    ours("C", "", "build|%nat%cen", "3-6", Action::Build("%nat%cen")),
    ours("H", "", "build|%nat%hou", "7-10", Action::Build("%nat%hou")),
    ours(
        "L",
        "",
        "build|%nat%bla",
        "11-14",
        Action::Build("%nat%bla"),
    ),
    ours(
        "B",
        "",
        "build|%nat%bar",
        "15-18",
        Action::Build("%nat%bar"),
    ),
    ours(
        "E",
        "",
        "build|%nat%aca",
        "19-22",
        Action::Build("%nat%aca"),
    ),
    ours(
        "S",
        "",
        "build|%nat%sta",
        "23-26",
        Action::Build("%nat%sta"),
    ),
    ours(
        "R",
        "",
        "build|%nat%art",
        "27-30",
        Action::Build("%nat%art"),
    ),
    ours(
        "D",
        "",
        "build|%nat%dip",
        "31-34",
        Action::Build("%nat%dip"),
    ),
    ours(
        "K",
        "",
        "build|%nat%ba2",
        "35-38",
        Action::Build("%nat%ba2"),
    ),
    ours(
        "J",
        "",
        "build|%nat%tem",
        "39-42",
        Action::Build("%nat%tem"),
    ),
    ours(
        "I",
        "",
        "build|%com%mil",
        "43-46",
        Action::Build("%com%mil"),
    ),
    ours(
        "O",
        "",
        "build|%com%sto",
        "47-50",
        Action::Build("%com%sto"),
    ),
    ours(
        "M",
        "",
        "build|%com%mar",
        "51-54",
        Action::Build("%com%mar"),
    ),
    ours(
        "N",
        "",
        "build|%com%gol",
        "55-58",
        Action::Build("%com%gol"),
    ),
    ours(
        "N",
        "",
        "build|%com%iro",
        "59-62",
        Action::Build("%com%iro"),
    ),
    ours(
        "N",
        "",
        "build|%com%coa",
        "63-66",
        Action::Build("%com%coa"),
    ),
    ours(
        "P",
        "",
        "build|%com%por",
        "67-70",
        Action::Build("%com%por"),
    ),
    ours(
        "T",
        "",
        "build|%com%tow",
        "71-74",
        Action::Build("%com%tow"),
    ),
    ours("", "", "build|%com%wwa", "75-78", Action::Build("%com%wwa")),
    ours("", "", "build|%com%swa", "79-82", Action::Build("%com%swa")),
    ours("A", "", "unit|attack", "84-87", Action::Attack),
    ours(
        "S",
        "",
        "unit|standground",
        "88-91",
        Action::StandGround(true),
    ),
    ours(
        "C",
        "",
        "unit|nostandground",
        "92-95",
        Action::StandGround(false),
    ),
    ours("F", "", "squad|fill", "96-99", Action::Fill),
    ours("", "", "squad|disband", "100-103", Action::Disband),
    ours("G", "", "unit|cancelguard", "104-107", Action::Guard),
    ours("G", "", "unit|guard", "108-111", Action::Guard),
    ours(
        "E",
        "",
        "unit|enableattack",
        "112-115",
        Action::SearchEnemy(true),
    ),
    ours(
        "D",
        "",
        "unit|disableattack",
        "116-119",
        Action::SearchEnemy(false),
    ),
    ours("R", "", "unit|attackpoint", "120-123", Action::AttackPoint),
    ours(
        "J",
        "",
        "squad|rank",
        "124-127",
        Action::Form(FormationKind::Line),
    ),
    ours(
        "K",
        "",
        "squad|column",
        "128-131",
        Action::Form(FormationKind::Square),
    ),
    ours(
        "L",
        "",
        "squad|square",
        "132-135",
        Action::Form(FormationKind::Kare),
    ),
    ours("Ctrl+S", "", "unit|stop", "136-139", Action::Stop),
    ours("U", "", "unit|unloadall", "140-143", Action::UnloadAll),
    ours("Alt+M", "", "interface|minimap", "145-148", Action::Minimap),
    e("Q", "", "interface|viewcollision", "149-152"),
    ours_rep(
        "Ctrl+Alt+A",
        "Ctrl+Shift+A",
        "select|militaryunits",
        "153-158",
        Action::SelectAll { military: true },
    ),
    ours_rep(
        "Ctrl+A",
        "",
        "select|allunits",
        "159-163",
        Action::SelectAll { military: false },
    ),
    ours_rep(
        "Ctrl+Q",
        "",
        "select|allships",
        "164-168",
        Action::SelectShips,
    ),
    ours_rep(
        "Ctrl+B",
        "",
        "select|allbuildings",
        "169-173",
        Action::SelectBuildings,
    ),
    ours(
        "Ctrl+P",
        "`",
        "select|idlepeasants",
        "174-178",
        Action::SelectPeasants { idle: true },
    ),
    ours_rep(
        "Ctrl+`",
        "",
        "select|allpeasants",
        "179-183",
        Action::SelectPeasants { idle: false },
    ),
    ours(
        "Ctrl+M",
        "",
        "select|idlemines",
        "184-187",
        Action::SelectIdleMines,
    ),
    ours_rep(
        "Z",
        "",
        "select|unitsofsametype",
        "188-192",
        Action::SelectSameType {
            all_map: false,
            add: false,
        },
    ),
    ours_rep(
        "Shift+Z",
        "",
        "select|addunitsofsametype",
        "193-197",
        Action::SelectSameType {
            all_map: false,
            add: true,
        },
    ),
    ours_rep(
        "Ctrl+Shift+Z",
        "",
        "select|addallunitsofsametype",
        "198-202",
        Action::SelectSameType {
            all_map: true,
            add: true,
        },
    ),
    ours_rep(
        "Ctrl+Z",
        "",
        "select|allunitsofsametype",
        "203-207",
        Action::SelectSameType {
            all_map: true,
            add: false,
        },
    ),
    // Главное меню: те же буквы работают через категорию `event` (эмуляция
    // нажатия кнопки экрана), конфликт со стройкой решает видимость экрана.
    e_up("C", "", "event|eventmainmenu|bcampaign", "208-212"),
    ours_up(
        "R",
        "",
        "event|eventmainmenu|brandommap",
        "213-217",
        Action::MainMenu(MenuItem::RandomMap),
    ),
    ours_up(
        "S",
        "",
        "event|eventmainmenu|bsettings",
        "218-222",
        Action::MainMenu(MenuItem::Settings),
    ),
    ours_up(
        "E",
        "",
        "event|eventmainmenu|beditor",
        "223-227",
        Action::MainMenu(MenuItem::Editor),
    ),
    ours_up(
        "L",
        "",
        "event|eventmainmenu|bloadgame",
        "228-232",
        Action::MainMenu(MenuItem::LoadGame),
    ),
    ours_up(
        "X",
        "",
        "event|eventmainmenu|bexit",
        "233-237",
        Action::MainMenu(MenuItem::Exit),
    ),
    ours_up(
        "M",
        "",
        "event|eventmainmenu|bmultiplayer",
        "238-242",
        Action::MainMenu(MenuItem::Multiplayer),
    ),
];

/// Строка НАШЕЙ раскладки, которой в оригинале нет: сознательное отступление
/// из `coverage/improvements.ron`.
///
/// Зашитые клавиши (`registershortcuts.inc`) в [`HOTKEYS_CFG`] не входят —
/// та таблица обязана оставаться снимком файла `hotkeys.cfg`. Отступления
/// живут здесь, чтобы «что на самом деле делает клавиша у нас» читалось в
/// одном месте с раскладкой и не расходилось с реестром улучшений.
pub struct Departure {
    /// Клавиша (или их набор) в записи оригинала.
    pub key: &'static str,
    /// Что она делает У НАС.
    pub ours: &'static str,
    /// Что она делает в ОРИГИНАЛЕ, со ссылкой на скрипт.
    pub original: &'static str,
    /// Ключ записи в `coverage/improvements.ron`.
    pub improvement: &'static str,
}

/// Отступления от раскладки оригинала — ровно те, что записаны владельцем.
///
/// Оба приняты 2026-08-21 (П28, «оба отступления») и сделаны кирпичом N-C33;
/// до него клиент вёл себя как оригинал (N-C2b). Поведение Escape уточнено в
/// тот же день ответом «Б» на вопрос N-C33 (кирпич N-C39, второе отступление
/// `escape-cancels-before-menu`): меню он открывает только с пустых рук.
pub const DEPARTURES: &[Departure] = &[
    Departure {
        key: "Escape",
        ours: "сначала гасит активное (призрак постройки, режимы A/G/R), и \
только если гасить было нечего — открывает меню матча; при открытом меню \
закрывает его",
        original: "меню НЕ открывает: снимает паузу, гасит режимы и отменяет \
постройку (onshortcut.inc:865-883); меню — только F10 (:904-926) и кнопка \
полосы ресурсов (eventresourcepanel.inc:22-27)",
        improvement: "escape-cancels-before-menu",
    },
    Departure {
        key: "Left / Right / Up / Down",
        ours: "при открытом меню матча камеру НЕ двигают — модальность полная",
        original: "двигают: стрелки висят на состоянии OnCamera тегами 20-23 \
(registershortcuts.inc:9-12) и идут мимо перехвата шорткатов модальным \
экраном (oncamera.inc:4-5, 18-21)",
        improvement: "menu-blocks-camera-arrows",
    },
];

/// Запись раскладки, которой клиент НЕ исполняет, и честная причина.
///
/// Таблица обязана покрывать ровно те строки [`HOTKEYS_CFG`], у которых
/// `ours = None` (тест `debt_is_named_row_by_row`): «клавиша молчит» в этом
/// файле всегда имеет имя и адрес, а не остаётся пустым местом.
pub struct Missing {
    /// `Action` записи — ключ в [`HOTKEYS_CFG`].
    pub action: &'static str,
    /// Почему у нас этого нет.
    pub why: &'static str,
    /// Где оно появится: крейт/область или «нигде» с причиной.
    pub blocked_by: &'static str,
}

/// Остаются две записи из 55.
///
/// `squad|disband` из долга ушла: клавиши у записи файла нет и в оригинале
/// (`Key = ` пусто → `nohotkey<i>`, registershortcuts.inc:214-215), но зовёт
/// её кнопка панели через `EmulateGUIShortcut` — кнопка появилась, ветка
/// [`Action::Disband`] исполняется.
pub const MISSING: &[Missing] = &[
    Missing {
        action: "interface|viewcollision",
        why: "отладочный показ сетки коллизий (`EditorSetWorldViewerCollisionVisible`, onshortcut.inc:509-514) у клиента не сделан",
        blocked_by: "client: отладочный слой редактора",
    },
    Missing {
        action: "event|eventmainmenu|bcampaign",
        why: "экрана кампании у нас нет — кнопки, которую эмулирует запись, не существует",
        blocked_by: "client: кампания (вне вех M0-M4)",
    },
];

/// Зашитый шорткат `RegisterShortcuts` (`registershortcuts.inc:9-182`) — не
/// строка `hotkeys.cfg`, а вызов `RegisterGUIShortcutIgnoreShift` прямо в
/// скрипте, со СВОИМ фильтром модификаторов (четвёртый аргумент).
///
/// Регистрируются они ДО файла раскладки (`:9-182` против `:187-221`), то
/// есть стоят в голове списка движка, и сличение с хвоста (`FUN_007704c8`,
/// `cossacks.c:440707-440709`) доходит до них ПОСЛЕ всех записей файла. Одна
/// буква может нести и запись файла, и зашитый шорткат: `P` — это
/// `build|%com%por` (hotkeys.cfg:67-70) и «развернуть палитру» (`:182`);
/// поднимаются оба, лишнее гасит гейт ветки, как и у записей файла.
///
/// Back (строка 93) с пустым фильтром остаётся у своего обработчика.
pub struct Builtin {
    /// Имя события. У SpaceD отличается от имени клавиши Space.
    pub name: &'static str,
    pub filter: Mods,
    pub press: Press,
    pub line: &'static str,
    pub ours: Action,
}

impl Builtin {
    pub fn binding(&self) -> &'static str {
        if self.name == "SpaceD" {
            "Space"
        } else {
            self.name
        }
    }
}

const fn fixed(name: &'static str, press: Press, line: &'static str, ours: Action) -> Builtin {
    Builtin {
        name,
        filter: Mods::ALL,
        press,
        line,
        ours,
    }
}

// registershortcuts.inc:86–91, внутри каждого прохода ровно три регистрации.
macro_rules! builtins {
    ($($n:literal),*) => { &[
        fixed("SpaceD", Press::Down, "27", Action::CenterSelection),
        fixed("Space", Press::Up, "30", Action::ReleaseSpace),
        fixed("Escape", Press::Up, "31", Action::Escape),
        fixed("F10", Press::Up, "38", Action::F10),
        fixed("Pause", Press::Down, "47", Action::Pause),
        fixed("Ctrl+Shift+P", Press::Down, "48", Action::Pause),
        fixed("Sub", Press::Down, "51", Action::Speed(false)),
        fixed("Add", Press::Down, "52", Action::Speed(true)),
        fixed("-", Press::Down, "53", Action::Speed(false)),
        fixed("=", Press::Down, "54", Action::Speed(true)),
        fixed("PGUP", Press::Repeat, "55", Action::PageUp),
        fixed("PGDN", Press::Repeat, "56", Action::PageDown),
        fixed("Ctrl+PGUP", Press::Repeat, "57", Action::FocusUp),
        fixed("Ctrl+PGDN", Press::Repeat, "58", Action::FocusDown),
        fixed("Del", Press::Down, "59", Action::Demolish),
        fixed("Home", Press::Down, "60", Action::Home { instant: false }),
        fixed("Ctrl+Home", Press::Down, "61", Action::Home { instant: true }),
        $(
            fixed(stringify!($n), Press::Down, "88", Action::Group($n, GroupOp::Recall)),
            fixed(concat!("Ctrl+", $n), Press::Down, "89", Action::Group($n, GroupOp::Replace)),
            fixed(concat!("Shift+", $n), Press::Down, "90", Action::Group($n, GroupOp::Append)),
        )*
        fixed("Ctrl+F", Press::Down, "177", Action::FogOfWar),
        fixed("P", Press::Down, "182", Action::PlaceUnitsMaximize),
    ] };
}

pub const BUILTINS: &[Builtin] = builtins!(0, 1, 2, 3, 4, 5, 6, 7, 8, 9);

/// Долг: клавиша есть в файле, ветки у нас нет. Тип нажатия — `spiDown`.
const fn e(
    key: &'static str,
    alt: &'static str,
    action: &'static str,
    lines: &'static str,
) -> Entry {
    Entry {
        key,
        alt,
        action,
        lines,
        press: Press::Down,
        ours: None,
    }
}

/// Долг с `Up = True` (семь записей главного меню).
const fn e_up(
    key: &'static str,
    alt: &'static str,
    action: &'static str,
    lines: &'static str,
) -> Entry {
    Entry {
        press: Press::Up,
        ..e(key, alt, action, lines)
    }
}

const fn ours(
    key: &'static str,
    alt: &'static str,
    action: &'static str,
    lines: &'static str,
    ours: Action,
) -> Entry {
    Entry {
        key,
        alt,
        action,
        lines,
        press: Press::Down,
        ours: Some(ours),
    }
}

/// Реализованная запись с `Repeat = True` (все шесть — выборки `select|*`).
const fn ours_rep(
    key: &'static str,
    alt: &'static str,
    action: &'static str,
    lines: &'static str,
    o: Action,
) -> Entry {
    Entry {
        press: Press::Repeat,
        ..ours(key, alt, action, lines, o)
    }
}

/// Реализованная запись с `Up = True` — пять кнопок главного меню, которые
/// у нас есть (`Repeat`/`Up` решают, на нажатии или на отпускании,
/// registershortcuts.inc:204-213).
const fn ours_up(
    key: &'static str,
    alt: &'static str,
    action: &'static str,
    lines: &'static str,
    o: Action,
) -> Entry {
    Entry {
        press: Press::Up,
        ..ours(key, alt, action, lines, o)
    }
}

/// Имя нажатия в формате `hotkeys.cfg`: `Ctrl+`, `Shift+`, `Alt+`, потом сама
/// клавиша (порядок из файла — `Ctrl+Alt+A` :154, `Ctrl+Shift+Z` :200).
pub fn key_name(key: Key, m: Mods) -> String {
    let mut s = String::new();
    if m.ctrl {
        s.push_str("Ctrl+");
    }
    if m.shift {
        s.push_str("Shift+");
    }
    if m.alt {
        s.push_str("Alt+");
    }
    s.push_str(key.name());
    s
}
/// Разбор имени шортката на ТРЕБУЕМЫЕ модификаторы и саму клавишу — как
/// парсер движка (`FUN_005a261c`, `cossacks.c:261485`).
///
/// Движок идёт по строке слева направо: пока очередной токен — модификатор
/// (`Shift`/`Ctrl`/`Alt`, а также кнопки мыши) и за ним стоит `+`, бит уходит
/// в маску; первый не-модификатор становится КЛАВИШЕЙ и разбор кончается.
/// Поэтому порядок префиксов в файле не значим: `Ctrl+Alt+A` и `Alt+Ctrl+A` —
/// один и тот же шорткат. Мы держим только три клавиатурных модификатора:
/// кнопок мыши в `hotkeys.cfg` нет.
fn split_shortcut(name: &str) -> (Mods, &str) {
    let mut req = Mods::default();
    let mut rest = name;
    while let Some((head, tail)) = rest.split_once('+') {
        if tail.is_empty() {
            break;
        }
        match head {
            "Ctrl" => req.ctrl = true,
            "Shift" => req.shift = true,
            "Alt" => req.alt = true,
            _ => break,
        }
        rest = tail;
    }
    (req, rest)
}

/// Сличение нажатия с одним шорткатом — правило движка целиком.
///
/// Регистрация (`FUN_007701f0`, `cossacks.c:440492`) кладёт в шорткат три
/// вещи: клавишу, маску ТРЕБУЕМЫХ модификаторов (из самого имени шортката) и
/// маску ЗАПРЕЩЁННЫХ — `~required & filter`, где `filter` — четвёртый аргумент
/// `RegisterGUIShortcutIgnoreShift` (`cossacks.c:440542`). Сличение
/// (`FUN_007704c8`, `cossacks.c:440713`) поднимает шорткат, когда
/// клавиша нажата, `required` зажаты ВСЕ и из `forbidden` не зажат НИ ОДИН.
///
/// То есть четвёртый аргумент — не «что игнорировать», а «что учитывать»:
/// модификатор, попавший в фильтр и не требуемый шорткатом, ЗАПРЕЩАЕТ его.
/// Записи `hotkeys.cfg` регистрируются с `'Shift+Ctrl+Alt'`
/// (registershortcuts.inc:217), значит клавиатурные модификаторы у них должны
/// совпасть ТОЧНО: `Ctrl+S` — только `unit|stop`, голое `S` от `Ctrl+S` не
/// поднимается. Именно это и было измерено на живом оригинале
/// (`controls.md`, замер 2026-08-26: `Ctrl+I` призрака мельницы не даёт).
/// Стрелки камеры и клавиши-модификаторы регистрируются с ПУСТЫМ фильтром
/// (:9-17, 74-79) — у них запрещённых нет вовсе, поэтому `Ctrl+←` в релизе
/// камеру двигает, а `Ctrl+Shift` поднимает и `Shift`, и `Ctrl`.
fn shortcut_matches(name: &str, filter: Mods, key: Key, m: Mods) -> bool {
    shortcut_held(name, filter, &|k| k == key, m)
}

/// Тот же предикат движка, но по ТЕКУЩЕМУ состоянию клавиатуры, а не по
/// одному нажатию: `down` отвечает, зажата ли клавиша сейчас.
///
/// Так его и считает движок: `FUN_005a22a4` (`cossacks.c:261195`) читает
/// таблицу состояния клавиш по VK-коду шортката (`+4`), а маска модификаторов
/// берётся один раз на такт из `FUN_005a23ac` (`cossacks.c:261268`).
/// Уровень, а не фронт — на этом и держится ветка отпускания: шорткат
/// перестаёт быть зажатым не только когда отпустили клавишу, но и когда
/// перестали выполняться маски.
fn shortcut_held(name: &str, filter: Mods, down: &dyn Fn(Key) -> bool, m: Mods) -> bool {
    let (required, base) = split_shortcut(name);
    let Some(key) = Key::by_name(base) else {
        return false;
    };
    down(key) && m.contains(required) && !filter.without(required).intersects(m)
}

/// Пользовательское переопределение ОДНОЙ записи [`HOTKEYS_CFG`] — наш аналог
/// строки `hotkeys.cfg`, переписанной экраном настроек (§8.3 п.4,
/// `gTmpHotkeyArray[i,0..1]`). Пустая строка = клавиши нет
/// (`nohotkey<i>`, registershortcuts.inc:214-215).
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct Rebind {
    pub key: String,
    pub alt: String,
}

/// Все переопределения раскладки — часть `SettingsStore`
/// (improvements `settings-global-single-store`: у оригинала это отдельный
/// файл `hotkeys.cfg` в профиле игрока, у нас — поле общего хранилища).
/// Ключ карты — [`Entry::action`]. Запись отсутствует ⇒ используется
/// умолчание [`HOTKEYS_CFG`] (файл поставки). `BTreeMap`, а не `HashMap`:
/// детерминизм ядру тут не нужен (клиент), но стабильный порядок
/// сериализации избавляет от лишнего ron-диффа в git.
pub type Overrides = BTreeMap<String, Rebind>;

/// Текущий эффективный `Key`/`AlternativeKey` записи с учётом черновика
/// экрана — то же самое проходит `showsettings.inc:1245-1253` при первом
/// открытии подстраницы «Изменяемые» (грузит `gTmpHotkeyArray` из умолчания,
/// если ещё пусто).
pub fn effective_binding(entry: &Entry, overrides: &Overrides) -> (String, String) {
    match overrides.get(entry.action) {
        Some(r) => (r.key.clone(), r.alt.clone()),
        None => (entry.key.to_string(), entry.alt.to_string()),
    }
}

/// `%com%gol`/`%com%iro`/`%com%coa` — три записи файла, одна «шахта» экрана:
/// переназначение `gol` копируется в обе соседние (`hotkeysettings.inc:
/// 271-275, 300-304`). Ключи — полные [`Entry::action`] в порядке файла.
pub const MINE_SHAFT: [&str; 3] = ["build|%com%gol", "build|%com%iro", "build|%com%coa"];

/// Клавиши, запрещённые к переназначению БЕЗ модификаторов
/// (`hotkeysettings.inc:25-77`, `forbiddenkeys`, 54 записи оригинала —
/// `keysarraycount = 60` там же размер МАССИВА, не число записей: цикл
/// заполнения гоняет 6 пустых итераций сверх реальных 54, `profile-
/// settings.md:403`).
/// Транскрипция полная, хотя из 24 клавиш нашей раскладки ([`Key::ALL`]) в
/// список попадает только `P` (зашита под «открыть палитру», [`BUILTINS`],
/// `:182`) — остальные (стрелки, `NUM*`, цифры, `PGUP`…) у нас не
/// назначаемы вовсе ([`Key::by_name`] отдаёт `None`), но список не урезан:
/// урезка «по составу нашей раскладки» — это уже допущение, а не якорь.
const FORBIDDEN_KEYS: &[&str] = &[
    "LButton",
    "RButton",
    "MButton",
    "Left",
    "Right",
    "Up",
    "Down",
    "Space",
    "Return",
    "PrintScreen0",
    "PrintScreen1",
    "PrintScreen2",
    "F10",
    "Sub",
    "Add",
    "-",
    "=",
    "PGUP",
    "PGDN",
    "Del",
    "Home",
    "Shift",
    "ShiftUp",
    "Ctrl",
    "CtrlUp",
    "Alt",
    "AltUp",
    "0",
    "1",
    "2",
    "3",
    "4",
    "5",
    "6",
    "7",
    "8",
    "9",
    "Back",
    "F5",
    "F7",
    "NUM0",
    "NUM1",
    "NUM2",
    "NUM3",
    "NUM4",
    "NUM5",
    "NUM6",
    "NUM7",
    "NUM8",
    "NUM9",
    "P",
    "[",
    "]",
    "Escape",
];

/// Комбинации, запрещённые к переназначению (`hotkeysettings.inc:78-118`,
/// `forbiddencombokeys`, 54 записи — `keysarraycount = 60` там же тоже размер
/// массива, не число записей). Полная транскрипция теми же соображениями,
/// что у [`FORBIDDEN_KEYS`]; в нашей раскладке реально достижимы пять:
/// `Ctrl+Shift+P`, `Ctrl+S`, `Ctrl+W`, `Ctrl+F`, `Ctrl+T`.
const FORBIDDEN_COMBOS: &[&str] = &[
    "Alt+F4",
    "Ctrl+Shift+P",
    "Ctrl+PGUP",
    "Ctrl+PGDN",
    "Ctrl+Home",
    "Ctrl+S",
    "Ctrl+Tab",
    "Ctrl+0",
    "Ctrl+1",
    "Ctrl+2",
    "Ctrl+3",
    "Ctrl+4",
    "Ctrl+5",
    "Ctrl+6",
    "Ctrl+7",
    "Ctrl+8",
    "Ctrl+9",
    "Shift+0",
    "Shift+1",
    "Shift+2",
    "Shift+3",
    "Shift+4",
    "Shift+5",
    "Shift+6",
    "Shift+7",
    "Shift+8",
    "Shift+9",
    "Shift+Alt+0",
    "Shift+Alt+1",
    "Shift+Alt+2",
    "Shift+Alt+3",
    "Shift+Alt+4",
    "Shift+Alt+5",
    "Shift+Alt+6",
    "Shift+Alt+7",
    "Shift+Alt+8",
    "Shift+Alt+9",
    "Shift+Alt+Mul",
    "Alt+0",
    "Alt+1",
    "Alt+2",
    "Alt+3",
    "Alt+4",
    "Alt+5",
    "Alt+6",
    "Alt+7",
    "Alt+8",
    "Alt+9",
    "Alt+Mul",
    "Ctrl+W",
    "Ctrl+F",
    "Ctrl+Sub",
    "Ctrl+Add",
    "Ctrl+T",
];

/// `IsValidKey` (`hotkeysettings.inc:135-160`): пустая строка (снятие
/// привязки, из `Escape`) всегда валидна и сюда не заходит — гейт в
/// вызывающем ([`can_assign`]). Комбинация (есть `+`) сверяется с
/// [`FORBIDDEN_COMBOS`], одиночная клавиша — с [`FORBIDDEN_KEYS`]; отдельная
/// проверка `LButton`/`RButton`/`Escape` подстрокой (`:157-159`) у нас
/// избыточна — эти три имени никогда не выходят из [`key_name`].
fn is_valid_key(name: &str) -> bool {
    if name.contains('+') {
        !FORBIDDEN_COMBOS.contains(&name)
    } else {
        !FORBIDDEN_KEYS.contains(&name)
    }
}

/// Группа конфликта записи для `IsKeyAlreadySet` (`hotkeysettings.inc:
/// 173-219`) по префиксу её [`Entry::action`] — с КЕМ сверяется клавиша,
/// когда переназначают запись ИЗ этой группы.
fn conflict_peers(category: &str) -> &'static [&'static str] {
    match category {
        "build" => &["build", "interface", "select"],
        "unit" | "squad" => &["unit", "squad", "interface", "select"],
        "event" => &["event"],
        // "up" в файле поставки не встречается (0 записей), но правило
        // оригинала транскрибировано целиком, а не урезано по факту.
        "up" => &["interface", "select"],
        // "select"/"interface" сверяются со всеми, КРОМЕ "event".
        _ => &["build", "unit", "squad", "select", "interface"],
    }
}

/// `IsKeyAlreadySet` (`hotkeysettings.inc:162-223`): `name` уже сцеплен с
/// какой-то записью ГРУППЫ `edited_action` (по [`conflict_peers`]) — либо как
/// основная, либо как альтернативная клавиша. Пустая строка никогда не
/// конфликтует (`:165-166`).
///
/// Обходятся ВСЕ записи [`HOTKEYS_CFG`], а не только видимые в таблице
/// (`select|*`/`build|*`/… скрытых от пользователя нет, а `event|*` скрыты,
/// но участвуют в своей группе) — ровно как `gTmpHotkeyArray[0..
/// gc_settings_maxhotkeycount]` оригинала. Проверка включает и САМУ
/// редактируемую строку: назначить ей то же значение, что уже стоит, тоже
/// даёт «уже используется» — воспроизведено буквально, это квирк оригинала
/// (`:176-178` не пропускает `i = gint_gui_hotkeytoedit`), а не наша ошибка.
pub fn is_key_already_set(edited_action: &str, name: &str, overrides: &Overrides) -> bool {
    if name.is_empty() {
        return false;
    }
    let category = edited_action.split_once('|').map_or(edited_action, |x| x.0);
    let peers = conflict_peers(category);
    HOTKEYS_CFG.iter().any(|e| {
        let cat = e.action.split_once('|').map_or(e.action, |x| x.0);
        if !peers.contains(&cat) {
            return false;
        }
        let (key, alt) = effective_binding(e, overrides);
        key == name || alt == name
    })
}

/// Итог попытки переназначения (§8.3 п.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Assign {
    /// Клавиша принята (пустая строка = снятие привязки).
    Ok,
    /// Конфликт с другой записью той же группы (`hotkey.alreadyset`,
    /// `new.txt`) — экран должен показать модалку.
    Conflict,
    /// Заведомо недопустимая клавиша ([`is_valid_key`] лжёт): молчаливый
    /// игнор, как у оригинала (`hotkeysettings.inc:258-259` — просто `exit`,
    /// без модалки и без выхода из режима ожидания).
    Ignored,
}

/// `IsValidKey(resultkey) or bEscapeKey` → `IsKeyAlreadySet` (§8.3 п.3,
/// `hotkeysettings.inc:258-283`) одним вызовом.
pub fn try_assign(edited_action: &str, name: &str, overrides: &Overrides) -> Assign {
    if !name.is_empty() && !is_valid_key(name) {
        return Assign::Ignored;
    }
    if is_key_already_set(edited_action, name, overrides) {
        Assign::Conflict
    } else {
        Assign::Ok
    }
}

/// Записывает принятое [`Assign::Ok`] значение в черновик (`gTmpHotkeyArray
/// [i, 0|1] := resultkey`, `hotkeysettings.inc:264-269, 291-296`): `action` —
/// редактируемая запись, `alt` — основная клавиша или альтернативная, `name`
/// — новое значение (пустая строка = снятие). `%com%gol` копирует ТО ЖЕ ПОЛЕ
/// в `%com%iro`/`%com%coa` ([`MINE_SHAFT`]) — правым кликом (снятием) НЕ
/// копируется: `eventsettings.inc:904-922` чистит только кликнутую строку, у
/// оригинала это асимметрия, а не наша, воспроизведена буквально.
pub fn apply_assign(overrides: &mut Overrides, action: &str, alt: bool, name: String) {
    let mut set_one = |action: &str, name: String| {
        let entry = HOTKEYS_CFG.iter().find(|e| e.action == action);
        let rebind = overrides.entry(action.to_string()).or_insert_with(|| {
            let (key, alt_key) = entry
                .map(|e| (e.key.to_string(), e.alt.to_string()))
                .unwrap_or_default();
            Rebind { key, alt: alt_key }
        });
        if alt {
            rebind.alt = name;
        } else {
            rebind.key = name;
        }
    };
    set_one(action, name.clone());
    if action == MINE_SHAFT[0] {
        set_one(MINE_SHAFT[1], name.clone());
        set_one(MINE_SHAFT[2], name);
    }
}

/// Снятие привязки правым кликом (`eventsettings.inc:904-922`) — только
/// кликнутое поле, без копирования на `%com%gol`'s соседей (см.
/// [`apply_assign`]).
pub fn clear_binding(overrides: &mut Overrides, action: &str, alt: bool) {
    let entry = HOTKEYS_CFG.iter().find(|e| e.action == action);
    let rebind = overrides.entry(action.to_string()).or_insert_with(|| {
        let (key, alt_key) = entry
            .map(|e| (e.key.to_string(), e.alt.to_string()))
            .unwrap_or_default();
        Rebind { key, alt: alt_key }
    });
    if alt {
        rebind.alt.clear();
    } else {
        rebind.key.clear();
    }
}

/// ВСЁ, что поднимает это нажатие, в порядке ДВИЖКА (с хвоста файла) —
/// пустой список, если клавиши нет в раскладке или все её записи у нас долг
/// ([`MISSING`]).
///
/// Список, а не одна ветка: у оригинала каждая запись `hotkeys.cfg` — это
/// ОТДЕЛЬНЫЙ шорткат с тем же именем клавиши (registershortcuts.inc:187-221),
/// и на нажатие поднимаются ВСЕ, каждая со своим условием внутри `OnShortcut`.
/// Так `S` — это и `build|%nat%sta` (нужна сетка построек крестьянина, :24), и
/// `unit|standground` (нужна кнопка панели, :89), и `event|…|bsettings`
/// (нужно открытое меню, :219): гасит лишнее гейт ветки, а не выбор одной
/// записи из трёх.
///
/// **Порядок — движковый, с хвоста списка.** Регистрация идёт по файлу сверху
/// вниз (`registershortcuts.inc:194`, `for i:=0 to count-1`) и добавляет
/// шорткат в КОНЕЦ списка (`FUN_0089dd90`, `cossacks.c:610077`), а сличение
/// обходит список с хвоста (`FUN_007704c8`, `cossacks.c:440707-440709`:
/// `iVar4 = count-1 … while (iVar4 != -1)`) — то есть последняя запись файла
/// обрабатывается первой. Раньше эта функция отдавала записи в порядке файла,
/// а [`Shortcuts::tick`] — в обратном: два пути одного модуля расходились.
/// Сведены на один обход [`registered`] (кирпич N-C82); наблюдаемой разницы у
/// трёх веток одной буквы (`build` / `unit`+`squad` / `event`) не найдено —
/// их гейты одновременно не открыты, — но расходиться им нельзя.
///
/// Модификаторы — ЧАСТЬ клавиши, и это не допущение: правило сличения движка
/// разобрано в [`shortcut_matches`], фильтр записей файла — `'Shift+Ctrl+Alt'`
/// (registershortcuts.inc:217), то есть совпадение точное. Зашитые шорткаты
/// ([`BUILTINS`]) идут тем же обходом, каждый со своим фильтром.
pub fn actions(key: Key, m: Mods) -> Vec<Action> {
    actions_impl(key, m, None)
}

/// То же самое, но с учётом переназначений экрана настроек (N-C20d): игровой
/// такт ([`crate::input::shortcuts`]) должен слышать перевязанную клавишу, а
/// не умолчание поставки — ровно как оригинал после `RegisterShortcuts`
/// (`eventsettings.inc:726-729`, «Принять» перечитывает раскладку).
pub fn actions_with_overrides(key: Key, m: Mods, overrides: &Overrides) -> Vec<Action> {
    actions_impl(key, m, Some(overrides))
}

fn actions_impl(key: Key, m: Mods, overrides: Option<&Overrides>) -> Vec<Action> {
    registered(overrides)
        .rev()
        .filter(|r| shortcut_matches(&r.name, r.filter, key, m))
        .filter_map(|r| r.ours)
        .collect()
}

/// Тип нажатия, на котором действие срабатывает: `spiDown` (умолчание),
/// `spiRepeat` или `spiUp` (`registershortcuts.inc:204-213`). Нужен ветке
/// главного меню — её семь записей идут на ОТПУСКАНИИ клавиши.
pub fn press_of(a: Action) -> Press {
    registered(None)
        .find(|r| r.ours == Some(a))
        .map(|r| r.press)
        .unwrap_or(Press::Down)
}

/// Состояние сличения шорткатов между кадрами — байт `+0x20` записи движка
/// (`FUN_007701f0`, `cossacks.c:440492`; выставляется в `FUN_007704c8`).
///
/// Нужно ровно затем, зачем оно есть у движка: `spiUp` срабатывает не на
/// отпускании клавиши, а на ПАДАЮЩЕМ ФРОНТЕ сличения, а сличение включает и
/// маски модификаторов ([`shortcut_held`]).
#[derive(Debug, Clone)]
pub struct Shortcuts {
    /// По ШОРТКАТУ (а не по записи): был ли он сличён на прошлом такте.
    /// Индекс — как в [`registered`].
    held: [bool; REGISTERED],
    /// После Ctrl+Z отпускание Ctrl раньше Z не должно сужать выбор до кадра.
    /// Храним базовые клавиши с учётом переназначений и альтернатив.
    map_selection_keys: Vec<Key>,
}

/// Дополнительная клавиша клиента для повтора. В hotkeys.cfg:208-242
/// отдельной записи нет. Назначения из файла имеют приоритет.
pub const REPLAY_SHORTCUT: &str = "Shift+P";
const REGISTERED: usize = BUILTINS.len() + HOTKEYS_CFG.len() * 2 + 1;

impl Default for Shortcuts {
    fn default() -> Self {
        Shortcuts {
            held: [false; REGISTERED],
            map_selection_keys: Vec::new(),
        }
    }
}

impl Shortcuts {
    /// Для таймера камеры нужен уровень уже сличённой записи, не физической клавиши.
    pub fn builtin_held(&self, action: Action) -> bool {
        BUILTINS
            .iter()
            .enumerate()
            .any(|(i, b)| b.ours == action && self.held[i])
    }

    /// Один такт сличения таблицы — обе ветки `FUN_007704c8`
    /// (`cossacks.c:440696-440747`) в их порядке; возвращает всё, что
    /// сработало.
    ///
    /// Ветка ОТПУСКАНИЯ идёт ПЕРВОЙ (`:440707-440724`) и берёт записи, у
    /// которых предикат сличения ЛОЖЕН (`:440712-440713` — дословное
    /// отрицание предиката ветки нажатия с `:440732-440733`):
    ///
    /// ```text
    /// if (!key_down(key) || required != (required & cur) || (forbidden & cur) != 0) {
    ///     if (state != 0 && presstype == spiUp) fire();   // :440714-440720
    ///     state = 0;
    /// }
    /// ```
    ///
    /// Отсюда суть кирпича N-C79: шорткат «отпускается» и когда клавишу не
    /// отпускали, а просто нажали ЗАПРЕЩЁННЫЙ модификатор — предикат перестал
    /// выполняться. Записи `hotkeys.cfg` регистрируются с фильтром
    /// `'Shift+Ctrl+Alt'` (registershortcuts.inc:217), поэтому у голой `S`
    /// запрещены все три: зажал `S`, нажал `Ctrl` — и «Настройки» открылись,
    /// не дожидаясь отпускания.
    ///
    /// Ветка НАЖАТИЯ (`:440727-440747`) — зеркальная: на восходящем фронте
    /// сличения срабатывает всё, что НЕ `spiUp` (`presstype != 2`), и в любом
    /// случае ставит `state = 1`.
    ///
    /// `presstype` — индекс в таблице строк движка `spiNone`, `spiDown`,
    /// `spiUp`, `spiRepeat` (`FUN_0076b750`, `cossacks.c:438201`; сами строки
    /// лежат подряд с `0x0076b714`), то есть `spiUp` = 2, `spiRepeat` = 3 —
    /// отсюда и сравнения `!= ''` / `== ''` в корпусе.
    ///
    /// Обе ветки живые: сюда сведена ВСЯ игровая раскладка (кирпич N-C82), а
    /// не только семь пунктов меню. Наблюдаемое следствие ветки нажатия —
    /// ПОВТОРНОЕ срабатывание без повторного нажатия клавиши: зажал `S`
    /// (ушла стойка), нажал `Ctrl` (сличение голой `S` порвалось, ушёл
    /// `unit|stop`), отпустил `Ctrl` — сличение голой `S` поднялось заново, и
    /// стойка уходит ВТОРОЙ раз. Фронт здесь у СЛИЧЕНИЯ, а не у клавиши.
    ///
    /// Автоповтор `spiRepeat` не перенесён потому, что его нет и в игре:
    /// таймер `param_1 + 0x294` ветка нажатия ЗАПИСЫВАЕТ (`:440736`, `:440760`
    /// — `= *(float *)(param_1 + 0x288) * 10.0`), но во всём корпусе
    /// `cossacks.exe` его никто не читает (45 упоминаний `0x294`, все прочие —
    /// чужие объекты). Значит запись `Repeat = True` наблюдается ровно как
    /// `spiDown`: одно срабатывание на восходящий фронт сличения. От
    /// [`Press::Down`] запись [`Press::Repeat`] отличается двумя вещами, обе
    /// вне машинки, в сборке события `FUN_0076d678` (`:439253-439263`):
    /// строкой поля `Press` и тем, что ДВОЙНОЕ нажатие ведётся только для
    /// `spiDown` — `FUN_00770690` зовётся на `:439254` под условием
    /// `presstype == 1` (`:439253`), а `spiRepeat` идёт мимо него.
    ///
    /// Гейт ветки нажатия — `typing`, у движка `FUN_00867f24()->[0x170] & 2`
    /// (`:440725-440726`): `FUN_00867f24` отдаёт элемент GUI с фокусом
    /// (`DAT_00905280`, `cossacks.c:578198`), а бит 2 его флагов — «принимает
    /// клавиатуру»: по нему `FUN_0086a04c` (`:579703`) отдаёт нажатия
    /// элементу, то есть это фокус на поле ввода. При поднятом флаге движок
    /// вместо ветки нажатия уходит в ТРЕТЬЮ (`:440750-440772`) — дословную
    /// копию с добавленным условием `+0x21 != 0` ВО ВНЕШНЕМ предикате
    /// (`:440754`). `+0x21` — четвёртый параметр `FUN_007701f0`
    /// (`:440535`), первый скриптовый аргумент `RegisterGUIShortcutIgnoreShift`,
    /// и он `False` у всех регистраций (`registershortcuts.inc:9-182`,
    /// `:187-221`): третья ветка не стреляет никогда и состояния не поднимает.
    /// Наблюдаемое правило одно: пока курсор ввода стоит в поле, ветка
    /// нажатия молчит целиком, ветка отпускания живёт — она стоит ДО гейта
    /// (кирпич N-C84).
    pub fn tick(&mut self, down: &dyn Fn(Key) -> bool, m: Mods, typing: bool) -> Vec<Action> {
        self.tick_impl(down, m, typing, None)
    }

    /// То же самое, но раскладка сначала проходит через переназначения экрана
    /// настроек (N-C20d) — единственная точка входа игрового такта
    /// ([`crate::input::shortcuts`]) в override-осведомлённую машинку.
    pub fn tick_with_overrides(
        &mut self,
        down: &dyn Fn(Key) -> bool,
        m: Mods,
        typing: bool,
        overrides: &Overrides,
    ) -> Vec<Action> {
        self.tick_impl(down, m, typing, Some(overrides))
    }

    fn tick_impl(
        &mut self,
        down: &dyn Fn(Key) -> bool,
        m: Mods,
        typing: bool,
        overrides: Option<&Overrides>,
    ) -> Vec<Action> {
        let mut fired = Vec::new();
        self.map_selection_keys.retain(|&key| down(key));
        // Ветка ОТПУСКАНИЯ (`:440707-440724`) — целиком, и только потом
        // ветка нажатия (`:440727-440747`): это два ОТДЕЛЬНЫХ обхода списка,
        // а не две половины одного, и на общей букве порядок виден.
        for r in registered(overrides).rev() {
            if shortcut_held(&r.name, r.filter, down, m) {
                continue;
            }
            // `:440714` — `if (state == 0 || presstype != spiUp)`, то есть
            // сработать может только `spiUp` и только с поднятого состояния.
            if self.held[r.index] && r.press == Press::Up {
                fired.extend(r.ours);
            }
            self.held[r.index] = false;
        }
        // `:440725-440726` — при фокусе на поле ввода ветки нажатия нет.
        if typing {
            return fired;
        }
        for r in registered(overrides).rev() {
            if !shortcut_held(&r.name, r.filter, down, m) {
                continue;
            }
            // `:440734` — зеркало: `state == 0 && presstype != spiUp`.
            if !self.held[r.index] && r.press != Press::Up && !self.repeats_map_selection(&r) {
                fired.extend(r.ours);
            }
            self.held[r.index] = true;
        }
        fired
    }

    fn repeats_map_selection(&mut self, r: &Registered) -> bool {
        let Some(Action::SelectSameType { all_map, .. }) = r.ours else {
            return false;
        };
        let Some(key) = Key::by_name(split_shortcut(&r.name).1) else {
            return false;
        };
        if self.map_selection_keys.contains(&key) {
            return true;
        }
        if all_map {
            self.map_selection_keys.push(key);
        }
        false
    }
}

/// Шорткаты в порядке регистрации — обход `rev()` даёт порядок ДВИЖКА
/// (`:440707-440709`, `iVar4 = count-1 … while (iVar4 != -1)`; регистрация
/// кладёт шорткат в конец списка, `FUN_0089dd90`, `cossacks.c:610077`).
///
/// Сначала зашитые ([`BUILTINS`], `registershortcuts.inc:9-182`), потом файл
/// (`:187-221`) — в этом порядке их регистрирует `RegisterShortcuts`.
///
/// У записи с `AlternativeKey` шортката ДВА —
/// оригинал регистрирует альтернативу отдельным шорткатом `<Action>|alt`
/// (registershortcuts.inc:218-219), со своим состоянием нажатия. Индекс
/// шортката — `BUILTINS.len() + 2 * номер записи`, плюс 1 для
/// `AlternativeKey`.
///
/// `overrides` — переназначения экрана настроек (N-C20d, `Some` только у
/// [`actions_with_overrides`]/[`Shortcuts::tick_with_overrides`]): запись
/// файла с найденным [`Rebind`] сличается по ПЕРЕВЯЗАННОМУ имени, а не по
/// умолчанию поставки — [`BUILTINS`] переназначению не подлежат вовсе (их нет
/// в `hotkeys.cfg`, экран их не показывает).
fn registered(overrides: Option<&Overrides>) -> impl DoubleEndedIterator<Item = Registered> + '_ {
    let builtins = BUILTINS.iter().enumerate().map(|(i, b)| Registered {
        index: i,
        name: Cow::Borrowed(b.binding()),
        filter: b.filter,
        press: b.press,
        ours: Some(b.ours),
    });
    let file = HOTKEYS_CFG.iter().enumerate().flat_map(move |(i, e)| {
        let bind = overrides.and_then(|o| o.get(e.action));
        let key: Cow<'static, str> = match bind {
            Some(r) => Cow::Owned(r.key.clone()),
            None => Cow::Borrowed(e.key),
        };
        let alt: Cow<'static, str> = match bind {
            Some(r) => Cow::Owned(r.alt.clone()),
            None => Cow::Borrowed(e.alt),
        };
        let base = BUILTINS.len() + 2 * i;
        [
            Registered {
                index: base,
                name: key,
                filter: Mods::ALL,
                press: e.press,
                ours: e.ours,
            },
            Registered {
                index: base + 1,
                name: alt,
                filter: Mods::ALL,
                press: e.press,
                ours: e.ours,
            },
        ]
    });
    let replay = Registered {
        index: REGISTERED - 1,
        name: Cow::Borrowed(REPLAY_SHORTCUT),
        filter: Mods::ALL,
        press: Press::Up,
        ours: Some(Action::MainMenu(MenuItem::LoadReplay)),
    };
    builtins.chain([replay]).chain(file)
}

/// Один шорткат списка движка (`FUN_007701f0`, `cossacks.c:440492`): имя с
/// требуемыми модификаторами, фильтр, тип нажатия и наша ветка.
///
/// `name` — `Cow`, а не `&'static str`: без переназначений (`overrides =
/// None`) это всегда заимствование статики [`HOTKEYS_CFG`]/[`BUILTINS`] и
/// нулевая аллокация, а с переназначением — собственная строка [`Rebind`].
#[derive(Debug, Clone)]
struct Registered {
    /// Место в списке движка — индекс байта состояния в [`Shortcuts`].
    index: usize,
    name: Cow<'static, str>,
    filter: Mods,
    press: Press,
    ours: Option<Action>,
}

/// Маска записи `build|…` → sid постройки для нации `country`
/// (`_country_GetUnitSIDBySIDMask`, country.script:152-206).
///
/// `%nat%` — просто sid нации плюс три буквы записи (`:158-159`). `%com%` —
/// ОБЩИЙ вариант постройки: по умолчанию `eur`, и таблица исключений на
/// `:166-202`. Шахты (`gol`, `iro`, `coa`) исключений не имеют вовсе — их
/// строка в оригинале закомментирована (`:201`), то есть всегда `eur`; тип
/// шахты решает не клавиша, а залежь под курсором при постановке
/// (`_unit_FindMinePositionAndType`, onmousedown.inc:211-235).
pub fn build_sid(mask: &str, country: &str) -> String {
    let Some(tail) = mask.get(mask.len().saturating_sub(3)..) else {
        return String::new();
    };
    if mask.starts_with("%nat%") {
        return format!("{country}{tail}");
    }
    if !mask.starts_with("%com%") {
        return tail.to_string();
    }
    // country.script:166-202, порядок веток файла.
    let prefix = match (tail, country) {
        ("por", "ukr") => "ukr",
        ("por", "rus") => "rus",
        ("por", "tur" | "alg") => "tur",
        ("por", "por") => "por",
        ("mil" | "tow" | "swa", "rus" | "ukr") => "rus",
        ("mil" | "tow" | "swa", "tur" | "alg") => "tur",
        ("wwa", _) => "ukr",
        ("sto", "tur" | "alg") => "tur",
        ("sto", "rus" | "ukr") => "rus",
        ("sto", "spa" | "por") => "spa",
        ("mar", "rus" | "ukr") => "rus",
        ("mar", "tur" | "alg") => "tur",
        ("mar", "spa" | "por") => "spa",
        _ => "eur",
    };
    format!("{prefix}{tail}")
}

/// Состав выделения глазами `ShowUnitControl` (`showunitcontrol.inc:200-510`).
///
/// Считается по ВЫДЕЛЕНИЮ, а не по панели: панель у нас перерисовывается своим
/// путём, а хоткею нужен ровно тот же ответ, что и ей.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SelectionInfo {
    /// Живых юнитов в выделении.
    pub total: usize,
    /// `bcansearchvictim` — есть юнит с включённым стволом
    /// (`weapon[0].enabled or weapon[1].enabled`, showunitcontrol.inc:332, 493).
    pub armed: bool,
    /// Выделенных ОТРЯДОВ (`TSquad.fSelected`).
    pub squads: usize,
    /// Выделенных юнитов ВНЕ отрядов (`gSelectedObjects`).
    pub singles: usize,
    /// Различных классов среди одиночек (`cid`/`id` оригинала).
    pub types: usize,
    /// `bguard` — кто-то из выделенных охраняет (`gc_obj_order_type_guard`,
    /// showunitcontrol.inc:410-411). С кирпича N-K19 это ПРИКАЗ
    /// ([`UnitView::guarding`], `sim::Order::Guard`), как в оригинале;
    /// прежняя стойка [`sim::Stance::Guard`] засчитывается тоже — её всё ещё
    /// умеет выставить `Command::SetStance` (кнопка панели, когда появится),
    /// и охрана не должна оказаться неснимаемой.
    pub guard: bool,
    /// `shipscount` — выделенных ВОДНЫХ отрядов (showunitcontrol.inc:215).
    pub ships: usize,
    pub can_unload: bool,
    /// `bbuildingexists` — в выделении есть здание; тогда блока кнопок
    /// управления войсками нет вовсе (`if (not bbuildingexists)`, :1409).
    pub building: bool,
    /// `bstandground` — кто-то из выделенных стои́т на месте
    /// (`showunitcontrol.inc:328`, `:489`). Рамка «нажато» кнопки
    /// `unit|standground` (`:1475`).
    pub stand_ground: bool,
    /// `bnostandground` — кто-то из выделенных НЕ стои́т на месте (`:329`,
    /// `:490`): флаги не взаимоисключающи, у смешанного выделения горят оба.
    pub no_stand_ground: bool,
    /// `bsearchvictim` — кто-то сам ищет цель (`:330`, `:491`); рамка
    /// `unit|enableattack` (`:1494`).
    pub search_victim: bool,
    /// `bnosearchvictim` — кто-то цель НЕ ищет (`:331`, `:492`); рамка
    /// `unit|disableattack` (`:1495`).
    pub no_search_victim: bool,
}

impl SelectionInfo {
    /// `bsquadexists` (showunitcontrol.inc:323).
    pub fn squad_exists(&self) -> bool {
        self.squads > 0
    }

    /// `bmorethenonetype` — «в выделении больше одного вида».
    ///
    /// Складывается из трёх правил оригинала: два разных типа среди одиночек
    /// (`:388-389`), два выделенных отряда (у них всегда разный `squad`,
    /// `:325-326`) и любой одиночка вместе с любым отрядом (`or (bsquadexists)`
    /// в том же условии `:388`).
    pub fn more_than_one_type(&self) -> bool {
        self.squads > 1 || (self.squads > 0 && self.singles > 0) || self.types > 1
    }
}

/// Разбор выделения: `armed_class` отвечает, есть ли у класса включённый ствол.
pub fn selection_info(
    sel: &[UnitId],
    units: &[UnitView],
    building: bool,
    armed_class: impl Fn(u16) -> bool,
) -> SelectionInfo {
    let mut info = SelectionInfo {
        building,
        ..Default::default()
    };
    let mut squads: Vec<u16> = Vec::new();
    let mut types: Vec<u16> = Vec::new();
    for id in sel {
        let Some(u) = units.get(id.index as usize) else {
            continue;
        };
        if !u.alive || u.id != *id {
            continue;
        }
        info.total += 1;
        if u.naval.is_water() {
            info.ships += 1;
            info.can_unload |= u.naval.can_unload();
        }
        if armed_class(u.class) {
            info.armed = true;
        }
        if u.guarding || matches!(u.stance, sim::Stance::Guard) {
            info.guard = true;
        }
        // Четыре флага состояния — «есть хоть один такой» по всему выделению
        // (`showunitcontrol.inc:328-331` для отрядов, `:489-492` для
        // одиночек). Пар «стоит/не стоит» и «ищет/не ищет» оригинал НЕ
        // считает взаимоисключающими: у смешанного выделения обе рамки горят
        // разом, и это не ошибка переноса.
        if u.stand_ground {
            info.stand_ground = true;
        } else {
            info.no_stand_ground = true;
        }
        if u.search_enemy {
            info.search_victim = true;
        } else {
            info.no_search_victim = true;
        }
        match u.squad {
            Some(s) => {
                if !squads.contains(&s) {
                    squads.push(s);
                }
            }
            None => {
                info.singles += 1;
                if !types.contains(&u.class) {
                    types.push(u.class);
                }
            }
        }
    }
    info.squads = squads.len();
    info.types = types.len();
    info
}

/// Видимые кнопки панели управления войсками — тот самый гейт, который
/// проверяют ветки `unit` и `squad` обработчика (`onshortcut.inc:349-350,
/// 367-370, 410-412`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Buttons {
    pub standground: bool,
    pub nostandground: bool,
    pub attack: bool,
    pub enableattack: bool,
    pub disableattack: bool,
    pub guard: bool,
    pub cancelguard: bool,
    pub squadfill: bool,
    pub squaddisband: bool,
    pub squadrank: bool,
}

/// Видимые слоты строя у отряда и офицера (`showunitcontrol.inc:1547-1549,1600`).
/// Один список для создания кнопок и обработки J/K/L (`onshortcut.inc:410-412`).
pub fn form_kinds(branch: Branch) -> &'static [FormationKind] {
    use FormationKind::{Kare, Line, Square};
    match branch {
        Branch::Artillery => &[Line],
        _ => &[Line, Square, Kare],
    }
}

impl Buttons {
    pub fn formation_visible(&self, kind: FormationKind, branch: Branch) -> bool {
        self.squadrank && form_kinds(branch).contains(&kind)
    }
}

/// Видимость кнопок по составу выделения — построчный перенос
/// `showunitcontrol.inc:1413-1421` и `:1547-1549`.
///
/// Весь блок стоит под `if (not bbuildingexists)` и `bshowcontrol` (`:1409,
/// 1411`): выделено здание или не выделено ничего — кнопок нет, и ни один
/// `unit|*`/`squad|*` хоткей не работает.
///
/// `officer` — `bofficerexists`: в выделении есть офицер, вокруг которого
/// можно собрать строй (у нас это запись `entry`
/// [`crate::logic::orders::officer_panel`], см. её `bofficerexists`).
pub fn buttons(info: &SelectionInfo, officer: bool) -> Buttons {
    if info.building || info.total == 0 {
        return Buttons::default();
    }
    let more = info.more_than_one_type();
    let squad = info.squad_exists();
    let form = form_buttons(squad, officer, more);
    Buttons {
        // :1413-1417 — пять кнопок висят на одном флаге «есть чем стрелять».
        standground: info.armed,
        nostandground: info.armed,
        attack: info.armed,
        enableattack: info.armed,
        disableattack: info.armed,
        // :1418-1419 — охрана только для однородного выделения без отрядов и
        // без кораблей, и две кнопки взаимоисключающи по состоянию `bguard`.
        guard: !squad && !more && !info.guard && info.ships == 0,
        cancelguard: !squad && !more && info.guard,
        // :1420-1421.
        squadfill: squad && !more,
        squaddisband: squad && !more,
        // :1547-1549. Ограничение по роду войск учитывает formation_visible.
        squadrank: form,
    }
}

/// `bsquadrank/column/square` — гейт кнопок строя и хоткеев `J`/`K`/`L`
/// (`showunitcontrol.inc:1547-1549`, `:1596`, `:1602-1603`;
/// `onshortcut.inc:410-412`).
///
/// ДОСЛОВНО: `(bsquadexists or bOfficer) and (not bmorethenonetype)`.
/// Множитель однородности вернул кирпич N-C48 вместе с моделью оригинала:
/// состав отряда набирается РАДИУСОМ в мире (`showunitcontrol.inc:514`,
/// `writesquadnew.inc:42-43`), а в выделении при этом стои́т ОДИН офицер —
/// условие выполняется само собой. Пока состав приходил из выделения
/// («офицер + барабанщик + рота» — три разных вида, `bmorethenonetype`
/// всегда), множитель приходилось снимать: снятое отступление
/// `improvements.ron` `squad-search-radius-24` (кирпич N-C66).
///
/// `officer` — `bofficerexists`, и он уже несёт свою половину `:504`: поиск
/// офицера у оригинала лежит под тем же `not bmorethenonetype`, поэтому у
/// смешанного выделения он ложен и без множителя
/// ([`crate::logic::orders::officer_panel`] зовётся только при одном виде).
fn form_buttons(squad: bool, officer: bool, more: bool) -> bool {
    (squad || officer) && !more
}

/// `UnitsListCanAttackPoint(plInd, gSelectedObjects)` — гейт ВХОДА в режим
/// обстрела точки (`onshortcut.inc:316-322`).
///
/// Тела у функции в скриптах нет (она движковая — честный список
/// `docs/spec/revision-lib-vs-sim.md` §13 п. 2), но из единственного места
/// вызова оно выводится однозначно: приказ по точке получают ТОЛЬКО объекты с
/// `objprop.bartprepare` (`_player_OrderUnitsToAttackPoint`,
/// player.script:2456), значит «можно» = «в списке есть хоть один такой».
/// Отказ молчит: ни звука, ни сообщения — режим просто не взводится
/// (`onshortcut.inc:317`).
///
/// Список — именно `gSelectedObjects`, а туда попадают только юниты ВНЕ
/// отрядов (`if TObj(pObj).squad < 0 then gSelectedObjects.Add(goHnd)`,
/// control.script:453-454, 468-469). Поэтому выделенная одна лишь
/// артиллерийская БАТАРЕЯ (все в отряде) режим не взводит — при том что клик
/// в уже взведённом режиме приказ ей всё же выдаёт, поимённым списком отряда
/// (`onmousedown.inc:428`). Это квирк оригинала, а не наша экономия: он
/// повторён буквально.
///
/// `artillery_class` отвечает, есть ли у класса `bartprepare`
/// (`sim::UnitClass::bartprepare`, class.rs:262).
pub fn can_attack_point(
    sel: &[UnitId],
    units: &[UnitView],
    artillery_class: impl Fn(u16) -> bool,
) -> bool {
    sel.iter().any(|id| {
        units.get(id.index as usize).is_some_and(|u| {
            u.alive && u.id == *id && u.squad.is_none() && artillery_class(u.class)
        })
    })
}

/// Та же проверка по ПОСТРОЙКАМ выделения (кирпич N-C110).
///
/// `UnitsListCanAttackPoint` перебирает `gSelectedObjects`
/// (`onshortcut.inc:100-109`), а туда попадают и здания
/// (`onselection.inc:162-169`); отдельного гейта «не здание» у функции нет —
/// единственное условие всё то же `objprop.bartprepare` (`:104`). Поэтому
/// выделенная БАШНЯ режим `R` взводит, и приказ по клику получает
/// (`_player_OrderUnitsToAttackPoint(myPlHnd, gSelectedObjects, x, z, …)`,
/// `onmousedown.inc:417`; гейт `bartprepare` — `player.script:2456`).
///
/// Квирка «только вне отряда» здесь нет: у построек отрядов не бывает.
pub fn can_attack_point_buildings(
    sel: &[sim::BuildingId],
    buildings: &[crate::logic::BuildingView],
    artillery_class: impl Fn(u16) -> bool,
) -> bool {
    sel.iter().any(|id| {
        buildings
            .get(id.index as usize)
            .is_some_and(|b| b.alive && b.id == *id && artillery_class(b.class))
    })
}

/// Что делает нажатие `G` (`onshortcut.inc:349-365`).
///
/// Обе записи клавиши ведут в одну ветку, и она перебирает `gSelectedObjects`
/// (`:353`): у НЕ охраняющих взводится режим курсора
/// (`gbool_gui_guardmode := True`, :356-359), охраняющим чистятся приказы
/// (`_unit_ClearOrders`, :362). Гейт — видимая кнопка: `unit|guard` требует
/// `bguard`, `unit|cancelguard` — `bcancelguard` (:349-350).
///
/// Список ветки — ОДИНОЧКИ: члены сухопутного отряда в `gSelectedObjects` не
/// попадают вовсе, а флагман водного попадает лишь на время работы панели и до
/// `OnShortcut` не доживает (разбор с якорями — комментарий фильтра внутри
/// [`guard_press`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuardPress {
    /// Взвести режим охраны (курсор `crGuard`/`crNotGuard`, приказ по клику).
    pub enter_mode: bool,
    /// Кому снять охрану.
    pub clear: Vec<UnitId>,
}

/// `None` — обе кнопки скрыты, клавиша не делает НИЧЕГО (у нас до этого пакета
/// делала: тумблер работал на любом выделении).
pub fn guard_press(sel: &[UnitId], units: &[UnitView], b: &Buttons) -> Option<GuardPress> {
    if !b.guard && !b.cancelguard {
        return None;
    }
    let mut out = GuardPress::default();
    for id in sel {
        let Some(u) = units.get(id.index as usize) else {
            continue;
        };
        if !u.alive || u.id != *id {
            continue;
        }
        // Ветка перебирает `gSelectedObjects` (`onshortcut.inc:353`), а туда
        // члены СУХОПУТНОГО отряда не попадают: юнита с `squad >= 0` уводит в
        // отрядную ветку `onselection.inc:64`, а `gSelectedObjects.Add`
        // стои́т во взаимоисключающей ветке одиночки (`else` — `:121`, сам
        // `Add` — `:135`); тот же фильтр `if TObj(pObj).squad < 0` — в
        // `control.script:453-454` и `:468-469`. Значит отрядному ни режим
        // курсора не взводится, ни `_unit_ClearOrders` (`:362`) не достаётся.
        //
        // Кирпич N-C113: у нас `clear` уходит в `Command::Stop`, а он по
        // отряду — вовсе не «голый ClearOrders»: считает центр масс и
        // средний фронт, зовёт `squad_form_up` и пересобирает `arGrid`
        // (`sim::world::issue::stop_units`, `player.script:573-584`). До
        // ядра это не доезжало только потому, что при выделенном отряде обе
        // кнопки скрыты (`bsquadexists`, `showunitcontrol.inc:1418-1419`);
        // фильтр ставит на пути САМОЙ ветки то же условие, что у оригинала,
        // и не оставляет гейт кнопок единственной защитой.
        if u.squad.is_some() {
            continue;
        }
        if u.guarding || matches!(u.stance, sim::Stance::Guard) {
            out.clear.push(*id);
        } else {
            out.enter_mode = true;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(index: u32, class: u16, squad: Option<u16>, stance: sim::Stance) -> UnitView {
        UnitView {
            naval: Default::default(),
            facing: (0.0, -1.0),
            id: UnitId {
                index,
                generation: 0,
            },
            alive: true,
            owner: 0,
            class,
            squad,
            stand_ground: false,
            search_enemy: true,
            x: 0.0,
            y: 0.0,
            radius: 0.2,
            pick_box: crate::logic::pick::HitBox::UNIT,
            hp_frac: 1.0,
            ranged: false,
            cooldown: 0,
            strike_seq: 0,
            attack_state: None,
            clip_ticks: 0,
            clip_after_strike: false,
            prev_weapon_tag: None,
            weapon_ready: false,
            hidden: false,
            birth: false,
            stance,
            guarding: matches!(stance, sim::Stance::Guard),
            direct_attack: false,
            walking: false,
            carry: sim::Carry::NONE,
            weapon_slot: 0,
            work: crate::logic::WorkKind::None,
            work_beat: 0,
            work_face: None,
            idle: false,
        }
    }

    fn id(index: u32) -> UnitId {
        UnitId {
            index,
            generation: 0,
        }
    }

    /// Таблица — снимок файла игры: 55 записей `Action` при лимите 64
    /// (`gc_settings_maxhotkeycount`, dmscript.global:1666), и ни одна строка
    /// не потеряна.
    #[test]
    fn layout_is_the_whole_file() {
        assert_eq!(HOTKEYS_CFG.len(), 55, "записей Action в hotkeys.cfg");
        // Две записи без клавиши (`nohotkey<i>`): деревянная и каменная стена,
        // плюс `squad|disband` — итого три.
        assert_eq!(
            HOTKEYS_CFG.iter().filter(|e| e.key.is_empty()).count(),
            3,
            "действия без клавиши"
        );
        // Альтернативных клавиш в файле две: Ctrl+Shift+A и `.
        assert_eq!(HOTKEYS_CFG.iter().filter(|e| !e.alt.is_empty()).count(), 2);

        // Тип нажатия (`registershortcuts.inc:204-213`). ЗАМЕР по файлу:
        // `grep -c 'Repeat = True'` = 9, `grep -c 'Up = True'` = 7. Repeat
        // стоит у девяти выборок `select|*` — но НЕ у `idlepeasants` (:174-178)
        // и `idlemines` (:184-187): у них повтор сломал бы «двойное нажатие
        // ведёт камеру» (onshortcut.inc:533-536). Up — у всех семи записей
        // главного меню.
        let rep = HOTKEYS_CFG
            .iter()
            .filter(|e| e.press == Press::Repeat)
            .count();
        let up = HOTKEYS_CFG.iter().filter(|e| e.press == Press::Up).count();
        assert_eq!(rep, 9, "записей с Repeat = True");
        assert_eq!(up, 7, "записей с Up = True");
        assert!(
            HOTKEYS_CFG
                .iter()
                .filter(|e| e.press == Press::Repeat)
                .all(|e| e.action.starts_with("select|")),
            "Repeat стоит только у выборок"
        );
        assert!(
            HOTKEYS_CFG
                .iter()
                .filter(|e| e.press == Press::Up)
                .all(|e| e.action.starts_with("event|")),
            "Up — только у кнопок экрана"
        );

        // Покрытие: сколько записей клиент исполняет. Число зафиксировано
        // намеренно — оно и есть отчёт «сделано/долг», и растить его можно
        // только вместе с реализацией.
        let done = HOTKEYS_CFG.iter().filter(|e| e.ours.is_some()).count();
        assert_eq!(done, 53, "исполняемых записей hotkeys.cfg");
        // Из них ни одна не осталась без разбора клавиши: запись с клавишей
        // обязана находиться поиском [`actions`] (иначе «в таблице есть, в
        // клиенте нет»).
        for e in HOTKEYS_CFG.iter().filter(|e| e.ours.is_some()) {
            if e.key.is_empty() {
                continue; // `nohotkey`: нажать нечем и в оригинале
            }
            assert!(
                HOTKEYS_CFG
                    .iter()
                    .any(|o| (o.key == e.key || o.alt == e.key) && o.ours == e.ours),
                "запись {} ({}) не находится по своей клавише",
                e.action,
                e.key
            );
        }
    }

    /// Долг назван построчно: у каждой записи с `ours = None` есть строка
    /// [`MISSING`], и наоборот — ни одной лишней. Тест держит файл честным:
    /// «клавиша молчит» без имени и адреса сюда не проходит.
    #[test]
    fn debt_is_named_row_by_row() {
        let debt: Vec<&str> = HOTKEYS_CFG
            .iter()
            .filter(|e| e.ours.is_none())
            .map(|e| e.action)
            .collect();
        assert_eq!(debt.len(), 2, "записей долга");
        assert_eq!(MISSING.len(), debt.len(), "строк таблицы долга");
        for action in &debt {
            let rows = MISSING.iter().filter(|m| m.action == *action).count();
            assert_eq!(rows, 1, "{action}: ровно одна строка долга");
        }
        for m in MISSING {
            assert!(
                debt.contains(&m.action),
                "{} числится долгом, а в таблице исполняется",
                m.action
            );
            assert!(
                !m.why.is_empty() && !m.blocked_by.is_empty(),
                "{}",
                m.action
            );
        }
    }

    /// Записи без клавиши (`Key = ` пусто → `nohotkey<i>`,
    /// registershortcuts.inc:214-215) недостижимы с клавиатуры — и у нас
    /// тоже. Две из них (`wwa`/`swa`) помечены исполняемыми: ветка стройки у
    /// клиента есть, нажать её нечем — ровно как в оригинале.
    #[test]
    fn keyless_entries_are_unreachable() {
        let keyless: Vec<&Entry> = HOTKEYS_CFG.iter().filter(|e| e.key.is_empty()).collect();
        assert_eq!(keyless.len(), 3);
        for e in keyless {
            if let Some(a) = e.ours {
                assert!(
                    !ALL_KEYS
                        .iter()
                        .flat_map(|k| ALL_MODS.iter().map(move |m| (*k, *m)))
                        .any(|(k, m)| actions(k, m).contains(&a)),
                    "{} достижима с клавиатуры, хотя клавиши у записи нет",
                    e.action
                );
            }
        }
    }

    /// Отступления таблицы — не самодеятельность: каждый ключ обязан лежать в
    /// `coverage/improvements.ron`, иначе это «агенту так показалось лучше».
    /// Обратной проверки (реестр → таблица) тут нет нарочно: в реестре есть
    /// отступления не про клавиши.
    #[test]
    #[ignore = "requires the internal coverage registry"]
    fn departures_are_all_registered_improvements() {
        let registry = std::fs::read_to_string("../../coverage/improvements.ron").unwrap();
        assert_eq!(DEPARTURES.len(), 2, "отступлений в раскладке");
        for d in DEPARTURES {
            assert!(
                registry.contains(&format!("\"{}\": (", d.improvement)),
                "{} нет в coverage/improvements.ron",
                d.improvement
            );
            assert!(!d.key.is_empty() && !d.ours.is_empty() && !d.original.is_empty());
        }
    }

    /// Escape и стрелки — ЗАШИТЫЕ клавиши (`registershortcuts.inc`), их в
    /// `hotkeys.cfg` нет; снимок файла отступлениями не разбавляется.
    ///
    /// Ключ записи может перечислять несколько клавиш через `/`
    /// (`Left / Right / Up / Down`), и сравнивать надо КАЖДУЮ: целиком такая
    /// строка не совпала бы с `hotkeys.cfg` никогда, и тест проверял бы один
    /// `Escape`.
    #[test]
    fn departures_do_not_leak_into_the_file_snapshot() {
        let mut checked = 0;
        for d in DEPARTURES {
            for key in d.key.split('/').map(str::trim) {
                assert!(!key.is_empty(), "пустая клавиша в {:?}", d.key);
                assert!(
                    !HOTKEYS_CFG.iter().any(|e| e.key == key || e.alt == key),
                    "{key} попала в снимок hotkeys.cfg"
                );
                checked += 1;
            }
        }
        // Escape + четыре стрелки: если разбор ключа сломается, счётчик упадёт.
        assert_eq!(checked, 5, "проверенных клавиш отступлений");
    }

    /// Все клавиши раскладки — для обхода «что достижимо с клавиатуры».
    const ALL_KEYS: [Key; 24] = Key::ALL;

    /// Восемь наборов модификаторов.
    const ALL_MODS: [Mods; 8] = [
        Mods {
            ctrl: false,
            shift: false,
            alt: false,
        },
        Mods {
            ctrl: true,
            shift: false,
            alt: false,
        },
        Mods {
            ctrl: false,
            shift: true,
            alt: false,
        },
        Mods {
            ctrl: false,
            shift: false,
            alt: true,
        },
        Mods {
            ctrl: true,
            shift: true,
            alt: false,
        },
        Mods {
            ctrl: true,
            shift: false,
            alt: true,
        },
        Mods {
            ctrl: false,
            shift: true,
            alt: true,
        },
        Mods {
            ctrl: true,
            shift: true,
            alt: true,
        },
    ];

    /// Главная правка пакета: `S` — «стоять на месте» (hotkeys.cfg:88-91), а
    /// стоп живёт на `Ctrl+S` (:136-139). До неё у нас было наоборот.
    #[test]
    fn s_is_standground_and_stop_is_ctrl_s() {
        assert!(actions(Key::S, Mods::default()).contains(&Action::StandGround(true)));
        assert_eq!(
            actions(Key::S, Mods::new(true, false, false)),
            vec![Action::Stop]
        );
        // Голое C снимает «стоять на месте» — вторая половина пары (:92-95).
        assert!(actions(Key::C, Mods::default()).contains(&Action::StandGround(false)));
    }

    /// Общая буква поднимает ВСЕ свои записи, и в порядке ДВИЖКА — с хвоста
    /// файла: кнопка меню первой (она ниже всех в `hotkeys.cfg`), приказ
    /// вторым, стройка последней. Кто из них сработает, решает гейт ветки, а
    /// не эта функция. Тот же порядок обязан отдавать [`Shortcuts::tick`] —
    /// это один обход [`registered`] на двоих (кирпич N-C82).
    #[test]
    fn shared_letters_raise_every_entry_in_engine_order() {
        assert_eq!(
            actions(Key::E, Mods::default()),
            vec![
                Action::MainMenu(MenuItem::Editor),
                Action::SearchEnemy(true),
                Action::Build("%nat%aca"),
            ],
            "E: академия (:19-22), «разрешить атаковать» (:112-115), редактор (:223-227)"
        );
        assert_eq!(
            actions(Key::D, Mods::default()),
            vec![Action::SearchEnemy(false), Action::Build("%nat%dip")],
            "D: дипцентр (:31-34) и «запретить атаковать» (:116-119)"
        );
        assert_eq!(
            actions(Key::S, Mods::default()),
            vec![
                Action::MainMenu(MenuItem::Settings),
                Action::StandGround(true),
                Action::Build("%nat%sta"),
            ],
            "S: конюшня (:23-26), стойка (:88-91), настройки (:218-222)"
        );
        assert_eq!(
            actions(Key::C, Mods::default()),
            vec![Action::StandGround(false), Action::Build("%nat%cen")],
            "C: ратуша (:3-6) и снятие стойки (:92-95); кампания — долг"
        );
        assert_eq!(
            actions(Key::R, Mods::default()),
            vec![
                Action::MainMenu(MenuItem::RandomMap),
                Action::AttackPoint,
                Action::Build("%nat%art"),
            ],
            "R: арт. склад (:27-30), обстрел точки (:120-123), случайная карта (:213-217)"
        );
        assert_eq!(
            actions(Key::J, Mods::default()),
            vec![Action::Form(FormationKind::Line), Action::Build("%nat%tem"),]
        );
        assert_eq!(
            actions(Key::K, Mods::default()),
            vec![
                Action::Form(FormationKind::Square),
                Action::Build("%nat%ba2"),
            ]
        );
        assert_eq!(
            actions(Key::L, Mods::default()),
            vec![
                Action::MainMenu(MenuItem::LoadGame),
                Action::Form(FormationKind::Kare),
                Action::Build("%nat%bla")
            ],
            "L: загрузка в меню, каре и кузница в матче"
        );
        assert_eq!(actions(Key::U, Mods::default()), vec![Action::UnloadAll]);
        assert!(
            actions(Key::Q, Mods::default()).is_empty(),
            "viewcollision — долг"
        );
        assert_eq!(
            actions(Key::Q, Mods::new(true, false, false)),
            vec![Action::SelectShips]
        );
    }

    /// ТАБЛИЦА постройки целиком: клавиша → маска записи, все 18 клавиш
    /// (`hotkeys.cfg:3-74`). Пиннится не разбор, а ДАННЫЕ: если запись уедет
    /// на другую букву, упадёт именно эта строка.
    #[test]
    fn every_build_key_reaches_its_mask() {
        const TABLE: [(Key, &str); 18] = [
            (Key::C, "%nat%cen"),
            (Key::H, "%nat%hou"),
            (Key::L, "%nat%bla"),
            (Key::B, "%nat%bar"),
            (Key::E, "%nat%aca"),
            (Key::S, "%nat%sta"),
            (Key::R, "%nat%art"),
            (Key::D, "%nat%dip"),
            (Key::K, "%nat%ba2"),
            (Key::J, "%nat%tem"),
            (Key::I, "%com%mil"),
            (Key::O, "%com%sto"),
            (Key::M, "%com%mar"),
            (Key::N, "%com%gol"),
            (Key::P, "%com%por"),
            (Key::T, "%com%tow"),
            // Три записи шахт висят на одной `N` (:55-66) и дают один и тот
            // же результат: тип решает залежь под курсором.
            (Key::N, "%com%iro"),
            (Key::N, "%com%coa"),
        ];
        for (key, mask) in TABLE {
            assert!(
                actions(key, Mods::default()).contains(&Action::Build(mask)),
                "{} не поднимает {mask}",
                key.name()
            );
        }
        // Ни одна постройка не требует модификатора: в файле все 20 записей
        // `build|*` идут голой буквой.
        for e in HOTKEYS_CFG
            .iter()
            .filter(|e| e.action.starts_with("build|"))
        {
            assert!(!e.key.contains('+'), "{}: {}", e.action, e.key);
        }
    }

    /// ТАБЛИЦА выборок: пять записей `select|*`, добавленных кирпичом N-C40,
    /// плюс их альтернативная клавиша (`` ` `` у простаивающих крестьян,
    /// hotkeys.cfg:176).
    #[test]
    fn select_keys_reach_their_actions() {
        let m = Mods::new;
        assert_eq!(
            actions(Key::B, m(true, false, false)),
            vec![Action::SelectBuildings],
            "Ctrl+B — все здания (:169-173)"
        );
        assert_eq!(
            actions(Key::P, m(true, false, false)),
            vec![Action::SelectPeasants { idle: true }],
            "Ctrl+P — простаивающие крестьяне (:174-178)"
        );
        assert_eq!(
            actions(Key::Backquote, Mods::default()),
            vec![Action::SelectPeasants { idle: true }],
            "альтернативная клавиша ` (:176)"
        );
        assert_eq!(
            actions(Key::Backquote, m(true, false, false)),
            vec![Action::SelectPeasants { idle: false }],
            "Ctrl+` — все крестьяне (:179-183)"
        );
        assert_eq!(
            actions(Key::M, m(true, false, false)),
            vec![Action::SelectIdleMines],
            "Ctrl+M — шахты с недобором (:184-187)"
        );
    }

    /// Доступные кнопки главного меню с `Up = True` (hotkeys.cfg:208-242).
    #[test]
    fn menu_keys_are_release_edge() {
        const TABLE: [(Key, MenuItem); 6] = [
            (Key::L, MenuItem::LoadGame),
            (Key::M, MenuItem::Multiplayer),
            (Key::R, MenuItem::RandomMap),
            (Key::S, MenuItem::Settings),
            (Key::E, MenuItem::Editor),
            (Key::X, MenuItem::Exit),
        ];
        for (key, item) in TABLE {
            let a = Action::MainMenu(item);
            assert!(
                actions(key, Mods::default()).contains(&a),
                "{} не поднимает {item:?}",
                key.name()
            );
            assert_eq!(press_of(a), Press::Up, "{item:?} — на отпускании");
        }
        // Остальные ветки идут на НАЖАТИИ — иначе стойка срабатывала бы на
        // отпускании клавиши.
        assert_eq!(press_of(Action::StandGround(true)), Press::Down);
        assert_eq!(press_of(Action::Build("%nat%cen")), Press::Down);
        // А выборки — `spiRepeat` (:156, 162): держишь — повторяется.
        assert_eq!(press_of(Action::SelectBuildings), Press::Repeat);
    }

    /// Пункт меню поднимается на ПАДАЮЩЕМ ФРОНТЕ СЛИЧЕНИЯ, а не на отпускании
    /// клавиши: зажал `S`, не отпуская нажал `Ctrl` — «Настройки» открылись
    /// (ветка отпускания `FUN_007704c8`, `cossacks.c:440712-440720`; голая
    /// `S` зарегистрирована с фильтром `'Shift+Ctrl+Alt'`,
    /// registershortcuts.inc:217, значит `Ctrl` ей ЗАПРЕЩЁН).
    ///
    /// Проверяется наблюдаемое: что отдал такт, а не внутренний байт.
    #[test]
    fn forbidden_modifier_releases_the_held_menu_key() {
        let settings = Action::MainMenu(MenuItem::Settings);
        let held_s = |k: Key| k == Key::S;
        let none = Mods::default();
        let ctrl = Mods::new(true, false, false);

        let mut sc = Shortcuts::default();
        // Кадр 1 — зажали `S`: пункт меню молчит (он на `spiUp`), а ветки
        // нажатия той же буквы срабатывают.
        let f = sc.tick(&held_s, none, false);
        assert!(
            !f.contains(&settings),
            "на нажатии пункт меню не поднимается"
        );
        assert!(f.contains(&Action::StandGround(true)), "`S` — стойка (:89)");
        // Кадр 2 — клавишу НЕ отпускали, нажали `Ctrl`.
        let f = sc.tick(&held_s, ctrl, false);
        assert!(
            f.contains(&settings),
            "запрещённый модификатор отпускает `S`"
        );
        // Кадр 3 — ничего нового: шорткат уже отпущен.
        assert!(!sc.tick(&held_s, ctrl, false).contains(&settings));
        // Кадр 4 — отпустили саму клавишу: второй раз не срабатывает.
        assert!(!sc.tick(&|_| false, ctrl, false).contains(&settings));
    }

    /// Обычный ход — нажал и отпустил — по-прежнему открывает пункт, и ровно
    /// один раз; а нажатие с зажатым `Ctrl` не поднимает его вовсе, пока
    /// `Ctrl` не отпустят.
    #[test]
    fn menu_item_fires_once_on_the_release_of_a_clean_press() {
        let settings = Action::MainMenu(MenuItem::Settings);
        let held_s = |k: Key| k == Key::S;
        let up = |_: Key| false;
        let none = Mods::default();
        let ctrl = Mods::new(true, false, false);

        let mut sc = Shortcuts::default();
        assert!(!sc.tick(&held_s, none, false).contains(&settings));
        assert!(
            sc.tick(&up, none, false).contains(&settings),
            "открылось отпусканием"
        );
        assert!(
            !sc.tick(&up, none, false).contains(&settings),
            "ровно один раз"
        );

        // `Ctrl+S` — это `unit|stop` (:137), а не «Настройки»: пока `Ctrl`
        // зажат, голая `S` не сличается и потому не может отпуститься.
        let mut sc = Shortcuts::default();
        assert!(!sc.tick(&held_s, ctrl, false).contains(&settings));
        assert!(
            !sc.tick(&up, ctrl, false).contains(&settings),
            "с `Ctrl` — не пункт меню"
        );
        // А если `Ctrl` отпустить, не отпуская `S`, — шорткат сличился, и
        // отпускание клавиши его поднимет.
        let mut sc = Shortcuts::default();
        assert!(!sc.tick(&held_s, ctrl, false).contains(&settings));
        assert!(
            !sc.tick(&held_s, none, false).contains(&settings),
            "нажатие молчит"
        );
        assert!(
            sc.tick(&up, none, false).contains(&settings),
            "а отпускание — нет"
        );
    }

    /// Все семь записей меню (`event|eventmainmenu|b…`, hotkeys.cfg:208-242)
    /// сидят на `spiUp` — и других записей `Press::Up` в файле нет: только их
    /// и задевает ветка отпускания.
    #[test]
    fn the_seven_menu_entries_are_the_whole_up_branch() {
        let up: Vec<&str> = HOTKEYS_CFG
            .iter()
            .filter(|e| e.press == Press::Up)
            .map(|e| e.action)
            .collect();
        assert_eq!(
            up,
            [
                "event|eventmainmenu|bcampaign",
                "event|eventmainmenu|brandommap",
                "event|eventmainmenu|bsettings",
                "event|eventmainmenu|beditor",
                "event|eventmainmenu|bloadgame",
                "event|eventmainmenu|bexit",
                "event|eventmainmenu|bmultiplayer",
            ],
            "записи `Up = True` файла"
        );
    }

    /// Имя клавиши разбирается обратно в клавишу — [`Key::by_name`] держит
    /// сличение по текущему состоянию клавиатуры, и промах здесь тихо убил бы
    /// шорткат.
    #[test]
    fn every_key_name_parses_back_to_its_key() {
        for k in Key::ALL {
            assert_eq!(Key::by_name(k.name()), Some(k), "{}", k.name());
        }
        assert_eq!(Key::by_name(""), None);
        assert_eq!(Key::by_name("F1"), None, "F-клавиш у нас нет (MISSING)");
        for e in HOTKEYS_CFG {
            for name in [e.key, e.alt] {
                let (_, base) = split_shortcut(name);
                if let Some(k) = Key::by_name(base) {
                    // Уровневое сличение и точечное обязаны отвечать одно и
                    // то же на одиночном нажатии.
                    let m = Mods::default();
                    assert_eq!(
                        shortcut_matches(name, Mods::ALL, k, m),
                        shortcut_held(name, Mods::ALL, &|x| x == k, m),
                        "{name}"
                    );
                }
            }
        }
    }

    /// СУТЬ кирпича N-C82: ветка нажатия тоже смотрит на маску КАЖДЫЙ кадр,
    /// поэтому зажатая клавиша срабатывает ПОВТОРНО без повторного нажатия —
    /// достаточно, чтобы запрещённый модификатор пришёл и ушёл.
    ///
    /// Ход в ход: `S` зажата — ушла стойка (`unit|standground`, :88-91);
    /// пришёл `Ctrl` — сличение голой `S` порвалось (`:440712-440713`), зато
    /// сличился `Ctrl+S` и ушёл `unit|stop` (:136-139); `Ctrl` отпустили —
    /// голая `S` сличилась ЗАНОВО (`:440732-440734`), и стойка уходит второй
    /// раз. Проверяется наблюдаемое — какие действия отдал такт.
    #[test]
    fn a_held_key_fires_again_when_a_forbidden_modifier_comes_and_goes() {
        let held_s = |k: Key| k == Key::S;
        let none = Mods::default();
        let ctrl = Mods::new(true, false, false);
        let mut sc = Shortcuts::default();

        let f = sc.tick(&held_s, none, false);
        assert!(f.contains(&Action::StandGround(true)), "стойка на нажатии");
        assert!(f.contains(&Action::Build("%nat%sta")), "и конюшня (:23-26)");
        assert!(
            sc.tick(&held_s, none, false).is_empty(),
            "держим дальше — фронта нет, второй кадр молчит"
        );

        let f = sc.tick(&held_s, ctrl, false);
        assert!(f.contains(&Action::Stop), "`Ctrl+S` — приказ «стоять»");
        assert!(
            !f.contains(&Action::StandGround(true)),
            "голая `S` в этот кадр не сличена"
        );
        assert!(
            f.contains(&Action::MainMenu(MenuItem::Settings)),
            "и она же ОТПУСТИЛАСЬ — ветка `spiUp` (кирпич N-C79)"
        );

        let f = sc.tick(&held_s, none, false);
        assert!(
            f.contains(&Action::StandGround(true)),
            "второе срабатывание без второго нажатия клавиши"
        );
        assert!(!f.contains(&Action::Stop), "`Ctrl+S` отпустился молча");
    }

    /// Два пути одного модуля отдают ОДНО И ТО ЖЕ: первый такт машинки с
    /// одной зажатой клавишей — это ровно [`actions`] без записей `spiUp`
    /// (те уходят на падающем фронте). Сверяется вся раскладка: 24 клавиши на
    /// 8 наборов модификаторов, включая порядок внутри списка (кирпич N-C82 —
    /// до него `actions` шла по файлу, а `tick` с хвоста).
    #[test]
    fn the_first_tick_agrees_with_the_table_lookup_key_by_key() {
        for k in Key::ALL {
            for m in ALL_MODS {
                let mut sc = Shortcuts::default();
                let fired = sc.tick(&|x| x == k, m, false);
                let expect: Vec<Action> = actions(k, m)
                    .into_iter()
                    .filter(|a| press_of(*a) != Press::Up)
                    .collect();
                assert_eq!(fired, expect, "{} {m:?}", k.name());
            }
        }
    }

    /// `Repeat = True` наблюдается как `spiDown` — ОДНО срабатывание на фронт
    /// сличения, сколько клавишу ни держи. Автоповтора в игре нет: ветка
    /// нажатия таймер `param_1 + 0x294` записывает (`cossacks.c:440736`,
    /// `:440760`), но во всём корпусе `cossacks.exe` его никто не читает —
    /// 45 упоминаний `0x294`, все прочие принадлежат чужим объектам.
    #[test]
    fn repeat_entries_fire_once_per_edge_because_the_engine_timer_is_dead() {
        let same_type = Action::SelectSameType {
            all_map: false,
            add: false,
        };
        assert_eq!(press_of(same_type), Press::Repeat, "`Z` — запись Repeat");
        let held_z = |k: Key| k == Key::Z;
        let mut sc = Shortcuts::default();
        assert!(sc
            .tick(&held_z, Mods::default(), false)
            .contains(&same_type));
        for _ in 0..120 {
            assert!(
                sc.tick(&held_z, Mods::default(), false).is_empty(),
                "держим `Z` две секунды — повторов нет"
            );
        }
        // А новый фронт сличения — новое срабатывание.
        assert!(sc.tick(&|_| false, Mods::default(), false).is_empty());
        assert!(sc
            .tick(&held_z, Mods::default(), false)
            .contains(&same_type));
    }

    /// Маска `%nat%`/`%com%` → sid постройки: построчный перенос
    /// `_country_GetUnitSIDBySIDMask` (country.script:152-206). Данные, а не
    /// формула: каждая строка — пара «нация + маска» из таблицы файла.
    #[test]
    fn build_masks_resolve_like_the_country_script() {
        // `%nat%` — просто sid нации (:158-159).
        assert_eq!(build_sid("%nat%cen", "ukr"), "ukrcen");
        assert_eq!(build_sid("%nat%ba2", "tur"), "turba2");
        // `%com%` без исключений — `eur` (:165).
        assert_eq!(build_sid("%com%mil", "fra"), "eurmil");
        assert_eq!(build_sid("%com%sto", "eng"), "eursto");
        assert_eq!(build_sid("%com%mar", "aus"), "eurmar");
        // Мельница, башня и каменная стена: rus/ukr → rus, tur/alg → tur
        // (:175-180).
        for m in ["%com%mil", "%com%tow", "%com%swa"] {
            assert_eq!(build_sid(m, "rus"), format!("rus{}", &m[5..]));
            assert_eq!(build_sid(m, "ukr"), format!("rus{}", &m[5..]));
            assert_eq!(build_sid(m, "tur"), format!("tur{}", &m[5..]));
            assert_eq!(build_sid(m, "alg"), format!("tur{}", &m[5..]));
            assert_eq!(build_sid(m, "spa"), format!("eur{}", &m[5..]));
        }
        // Деревянная стена — ВСЕГДА ukr (:181-183).
        assert_eq!(build_sid("%com%wwa", "spa"), "ukrwwa");
        assert_eq!(build_sid("%com%wwa", "ukr"), "ukrwwa");
        // Склад: tur/alg → tur, rus/ukr → rus, spa/por → spa (:184-190).
        assert_eq!(build_sid("%com%sto", "alg"), "tursto");
        assert_eq!(build_sid("%com%sto", "ukr"), "russto");
        assert_eq!(build_sid("%com%sto", "por"), "spasto");
        // Рынок: те же три пары, но в другом порядке веток (:191-197).
        assert_eq!(build_sid("%com%mar", "rus"), "rusmar");
        assert_eq!(build_sid("%com%mar", "alg"), "turmar");
        assert_eq!(build_sid("%com%mar", "spa"), "spamar");
        // Верфь — единственная, у кого ukr и rus РАЗНЫЕ (:167-173).
        assert_eq!(build_sid("%com%por", "ukr"), "ukrpor");
        assert_eq!(build_sid("%com%por", "rus"), "ruspor");
        assert_eq!(build_sid("%com%por", "tur"), "turpor");
        assert_eq!(build_sid("%com%por", "alg"), "turpor");
        assert_eq!(build_sid("%com%por", "por"), "porpor");
        assert_eq!(build_sid("%com%por", "spa"), "eurpor");
        // Шахты исключений не имеют (строка :201 закомментирована).
        for (m, sid) in [
            ("%com%gol", "eurgol"),
            ("%com%iro", "euriro"),
            ("%com%coa", "eurcoa"),
        ] {
            for country in ["rus", "ukr", "tur", "spa", "fra"] {
                assert_eq!(build_sid(m, country), sid, "{m} у {country}");
            }
        }
    }

    /// Маски таблицы разрешаются в sid, который есть у КАЖДОЙ релизной нации:
    /// иначе клавиша молчала бы у половины наций, а мы бы этого не заметили.
    /// Проверяется только форма (три буквы префикса + три записи), справочник
    /// зданий здесь недоступен.
    #[test]
    fn every_mask_of_the_table_resolves_for_every_release_country() {
        for e in HOTKEYS_CFG
            .iter()
            .filter(|e| e.action.starts_with("build|"))
        {
            let mask = e.action.trim_start_matches("build|");
            for cid in 0..sim::nation::MAX_COUNTRY_COUNT_RELEASE {
                let country = sim::nation::COUNTRY_SIDS[cid as usize];
                let sid = build_sid(mask, country);
                assert_eq!(sid.len(), 6, "{mask} у {country} → {sid}");
                assert!(sid.ends_with(&mask[5..]), "{mask} у {country} → {sid}");
            }
        }
    }

    /// Модификаторы — часть клавиши: Z/Shift+Z/Ctrl+Z/Ctrl+Shift+Z дают четыре
    /// разных выборки (:188-207), Alt+M — миникарта (:145-148), а
    /// `Ctrl+Alt+A` и его альтернатива `Ctrl+Shift+A` — одно и то же (:153-158).
    ///
    /// Это не наше упрощение, а правило движка: записи файла регистрируются с
    /// фильтром `'Shift+Ctrl+Alt'` (registershortcuts.inc:217), фильтр минус
    /// требуемые модификаторы становится маской ЗАПРЕЩЁННЫХ
    /// (`cossacks.c:440542`), и шорткат не поднимается, если зажат хоть один из
    /// них (`cossacks.c:440713`). Совпадает с замером на живом оригинале
    /// (`controls.md`, 2026-08-26).
    #[test]
    fn modifiers_are_part_of_the_key() {
        let m = Mods::new;
        assert_eq!(
            actions(Key::Z, Mods::default()),
            vec![Action::SelectSameType {
                all_map: false,
                add: false
            }]
        );
        assert_eq!(
            actions(Key::Z, m(false, true, false)),
            vec![Action::SelectSameType {
                all_map: false,
                add: true
            }]
        );
        assert_eq!(
            actions(Key::Z, m(true, false, false)),
            vec![Action::SelectSameType {
                all_map: true,
                add: false
            }]
        );
        assert_eq!(
            actions(Key::Z, m(true, true, false)),
            vec![Action::SelectSameType {
                all_map: true,
                add: true
            }]
        );
        assert_eq!(
            actions(Key::M, m(false, false, true)),
            vec![Action::Minimap]
        );
        assert_eq!(
            actions(Key::M, Mods::default()),
            vec![
                Action::MainMenu(MenuItem::Multiplayer),
                Action::Build("%com%mar")
            ],
            "голое M — рынок (:51-54) или сетевая игра (:238-242) по экрану"
        );
        assert_eq!(
            actions(Key::A, m(true, false, true)),
            vec![Action::SelectAll { military: true }]
        );
        assert_eq!(
            actions(Key::A, m(true, true, false)),
            vec![Action::SelectAll { military: true }],
            "альтернативная клавиша Ctrl+Shift+A"
        );
        assert_eq!(
            actions(Key::A, m(true, false, false)),
            vec![Action::SelectAll { military: false }]
        );
        assert_eq!(actions(Key::A, Mods::default()), vec![Action::Attack]);
    }

    /// Правило сличения движка целиком: требуемые модификаторы обязаны быть
    /// зажаты, запрещённые (`фильтр \ требуемые`) — нет, остальные не значат
    /// ничего. `FUN_007701f0` (`cossacks.c:440542`) и `FUN_007704c8`
    /// (`cossacks.c:440713`).
    #[test]
    fn filter_is_the_mask_of_forbidden_modifiers() {
        let m = Mods::new;
        // Записи hotkeys.cfg: фильтр 'Shift+Ctrl+Alt' — совпадение точное.
        assert!(shortcut_matches(
            "Ctrl+S",
            Mods::ALL,
            Key::S,
            m(true, false, false)
        ));
        assert!(!shortcut_matches(
            "Ctrl+S",
            Mods::ALL,
            Key::S,
            m(true, true, false)
        ));
        assert!(!shortcut_matches(
            "Ctrl+S",
            Mods::ALL,
            Key::S,
            Mods::default()
        ));
        assert!(!shortcut_matches(
            "S",
            Mods::ALL,
            Key::S,
            m(true, false, false)
        ));
        assert!(shortcut_matches("S", Mods::ALL, Key::S, Mods::default()));

        // Пустой фильтр (стрелки камеры и клавиши-модификаторы,
        // registershortcuts.inc:9-17, 74-79): запрещённых нет — лишние
        // модификаторы шорткат не гасят.
        assert!(shortcut_matches(
            "S",
            Mods::default(),
            Key::S,
            m(true, true, true)
        ));
        assert!(shortcut_matches(
            "Ctrl+S",
            Mods::default(),
            Key::S,
            m(true, false, true)
        ));

        // Фильтр 'Alt' (дев-режим стрелок, :4-6): Alt гасит, Ctrl и Shift нет.
        let alt_only = m(false, false, true);
        assert!(shortcut_matches(
            "S",
            alt_only,
            Key::S,
            m(true, true, false)
        ));
        assert!(!shortcut_matches(
            "S",
            alt_only,
            Key::S,
            m(false, false, true)
        ));

        // Порядок префиксов не значим — движок разбирает имя в маску.
        for name in ["Ctrl+Alt+A", "Alt+Ctrl+A"] {
            assert!(
                shortcut_matches(name, Mods::ALL, Key::A, m(true, false, true)),
                "{name}"
            );
        }
        assert_eq!(split_shortcut("Shift+Z"), (m(false, true, false), "Z"));
        assert_eq!(split_shortcut("Q"), (Mods::default(), "Q"));
    }

    /// Имена таблицы разбираются обратно в ту же пару (клавиша, модификаторы),
    /// какую строит [`key_name`]: порядок префиксов в файле — `Ctrl+`,
    /// `Shift+`, `Alt+`, и наш разбор его повторяет.
    #[test]
    fn every_name_of_the_file_splits_back() {
        for e in HOTKEYS_CFG {
            for name in [e.key, e.alt] {
                if name.is_empty() {
                    continue;
                }
                let (mods, base) = split_shortcut(name);
                let key = ALL_KEYS.iter().copied().find(|k| k.name() == base);
                let Some(key) = key else {
                    continue;
                };
                assert_eq!(key_name(key, mods), name, "имя {name} собирается обратно");
                assert!(
                    shortcut_matches(name, Mods::ALL, key, mods),
                    "запись {name} поднимается своим же нажатием"
                );
            }
        }
    }

    /// Гейт кнопок: пять «стрелковых» кнопок висят на `bcansearchvictim`, а
    /// охрана требует однородного выделения без отрядов.
    #[test]
    fn buttons_follow_selection_composition() {
        let units = vec![
            unit(0, 1, None, sim::Stance::Normal),
            unit(1, 1, None, sim::Stance::Normal),
            unit(2, 2, None, sim::Stance::Normal),
            unit(3, 1, Some(7), sim::Stance::Normal),
        ];
        let armed = |c: u16| c != 9; // класс 9 — безоружный
                                     // Один тип, без отрядов: стрелковые кнопки и охрана есть.
        let info = selection_info(&[id(0), id(1)], &units, false, armed);
        let b = buttons(&info, false);
        assert!(b.standground && b.nostandground && b.enableattack && b.disableattack);
        assert!(b.guard && !b.cancelguard);
        assert!(!b.squadfill && !b.squadrank, "отряда нет — строя нет");

        // Два разных типа: охраны нет, стрелковые кнопки остаются.
        let info = selection_info(&[id(0), id(2)], &units, false, armed);
        let b = buttons(&info, false);
        assert!(b.standground, "стойка от однородности не зависит");
        assert!(
            !b.guard && !b.cancelguard,
            "смешанное выделение — охраны нет"
        );

        // Одиночка вместе с отрядом — тоже «больше одного вида» (:388).
        let info = selection_info(&[id(0), id(3)], &units, false, armed);
        assert!(info.more_than_one_type());
        assert!(!buttons(&info, false).squadfill);

        // Отряд один: пополнение и роспуск есть, охраны нет.
        let info = selection_info(&[id(3)], &units, false, armed);
        let b = buttons(&info, false);
        assert!(b.squadfill && b.squaddisband && b.squadrank);
        assert!(!b.guard, "у отряда кнопки охраны нет вовсе");

        // Безоружные (класс 9): стрелковых кнопок нет.
        let unarmed = vec![unit(0, 9, None, sim::Stance::Normal)];
        let info = selection_info(&[id(0)], &unarmed, false, armed);
        let b = buttons(&info, false);
        assert!(!b.standground && !b.enableattack);
        assert!(b.guard, "а охрана безоружному доступна");

        // Здание в выделении гасит блок целиком (`if (not bbuildingexists)`).
        let info = selection_info(&[id(0)], &units, true, armed);
        assert_eq!(buttons(&info, false), Buttons::default());
        // И пустое выделение тоже.
        assert_eq!(buttons(&SelectionInfo::default(), true), Buttons::default());
    }

    /// `R` (`unit|attackpoint`, hotkeys.cfg:120-123) и его гейт
    /// `UnitsListCanAttackPoint` (onshortcut.inc:316-322): режим взводится
    /// ТОЛЬКО если в выделении есть одиночка с `bartprepare`
    /// (player.script:2456).
    #[test]
    fn attack_point_mode_needs_artillery_with_bartprepare() {
        // Класс 5 — пушка (`bartprepare`), класс 1 — мушкетёр, класс 2 —
        // мортира: у неё флага НЕТ (`search-enemy.md` §133), и она гейт не
        // открывает — ровно как `multicannon` (unit.script:1794-1822).
        let artillery = |c: u16| c == 5;
        let units = vec![
            unit(0, 1, None, sim::Stance::Normal),
            unit(1, 5, None, sim::Stance::Normal),
            unit(2, 2, None, sim::Stance::Normal),
            unit(3, 5, Some(7), sim::Stance::Normal),
        ];

        // Клавиша живёт в раскладке и без модификаторов.
        assert!(actions(Key::R, Mods::default()).contains(&Action::AttackPoint));
        assert!(actions(Key::R, Mods::new(true, false, false)).is_empty());
        assert!(actions(Key::R, Mods::new(false, true, false)).is_empty());

        assert!(
            can_attack_point(&[id(1)], &units, artillery),
            "пушка — режим взводится"
        );
        assert!(
            !can_attack_point(&[id(0)], &units, artillery),
            "мушкетёры — режим не взводится (и молча)"
        );
        assert!(
            !can_attack_point(&[id(2)], &units, artillery),
            "мортира без bartprepare — тоже нет"
        );
        assert!(
            can_attack_point(&[id(0), id(2), id(1)], &units, artillery),
            "хватает ОДНОГО годного в списке"
        );
        assert!(!can_attack_point(&[], &units, artillery), "пусто — нет");
        // Квирк оригинала: `gSelectedObjects` держит только внеотрядных
        // (control.script:453-454), значит батарея в отряде режим не взводит.
        assert!(
            !can_attack_point(&[id(3)], &units, artillery),
            "пушка В ОТРЯДЕ гейт не открывает"
        );
        // Мёртвый и «чужой» слот (переиспользованный generation) не считаются.
        let mut dead = units.clone();
        dead[1].alive = false;
        assert!(!can_attack_point(&[id(1)], &dead, artillery));
        let mut reused = units.clone();
        reused[1].id.generation = 3;
        assert!(!can_attack_point(&[id(1)], &reused, artillery));
    }

    /// Кирпич N-C22 ч. 2: `bguard` панели — ПРИКАЗ охраны, а не стойка.
    ///
    /// Оригинал читает `orders[0].itype = gc_obj_order_type_guard`
    /// (`showunitcontrol.inc:410-411`); с N-K19 у нас это `sim::Order::Guard`,
    /// который приезжает в [`UnitView::guarding`]. Без этого вторая половина
    /// хоткея `G` (`unit|cancelguard`, hotkeys.cfg:104-107) перестала бы
    /// работать вовсе: кнопка `cancelguard` висит на `bguard`, а стойку
    /// `Stance::Guard` тракт охраны больше не выставляет.
    #[test]
    fn bguard_follows_the_guard_order_not_the_stance() {
        let armed = |_: u16| true;
        // Юнит охраняет ПРИКАЗОМ: стойка обычная, `guarding` взведён.
        let mut units = vec![
            unit(0, 1, None, sim::Stance::Normal),
            unit(1, 1, None, sim::Stance::Normal),
        ];
        units[1].guarding = true;

        let info = selection_info(&[id(1)], &units, false, armed);
        assert!(info.guard, "приказ охраны обязан поднимать bguard");
        let b = buttons(&info, false);
        assert!(b.cancelguard && !b.guard, "видна кнопка «снять охрану»");
        let press = guard_press(&[id(1)], &units, &b).expect("кнопка видима");
        assert!(!press.enter_mode, "режим курсора второй раз не взводится");
        assert_eq!(press.clear, vec![id(1)], "охраняющему — ClearOrders");

        // Не охраняющий — как раньше: взводится режим курсора.
        let info = selection_info(&[id(0)], &units, false, armed);
        assert!(!info.guard);
        let b = buttons(&info, false);
        let press = guard_press(&[id(0)], &units, &b).expect("кнопка guard видима");
        assert!(press.enter_mode && press.clear.is_empty());

        // Прежняя СТОЙКА засчитывается тоже: `Command::SetStance` её всё ещё
        // умеет выставить, и охрана не должна стать неснимаемой.
        let mut stance_only = vec![unit(0, 1, None, sim::Stance::Guard)];
        stance_only[0].guarding = false; // приказа нет, только стойка
        assert!(selection_info(&[id(0)], &stance_only, false, armed).guard);
    }

    /// Кирпич N-C113: `G` по ОХРАНЯЮЩЕМУ отряду не трогает ни фронт отряда,
    /// ни `arGrid`, ни флаги — и доказывается это наблюдаемым состоянием мира,
    /// а не формой команды.
    ///
    /// Ветка `G` перебирает `gSelectedObjects` (`onshortcut.inc:353`), а члены
    /// отряда туда не попадают (`onselection.inc:64` уводит их в отрядную
    /// ветку, `Add` стои́т во взаимоисключающей `:121`/`:135`). У нас же
    /// `press.clear` уезжает в `Command::Stop`, а тот по отряду зовёт
    /// `squad_form_up` и пересобирает сетку (`player.script:573-584`).
    /// Контрольная половина теста показывает, что разница НЕ умозрительная:
    /// тот самый `Command::Stop` состояние отряда меняет.
    #[test]
    fn g_on_a_guarding_squad_touches_neither_front_nor_grid() {
        use sim::scenario::{CLASS_DRUMMER, CLASS_OFFICER, CLASS_PIKEMAN};
        use sim::{Command, Map, Target, World};

        let mut w = World::new(3, Map::open(96, 96), sim::scenario::m1_classes());
        let soldiers: Vec<UnitId> = (0..36)
            .map(|k| w.spawn(0, CLASS_PIKEMAN, Map::tile_center(30 + k % 8, 30 + k / 8)))
            .collect();
        let officer = w.spawn(0, CLASS_OFFICER, Map::tile_center(28, 30));
        let drummer = w.spawn(0, CLASS_DRUMMER, Map::tile_center(28, 32));
        w.step(&[Command::FormSquad {
            officer,
            drummer,
            soldiers,
            kind: sim::FormationKind::Line,
        }]);
        // Охраняемый — свой юнит рядом; получателей охраны отбирает ЯДРО
        // (`sim::guard::recipients`), фильтра «не отрядный» у него нет.
        let ward = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(34, 31));
        let members: Vec<UnitId> = w.squads[0].members(&w).collect();
        w.step(&[Command::Guard {
            units: members.clone(),
            target: Target::Unit(ward),
        }]);

        let views = crate::logic::view_units(&w);
        assert!(
            members.iter().any(|m| views[m.index as usize].guarding),
            "приказ охраны обязан лечь хоть на кого-то из отряда"
        );

        // 1. Настоящий гейт: выделен отряд — обе кнопки скрыты, клавиша молчит.
        let info = selection_info(&members, &views, false, |_| true);
        assert!(
            info.squad_exists() && info.guard,
            "отряд выделен и охраняет"
        );
        let b = buttons(&info, false);
        assert!(
            !b.guard && !b.cancelguard,
            "bsquadexists прячет обе кнопки (showunitcontrol.inc:1418-1419)"
        );
        assert!(
            guard_press(&members, &views, &b).is_none(),
            "кнопок нет — ветка `G` не выполняется вовсе"
        );

        // 2. И даже с НАСИЛЬНО открытыми кнопками отрядные в список ветки не
        // попадают: её список — `gSelectedObjects`, а там только одиночки.
        let forced = Buttons {
            guard: true,
            cancelguard: true,
            ..Buttons::default()
        };
        let press = guard_press(&members, &views, &forced).expect("кнопка «видима»");
        assert!(
            press.clear.is_empty(),
            "отрядным `_unit_ClearOrders` не достаётся: {:?}",
            press.clear
        );
        assert!(!press.enter_mode, "и режим курсора отрядным не взводится");

        // 3. Пустой `clear` спасает мир только пока ветка `input.rs` берёт
        // список ИМЕННО оттуда. Копировать её тело сюда бессмысленно (копия
        // разойдётся молча), поэтому проверяется сам исходник ветки.
        let src = include_str!("../input.rs");
        let at = src.find("Action::Guard => {").expect("ветка `G`");
        let end = src[at..].find("// R — ЗАЩЁЛКА").expect("конец ветки") + at;
        // Форма записи — дело rustfmt (одну строку он волен развернуть в три,
        // дописав висячую запятую), а тест сторожит СМЫСЛ: пробелы
        // схлопываются в один, висячая запятая перед скобкой снимается.
        let branch = src[at..end]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace(", }", " }")
            .replace(", )", " )");
        assert!(
            branch.contains("Command::ClearOrders { units: press.clear }"),
            "снятие охраны обязано брать список из `press.clear` и слать голый `_unit_ClearOrders`"
        );
        assert!(
            !branch.contains("Command::Stop"),
            "`_unit_Stop` (со сбросом STO) ветке `G` не принадлежит (N-K123)"
        );
        assert!(
            !branch.contains("units: selected"),
            "ни одна команда ветки не смеет уходить по `selected`: там отрядные"
        );
        assert_eq!(
            branch.matches("net.send_commands(").count(),
            1,
            "у ветки один выход в сеть — его и стережёт `press.clear`"
        );

        // 4. Наблюдаемое состояние: `Command::Stop`, попади в него отрядные,
        // отряд МЕНЯЕТ — значит фильтр не косметика (с N-K123 ветка шлёт
        // `ClearOrders`, но список всё так же обязан быть без отрядных).
        let mut idle = w.clone();
        idle.step(&[]);
        let mut stopped = w.clone();
        stopped.step(&[Command::Stop {
            units: members.clone(),
        }]);
        assert_ne!(
            stopped.squads, idle.squads,
            "Command::Stop по отряду обязан быть заметен — иначе тест ничего не стережёт"
        );
    }

    /// `G`: не охраняют — режим курсора; охраняют — снятие охраны; кнопок нет —
    /// клавиша молчит.
    #[test]
    fn guard_press_matches_the_two_entries() {
        let units = vec![
            unit(0, 1, None, sim::Stance::Normal),
            unit(1, 1, None, sim::Stance::Guard),
        ];
        let armed = |_: u16| true;

        let info = selection_info(&[id(0)], &units, false, armed);
        let b = buttons(&info, false);
        let press = guard_press(&[id(0)], &units, &b).expect("кнопка guard видима");
        assert!(press.enter_mode, "не охраняет — взводим режим курсора");
        assert!(press.clear.is_empty());

        let info = selection_info(&[id(1)], &units, false, armed);
        let b = buttons(&info, false);
        assert!(b.cancelguard && !b.guard);
        let press = guard_press(&[id(1)], &units, &b).expect("кнопка cancelguard видима");
        assert!(!press.enter_mode);
        assert_eq!(press.clear, vec![id(1)], "охраняющему — ClearOrders");

        // Смешанное по стойке выделение одного типа: ветка `cancelguard` даёт
        // и режим, и снятие — так буквально написан цикл (:355-364).
        let sel = vec![id(0), id(1)];
        let info = selection_info(&sel, &units, false, armed);
        let b = buttons(&info, false);
        let press = guard_press(&sel, &units, &b).expect("кнопка видима");
        assert!(press.enter_mode && press.clear == vec![id(1)]);

        // Выделено здание — кнопок нет, клавиша не делает ничего.
        let info = selection_info(&sel, &units, true, armed);
        let b = buttons(&info, false);
        assert!(guard_press(&sel, &units, &b).is_none());
    }

    /// Гейт клавиш строя `J`/`K`/`L` — ДОСЛОВНАЯ формула оригинала
    /// `(bsquadexists or bOfficer) and (not bmorethenonetype)`
    /// (`showunitcontrol.inc:1547-1549`, `:1596`, `:1602-1603`; тот же флаг
    /// гейтит клавишу, `onshortcut.inc:410-412`).
    ///
    /// Множитель однородности вернулся на место кирпичом N-C48: состав
    /// набирается РАДИУСОМ в мире, и в выделении стои́т один офицер, а не
    /// «офицер + барабанщик + рота». До него множитель приходилось снимать —
    /// снятое отступление `improvements.ron` `squad-search-radius-24`.
    ///
    /// Раскладка сверена с файлом: `J` → `squad|rank` (hotkeys.cfg:124-127),
    /// `K` → `squad|column` (:128-131), `L` → `squad|square` (:132-135), без
    /// модификаторов и без `Repeat`/`Up`. Записи ЖИВЫЕ (в `.inc` префикс
    /// `[*] = ;` — формат парсера, а не комментарий). Клавиш у клеток полосы
    /// состава и у пары «сжать/расширить» в конфиге НЕТ вовсе: `squad|*` там
    /// ровно пять записей (`:98`, `:102`, `:126`, `:130`, `:134`).
    #[test]
    fn formation_hotkey_gate_is_the_original_formula() {
        const TABLE: [(Key, FormationKind); 3] = [
            (Key::J, FormationKind::Line),
            (Key::K, FormationKind::Square),
            (Key::L, FormationKind::Kare),
        ];
        let shown = |b: &Buttons, kind| b.formation_visible(kind, Branch::Infantry);
        // Один офицер: выделение однородно, `bOfficer` истинно — кнопки есть.
        let lone = vec![unit(0, 0, None, sim::Stance::Normal)];
        let sel = vec![id(0)];
        let info = selection_info(&sel, &lone, false, |_| true);
        assert!(!info.more_than_one_type(), "один юнит — один вид");
        let btns = buttons(&info, true);
        for (key, kind) in TABLE {
            assert!(
                actions(key, Mods::default()).contains(&Action::Form(kind)),
                "{key:?} обязана поднимать {kind:?}"
            );
            assert!(shown(&btns, kind), "у офицера кнопка строя есть");
        }
        // Тот же юнит, но его sid не офицерский: `bofficerexists = false`.
        assert!(!shown(&buttons(&info, false), FormationKind::Line));

        // «Офицер + барабанщик + рота» — `bmorethenonetype` (`:388-389`), и
        // тройка гаснет целиком, даже если офицер в выделении есть.
        let mut mixed = vec![
            unit(0, 0, None, sim::Stance::Normal),
            unit(1, 1, None, sim::Stance::Normal),
        ];
        for i in 0..20u32 {
            mixed.push(unit(2 + i, 2, None, sim::Stance::Normal));
        }
        let msel: Vec<UnitId> = (0..mixed.len() as u32).map(id).collect();
        let minfo = selection_info(&msel, &mixed, false, |_| true);
        assert!(minfo.more_than_one_type());
        let mbtns = buttons(&minfo, true);
        for (_, kind) in TABLE {
            assert!(
                !shown(&mbtns, kind),
                "смешанное выделение гасит строй (`not bmorethenonetype`)"
            );
        }

        // Собранный отряд — второе слагаемое формулы: `bsquadexists` при
        // однородном выделении (`:1547`), офицера в нём уже не ищут.
        let squad = vec![
            unit(0, 2, Some(0), sim::Stance::Normal),
            unit(1, 2, Some(0), sim::Stance::Normal),
        ];
        let ssel = vec![id(0), id(1)];
        let sinfo = selection_info(&ssel, &squad, false, |_| true);
        assert!(
            !sinfo.more_than_one_type(),
            "один отряд — один вид (`:325`)"
        );
        assert!(shown(&buttons(&sinfo, false), FormationKind::Line));
    }

    /// Пополнение — клавиша `F` и только она (hotkeys.cfg:96-99: `Key = F`,
    /// `Action = squad|fill`, ни `AlternativeKey`, ни `Repeat`, ни `Up`),
    /// поэтому срабатывание на НАЖАТИИ и модификаторов не терпит.
    ///
    /// У роспуска (`:100-103`) `Key` ПУСТ — и это не порча файла: запись
    /// живая, `registershortcuts.inc:214-215` регистрирует её как
    /// `nohotkey<i>`, нажать её нельзя и в оригинале. Клавишу роспуску не
    /// выдумывать: зовёт его ТОЛЬКО кнопка панели.
    #[test]
    fn fill_is_f_and_disband_has_no_key_at_all() {
        assert!(actions(Key::F, Mods::new(false, false, false)).contains(&Action::Fill));
        assert_eq!(press_of(Action::Fill), Press::Down);
        for m in ALL_MODS
            .iter()
            .filter(|m| **m != Mods::new(false, false, false))
        {
            assert!(
                !actions(Key::F, *m).contains(&Action::Fill),
                "пополнение сработало с модификатором"
            );
        }
        let fill = HOTKEYS_CFG
            .iter()
            .find(|e| e.action == "squad|fill")
            .expect("запись пополнения");
        assert_eq!((fill.key, fill.alt, fill.press), ("F", "", Press::Down));
        let disband = HOTKEYS_CFG
            .iter()
            .find(|e| e.action == "squad|disband")
            .expect("запись роспуска");
        assert!(
            disband.key.is_empty() && disband.alt.is_empty(),
            "клавиши у роспуска нет и в оригинале (hotkeys.cfg:101)"
        );
        // Ветка у роспуска ЕСТЬ (кирпич N-C46), но поднимает её только
        // кнопка панели через `EmulateGUIShortcut`: клавиатурой она
        // недостижима, потому что `Key` записи пуст (сторож — соседний тест
        // `keyless_entries_are_unreachable`).
        assert_eq!(
            disband.ours,
            Some(Action::Disband),
            "роспуск зовёт кнопка панели ряда управления"
        );
        assert!(
            !ALL_KEYS
                .iter()
                .flat_map(|k| ALL_MODS.iter().map(move |m| (*k, *m)))
                .any(|(k, m)| actions(k, m).contains(&Action::Disband)),
            "роспуск достался клавише, хотя клавиши у записи нет"
        );
        assert!(
            !ALL_KEYS
                .iter()
                .flat_map(|k| ALL_MODS.iter().map(move |m| (*k, *m)))
                .any(|(k, m)| actions(k, m)
                    .iter()
                    .any(|a| *a == Action::Fill && k != Key::F)),
            "пополнение достижимо чужой клавишей"
        );
    }

    /// `Ctrl+F` — зашитый шорткат с фильтром `'Shift+Ctrl+Alt'`
    /// (`registershortcuts.inc:177`): поднимается ровно с одним `Ctrl`;
    /// `Ctrl+Shift+F` и `Ctrl+Alt+F` у оригинала не существуют. Голая `F` —
    /// `squad|fill` (hotkeys.cfg:96-99), тумана не трогает.
    #[test]
    fn fog_of_war_is_exactly_ctrl_f() {
        let ctrl = Mods::new(true, false, false);
        for m in ALL_MODS {
            let got = actions(Key::F, m).contains(&Action::FogOfWar);
            assert_eq!(got, m == ctrl, "{m:?}");
        }
        assert_eq!(actions(Key::F, Mods::default()), vec![Action::Fill]);

        let held_f = |k: Key| k == Key::F;
        let mut sc = Shortcuts::default();
        assert_eq!(sc.tick(&held_f, ctrl, false), vec![Action::FogOfWar]);
        assert!(
            sc.tick(&held_f, ctrl, false).is_empty(),
            "spiDown — один раз на фронт сличения"
        );
        // Дожали `Shift`: сличение порвалось; отпустили `Shift` — поднялось
        // заново, как у любого шортката с полным фильтром.
        assert!(sc
            .tick(&held_f, Mods::new(true, true, false), false)
            .is_empty());
        assert_eq!(sc.tick(&held_f, ctrl, false), vec![Action::FogOfWar]);
    }

    /// `P` несёт ДВА шортката: запись файла `build|%com%por` (hotkeys.cfg:67-70)
    /// и зашитый «развернуть палитру» (`registershortcuts.inc:182`). Оба —
    /// голая `P` с полным фильтром; порядок движковый, с хвоста списка:
    /// файл зарегистрирован ПОСЛЕ зашитых (`:187-221` против `:9-182`) и
    /// потому сличается первым. С любым модификатором палитра молчит.
    #[test]
    fn p_raises_the_port_entry_and_then_the_palette() {
        assert_eq!(
            actions(Key::P, Mods::default()),
            vec![Action::Build("%com%por"), Action::PlaceUnitsMaximize]
        );
        for m in ALL_MODS.into_iter().filter(|m| *m != Mods::default()) {
            assert!(
                !actions(Key::P, m).contains(&Action::PlaceUnitsMaximize),
                "{m:?}"
            );
        }
        let head: Vec<String> = registered(None)
            .take(BUILTINS.len())
            .map(|r| r.name.into_owned())
            .collect();
        let builtins: Vec<String> = BUILTINS.iter().map(|b| b.binding().to_string()).collect();
        assert_eq!(head, builtins, "зашитые — в голове списка движка");
        assert!(
            registered(None).all(|r| r.index < REGISTERED),
            "индекс состояния в пределах массива"
        );
    }

    /// Гейт `FUN_00867f24()->[0x170] & 2` (`cossacks.c:440725-440726`): пока
    /// фокус у элемента, принимающего клавиатуру (поле ввода), ветка нажатия
    /// не работает ВООБЩЕ — третья ветка (`:440750-440772`) требует
    /// `+0x21 != 0` во внешнем предикате, а это первый аргумент регистрации,
    /// `False` у всех (`registershortcuts.inc:9-182`, `:187-221`). Ветка
    /// отпускания стоит ДО гейта и живёт.
    #[test]
    fn typing_silences_the_press_branch_but_not_the_release() {
        let settings = Action::MainMenu(MenuItem::Settings);
        let stand = Action::StandGround(true);
        let held_s = |k: Key| k == Key::S;
        let up = |_: Key| false;
        let none = Mods::default();

        // Печатаем `S` в поле: ни стойки, ни (после отпускания) пункта меню —
        // состояние сличения так и не поднялось.
        let mut sc = Shortcuts::default();
        assert!(sc.tick(&held_s, none, true).is_empty(), "нажатие молчит");
        assert!(sc.tick(&up, none, true).is_empty(), "отпускать нечего");

        // Нажали до фокуса, отпустили уже в поле: отпускание живёт.
        let mut sc = Shortcuts::default();
        assert!(sc.tick(&held_s, none, false).contains(&stand));
        assert!(
            sc.tick(&up, none, true).contains(&settings),
            "ветка отпускания — до гейта"
        );

        // Держали клавишу, пока фокус был в поле; фокус ушёл — восходящий
        // фронт сличения, как у любого «сличение поднялось».
        let mut sc = Shortcuts::default();
        assert!(sc.tick(&held_s, none, true).is_empty());
        assert!(sc.tick(&held_s, none, false).contains(&stand));
    }

    // ---- N-C20d: переназначения экрана настроек -------------------------

    /// Без переопределений `registered(Some(&empty))` — то же самое, что
    /// `registered(None)`: пустая карта не меняет ни одной строки.
    #[test]
    fn empty_overrides_behave_like_no_overrides() {
        let empty = Overrides::new();
        let with: Vec<String> = registered(Some(&empty))
            .map(|r| r.name.into_owned())
            .collect();
        let without: Vec<String> = registered(None).map(|r| r.name.into_owned()).collect();
        assert_eq!(with, without);
    }

    /// Перевязка `build|%nat%cen` с `C` на `Ctrl+Shift+Alt+A` —
    /// `actions_with_overrides` слышит новую клавишу, а не `C`. Комбинация с
    /// тремя модификаторами взята нарочно: ни одна из 55 записей поставки не
    /// требует больше двух (максимум в файле — `Ctrl+Alt+A`/`Ctrl+Shift+A`,
    /// `select|militaryunits`, controls.md §3.2), так что она заведомо не
    /// пересекается ни с одним умолчанием.
    #[test]
    fn rebound_key_replaces_the_default_in_actions() {
        let mods_all = Mods::new(true, true, true);
        let name = key_name(Key::A, mods_all);
        let mut overrides = Overrides::new();
        overrides.insert(
            "build|%nat%cen".to_string(),
            Rebind {
                key: name,
                alt: String::new(),
            },
        );
        let none = Mods::default();
        assert!(actions_with_overrides(Key::A, mods_all, &overrides)
            .contains(&Action::Build("%nat%cen")));
        assert!(
            !actions_with_overrides(Key::C, none, &overrides).contains(&Action::Build("%nat%cen"))
        );
        // Умолчание нетронуто: без карты (или с пустой) `C` работает как раньше.
        assert!(actions(Key::C, none).contains(&Action::Build("%nat%cen")));
    }

    /// То же самое через живой такт [`Shortcuts::tick_with_overrides`] — не
    /// только выборка `actions`, но и весь автомат «нажатие/отпускание».
    #[test]
    fn tick_with_overrides_follows_the_live_rebind() {
        let mods_all = Mods::new(true, true, true);
        let name = key_name(Key::A, mods_all);
        let mut overrides = Overrides::new();
        overrides.insert(
            "build|%nat%cen".to_string(),
            Rebind {
                key: name,
                alt: String::new(),
            },
        );
        let mut sc = Shortcuts::default();
        let held = |k: Key| k == Key::A;
        assert!(sc
            .tick_with_overrides(&held, mods_all, false, &overrides)
            .contains(&Action::Build("%nat%cen")));
    }

    /// `IsValidKey`: `P` голым запрещён (зашит под палитру), `Ctrl+P` —
    /// разрешён (в списке комбинаций его нет, `hotkeysettings.inc:78-118`).
    #[test]
    fn bare_p_is_forbidden_but_ctrl_p_is_not() {
        assert!(!is_valid_key("P"));
        assert!(is_valid_key("Ctrl+P"));
        assert!(is_valid_key("Ctrl+Shift+A"));
        assert!(!is_valid_key("Ctrl+S"));
    }

    /// `IsKeyAlreadySet` по группам (§8.3 п.3, `hotkeysettings.inc:173-219`):
    /// клавиша, занятая внутри группы `event`, не видна группам
    /// `build`/`unit`/`select` — ровно как `S` легально стоит и на
    /// `build|%nat%sta`, и на `unit|standground` в поставке
    /// (hotkeys.cfg:24, 89).
    ///
    /// `V` взята нарочно: в поставке эта буква не занята НИ ОДНОЙ из 55
    /// записей (сверено с полной таблицей `controls.md` §3.2) — конфликт
    /// ниже целиком от нашей же вставки через [`apply_assign`], а не от
    /// случайного совпадения с умолчанием.
    #[test]
    fn conflicts_are_scoped_to_the_group_not_global() {
        let mut overrides = Overrides::new();
        apply_assign(
            &mut overrides,
            "event|eventmainmenu|bcampaign",
            false,
            "V".to_string(),
        );
        // Внутри группы `event` — конфликт: другая запись event уже держит `V`.
        assert!(is_key_already_set(
            "event|eventmainmenu|brandommap",
            "V",
            &overrides
        ));
        // В `build`/`unit`/`select` эта `V` не видна вовсе: пересечения групп нет.
        assert!(!is_key_already_set("build|%nat%hou", "V", &overrides));
        assert!(!is_key_already_set("unit|standground", "V", &overrides));
        assert!(!is_key_already_set("select|allunits", "V", &overrides));

        // А вот назначить `C` (уже занята `build|%nat%cen`) другой постройке —
        // конфликт: обе в группе `build`.
        assert!(is_key_already_set("build|%nat%hou", "C", &overrides));
        assert!(matches!(
            try_assign("build|%nat%hou", "C", &overrides),
            Assign::Conflict
        ));
    }

    /// Переназначение `%com%gol` копируется в `%com%iro`/`%com%coa`
    /// (`hotkeysettings.inc:271-275`), а снятие правым кликом — нет
    /// ([`clear_binding`], `eventsettings.inc:904-922`).
    #[test]
    fn mine_shaft_shares_the_key_only_on_assignment() {
        let mut overrides = Overrides::new();
        apply_assign(&mut overrides, "build|%com%gol", false, "V".to_string());
        assert_eq!(overrides["build|%com%gol"].key, "V");
        assert_eq!(overrides["build|%com%iro"].key, "V");
        assert_eq!(overrides["build|%com%coa"].key, "V");

        clear_binding(&mut overrides, "build|%com%gol", false);
        assert_eq!(overrides["build|%com%gol"].key, "");
        // Правый клик по `gol` не трогает соседей — асимметрия оригинала.
        assert_eq!(overrides["build|%com%iro"].key, "V");
        assert_eq!(overrides["build|%com%coa"].key, "V");
    }

    /// Переназначение той же клавиши, что уже стоит на редактируемой строке,
    /// — тоже конфликт: `IsKeyAlreadySet` не пропускает саму себя
    /// (`hotkeysettings.inc:176-178` не исключает `i = gint_gui_hotkeytoedit`
    /// из обхода). Воспроизведено буквально, это квирк оригинала.
    #[test]
    fn reassigning_the_same_key_to_itself_is_still_a_conflict() {
        let overrides = Overrides::new();
        assert!(is_key_already_set("build|%nat%cen", "C", &overrides));
    }

    /// `event|*` — единственная группа, что конфликтует ТОЛЬКО сама с собой
    /// (§8.3 п.3): клавиша, занятая в `build`, для события невидима, а внутри
    /// `event` конфликт по-прежнему живой.
    #[test]
    fn event_group_conflicts_only_with_itself() {
        let mut overrides = Overrides::new();
        apply_assign(&mut overrides, "build|%nat%hou", false, "V".to_string());
        // `build` ушёл на `V` — группа `event` этого не видит.
        assert!(!is_key_already_set(
            "event|eventmainmenu|brandommap",
            "V",
            &overrides
        ));
        // ...а внутри `build` конфликт по-прежнему живой.
        assert!(is_key_already_set("build|%nat%tem", "V", &overrides));
        // Свести `bcampaign` (умолчание `C`) на `R` — конфликт с `brandommap`,
        // они обе в группе `event`.
        apply_assign(
            &mut overrides,
            "event|eventmainmenu|bcampaign",
            false,
            "R".to_string(),
        );
        assert!(is_key_already_set(
            "event|eventmainmenu|brandommap",
            "R",
            &overrides
        ));
    }
}

#[cfg(test)]
mod builtin_tests {
    use super::*;

    #[test]
    fn builtin_key_edges_for_all_eight_masks() {
        assert_eq!(BUILTINS.len(), 47 + 2);
        for row in &BUILTINS[..47] {
            let (required, base) = split_shortcut(row.binding());
            let key = Key::by_name(base).expect("known key");
            assert_eq!(key.name(), base);
            for mask in 0..8 {
                let mods = Mods::new(mask & 1 != 0, mask & 2 != 0, mask & 4 != 0);
                let mut sc = Shortcuts::default();
                let down = |k| k == key;
                let on = sc.tick(&down, mods, false);
                assert_eq!(
                    on.contains(&row.ours),
                    required == mods && row.press != Press::Up,
                    "{} mask={mask}",
                    row.name
                );
                assert!(sc.tick(&down, mods, false).is_empty());
                let off = sc.tick(&|_| false, mods, false);
                assert_eq!(
                    off.contains(&row.ours),
                    required == mods && row.press == Press::Up,
                    "{} mask={mask}",
                    row.name
                );
                assert!(sc.tick(&down, mods, true).is_empty());
            }
        }
    }

    #[test]
    fn builtin_modifier_transitions_dont_need_a_second_keypress() {
        let mut sc = Shortcuts::default();
        let ctrl = Mods::new(true, false, false);
        let bare = Mods::default();
        let home = |k| k == Key::Home;
        assert_eq!(
            sc.tick(&home, ctrl, false),
            [Action::Home { instant: true }]
        );
        assert_eq!(
            sc.tick(&home, bare, false),
            [Action::Home { instant: false }]
        );
        let space = |k| k == Key::Space;
        assert_eq!(sc.tick(&space, bare, false), [Action::CenterSelection]);
        assert_eq!(sc.tick(&space, ctrl, true), [Action::ReleaseSpace]);
        let page = |k| k == Key::PageUp;
        assert_eq!(sc.tick(&page, ctrl, false), [Action::FocusUp]);
        assert!(!sc.builtin_held(Action::PageUp));
        assert_eq!(sc.tick(&page, bare, false), [Action::PageUp]);
        assert!(sc.builtin_held(Action::PageUp));
    }
}
