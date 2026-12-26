//! Модель кадра панели: клетка сетки, строка параметра, левый блок и ключ
//! пересборки дерева узлов, плюс ресурс состояния панели между кадрами.

use super::*;

/// Что делает клик по клетке сетки.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotAction {
    /// Сетка крестьянина: ЛКМ включает режим постановки здания класса.
    Construct(u16),
    /// Стена из той же сетки: ЛКМ включает режим ЛОМАНОЙ, а не постановки
    /// одного здания (`onmousedown.inc:161-207`).
    Wall(u16),
    /// Сетка здания: ЛКМ — `Produce`, ПКМ — `CancelProduce`.
    Produce(u16),
    /// Кнопка `field` мельницы (`country.script:3116`) — НЕ найм: приказ
    /// `usage = field` исполняется в тот же кадр и снимается
    /// (`doprogressorders.inc:129-136`), поэтому у нас это разовая команда
    /// [`Command::SeedField`]. ПКМ снимать нечего (спека
    /// `field-growth.md` §6.2), очередь и модификаторы количества к ней тоже
    /// не применяются.
    SeedField,
    /// Клетка апгрейда: ЛКМ — `Command::Upgrade` в выделенную постройку,
    /// ПКМ — `Command::CancelUpgrade`, если идёт именно этот (`bLeftButton`
    /// уходит в `_unit_MakeUpgrade` аргументом `bState`, unit.script:10271,
    /// 10318-10321).
    Upgrade(u16),
    /// Индивидуальное улучшение юнита. Выбор судна для заказа и отмены
    /// зависит от всей последовательности выделения (unit.script:10267–10292).
    UpgradeUnit(u16),
    /// Кнопка строя офицера. Отряд она НЕ собирает: без уже собранного
    /// отряда (`psquad = nil`) обработчик оригинала состоит из одного
    /// присваивания `gint_gui_officer_selectedformation := 0|1|2`
    /// (`onshortcut.inc:414-425`), то есть кнопка лишь ВЫБИРАЕТ строй и
    /// раскрывает под него полосу состава (`showunitcontrol.inc:1634`).
    /// Команду шлёт клетка полосы — [`SlotAction::FormUnit`].
    ///
    /// Второе поле — РОД ВОЙСК показанного офицера ([`build::form_branch`]):
    /// на действие он не влияет (обработчик оригинала идёт по ИМЕНИ кнопки
    /// `squad|rank/column/square`, eventunitcontrol.inc:378-381), но
    /// коннице подменяет клетку, иконку и подсказку
    /// (`showunitcontrol.inc:1612-1614`, кирпич N-C47) — подсказка читается
    /// с действия, поэтому род едет с ним.
    Form(FormationKind, Branch),
    /// Клетка ПОЛОСЫ СОСТАВА офицера — `_btn_officersunits<i>`
    /// (`showunitcontrol.inc:1680`, тег `cTagControlSquadFormationUnit` =
    /// 317). Поля: строй, ради которого полоса раскрыта, и sid типа рядовых
    /// этой клетки.
    ///
    /// Именно она, а НЕ кнопка строя, собирает отряд: обработчик тега
    /// разбирает строковый тег клетки на `sid` и имя маски и зовёт
    /// `_unit_MakeSquadList(offhnd, formInd, -1, radius, sid, ...)`
    /// (`eventunitcontrol.inc:391-418`). Кнопка строя без собранного отряда
    /// только ВЫБИРАЕТ строй (`onshortcut.inc:418-425`).
    FormUnit(FormationKind, &'static str),
    /// Кнопки «уменьшить/увеличить строй» офицера (теги 320/321,
    /// `eventunitcontrol.inc:453-466`). `true` — «уменьшить»: счётчик
    /// прибавляется, а показанная маска становится МЕНЬШЕ.
    FormSize(bool),
    /// Список типов выделения: ЛКМ сужает выделение до этого класса
    /// (`_misc_SetUnitsToSelection`, `eventunitcontrol.inc:204-217`),
    /// Ctrl+ЛКМ наоборот — убирает этот тип (`:164-201`).
    SelectType(u16),
    /// То же для ЗДАНИЙ: при `bmorethenonetype` панель показывает не сетку
    /// найма, а список типов (`bshowunitslist`, `showunitcontrol.inc:644`), и
    /// выделенных построек разных типов бывает несколько.
    SelectBuildingType((u8, u16)),
    /// Клетка ВЫДЕЛЕННОГО ОТРЯДА в начале того же списка
    /// (`showunitcontrol.inc:937-975`, тег `cBaseTagSelectSquad + i`, `:960`).
    /// Поле — индекс отряда в [`sim::World::squads`] (у оригинала `i` — номер
    /// в `gPlayer[plInd].squads`, см. [`build::selected_squads`]).
    ///
    /// Обработчик — `eventunitcontrol.inc:84-113`, только ЛКМ (`:80-81`):
    /// без модификаторов `_control_SelectOnlySquad(pSquad)` (`:110`;
    /// control.script:730-737 — снять всё, выделить членов отряда), с Ctrl —
    /// выбросить членов этого отряда из выделения (`:96-106`), с Shift —
    /// пометка `gSelectionSquads[ind].bshiftsel` (`:89-93`, у нас не
    /// перенесена — долг в блоке кирпича N-C78).
    SelectSquad(u16),
    /// Кнопки ворот `unit|opengate` / `unit|closegate`
    /// (`showunitcontrol.inc:1716-1718`, теги 318/319): `true` — открыть.
    /// Приказ уходит ВСЕМУ выделению (`eventunitcontrol.inc:428-438` перебирает
    /// `gSelectedObjects` целиком), поэтому одним кликом открываются все
    /// выделенные ворота.
    Gate(bool),
    /// Иконка «внутри» у выделенной шахты (`cBaseTagGoOutside`,
    /// `showunitcontrol.inc:895-926`): ЛКМ выпускает сидящих наружу
    /// (`_unit_DoUnitsGoOutside` → `_unit_OrderExitUnit`,
    /// `eventunitcontrol.inc:248-320`). Сколько за клик — `1`, с Shift `5`,
    /// с Ctrl `100` (`:255-262`). Хранится КЛАСС сидящего: у оригинала
    /// иконок столько, сколько РАЗНЫХ типов внутри, и на каждой счётчик.
    GoOutside(u16),
    /// Дубль кнопок «простаивающие крестьяне» / «простаивающие шахты» в
    /// панели РАТУШИ (`showunitcontrol.inc:1744-1786`): клетки (2,0) и (3,0),
    /// гейт `usage = gc_obj_usage_center` (= 3, dmscript.global:310) и
    /// `not bmorethenonetype` (`:1744`), над ним ещё `not bshowunitslist`
    /// (`:1729`) — то же самое условие вторым слоем (`:644`), а снаружи всего
    /// блок достроенности `:727-728…:1994`, который при `not
    /// bmorethenonetype` равен `bbuilt`, то есть `bshowunitinfo` (`:650`):
    /// у фундамента ратуши этих клеток нет.
    ///
    /// Своей команды у кнопки нет, как и у ряда управления: обработчик тегов
    /// `cTagIdlePeasants = 60` / `cTagIdleMines = 61` (`:74-75`) состоит из
    /// одного `EmulateGUIShortcut('select|idlepeasants')` и
    /// `…'select|idlemines'` (`eventunitcontrol.inc:562-567`) — тех же двух
    /// шорткатов, что поднимают кнопки ленты ресурсов
    /// ([`crate::resbar::IdleKind::shortcut`]).
    Idle(IdleKind),
    /// Кнопка РЯДА УПРАВЛЕНИЯ (`CreateControlButton`,
    /// `showunitcontrol.inc:1190-1204`). Своей команды у неё нет вовсе:
    /// если имя зарегистрировано, нажатие вызывает одноимённый шорткат
    /// (`eventunitcontrol.inc:374-384`).
    Control(ControlButton),
}

