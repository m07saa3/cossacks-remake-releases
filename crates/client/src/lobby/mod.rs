//! Экран лобби «Случайная карта» — наш `ShowCustomGame`
//! (`data/gui/menu.inc/showcustomgame.inc:250-1303`).
//!
//! Разбор оригинала — `docs/spec/game-lobby.md` (раскладка, полные списки
//! значений, разобранные баги), геометрия — `docs/spec/gui-widgets.md` §5.3.
//! Экран собирает партию целиком: восемь строк игроков (кто играет, за кого, в
//! чьей команде, каким цветом), шесть списков панели «Настройки», двухуровневый
//! список «Дополнительные опции» и пустая панель `s_6` справа снизу.
//!
//! Три решения владельца, которые тут видно:
//!
//! * **`lobby-fixes`** (`coverage/improvements.ron`, решения ТЗ §23.2-3, §23.6):
//!   «Случайно» в стартовых ресурсах РАЗЫГРЫВАЕТСЯ (оригинал молча давал
//!   миллион), подписи уровней ИИ честные и пятый уровень (`impossible`)
//!   доступен, готовность нулевого слота считается наравне с остальными.
//! * **правая нижняя панель ПУСТАЯ** (§23.1, `lobby-map-preview` = `rejected`):
//!   ни превью, ни описания карты — ровно как в оригинале.
//! * **сетевой слой выключаемый** (§23.4): раскладка знает про 11 строк, чат,
//!   колонки «Побед/Пинг/Готов» и третью кнопку, но [`LobbyState::online`]
//!   включается в предматчевой комнате LAN. «Скорость игры» остаётся в лобби (§23.5).
//!
//! «Вид рельефа» и «Сезон» показываются сразу (§26.4), даже пока сами опции
//! ещё не действуют в ядре.
//!
//! Кнопка «Начать игру» поднимает хост-поток со сценарием
//! [`server::Scenario::Match`] и подключает нас слотом 0 (host & play).

//!
//! **Карта файла** (кирпич N-T2 — механическое дробление, поведение не
//! менялось): здесь общее — константы оригинала, геометрия окна и таблицы
//! значений; слоты и состояние экрана — [`state`], списки и подписи
//! комбобоксов — [`lists`], цвета и розыгрыш «Случайно» — [`rules`], сборка
//! [`server::HostArgs`] — [`host`], раскладка и система `sync` — [`screen`],
//! дерево узлов — [`tree`], реакции на клик — [`clicks`].

mod cache;
mod clicks;
mod host;
mod lists;
mod room;
mod rules;
mod screen;
mod state;
mod tree;

pub(crate) use cache::prepare_match;
pub(crate) use clicks::*;
pub(crate) use host::*;
pub(crate) use lists::*;
pub(crate) use room::*;
pub(crate) use rules::*;
pub(crate) use screen::*;
pub(crate) use state::*;
use tree::*;

#[cfg(test)]
mod tests;

use crate::bitfont::BitFonts;
use crate::hudatlas::HudAtlasRes;
use crate::menu::{self, MenuEnt, MenuState, Screen};
use crate::ui::{self, UiFont};
use crate::widgets::{self, ComboBox};
use crate::GameDirRes;
use bevy::prelude::*;
use client::logic::playercolor;
use std::path::Path;

// ---- константы оригинала (dmscript.global, спека §15) ----------------------

/// `gc_MaxPlayerCount` (`dmscript.global:97`) — размер массива слотов.
pub const MAX_PLAYER_COUNT: usize = 12;
/// `gc_MaxNonSpectatorsCount` (`:98`) — потолок играющих.
pub const MAX_NON_SPECTATORS: usize = 8;
/// Строк игроков: оффлайн `maxplayercount-1 = 8`, онлайн 11
/// (`showcustomgame.inc:269-280`, `:560`).
pub const OFFLINE_ROWS: usize = 8;
pub const ONLINE_ROWS: usize = 11;
/// `gc_MaxCountryCount` (`:120`) — и число наций, и тег строки «Случайно».
pub const RANDOM_CID: u8 = 24;
/// Наибольшая команда лобби: `FillComboBoxTeams` кладёт «-» и 1..4
/// (`showcustomgame.inc:117-128`).
pub const MAX_TEAM: u8 = 4;
/// Порог показа «-»: `team > gc_MaxNonSpectatorsCount div 2`
/// (`showcustomgame.inc:689-690`).
pub const TEAM_SELF_THRESHOLD: u8 = 4;

