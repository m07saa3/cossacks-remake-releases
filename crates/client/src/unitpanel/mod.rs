//! Нижняя левая панель матча — `ShowUnitControl` оригинала: слева параметры
//! выделенного объекта (`client.selection-panel`), справа сетка иконок
//! (`client.production-panel`).
//!
//! Разбор и все числа — `docs/spec/hud.md` §5, источник —
//! `data/gui/menu.inc/showunitcontrol.inc` (раскладка) и
//! `eventunitcontrol.inc` (реакции на клик). Картинки — вырезки из BMP-атласа
//! `hud.mat` ([`crate::hudatlas`]); геометрия сверена с эталоном
//! `asset-cache/reference/game.hud.reference.png` корреляцией (средняя |ΔRGB|
//! по непрозрачным пикселям, перебор смещения ±4):
//!
//! | материал | позиция | разница |
//! |---|---|---|
//! | `unitpanel.leftbackground` | (0, 876) | 7.8 (поверх идут портрет и текст) |
//! | `unitpanel.rightbackground` | (209, 876) | 19.4 (поверх — 18 иконок) |
//! | `unitpanel.rightframe` | (471, 867) | 0.04 |
//! | `unitpanel.bottomframe` | (0, 1012) | 4.4 |
//! | `icons.bld.mil` (слот 1,0) | (266, 877) | 0.000 |
//! | `icons.bld.cen` (слот 2,2) | (312, 971) | 0.000 |
//! | `icons.weapon.2` (урон) | (81, 888) | 0.12 |
//! | `icons.defence.*` (защита) | (15\|81\|147, 959\|988) | 0.20 |
//!
//! Что важно знать читателю:
//!
//! * **`UserBlend` — множитель АЛЬФЫ, а не цвета.** Проверено на эталоне по
//!   гаснущим иконкам защиты: модель `bg·(1−α·blend) + icon·α·blend` даёт
//!   среднюю разницу 0.20, модель «умножить цвет» — 1.8…4.8, без затемнения —
//!   79…116. Поэтому затемнение делается `ImageNode::color = srgba(1,1,1,b)`.
//! * **Рамка `btn.56x56.frame` не рисуется** — материал битый (hud.md §3.3),
//!   и на эталоне иконки сходятся именно при невидимой рамке.
//! * **`gc_valBottomHeight` считает от нижней кромки ЭКРАНА, а не родителя** —
//!   `unitpanel.bottomframe` стоит в (0, viewerHeight−15) = (0, 1012).
//! * **Сетка построек крестьянина живёт в справочнике наций**, а не в ядре:
//!   у `UnitClass` нет `fixedproduce`. Берём её из [`sim::nation`] по нации
//!   игрока (`PlayerState::nation`), как оригинал берёт по `TObj(pobj).cid`.
//! * **Доступность спрашиваем у ЯДРА** ([`sim::access`], [`sim::upgrade`]), а
//!   не считаем сами: иначе панель разъедется с решением симуляции (то же
//!   правило, что у превью постройки).
//! * **Сетка одна на найм и на АПГРЕЙДЫ** (`bshowproduce` и `bshowupgrade` —
//!   два независимых флага одного `elmControl`, `:645-646`): клетки берутся из
//!   `fixedproduce` и из [`sim::UpgradeDef`] и в данных наций не пересекаются
//!   (тест `upgrade_cells_never_collide_with_produce`). Кнопка «построить
//!   ворота» — частный случай апгрейда, а не отдельная ветка.
//! * **Счётчик фрагов — свойство ВЫДЕЛЕНИЯ, а не показанного объекта**:
//!   `sumkills` оригинала складывается по всем выделенным отрядам и одиночкам
//!   (`:199`, `:309-386`), поэтому его считает [`client::logic::killcount`] по
//!   миру, а панель только рисует ряд `icons.kills` при `sumkills > 0`.
//! * Курсор над панелью определяется геометрически — узлы носят
//!   [`crate::resbar::HudUi`], клики по клеткам ловятся `ComputedNode`.