/// Одиннадцать кнопок ряда управления — ветка юнитов
/// (`showunitcontrol.inc:1475-1525`) и её огрызок у зданий (`:1721-1726`).
///
/// Порядок вариантов — порядок создания в скрипте. Имя действия варианта
/// ([`ControlButton::action_name`]) — это ИМЯ ШОРТКАТА `hotkeys.cfg`, потому
/// что кнопка и клавиша у оригинала физически одно и то же: имя элемента
/// `_btn_<action>` разбирается обратно в `<action>` и уходит в
/// `EmulateGUIShortcut`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlButton {
    /// `unit|standground`, клетка (1,2), `holdposition` (`:1475`).
    StandGround,
    /// `unit|nostandground`, (2,2), `freeposition` (`:1492`).
    NoStandGround,
    /// `unit|attack`, (3,2), `gowithattack` (`:1493`).
    Attack,
    /// `unit|enableattack`, (4,2), `enableattack` (`:1494`, у зданий `:1725`).
    EnableAttack,
    /// `unit|disableattack`, (5,2), `disableattack` (`:1495`, зданий `:1726`).
    DisableAttack,
    /// `unit|guard`, (1,1), `guard` (`:1497`).
    Guard,
    /// `unit|cancelguard`, ТА ЖЕ клетка (1,1), но иконка `disableattack`
    /// (`:1498`) — кнопки взаимоисключающи по `bguard`.
    CancelGuard,
    /// `squad|fill`, (0,1), `fillformation` (`:1499`).
    SquadFill,
    /// `squad|disband`, (0,2), `dismissformation` (`:1500`).
    SquadDisband,
    /// `unit|attackpoint`, (0,1), `artillerypreparation` (`:1524`, зданий
    /// `:1724`). Клетка ТА ЖЕ, что у `squad|fill`, и гейты у них не
    /// исключающие: артиллерийская батарея показывает обе кнопки одна поверх
    /// другой — квирк оригинала, а не наша ошибка.
    AttackPoint,
    /// `unit|unloadall`, (0,2), `ferryunloadall` (`:1525`) — тоже поверх
    /// `squad|disband`.
    UnloadAll,
}