// ---- геометрия оригинала (showcustomgame.inc, спека §5.3) ------------------

/// Окно экрана: `cWidth = 1018+20`, `cHeight = 750` (`:344-346`).
pub const WINDOW_W: f32 = 1038.0;
pub const WINDOW_H: f32 = 750.0;
/// Первая строка игроков и шаг между строками (`:558-760`).
pub const ROW_Y0: f32 = 103.0;
pub const ROW_STEP: f32 = 29.0;
/// Колонки строки игрока: имя, нация, команда, цвет (`:558-760`).
pub const COL_NAME_X: f32 = 71.0;
pub const COL_NATION_X: f32 = 311.0;
pub const COL_TEAM_X: f32 = 551.0;
pub const COL_COLOR_X: f32 = 598.0;
/// Ширины колонок: комбобоксы имени и нации 222, команды 37, флажок цвета 31.
pub const NAME_W: f32 = 222.0;
pub const NATION_W: f32 = 222.0;
pub const TEAM_W: f32 = 37.0;
pub const COLOR_W: f32 = 31.0;
/// Правая колонка настроек: метки на 686, комбобоксы на 825 шириной 145
/// (`:758-826`).
pub const SETTINGS_LABEL_X: f32 = 686.0;
pub const SETTINGS_COMBO_X: f32 = 825.0;
pub const SETTINGS_COMBO_W: f32 = 145.0;
/// Селектор доп. опций (`:838`) и список его значений (`:1068`).
pub const ADD_SELECTOR_X: f32 = 683.0;
pub const ADD_SELECTOR_W: f32 = 287.0;
pub const ADD_VALUES_X: f32 = 705.0;
pub const ADD_VALUES_W: f32 = 265.0;
/// Обрезка строки селектора: до `elmw − 32`, затем `'...'` (`:988-1002`).
pub const ADD_SELECTOR_TEXT_W: f32 = ADD_SELECTOR_W - 32.0;
/// Нижний ряд кнопок: `btn.medium` шириной 268, `posY = −43`, центры на ∓134
/// (`:362-438`).
pub const BTN_W: f32 = 268.0;
pub const BTN_DX: f32 = 134.0;
pub const BTN_BOTTOM: f32 = 43.0;
/// Подписи нижних кнопок — `serif12` (`:423`, `:430`, `:438`), а не шрифт
/// виджет-слоя по умолчанию.
pub const BTN_LABEL_FONT: &str = "serif12";
/// `UserBlend` приглушённой кнопки (`:425`, `:431`, `:439`).
pub const BTN_DIM_BLEND: f32 = 0.7;

/// Смещение центра кнопки `n` от середины окна:
/// `posX = −floor(268·(btncount−1)/2) + 268·n` (`:365-367`). Оффлайн
/// (`count = 2`) даёт ровно ∓[`BTN_DX`].
pub fn button_dx(n: usize, count: usize) -> f32 {
    -(BTN_DX * count.saturating_sub(1) as f32).floor() + BTN_W * n as f32
}
/// Шапки секций и панели декоративного каркаса (`:457-509`, спека §5.3).
pub const HEAD_Y: f32 = 57.0;
pub const PANEL_Y: f32 = 94.0;
/// Подпись окна внутри плашки `mainframe.header` (546×46): по центру плашки
/// со смещением (9, 3) (`showcustomgame.inc:356`). По вертикали у нашего
/// растрового шрифта своё ведущее поле, поэтому смещение узла — замеренная
/// константа, а не (46 − высота)/2 + 3.
pub const TITLE_TEXT_DX: f32 = 9.0;
pub const TITLE_TEXT_DY: f32 = 14.0;
/// Крестик `bback`: `btn.close` правым краем на `ширина окна + 4`, верхом на
/// −4 (`showcustomgame.inc:362`, `halParentRightWidth/valParentTop`).
pub const CLOSE_DX: f32 = 4.0;
pub const CLOSE_DY: f32 = -4.0;