//!
//! **Карта файла** (кирпич N-T2 — механическое дробление, поведение не
//! менялось): здесь общее — геометрия, маркеры узлов, тень текста; кадр
//! панели — [`model`], сборка кадра из мира — [`build`], дерево узлов —
//! [`tree`], системы `update`/`click`/`place`/`wall_input` — [`systems`],
//! тексты подсказок — [`hints`], общее окно — [`crate::hint`].

mod build;
mod hints;
mod market;
mod model;
mod systems;
mod tree;

use build::*;
use hints::*;
pub(crate) use market::{click_market, setup_market, update_market};
pub(crate) use model::*;
pub(crate) use systems::*;
pub(crate) use tree::*;

#[cfg(test)]
mod tests_catalog;
#[cfg(test)]
mod tests_control;
#[cfg(test)]
mod tests_gate;
#[cfg(test)]
mod tests_hint;
#[cfg(test)]
mod tests_idle;
#[cfg(test)]
mod tests_info;
#[cfg(test)]
mod tests_inside;
#[cfg(test)]
mod tests_layout;
#[cfg(test)]
mod tests_multisel;
#[cfg(test)]
mod tests_produce;
#[cfg(test)]
mod tests_squads;
#[cfg(test)]
mod tests_upgrades;

use crate::bitfont::{BitFonts, BitText};
use crate::game::{Game, NetRes};
use crate::hudatlas::HudAtlasRes;
use crate::input::SelRes;
use crate::logmsg::LogRes;
use crate::pause::PauseRes;
use crate::resbar::IdleKind;
use crate::ui::{self, UiFont, UiSerif};
use crate::GameEnt;
use bevy::prelude::*;
use client::logic::hotkeys;
use client::logic::orders;
use client::logic::walls::{self, WallDraft};
use sim::formation::Branch;
use sim::{access::Access, BuildingId, Command, FormationKind, UnitId};

// ---- геометрия оригинала (showunitcontrol.inc:49-70, 586-593) ----