impl ControlButton {
    /// Все одиннадцать в порядке создания скриптом
    /// (`showunitcontrol.inc:1475-1525`): он же порядок отрисовки, и у двух
    /// пар, делящих клетку, решает, кто ляжет сверху.
    pub const ALL: [ControlButton; 11] = [
        ControlButton::StandGround,
        ControlButton::NoStandGround,
        ControlButton::Attack,
        ControlButton::EnableAttack,
        ControlButton::DisableAttack,
        ControlButton::Guard,
        ControlButton::CancelGuard,
        ControlButton::SquadFill,
        ControlButton::SquadDisband,
        ControlButton::AttackPoint,
        ControlButton::UnloadAll,
    ];

    /// Имя действия = имя записи `hotkeys.cfg` (`_btn_<action>`).
    pub fn action_name(self) -> &'static str {
        match self {
            ControlButton::StandGround => "unit|standground",
            ControlButton::NoStandGround => "unit|nostandground",
            ControlButton::Attack => "unit|attack",
            ControlButton::EnableAttack => "unit|enableattack",
            ControlButton::DisableAttack => "unit|disableattack",
            ControlButton::Guard => "unit|guard",
            ControlButton::CancelGuard => "unit|cancelguard",
            ControlButton::SquadFill => "squad|fill",
            ControlButton::SquadDisband => "squad|disband",
            ControlButton::AttackPoint => "unit|attackpoint",
            ControlButton::UnloadAll => "unit|unloadall",
        }
    }

    /// Клетка сетки `(x, y)` — аргументы `CreateControlButton`.
    pub fn cell(self) -> (i8, u8) {
        match self {
            ControlButton::SquadFill | ControlButton::AttackPoint => (0, 1),
            ControlButton::Guard | ControlButton::CancelGuard => (1, 1),
            ControlButton::SquadDisband | ControlButton::UnloadAll => (0, 2),
            ControlButton::StandGround => (1, 2),
            ControlButton::NoStandGround => (2, 2),
            ControlButton::Attack => (3, 2),
            ControlButton::EnableAttack => (4, 2),
            ControlButton::DisableAttack => (5, 2),
        }
    }

    /// Материал иконки. У `cancelguard` он ЧУЖОЙ — `disableattack` (`:1498`),
    /// своей картинки у кнопки нет.
    pub fn icon(self) -> &'static str {
        match self {
            ControlButton::StandGround => "icons.control.holdposition",
            ControlButton::NoStandGround => "icons.control.freeposition",
            ControlButton::Attack => "icons.control.gowithattack",
            ControlButton::EnableAttack => "icons.control.enableattack",
            ControlButton::DisableAttack | ControlButton::CancelGuard => {
                "icons.control.disableattack"
            }
            ControlButton::Guard => "icons.control.guard",
            ControlButton::SquadFill => "icons.control.fillformation",
            ControlButton::SquadDisband => "icons.control.dismissformation",
            ControlButton::AttackPoint => "icons.control.artillerypreparation",
            ControlButton::UnloadAll => "icons.control.ferryunloadall",
        }
    }

    /// Строка подсказки: `(таблица локали, ключ)` — константы
    /// `showunitcontrol.inc:144-167`. Две берутся из `misc`, остальные из
    /// `gui`; это не описка скрипта, а комментарий в нём же (`:156`).
    pub fn hint_key(self) -> (bool, &'static str) {
        match self {
            ControlButton::StandGround => (false, "control.btn.holdposition"),
            ControlButton::NoStandGround => (false, "control.btn.cancelholdposition"),
            ControlButton::Attack => (false, "control.btn.gowithattack"),
            ControlButton::EnableAttack => (false, "control.btn.enableattack"),
            ControlButton::DisableAttack => (false, "control.btn.disableattack"),
            ControlButton::Guard => (false, "control.btn.guard"),
            ControlButton::CancelGuard => (false, "control.btn.cancelguard"),
            ControlButton::SquadFill => (true, "control.btn.fillform"),
            ControlButton::SquadDisband => (false, "control.btn.squaddisband"),
            ControlButton::AttackPoint => (false, "control.btn.artillerypreparation"),
            ControlButton::UnloadAll => (true, "control.btn.unloadall"),
        }
    }
}