/// Подпись внутри шапки секции стоит `valParentMiddle` в полосе 32 px
/// (`:459`, `:466-473`, `:484`). У нашего растрового шрифта глиф начинается
/// на 3 px ниже верха узла, поэтому смещение узла 6, а не 9: на эталоне
/// владельца верх глифа «Игроки» лежит на y = 66 внутри окна.
pub const HEAD_TEXT_DY: f32 = 6.0;
/// Высота панели игроков: `222 + cPanelAddHeight(23)` оффлайн,
/// `222 + 103` онлайн (`:269-280`).
pub const PANEL_ADD_HEIGHT: f32 = 23.0;
pub const PANEL_ADD_HEIGHT_ONLINE: f32 = 103.0;
/// Пустая панель `s_6` (`:504`): (674, 384), 303×254 — решение §23.1
/// оставляет её пустой, как в оригинале.
pub const EMPTY_PANEL: (f32, f32, f32, f32) = (674.0, 384.0, 303.0, 254.0);

// ---- таблицы значений (спека §4.3, §8, §9) ---------------------------------

/// Уровни ИИ. **`lobby-fixes` п.2**: у оригинала список сдвинут — подпись
/// «Нормальный» стоит на `gc_player_difficulty_easy`, «Невозможный» на
/// `veryhard`, а настоящий максимум `impossible` из лобби недостижим
/// (`showcustomgame.inc:73-86`, `ai-skirmish.md` §«Сложность»). Мы показываем
/// ЧЕСТНОЕ соответствие и пятый уровень; ключи локали при этом сдвинуты на
/// свои места, «Лёгкому» строки в `gui.txt` нет вовсе.
pub const AI_LEVELS: [(&str, &str); 5] = [
    ("", "Легкий"),                    // 0 easy
    ("difficulty.1", "Нормальный"),    // 1 normal
    ("difficulty.2", "Тяжелый"),       // 2 hard
    ("difficulty.3", "Очень тяжелый"), // 3 veryhard
    ("difficulty.4", "Невозможный"),   // 4 impossible
];

/// Номер набора стартовой расстановки → (ключ локали, запасное название).
/// Ключи — `gc_mapsettings_startingunits_*` (`showcustomgame.inc:1074-1088`);
/// у наборов 10..13 строка живёт в таблице `new` (`:1091-1094`).
pub const START_SETS: [&str; 14] = [
    "default",
    "armysmall",
    "armymedium",
    "armylarge",
    "peasantslot",
    "differentnations",
    "towers",
    "cannons",
    "cannonsandhowitzers",
    "barrack18",
    "barrack17",
    "village",
    "logcabins",
    "union",
];
/// Начиная с этого индекса подписи наборов берутся из `new`, а не из `gui`.
pub const START_SETS_NEW_FROM: usize = 10;

/// «Стартовые ресурсы» `gen.resourcestart` (`FillComboBoxResources`, `:205-218`):
/// 0..3 из `gui`, 4 — «Случайно» (`gui|text.random`).
pub const RESOURCE_STARTS: usize = 4;
/// «Ресурсы» — плотность залежей (`FillComboBoxResourceMines`, `:219-232`).
pub const RESOURCE_MINES: usize = 3;
/// «Тип карты» (`FillComboBoxTerrainTypes`, `:141-158`): 9 типов + «Случайно».
/// Тексты 0..5 — из `gui`, 6..8 — из `new` (ЛОВУШКА: в `gui` те же ключи несут
/// другие значения, спека §8.2).
pub const TERRAIN_TYPES: usize = 9;
pub const TERRAIN_TYPES_NEW_FROM: usize = 6;
/// «Вид рельефа» (`FillComboBoxReliefTypes`, `:159-172`): 5 + «Случайно».
/// `randommap.relieftype.5` («Пустыня») в список НЕ входит — она подпись
/// сезона-пустыни.
pub const RELIEF_TYPES: usize = 5;
/// «Размер карты» (`FillComboBoxMapSize`, `:233-249`) — единственный список,
/// где тег не равен индексу: (тег, ключ `new`, тайлов).
pub const MAP_SIZES: [(i32, &str, u32); 4] = [
    (3, "map.size.tiny", 256),
    (0, "map.size.normal", 320),
    (1, "map.size.large", 480),
    (2, "map.size.huge", 640),
];
/// «Сезон» (`FillComboBoxSeasons`, `:173-204`): тег 1 не используется никогда,
/// «Случайно» — тег −1. Зима и пустыня гейтятся DLC.
pub const SEASON_SUMMER: i32 = 0;
pub const SEASON_WINTER: i32 = 2;
pub const SEASON_DESERT: i32 = 3;
pub const SEASON_RANDOM: i32 = -1;