/// `cParentSizeY` (`:109`) — высота корня панели.
const PANEL_H: f32 = 151.0;
/// `posY = -9` корня при `valBottomHeight` (`:586`).
const PANEL_BOTTOM: f32 = 9.0;
/// `elmParams` — левый блок 209×142 (`:590`).
const PARAMS_W: f32 = 209.0;
const PARAMS_H: f32 = 142.0;
/// Левый блок прижат к низу корня (`valParentBottomHeight`).
const PARAMS_TOP: f32 = PANEL_H - PARAMS_H;
/// `cIconSize` (`:49`).
const ICON: f32 = 46.0;
/// `cIconMarginY` (`:52`); по X margin нулевой.
const ICON_MARGIN_Y: f32 = 1.0;
/// `cControlMarginLeft` / `cControlMarginTop` (`:54-55`).
const CONTROL_LEFT: f32 = 8.0;
const CONTROL_TOP: f32 = -2.0;
/// Иконка внутри клетки — `(+3, +3)` (`:995`, `:1198`, `:1308`).
const CELL_ICON_OFF: f32 = 3.0;
/// Хвост правого блока за последним столбцом (`:1997`).
const CONTROL_TAIL: f32 = 11.0;
/// Ширина материала правого фона (обрезаем ЛЕВУЮ часть — так работает
/// `_gui_CreateTileScaleImage`, gui.script:465-499).
const CONTROL_BG_W: f32 = 1663.0;
/// `cParamIconSize` / `cParamIconMargin` (`:69-70`).
const PARAM_ICON: f32 = 24.0;
const PARAM_ICON_MARGIN: f32 = 5.0;
/// `cParamProtectionRowOffset` / `cParamProtectionRowBase` (`:59-60`).
const PARAM_ROW_OFF: f32 = 66.0;
const PARAM_ROW_BASE: f32 = 15.0;
/// `cParamDmgShieldXOff` (`:62`) — общая добавка к X у рядов урона, щита и
/// убийств. В поставке ноль, но в формулах оригинала стоит явным слагаемым
/// (`:758`, `:785`, `:799`), поэтому держим его отдельно, а не растворяем.
const PARAM_DMG_SHIELD_X: f32 = 0.0;
/// `cParamMarginTop` (`:67`) и `cParamProtectionMarginHeight` (`:61`).
const PARAM_MARGIN_TOP: f32 = 12.0;
const PARAM_PROT_MARGIN: f32 = 8.0;
/// `cParamMineMarginWidth` / `cParamMineMarginHeight` (`:63-64`) — угол
/// текстового блока «шахта/транспорт»; Y считается от той же лестницы иконок,
/// что и ряды защиты: `(cIconSize + cParamIconSize + cParamIconMargin*2) +
/// cParamMineMarginHeight` (`:861-862`) = 46 + 24 + 10 - 2 = 78.
const MINE_TEXT_X: f32 = 8.0;
const MINE_TEXT_Y: f32 = ICON + PARAM_ICON + PARAM_ICON_MARGIN * 2.0 - 2.0;
/// Угол блока лимитов артдепо — голые числа `xOff := 72; yOff := 50`
/// (`:1804-1805`).
const ART_TEXT_X: f32 = 72.0;
const ART_TEXT_Y: f32 = 50.0;
/// Индикатор перезарядки `_meter_attackdelay` (`:846-850`). Столбик 4 px
/// шириной и до 134 px высотой, растущий СНИЗУ ВВЕРХ: оригинал ставит его в
/// `(4, maxheight+4)` с ОТРИЦАТЕЛЬНОЙ высотой `-height` (`:849`), то есть
/// якорь — нижняя кромка на `138`, а прямоугольник уходит вверх. Родитель —
/// `elmControl`, правый блок сетки, поэтому X считается от [`PARAMS_W`].
/// `SetGUIElementUserColor(elm, 0.9, 0.8, 0, 1)` (`:850`) — доли 0..1, то есть
/// sRGB примерно `#E6CC00` (спека §9.1).
const RELOAD_COLOR: Color = Color::srgba(0.9, 0.8, 0.0, 1.0);
const RELOAD_X: f32 = 4.0;
const RELOAD_W: f32 = 4.0;
const RELOAD_MAX_H: f32 = 134.0;
const RELOAD_BOTTOM: f32 = RELOAD_MAX_H + 4.0;
/// Столбец кнопок строя офицера — зашитая шестёрка обеих веток
/// (`showunitcontrol.inc:1551-1553`, `:1605-1607`).
const FORMATION_COLUMN: i8 = 6;
/// Первый столбец ПОЛОСЫ СОСТАВА офицера: `x := 7+enum`
/// (`showunitcontrol.inc:1645`), на узком экране `x := 7-enum-2` (`:1640`).
const ROSTER_COLUMN: i8 = 7;
/// `if (GetViewerWidth<1152)` (`showunitcontrol.inc:1637`) — ниже этой ширины
/// полоса состава уезжает в ряд 0 и раскладывается справа налево: «low screen
/// resolution won't allow us to show all icons» (комментарий скрипта там же).
const NARROW_VIEW_WIDTH: f32 = 1152.0;
/// Полоска удержания на кнопке `unit|standground`: высота 4 px, прижата к
/// НИЗУ кнопки (`gc_valParentBottomHeight`, `:1490`), материал
/// `gc_gui_material_white` без перекраски.
const HOLD_BAR_H: f32 = 4.0;
/// `cParamValueMarginLeft` (`:58`).
const PARAM_VALUE_LEFT: f32 = 7.0;
/// `cNameMarginLeft` (`:57`).
const NAME_LEFT: f32 = 27.0;
/// Портрет — `(14, 6+1)` от `elmParams` (`:683`).
const PORTRAIT: (f32, f32) = (14.0, 7.0);
/// Полоска hp: 46×4 у нижней кромки портрета, `posY = 6` (`:694`).
const HP_BAR_H: f32 = 4.0;
const HP_BAR_OFF_Y: f32 = 6.0;