/// Клетка сетки в кадре.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Slot {
    pub(super) gx: i8,
    pub(super) gy: u8,
    pub(super) icon: Option<String>,
    pub(super) action: SlotAction,
    /// Множитель альфы иконки: 1.0, [`ALPHA_NO_RES`] или
    /// [`ALPHA_NO_RES_UPGRADE`].
    pub(super) blend: f32,
    /// Множитель ЯРКОСТИ спрайта: чёрные маски оригинала (требования не
    /// выполнены, в постройке идёт другой апгрейд) дают `icon·(1−blend)`,
    /// см. [`dim_of`]. 1.0 — маски нет.
    pub(super) dim: f32,
    /// Бейдж уровня апгрейда (`icons.num.small.<level>` при `level > 1`,
    /// `:1916-1917`); 0 — бейджа нет.
    pub(super) level: i32,
    /// Рамка `icons.control.frame.active.3` — выбранное для постройки.
    pub(super) picked: bool,
    /// Шкала найма или исследования, число конечных и бесконечных заказов.
    /// Для улучшения юнита второе поле — номер отложенного приказа (:1943–1964).
    /// У исследования Some(0.0) показывает пустую рамку, None скрывает её.
    pub(super) queue: (Option<f32>, i64, i64),
    /// Счётчик выделенных этого типа (ветка списка типов).
    pub(super) count: i64,
    /// НОМЕР ОТРЯДА `i+1` в правом нижнем углу клетки отряда
    /// (`_txt_squadindex`, `showunitcontrol.inc:967-968`): `_gui_CreateTextShadowed`
    /// белым `cFont` с чёрной тенью `(2, 2)`, коробка во всю кнопку со
    /// смещением `(−2, 0)`, выравнивание `halRight`/`valBottom`. 0 — номера
    /// нет (все прочие клетки).
    pub(super) number: i32,
    /// `SetGUIElementEnabled` оригинала: `false` — нажатие до обработчика не
    /// доходит.
    ///
    /// В движке это байт `0x284` элемента; сеттер (`FUN_0057e218`,
    /// cossacks.c:241768) только подменяет материал кнопки на «серый»
    /// (`0x274` вместо `0x270`), а гасит флаг ровно одно место — `if Enabled`
    /// перед вызовом скриптовых `OnMouseUp`/`OnClick` (`FUN_0057ea68`,
    /// :242291). Значит погашенная клетка мышь у соседей ОТНИМАЕТ (событие
    /// берёт базовый элемент по прямоугольнику), но не делает ничего:
    /// `EventUnitControl` вместе со звуком (`eventunitcontrol.inc:228`) живёт
    /// ВНУТРИ обработчика.
    ///
    /// Подсказку флаг НЕ трогает — поэтому скрипт стирает её отдельной
    /// строкой там, где хочет убрать (`SetGUIElementHint(btnHnd, '')`,
    /// `showunitcontrol.inc:1508`, `:1518`, `:1533`), и НЕ стирает у
    /// апгрейда (`:1939-1940`): там красный ценник и есть ответ, почему
    /// кнопка мертва.
    pub(super) enabled: bool,
}