/// `bAllowWinter` / `bAllowDesert` (`showcustomgame.inc:43-46`): зима — DLC2
/// или Deluxe, пустыня — DLC3 или Deluxe.
pub fn allow_winter(dlcs: u8) -> bool {
    dlcs & (data::nation::dlc::DLC2 | data::nation::dlc::DELUXE) != 0
}
pub fn allow_desert(dlcs: u8) -> bool {
    dlcs & (data::nation::dlc::DLC3 | data::nation::dlc::DELUXE) != 0
}

/// Порядок строк комбобокса мирного времени: коды идут по возрастанию, но
/// 15 минут ВСТАВЛЕНЫ после 10 (`:1147-1150`). Код 10 (`_reserved`) в списке нет.
pub const PEACETIME_ORDER: [u8; 11] = [0, 1, 11, 2, 3, 4, 5, 6, 7, 8, 9];
/// Лимиты населения тегов 1..8 (`dmscript.global:1090-1097`).
pub const POPULATION_LIMITS: [u32; 8] = [500, 750, 1000, 1500, 2200, 3000, 5000, 8000];

/// Строки селектора «Дополнительные опции» (`:833-1014`, спека §9.1):
/// (таблица локали, ключ заголовка, запасной текст).
pub const ADD_OPTIONS: [(&str, &str, &str); 11] = [
    ("gui", "randommap.settings.startingunits", "Стартовые опции"),
    ("gui", "randommap.settings.balloon", "Опции монгольфьера"),
    ("gui", "randommap.settings.cannons", "Пушки"),
    ("gui", "randommap.settings.peacetime", "Время мира"),
    ("gui", "randommap.settings.century18", "Опции 18 века"),
    ("gui", "randommap.settings.capture", "Захват"),
    ("gui", "randommap.settings.marketdip", "Дип. центр и рынок"),
    ("gui", "randommap.settings.teams", "Союзники"),
    ("gui", "randommap.settings.limit", "Лимит населения"),
    ("tools", "CFG.PROFILE.GAMESPEED", "Скорость игры"),
    ("gui", "randommap.settings.adviserassistant", "Помощник"),
];
/// `cAdditionalSettingsCount` (`:833-837`): «Помощник» видна только сетевому
/// клиенту или владельцу DLC `exp1`.
pub const ADD_OPTIONS_BASE: usize = 10;

/// Суффиксы значений опций (`:1071-1273`). Пустая строка = значение считается
/// не по ключу (лимит населения, скорость игры, мирное время).
const VAL_BALLOON: [&str; 3] = ["default", "no", "with"];
const VAL_CANNONS: [&str; 3] = ["default", "nocannonstowerswalls", "expensivecannons"];
const VAL_CENTURY: [&str; 3] = ["default", "no", "with"];
const VAL_CAPTURE: [&str; 4] = [
    "default",
    "nopeasants",
    "nocenterspeasants",
    "onlyartillery",
];
const VAL_MARKETDIP: [&str; 5] = ["default", "nodip", "nomarket", "noboth", "expensivemercs"];
/// `expensivemercs` — единственная строка списка из таблицы `new` (`:1190-1193`).
const VAL_MARKETDIP_NEW_FROM: usize = 4;
const VAL_TEAMS: [&str; 2] = ["default", "nearby"];
const VAL_ADVISER: [&str; 2] = ["default", "without"];
/// Скорость игры: три фиксированных режима (ADR-0009 от 21.12.2026).
const VAL_GAMESPEED: [(i32, &str); 3] = [(0, "0"), (1, "1"), (2, "2")];