/// `cAlphaIconUnsufficientRes` (`:46`).
const ALPHA_NO_RES: f32 = 0.4;
/// Та же «не хватает ресурсов», но в сетке АПГРЕЙДОВ: там стоит не константа,
/// а литерал `0.2` (`:1920`). Расхождение в оригинале настоящее — у самой
/// константы `:46` в комментарии висит прежнее значение `// 0.2;`, то есть
/// производству яркость подняли, а апгрейдам забыли. Повторяем как есть.
const ALPHA_NO_RES_UPGRADE: f32 = 0.2;
/// `cAlphaBlackMaskReqsNotOk` (`:47`).
const ALPHA_BLACK_MASK: f32 = 0.75;
/// Маска требований, когда поверх клетки уже лежит маска «в постройке идёт
/// ДРУГОЙ апгрейд» (`_misc_SwitchFloat(cAlphaBlackMaskReqsNotOk, 0.65, ...)`,
/// `:1979`): две маски складываются, вторую делают слабее.
const ALPHA_BLACK_MASK_BUSY: f32 = 0.65;
/// Бейдж уровня апгрейда — `icons.num.small.<level>` у ПРАВОГО НИЖНЕГО угла
/// иконки со смещением (−3, −5) (`:1916-1917`).
const BADGE_OFF: (f32, f32) = (-3.0, -5.0);
/// Нулевой параметр не прячется, а гаснет (`:790`, `:827`).
const ALPHA_ZERO_PARAM: f32 = 0.125;

/// `colorBrown` (`:174-177`) — #FFE1B9.
const BROWN: Color = Color::srgb_u8(255, 225, 185);
/// Зелёный счётчика очереди (`:1326-1330`).
const QUEUE_GREEN: Color = Color::srgb(0.0, 1.0, 0.0);

/// Подмена растрового `gc_font_serif_13` (тот же кегль, что у полосы ресурсов;
/// родные растровые шрифты — долг записи `client.native-fonts`).
const FONT_SERIF_13: f32 = 14.7;
/// Подмена `gc_font_serif_12` — им набрано ЕДИНСТВЕННОЕ число панели, счётчик
/// убийств (`:801`), все прочие идут `cFont = gc_font_serif_13` (`:7`).
/// У обоих растровых шрифтов `CharHeight = 21`, но цифра у `serif12` на
/// пиксель уже (`Width['0']` 7 против 8, fonts.md §4.2), отсюда и кегль:
/// 14.7 · 7/8 ≈ 12.9. Родные растровые — долг записи `client.native-fonts`.
const FONT_SERIF_12: f32 = 12.9;
/// Высота коробки числа убийств: `_gui_CreateText` подставляет вместо нуля
/// ИЗМЕРЕННУЮ высоту строки (gui.script:290-297), а для одной строки это
/// `CharHeight` шрифта — у `serif12` он 21 (fonts.md §4.1).
///
/// У соседних рядов высота коробки — `GetGUIElementHeight` ИКОНКИ (`:791`,
/// `:830`), то есть `CoordH` материала из `hud.mat`, а вовсе не константа
/// `cParamIconSize`: у иконок рядов оба числа равны 24 случайно (по ширине
/// они уже расходятся, см. [`param_size`]). Текст центрируется по вертикали
/// в ОБЕИХ коробках (`gc_valMiddle` и в `:791`, и в `:801`), поэтому счётчик
/// сидит выше числа щита ровно на (24 − 21)/2 = 1.5 px.
const PARAM_KILLS_BOX_H: f32 = 21.0;
/// Подмена `gc_font_sans_14` для левого счётчика и при отсутствии растрового шрифта.
const FONT_SANS_14: f32 = 13.0;