/// Как набрано число строки параметра. Ряд убийств у оригинала набран НЕ так,
/// как соседние: у щита и защиты высота элемента берётся у ИКОНКИ
/// (`GetGUIElementHeight(elmHnd)`, `:791`, `:830` — это `CoordH` материала из
/// `hud.mat`, а не `cParamIconSize`), а у убийств переданы нули ширины И
/// высоты (`:801`), и нулевой размер `_gui_CreateText` заменяет ИЗМЕРЕННЫМ
/// размером текста (gui.script:290-297). Коробка убийств поэтому в одну
/// строку `serif12` ([`PARAM_KILLS_BOX_H`] = 21) вместо 24, а текст
/// центрируется по вертикали в обеих (`gc_valMiddle`) — значит счётчик сидит
/// выше числа щита на (24 − 21)/2 = 1.5 px.
///
/// Своего у ряда убийств ещё два: шрифт `gc_font_serif_12` вместо
/// `cFont = gc_font_serif_13` и ЕДИНСТВЕННОЕ в панели правое выравнивание
/// текста внутри коробки (`gc_halRight`, `:801`; у урона, щита и защиты —
/// `gc_halLeft`, `:760`, `:791`, `:830`). Видимой разницы выравнивание не
/// даёт: коробка измерена по самому тексту и жмётся к нему с обеих сторон.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ParamKind {
    /// Урон, щит, защита: `cFont`, коробка высотой в иконку, `valMiddle`.
    Value,
    /// Счётчик убийств: `gc_font_serif_12`, коробка в строку, `valParentTop`.
    Kills,
}

/// Строка параметра левого блока.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Param {
    /// Имя материала иконки; её размер — не константа, а `CoordW`/`CoordH`
    /// материала (см. [`param_size`]).
    pub(super) icon: String,
    /// Смещение внутри `elmParams`.
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) value: i32,
    /// Показывать число справа от иконки.
    pub(super) show_value: bool,
    pub(super) kind: ParamKind,
}

/// Многострочный текст в `elmParams`: блок «шахта/транспорт» (`:886-893`) или
/// лимиты артдепо (`:1789-1806`). Обе строки собираются одинаково — через
/// `gc_gui_breakline`, шрифтом `gc_font_serif_12` и цветом `colorBrown`, —
/// поэтому это один вид элемента, а не два.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct InfoText {
    pub(super) transport: bool,
    /// Смещение внутри `elmParams`, как у [`Param`].
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) lines: Vec<String>,
}