/// `gc_obj_weapon_kind_*` (dmscript.global:278-288) по индексам `KIND_*` ядра:
/// pike 1, sword 2, bullet 3, cannister 4, arrow 5, cannonball 7 (у ядра
/// cannonball — шестой столбец protection, classgen.rs:53-64).
const KIND_TO_ORIGINAL: [u8; 6] = [1, 2, 3, 4, 5, 7];

/// Порядок строк защиты панели: sword, pike, bullet, arrow, cannonball,
/// cannister (`:810-817`) — индексами protection ЯДРА.
const PROTECTION_ORDER: [u8; 6] = [
    sim::class::KIND_SWORD,
    sim::class::KIND_PIKE,
    sim::class::KIND_BULLET,
    sim::class::KIND_ARROW,
    sim::class::KIND_CANNONBALL,
    sim::class::KIND_CANNISTER,
];

/// Что вычтено из ширины окна: `-270-220-2` — ГОЛЫЕ ЛИТЕРАЛЫ выражения
/// `showunitcontrol.inc:53`, и разложения им в оригинале НЕТ. Ни одно из
/// трёх слагаемых не совпадает ни с чем в раскладке HUD, что бы ни
/// подсказывала интуиция:
///
/// * левый блок панели — **209**, а не 270 (`showunitcontrol.inc:590`
///   `_gui_CreateParent('params', …, 209, 142, …)`, материал
///   `hud/hud.mat:894-899` `unitpanel.leftbackground … CoordW = 209`; у нас
///   это [`PARAMS_W`]);
/// * миникарта — **240** (`initminimap.inc:5` `cMinimapSize = 240`), а
///   резерв панели под неё — **289** (`showunitcontrol.inc:110`
///   `cMinimapSizeX = 289`, им же обрезана ширина корня на `:586`), но не
///   220;
/// * поиск числа 270 по `data/gui/**/*.inc` даёт единственное попадание —
///   саму строку `:53`; 220 в раскладке HUD не встречается вовсе.
///
/// Поэтому слагаемые перенесены КАК ЕСТЬ и разбирать их на «левый блок» и
/// «миникарту» нельзя: «починка» 270 → 209 или 220 → 240/289 сдвинет число
/// столбцов. Чем это кончается, видно по прежней ошибке спеки «при 1920 →
/// 30»: 30 получается ровно из своей декомпозиции `209 + 11 + 289 = 509`,
/// а из формулы оригинала выходит 31.
const CONTROL_RESERVE: f32 = 270.0 + 220.0 + 2.0;

/// Потолок `Min(..., 35)` того же выражения (`showunitcontrol.inc:53`).
const MAX_COLUMNS_CAP: usize = 35;

/// `cMaxControlBtnCount` — сколько клеток влезает в РЯД правого блока:
/// `Min((GetViewerWidth-270-220-2) div (cIconSize+cIconMarginX), 35)`
/// (`showunitcontrol.inc:53`; `cIconSize = 46`, `cIconMarginX = 0` — `:49`,
/// `:51`). `GetViewerWidth` — ширина области вывода в пикселях (ею же
/// растягивается корень HUD, `doinitialize.inc:34`), у нас это ширина окна
/// Bevy.
///
/// 1920 -> 31, 1280 -> 17, 1024 -> 11; потолок 35 достигается с 2102.
///
/// Ниже 538 px выражение оригинала даёт 0 и меньше (при `W < 492` — вовсе
/// отрицательное, и раскладка вырождается: `ind mod` отрицательного числа
/// уводит клетки влево за панель). Оригинал в этот режим не заходит — окна
/// такой ширины он не создаёт, — а окно Bevy пользователь сузить может,
/// поэтому снизу держим 1: это защита от деления на ноль, а не своя
/// раскладка.
pub(super) fn max_control_btn_count(view_width: f32) -> usize {
    let free = view_width - CONTROL_RESERVE;
    if free < ICON {
        return 1;
    }
    ((free / ICON) as usize).min(MAX_COLUMNS_CAP)
}