/// Левый блок кадра.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct LeftBlock {
    pub(super) icon: Option<String>,
    pub(super) name: String,
    pub(super) hp: i32,
    pub(super) maxhp: i32,
    /// Выделено объектов этого типа (`gSelection[cid][id].count`, `:718`).
    pub(super) count: i64,
    /// `bshowunitinfo` — параметры выводятся только у достроенного (`:650`).
    /// У недостроя остаются портрет, полоска hp и число hp: они не под этим
    /// флагом (`:686-712` внутри `bshowuniticon`), и именно они показывают
    /// прогресс стройки — `construction` поднимает hp вместе с
    /// `build_progress`, отдельной полосы прогресса в панели оригинала НЕТ.
    pub(super) info: bool,
    /// `sumkills` — фраги ВСЕГО выделения (`showunitcontrol.inc:199`,
    /// правило — [`client::logic::killcount`]). Лежит в блоке, а не в строке
    /// параметра, потому что меняется по ходу боя и правится на месте, как hp.
    pub(super) kills: u32,
    pub(super) params: Vec<Param>,
    /// Текстовые блоки поверх рядов параметров ([`InfoText`]).
    pub(super) texts: Vec<InfoText>,
    /// Высота столбика перезарядки в px (`None` — столбика нет). Считается
    /// каждый кадр: в неё входит доля тика ([`Game::alpha`]), поэтому число
    /// живёт в модели, а в ключ пересборки идёт только ЕСТЬ/НЕТ.
    pub(super) reload: Option<f32>,
}

/// Кадр панели целиком.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct PanelModel {
    pub(super) left: Option<LeftBlock>,
    pub(super) slots: Vec<Slot>,
    /// `controlBtnMaxX + 1` — занятые столбцы (ширина правого блока).
    pub(super) columns: usize,
    /// Полоска удержания на кнопке `unit|standground` в долях её ширины
    /// (`showunitcontrol.inc:1478-1490`); `None` — полоски нет.
    ///
    /// Живёт в модели, а НЕ в клетке, по той же причине, что и высота
    /// столбика перезарядки: число меняется каждый тик, а в ключ пересборки
    /// [`PanelModel::key`] не входит вовсе — узел полоски правится на месте
    /// ([`super::systems::update`]). Одна на кадр: кнопка `standground` в
    /// панели ровно одна.
    pub(super) hold: Option<f32>,
}

impl PanelModel {
    pub(super) fn is_empty(&self) -> bool {
        self.left.is_none() && self.slots.is_empty()
    }

    /// `iwidth = (controlBtnMaxX+1)*46 + 11` (`:1997`); при пустой сетке
    /// остаётся хвост 11 px, как в скрипте (`controlBtnMaxX = -1`).
    pub(super) fn control_width(&self) -> f32 {
        (self.columns as f32 * ICON + CONTROL_TAIL).min(CONTROL_BG_W)
    }

    /// Сигнатура раскладки: дерево узлов пересобирается только при её смене,
    /// всё изменчивое (hp, очередь, затемнение) правится на месте.
    pub(super) fn key(&self) -> PanelKey {
        PanelKey {
            left: self.left.as_ref().map(|l| {
                (
                    l.icon.clone(),
                    l.name.clone(),
                    l.info,
                    l.params.iter().map(|p| p.icon.clone()).collect(),
                    // ЕСТЬ/НЕТ, а не высота: высота меняется каждый кадр, а
                    // само наличие столбика — свойство класса (`bshowdelay` и
                    // `attackmaxdelay > 0`, `:842-844`).
                    l.reload.is_some(),
                )
            }),
            // `dim` в ключе, а не в изменчивом: чёрная маска у нас не
            // оверлей, а ПРЕДУМНОЖЕННЫЙ спрайт (иначе линейное смешение Bevy
            // не сходится с sRGB движка, см. `HudAtlasRes::image_dimmed`),
            // поэтому её смена — смена картинки. Требования меняются редко:
            // при достройке или сносе здания. Там же `level` — бейдж это
            // отдельный узел клетки.
            slots: self
                .slots
                .iter()
                .map(|s| {
                    (
                        s.gx,
                        s.gy,
                        s.icon.clone(),
                        s.action,
                        (s.dim * 1000.0) as i32,
                        s.level,
                    )
                })
                .collect(),
            columns: self.columns,
        }
    }
}