/// Рядов в списке типов ровно два: клетка со строкой `y > 1` не рисуется
/// вовсе (`showunitcontrol.inc:951`, `:985` — `if (y>1) then break`).
const MAX_ROWS: usize = 2;

/// Верх коробки номера отряда (`:968`, `posY = 0`) в НАШИХ координатах:
/// текст прижат к низу коробки, поэтому сдвиг подбирается по кадру
/// (кирпич N-C78, см. блок кирпича).
const SQUAD_NUMBER_TOP: f32 = -1.0;

/// Тень текста оригинала — чёрная, (+1,+1).
fn shadow() -> TextShadow {
    TextShadow {
        offset: Vec2::splat(1.0),
        color: Color::BLACK,
    }
}

// ---- маркеры узлов -----------------------------------------------------

#[derive(Component)]
pub struct UnitPanelRoot;

/// Клетка сетки: индекс в модели, её действие и место в сетке (по клетке
/// считается позиция подсказки — `GetGUIElementAlignPosition`, onhint.inc:31).
#[derive(Component, Clone, Copy)]
pub struct GridSlot {
    index: usize,
    action: SlotAction,
    gx: i8,
    gy: u8,
    /// `SetGUIElementEnabled` — см. [`model::Slot::enabled`].
    enabled: bool,
    /// Текущий `UserBlend` спрайта клетки: альфа вмешана в картинку заранее
    /// (N-C109), поэтому её смена — смена картинки, и старое значение нужно
    /// помнить, чтобы не перевыдавать спрайт каждый кадр.
    blend: f32,
}

#[cfg(test)]
impl GridSlot {
    pub(crate) fn action(&self) -> SlotAction {
        self.action
    }
}

/// Элемент запроса «клетки панели под курсором».
pub(super) type SlotHit<'a> = (
    &'a GridSlot,
    &'a ComputedNode,
    &'a UiGlobalTransform,
    &'a InheritedVisibility,
);

/// Клетка, которая ВОЗЬМЁТ мышь в точке `cursor`, — общая для клика и
/// подсказки.
///
/// Оригинал обходит детей элемента от ПОСЛЕДНЕГО к первому и останавливается
/// на первом, кто событие взял: `for i := Count-1 downto 0` в обоих обходах —
/// поиске элемента под курсором (`FUN_0086a5fc`, cossacks.c:579969) и разборе
/// нажатия (`FUN_0086a67c`, :580008). Значит на общей клетке решает не
/// порядок создания, а его ОБРАТНЫЙ: побеждает кнопка, созданная ПОЗЖЕ, — та
/// самая, что видна сверху. Общих клеток в ряду управления три: `(1,1)`
/// (`unit|guard` / `unit|cancelguard`), `(0,1)` (`squad|fill` /
/// `unit|attackpoint`) и `(0,2)` (`squad|disband` / `unit|unloadall`),
/// `showunitcontrol.inc:1497-1500`, `:1524-1525`; плюс ряд 1 списка типов,
/// поверх которого ложится весь ряд управления (`:645-647`).
///
/// `index` клетки — её номер в [`model::PanelModel::slots`]; узлы `GridSlot`
/// рождаются в том же порядке ([`tree`]) и лежат ПЛОСКИМИ братьями, поэтому
/// максимум `index` и есть обход с конца. Берём максимум, а не первое
/// попадание из запроса, потому что порядок обхода ECS Bevy — свойство
/// архетипов, а не сцены.
///
/// Оговорка: «`index` = порядок создания скриптом» верно ВНУТРИ группы, а
/// между группами порядок задаёт сборка модели ([`build::build_model`]).
/// Оригинал, например, вставляет пару размера строя между кнопками ряда
/// (`:1503`, `:1513` раньше `:1524`, `:1525`), а у нас она приезжает после
/// всего ряда. Сегодня это ничего не решает — пара стои́т в `(4,1)` и `(5,1)`,
/// ни с кем не пересекаясь (сторож
/// `tests_control::the_formation_column_never_collides_with_the_control_row`),
/// — но если общая клетка появится между группами, порядок сборки придётся
/// приводить к скриптовому.
///
/// ПОГАШЕННАЯ клетка отсюда НЕ выпадает и мышь у соседей отнимает. Событие
/// берёт базовый элемент — по прямоугольнику и набору `Events` (байты
/// `0x170`, `FUN_0086a67c`), — а `Enabled` живёт в наследнике отдельным
/// байтом `0x284` (`SetGUIElementEnabled` = `FUN_0057e218`, :241768) и гасит
/// ТОЛЬКО вызов скриптового обработчика (`if Enabled` перед `OnClick`,
/// `FUN_0057ea68`, :242291). Проваливаться нажатию некуда: наверху всё равно
/// лежит погашенная кнопка. Косвенное подтверждение — сам скрипт: раз
/// `Enabled` подсказку не трогает, её приходится стирать руками
/// (`SetGUIElementHint(btnHnd, '')`, `:1508`, `:1518`, `:1533`).
pub(super) fn slot_under_cursor<'a>(
    hits: impl Iterator<Item = SlotHit<'a>>,
    cursor: Vec2,
) -> Option<GridSlot> {
    hits.filter(|(_, n, tf, vis)| vis.get() && n.contains_point(**tf, cursor))
        .max_by_key(|(s, ..)| s.index)
        .map(|(s, ..)| *s)
}

/// Накладки клетки, у которых меняется только видимость. Один компонент на
/// три роли: у `ParamSet` предел арности, а `With<A>`/`With<B>` Bevy не
/// считает непересекающимися — три отдельных запроса `&mut Visibility` в один
/// набор не влезли бы.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub struct SlotOverlay {
    index: usize,
    kind: OverlayKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OverlayKind {
    /// Рамка «выбрано для постройки».
    Picked,
    /// Рамка прогресс-бара очереди.
    Progress,
    /// Знак `sign.infinity` — в клетке идёт бесконечный найм
    /// (`showunitcontrol.inc:1336-1339`).
    Infinity,
}

/// Шкала прогресса найма или исследования внутри клетки (ширина + обрезка спрайта).
#[derive(Component)]
pub struct SlotMeter(usize);

/// Узел-счётчик клетки. Их ДВА на клетку, как у
/// оригинала: `_t_p` — число заказанных единиц (`:1348`), `_t_i` — число
/// бесконечных приказов (`:1340`) в верхнем правом углу.
/// Флаг `infinite` выбирает, какое число сюда попадает.
///
/// Третий узел того же рода — НОМЕР ОТРЯДА в клетке списка
/// (`_txt_squadindex`, `showunitcontrol.inc:967-968`, флаг `number`): `i+1`
/// — позиция в списке отрядов игрока, она сдвигается роспуском отряда с
/// меньшим номером без смены раскладки, поэтому правится на месте.
#[derive(Component)]
pub struct SlotCount {
    index: usize,
    infinite: bool,
    number: bool,
}

/// Полоска hp левого блока: длина и цвет переписываются каждый кадр.
/// У недостроя она же показывает ход стройки — `construction` поднимает hp
/// вместе с `build_progress`, и оригинал в панели рисует ровно её (`:686-712`
/// не под флагом `bshowunitinfo`).
#[derive(Component)]
pub struct HpMeter;

#[derive(Component)]
pub struct HpText;
#[derive(Component)]
pub struct CountText;
/// Число фрагов (`sumkills`, `:798`): правится на месте, как hp — фраг может
/// прилететь, не меняя раскладки панели. Появление и исчезновение самой
/// строки — уже смена раскладки: гейт `:796` добавляет/убирает `icons.kills`
/// из списка иконок, а он входит в [`PanelKey`].
#[derive(Component)]
pub struct KillsText;