/// Сигнатура левого блока: (иконка, имя, есть параметры, материалы строк,
/// есть столбик перезарядки).
pub(super) type LeftKey = (Option<String>, String, bool, Vec<String>, bool);

/// Ключ пересборки дерева узлов.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PanelKey {
    pub(super) left: Option<LeftKey>,
    pub(super) slots: Vec<(i8, u8, Option<String>, SlotAction, i32, i32)>,
    pub(super) columns: usize,
}

/// Состояние панели между кадрами.
#[derive(Resource, Default)]
pub struct PanelRes {
    pub(super) market: super::market::Draft,
    pub(super) built: Option<PanelKey>,
    /// Класс здания, выбранный в сетке для постановки — `gint_gui_pickedbldhnd`
    /// оригинала (eventunitcontrol.inc:477-497): курсор ведёт «призрака», ЛКМ
    /// по земле закладывает фундамент, ПКМ снимает режим.
    pub placing: Option<u16>,
    /// Режим стены: та же кнопка панели, но ведёт ЛОМАНУЮ (`gWallCluster`
    /// оригинала, classes.script:7687). Живёт только на клиенте.
    pub wall: Option<WallDraft>,
    /// Время и тайл последнего клика режима стены — двойной клик отправляет
    /// команду (`bDouble`, onmousedown.inc:163, 183).
    pub(super) wall_click: (f32, (i32, i32)),
    /// `gint_gui_officer_formationsizedecrease` — счётчик кнопок
    /// «уменьшить/увеличить строй» (`eventunitcontrol.inc:454`).
    ///
    /// Переменная глобальная, но панель ОБНУЛЯЕТ её, как только показывает
    /// ДРУГОЙ объект (`showunitcontrol.inc:1425-1429`), а потолком зажимает в
    /// момент нажатия (`:455-456`, `:460-461`). Пережить смену выделения
    /// счётчик может только у ТОГО ЖЕ объекта — см. [`PanelRes::shown`].
    pub formation_decrease: usize,
    /// `gint_gui_officer_selectedformation` — какой строй игрок выбрал у
    /// ОФИЦЕРА (`onshortcut.inc:421-423`; `-1` оригинала — это `None`).
    ///
    /// Пока отряда нет, кнопка строя отряд НЕ собирает: ветка `psquad = nil`
    /// (`onshortcut.inc:418-425`) кладёт сюда номер строя, и это единственное,
    /// что она делает. От номера зависит, какой ряд полосы состава виден
    /// (`bVisible := (i = gint_gui_officer_selectedformation) and
    /// bdrummerexists`, `showunitcontrol.inc:1634`) и показывается ли пара
    /// «−/+ строй» (`bShowAvailableSquads`, `:1424`, `:1503`, `:1513`).
    /// Обнуляется вместе со счётчиком, когда панель показывает другой объект
    /// (`:1425-1429`).
    pub formation_selected: Option<FormationKind>,
    /// Наш `gint_gui_prevshowunitcontrolunituid` (`showunitcontrol.inc:2024`):
    /// кто был показан прошлым кадром — `(здание?, индекс, поколение)`.
    /// Сравнение с ним обнуляет [`PanelRes::formation_decrease`] и выбранный
    /// строй [`PanelRes::formation_selected`] (`:1425-1429`).
    /// Пустое выделение uid НЕ трогает: присваивание `:2024` живёт внутри
    /// ветки «есть что показывать», поэтому возврат к тому же офицеру счётчик
    /// сохраняет.
    pub(super) shown: Option<(bool, u32, u32)>,
    /// Кэш справочника нации: `nation::build` перебирает весь country.script,
    /// а панель зовётся каждый кадр.
    pub(super) cache: Option<(u8, sim::nation::Nation)>,
}