/// Столбик перезарядки: живёт КАЖДЫЙ кадр (в высоту входит доля тика
/// `GetGameTime - lastprogresstime`, `:848`), поэтому его правит на месте
/// [`systems::update`], а не пересборка дерева.
#[derive(Component)]
pub struct ReloadMeter;

/// Полоска удержания на кнопке `unit|standground` (`holdprogress`,
/// `showunitcontrol.inc:1490-1491`): белый прямоугольник высотой 4 px у нижней
/// кромки кнопки, ширина — доля `fHoldModeProgress`. Как и столбик
/// перезарядки, растёт каждый тик, поэтому правится на месте, а не
/// пересборкой дерева.
#[derive(Component)]
pub struct HoldMeter;

/// Текстовый блок «шахта/транспорт» или «лимиты артдепо» ([`model::InfoText`]),
/// номер — индекс в `LeftBlock::texts`.
///
/// Метка нужна ровно затем же, зачем [`HpText`]: оригинал переписывает оба
/// текста на КАЖДОМ проходе панели — `_gui_CreateText('_txt_mineinfo', …,
/// bupdate)` (`showunitcontrol.inc:893`) и `'_txt_artlimitinfo'` (`:1806`), а
/// `bupdate` при `bGetUpdate = True` берёт существующий элемент по имени и
/// правит текст на месте (`gui.script:299-300`). Класть строки в
/// [`model::PanelKey`] нельзя: каждый зашедший в шахту крестьянин пересобирал
/// бы всё дерево панели.
#[derive(Component)]
pub struct InfoTextBox(pub usize);

/// Для J/K/L берём класс того же представителя, что показывает панель.
/// При нескольких отрядах все три клавиши уже закрыты по составу выделения.
pub(crate) fn squad_form_branch(w: &sim::World, game: &Game, sel: &[UnitId]) -> Option<Branch> {
    let index = orders::first_selected_squad(sel, &game.units)?;
    let squad = w.squads.get(index as usize)?;
    if !squad.alive || squad.owner != game.play_side()? {
        return None;
    }
    let rep = w.unit(build::squad_rep(w, squad)?)?;
    w.classes.get(rep.class as usize).map(build::form_branch)
}

/// Панель офицера в момент КЛИКА — те же гейты, что нарисовали клетку
/// (`showunitcontrol.inc:504-518`, `:621-623`).
///
/// Офицера обработчик тега берёт у панели, а не у выделения:
/// `offhnd := GetGameObjectHandleByUniqueId(gint_gui_unitcontroluid)`
/// (`eventunitcontrol.inc:399`), а `gint_gui_unitcontroluid` — это
/// представитель показанного объекта (`showunitcontrol.inc:578`). Панель
/// пересобирается каждый кадр, поэтому пересчёт здесь даёт ровно то же, что
/// нарисовано на экране.
///
/// Второе поле — род войск ([`build::form_branch`]): им отличается последний
/// созданный ряд строёв, а значит и потолок счётчика размера
/// ([`build::size_decrease_max`], `:1600`, `:1701`).
pub(crate) fn officer_of_selection(
    net: &NetRes,
    game: &Game,
    sel: &SelRes,
    res: &mut PanelRes,
    counting: bool,
) -> Option<(orders::OfficerPanel, Branch)> {
    let w = net.world()?;
    let side = game.play_side()?;
    let types = build::selection_types(&sel.current, game);
    // `bmorethenonetype` закрывает поиск офицера целиком (`:504`).
    if types.len() != 1 {
        return None;
    }
    let (_, _, rep) = *types.first()?;
    let cid = w.player(side).nation;
    let panel = orders::officer_panel(w, rep, cid, res.nation_of(cid), counting)?;
    let branch = game
        .units
        .get(rep.index as usize)
        .and_then(|u| w.classes.get(u.class as usize))
        .map_or(Branch::Infantry, build::form_branch);
    Some((panel, branch))
}