impl PanelRes {
    /// `_misc_GUICancelBuilding(False, False)` (miscext2.script:3900-3952) —
    /// ОДИН отказ от постановки на все входы: ПКМ по полю
    /// ([`super::systems::place`], [`super::systems::wall_input`]) и ПКМ по
    /// миникарте ([`crate::minimap::click`], `onmousedown.inc:641-644`).
    ///
    /// Стена и здание расходятся ровно там, где расходится оригинал: у стены
    /// «мягкая» отмена снимает ПОСЛЕДНИЙ сегмент и гасит режим только когда
    /// вершин не осталось (`gWallCluster.UndoSegment`, :3917-3935), у
    /// остального призрак уничтожается сразу (:3946-3951).
    ///
    /// `true` — было что гасить: по этому признаку оригинал играет
    /// `gc_snd_ind_cancel` (`onmousedown.inc:644`).
    pub fn cancel_building(&mut self) -> bool {
        if self.placing.is_some() {
            self.placing = None;
            return true;
        }
        if self.wall.is_some() {
            if !self.wall.as_mut().is_some_and(|d| d.undo()) {
                self.wall = None;
            }
            return true;
        }
        false
    }

    /// Классы построек, которые панель сейчас предлагает, — список прогрева
    /// моделей (кирпич N-P21, `buildings::warm`). Сама раскладка сетки живёт
    /// в [`super::build::peasant_slots`]; здесь только читается то, что она
    /// уже посчитала, чтобы правило «что можно строить» не завелось вторым
    /// экземпляром.
    pub fn buildable(&self) -> Vec<u16> {
        let mut out = Vec::new();
        let Some(key) = &self.built else {
            return out;
        };
        for (_, _, _, action, _, _) in &key.slots {
            match action {
                SlotAction::Construct(c) | SlotAction::Wall(c) => out.push(*c),
                _ => {}
            }
        }
        out
    }

    /// Есть ли в сетке КЛЕТКА постройки этого класса, и ведёт ли она стену.
    ///
    /// Это гейт хоткея `build|<маска>`: у оригинала ветка требует
    /// `gInterface.control.bshowproduce` (сетка построек вообще показана) и
    /// чтобы выбранный объект УМЕЛ строить этот sid — проход по
    /// `gCountry[cid].fixedproduce[fpind].build` (onshortcut.inc:237, 255-270).
    /// Обе проверки уже сделаны при сборке сетки ([`super::build::
    /// peasant_slots`]), и спрашивать их второй раз — заводить второй
    /// экземпляр правила «что можно строить».
    pub fn build_slot(&self, class: u16) -> Option<bool> {
        let key = self.built.as_ref()?;
        key.slots
            .iter()
            .find_map(|(_, _, _, action, _, _)| match action {
                SlotAction::Construct(c) if *c == class => Some(false),
                SlotAction::Wall(c) if *c == class => Some(true),
                _ => None,
            })
    }

    /// Панель показывает объект: смена показанного обнуляет счётчик строя
    /// (`showunitcontrol.inc:1425-1429`).
    pub(super) fn show_object(&mut self, key: (bool, u32, u32)) {
        if self.shown != Some(key) {
            self.shown = Some(key);
            self.formation_decrease = 0;
            self.formation_selected = None;
        }
    }

    pub(super) fn nation_of(&mut self, cid: u8) -> &sim::nation::Nation {
        if self.cache.as_ref().is_none_or(|(c, _)| *c != cid) {
            self.cache = Some((cid, sim::nation::build(cid)));
        }
        &self.cache.as_ref().expect("построено выше").1
    }
}
