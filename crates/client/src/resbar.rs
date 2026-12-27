//! Полоса ресурсов оригинала (`ShowResourcePanel`) — во всех режимах игры.
//!
//! Раскладка снята со скриптов игры и сверена с эталоном попиксельно; разбор —
//! `docs/spec/hud.md` §4, источник — `data/gui/menu.inc/showresourcepanel.inc`.
//! Все картинки — вырезки из BMP-атласа `hud.mat` ([`crate::hudatlas`]), а не
//! нарисованные заново прямоугольники.
//!
//! Ключевые числа (hud.md §6):
//!
//! * корень — `parent(halParentLeft, valParentTop, 0, 0, W/dpiscale, 58)`;
//! * фон `resourcepanel.background` (1159×58) — `halParentMiddle`, `(xoff, −7)`;
//! * шесть иконок ресурсов ВПЕЧАТАНЫ в фон (`icons.res.*` панелью не
//!   используются), поверх идут только числа;
//! * X слота i (1..6): `162·i − 483` при i<4 и `162·i − 484` при i≥4;
//! * порядок слотов — дерево, еда, камень, золото, железо, уголь: слоты 1 и 2
//!   переставлены относительно номеров типов («swap wood and food
//!   visualization to correspond c1», showresourcepanel.inc:87-90);
//! * `xoff` зависит от ширины окна: 0 при ≥1440, −100 при <1440, −45·dpiscale
//!   при <1280 (на 1280×720 полоса сдвинута влево на 100 px);
//! * цвет чисел — `#DDBB94`, тень чёрная со смещением (+1,+1).
//!
//! Слева от полосы висят две кнопки-счётчика — незанятые крестьяне и шахты с
//! недобором (`showresourcepanel.inc:216-243`): счёт идёт каждый второй кадр
//! ([`idle_scan`], каденс `doprogress.inc:282`), от него зависят яркость и
//! число у кнопки, а нажатие эмулирует тот же шорткат, что `Ctrl+P` и `Ctrl+M`
//! ([`idle_buttons`]).
//!
//! Шрифты — временные системные (`client.native-fonts` ещё не сделан):
//! родные растровые `serif13`/`sans12` из `data/hud/font1251.lib` дадут другие
//! глифы. Кегли подобраны по высоте цифр эталона, см. [`FONT_SERIF_13`].

use crate::bitfont::BitText;
use crate::game::{Game, NetRes};
use crate::hint::GuiHint;
use crate::hudatlas::HudAtlasRes;
use crate::input::FiredShortcuts;
use crate::pause::{self, PauseRes};
use crate::ui::{self, UiFont, UiSerif};
use crate::GameEnt;
use bevy::prelude::*;
use client::logic::hotkeys::Action;
use client::logic::select;

/// Высота полосы = `GetGUITextureHeight('resourcepanel.background')`.
pub const BAR_H: f32 = 58.0;
/// `cResourceOffY` (showresourcepanel.inc:25).
const RES_OFF_Y: f32 = -7.0;
/// `cResourceSizeX` — шаг и ширина слота ресурса.
const SLOT_W: f32 = 162.0;
/// `cPopulationOffsetX`.
const POP_TEXT_X: f32 = 64.0;
/// Период мигания иконки жилья при достигнутом лимите, сек (`:173`).
const BLINK_SEC: f32 = 0.85;

/// Порядок слотов на экране в индексах ресурсов сима
/// (`food, wood, stone, gold, iron, coal`): дерево, еда, камень, золото,
/// железо, уголь.
pub const RES_DISPLAY: [usize; 6] = [1, 0, 2, 3, 4, 5];

/// Цвет чисел: `r = 0.921875·0.94, g = 0.75·0.98, b = 0.59375·0.98`
/// (showresourcepanel.inc:69-72) = #DDBB94, проверено на эталоне.
const DIGIT_COLOR: Color = Color::srgb_u8(221, 187, 148);
/// `gc_color_grey` скобки прихода в hex для разметки (dmscript.global:1202).
const INCOME_GREY_HEX: &str = "707070";
/// `gc_color_red` (dmscript.global:1205).
const LIMIT_RED: Color = Color::srgb_u8(255, 0, 0);

/// Верх ячейки чисел на экране: для serif13 (`OffsY = 0`) чернила «0»
/// оказываются на y = 11..21, то есть верх ячейки = 7 (fonts.md §3.6).
const NUM_TOP: f32 = 7.0;

/// «Меню игры» пока подменным serif (родной растровый — числа ресурсов).
const FONT_SERIF_13: f32 = 14.7;
/// То же для `gc_font_sans_12` (цифры эталона 10 px даёт Fira Sans 14 px).
const FONT_SANS_12: f32 = 14.0;
/// Строка населения у нас на 1 px выше эталонной — та же природа.
const SANS_BASELINE_FIX: f32 = 1.0;

/// Порог «много ресурсов» (`:102-103`).
const LOTS_OF_RESOURCES: i64 = 99_999_999;

/// Кнопки незанятых: `(3, 64+posY)` у крестьян и `(3, 64+posY+50)` у шахт
/// (`showresourcepanel.inc:221, 234`). `posY = 50` только при видимых задачах
/// сценария (`:216-218`) — у нас задач нет, значит 0.
const IDLE_TOP: [f32; 2] = [64.0, 114.0];
/// Смещение числа внутри иконки — `(3, 0)`, выравнивание `halLeft/valTop`
/// (`:224, 237`).
const IDLE_TEXT_X: f32 = 3.0;
/// `SetGUIElementUserBlend` погашенной кнопки: 0.4 у крестьян (`:227-229`) и
/// 0.5 у шахт (`:240-242`). При ненуле обе — 1.
const IDLE_DIM: [f32; 2] = [0.4, 0.5];
/// Число незанятых пишется `gc_font_serif_14` (`:224, 237`) — растровым, как и
/// числа ресурсов.
const IDLE_FONT: &str = "serif14";

/// Тень текста оригинала: чёрная, 1 px вправо-вниз (`gui.script:348-372`).
fn shadow() -> TextShadow {
    TextShadow {
        offset: Vec2::splat(1.0),
        color: Color::BLACK,
    }
}

// ---- маркеры ----

/// Любая непрозрачная часть HUD: над ней мировые клики глушатся.
/// Проверка ГЕОМЕТРИЧЕСКАЯ (`ComputedNode::contains_point`), потому что
/// `Interaction` держит `Pressed` на нажатой кнопке всё удержание ЛКМ.
#[derive(Component)]
pub struct HudUi;

/// ОДИН гейт интерфейса на весь клиент — наш `GetGUIElementUnderMouse<>0`.
///
/// Оригинал не спрашивает «открыто ли меню» в каждом обработчике: он вешает
/// поверх экрана мышь-активную маску и гейтит мир, курсоры и камеру одним
/// условием «под курсором есть элемент GUI» (`onmousemove.inc:71`,
/// `doupdatecursor.inc:6`, `oncamera.inc:15-16`). Здесь то же самое:
/// геометрию считает [`hover`], а модальный экран поднимает `over` целиком.
#[derive(Resource, Default)]
pub struct UiHover {
    /// Ввод принадлежит интерфейсу: курсор над панелью ИЛИ открыт модальный
    /// экран. Мировые клики, приказы, зум и краевая прокрутка молчат.
    pub over: bool,
    /// Открыт модальный экран (меню матча). Отдельно от `over`, потому что
    /// геометрии для него мало: оригинал отпускает курсор из окна
    /// (`SetClipCursor(False)`, `eventmenu.inc:31`), а встроенные шорткаты
    /// глушит видимый экран с `PressState` независимо от курсора вообще
    /// (`onshortcut.inc:157-191`).
    pub modal: bool,
    /// Мышь захвачена модальным экраном до завершения всех жестов.
    pub modal_mouse: bool,
    pub(crate) modal_held: [bool; 2],
}

impl UiHover {
    /// Захват до нового модального перехода, включая отпускание жеста.
    pub(crate) fn captures_mouse(&self, buttons: &ButtonInput<MouseButton>) -> bool {
        self.modal
            || self
                .modal_held
                .iter()
                .zip([MouseButton::Left, MouseButton::Right])
                .any(|(was, button)| {
                    *was && (buttons.pressed(button) || buttons.just_released(button))
                })
    }
}

/// Корень полосы (`elmParent`).
#[derive(Component)]
pub struct ResourceBarRoot;

/// Элемент с горизонтальным выравниванием `halParentMiddle` внутри корня:
/// `x = parent.width div 2 − width div 2 + posX + xoff`.
#[derive(Component)]
pub struct CenteredX {
    pos_x: f32,
    width: f32,
}

/// Только у активной зоны ресурса сдвиг X зависит от масштаба полосы.
#[derive(Component)]
pub struct ResourceHint;

/// Число ресурса (индекс в порядке цен сима). Значение и серая скобка
/// прихода — один растровый [`BitText`] с разметкой `%color()%`.
#[derive(Component)]
pub struct ResValue(usize);

/// «%farmused%» — красное при достигнутом лимите.
#[derive(Component)]
pub struct PopUsed;

/// «… из %farmexist%».
#[derive(Component)]
pub struct PopRest;

/// `icons.nofarm` — мигает при достигнутом лимите.
#[derive(Component)]
pub struct NoFarmIcon;

/// Кнопка «Меню игры» (тег 8001 — `gc_gui_event_tagShow`).
#[derive(Component)]
pub struct GameMenuBtn;

/// Иконка «свободные крестьяне» / «свободные шахты».
#[derive(Component)]
pub struct IdleIcon(IdleKind);

/// Число поверх иконки незанятых (`_txt_idlepeasants` / `_txt_idlemines`).
#[derive(Component)]
pub struct IdleCount(IdleKind);

#[cfg(test)]
pub(crate) fn test_idle_peasant_button(world: &mut bevy::prelude::World) -> (Entity, Entity) {
    let button = world
        .spawn((IdleIcon(IdleKind::Peasants), Interaction::None))
        .id();
    let label = world
        .spawn((
            IdleCount(IdleKind::Peasants),
            BitText::new(IDLE_FONT, "", DIGIT_COLOR),
        ))
        .id();
    (button, label)
}

/// Какая из двух кнопок незанятых (`cTagIdlePeasants = 110`,
/// `cTagIdleMines = 111`, eventresourcepanel.inc:16-17).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleKind {
    Peasants,
    Mines,
}

impl IdleKind {
    /// Индекс в парах констант раскладки (0 — крестьяне, 1 — шахты).
    fn ind(self) -> usize {
        match self {
            IdleKind::Peasants => 0,
            IdleKind::Mines => 1,
        }
    }

    /// Шорткат, который кнопка ЭМУЛИРУЕТ. Обработчик кнопки у оригинала
    /// состоит ровно из `EmulateGUIShortcut('select|idlepeasants')` и
    /// `…'select|idlemines'` (`eventresourcepanel.inc:31-42`): выборку делает
    /// не кнопка, а ветка хоткея — у нас [`crate::input::select_system`],
    /// значит и «второе нажатие ведёт камеру» достаётся кнопке даром.
    pub(crate) fn shortcut(self) -> Action {
        match self {
            IdleKind::Peasants => Action::SelectPeasants { idle: true },
            IdleKind::Mines => Action::SelectIdleMines,
        }
    }
}

/// Счётчики незанятых: `gPlayer[myPlInd].counter.idlepeasants` и `…idlemines`
/// (`doprogress.inc:282-384`) — ровно то, что показывают кнопки полосы.
#[derive(Resource, Default)]
pub struct IdleRes {
    /// Незанятые крестьяне.
    peasants: usize,
    /// Шахты с недобором рабочих.
    mines: usize,
    /// `gint_gui_progresstick` — пересчёт идёт каждый второй тик (`:282`).
    tick: u64,
}

impl IdleRes {
    /// Сколько незанятых показывает кнопка.
    pub fn count(&self, kind: IdleKind) -> usize {
        match kind {
            IdleKind::Peasants => self.peasants,
            IdleKind::Mines => self.mines,
        }
    }
}

/// Яркость иконки: 1 при ненуле, иначе своя ступень гашения
/// (`showresourcepanel.inc:227-229, 240-242`).
fn idle_blend(kind: IdleKind, count: usize) -> f32 {
    if count > 0 {
        1.0
    } else {
        IDLE_DIM[kind.ind()]
    }
}

/// У крестьян игрока выводим и ноль, чтобы отличить занятость всех рабочих
/// от отсутствия данных. У шахт сохраняем порог из showresourcepanel.inc:238.
fn idle_text(kind: IdleKind, count: usize, player: bool) -> String {
    if player && (kind == IdleKind::Peasants || count > 0) {
        count.to_string()
    } else {
        String::new()
    }
}

/// Счёт незанятых до OnSelection (`doprogress.inc:291–339`). При выборе
/// отряда вместе с простаивающим могут выделиться и занятые крестьяне.
fn idle_counts(
    units: &[client::logic::UnitView],
    world: Option<&sim::World>,
    side: u8,
    is_peasant: impl Fn(u16) -> bool,
) -> (usize, usize) {
    (
        select::peasant_candidates(units, side, true, is_peasant).count(),
        world.map_or(0, |w| select::idle_mines(w, side).len()),
    )
}

/// `dpiscale` полосы (gui.script:157-161 + showresourcepanel.inc:48-53).
/// Наши окна (1920×1027, 1280×720) всегда дают 1; ветка `< 1260` считается,
/// но визуального масштабирования поддерева у нас нет — в таком окне полоса
/// просто верстается в своих пикселях.
fn dpi_scale(w: f32, h: f32) -> (f32, f32) {
    let base = if h > 1535.0 { 2.0 } else { 1.0 };
    let mut s = base;
    if w < 2520.0 {
        s = 1.0;
    }
    if w < 1260.0 {
        s = w / 1260.0;
    }
    (base, s)
}

/// Горизонтальный сдвиг всей полосы (showresourcepanel.inc:58-63).
fn x_offset(w: f32, h: f32) -> f32 {
    let (base, s) = dpi_scale(w, h);
    let v = w / base;
    if v < 1280.0 {
        (-45.0 * s).round()
    } else if v < 1440.0 {
        -100.0
    } else {
        0.0
    }
}

/// X слота ресурса i (1..6) в координатах `halParentMiddle`
/// (showresourcepanel.inc:78-85).
fn slot_pos_x(i: usize) -> f32 {
    let i = i as f32;
    if i < 4.0 {
        162.0 * i - 483.0
    } else {
        162.0 * i - 484.0
    }
}

/// showresourcepanel.inc:28–33,86–100, dmscript.global:792–797,1191,
/// classes.script:4714,4747. Только у еды нет добавки через spacer4.
fn resource_hint(atlas: &HudAtlasRes, index: usize) -> String {
    let name = ["food", "wood", "stone", "gold", "iron", "coal"][index];
    let key = format!("resourcepanel.{name}.hint");
    let mut text = format!("%style(sans13)%{}", atlas.gui_text(&key, ""));
    if name != "food" {
        text.push_str("\r\n%style(spacer4)%\r\n%style(normal)%");
        text.push_str(&atlas.gui_text(&format!("{key}.add"), ""));
    }
    text
}

/// Сборка полосы. Зовётся при входе в матч — и в редакторе, и в обычной
/// партии: `ShowResourcePanel` оригинала скрыт только в главном меню.
pub fn setup(
    mut commands: Commands,
    mut atlas: ResMut<HudAtlasRes>,
    ui_font: Res<UiFont>,
    ui_serif: Res<UiSerif>,
    mut images: ResMut<Assets<Image>>,
) {
    if !atlas.is_ready() {
        warn!("полоса ресурсов: атласа hud.mat нет — рисую плейсхолдеры");
    }
    let serif13 = ui::serif(&ui_font, &ui_serif, FONT_SERIF_13);
    let sans12 = ui::font(&ui_font, FONT_SANS_12);

    let bg = atlas.image("resourcepanel.background", &mut images);
    let (bg_w, bg_h) = atlas.size_or("resourcepanel.background", (1159.0, BAR_H));
    let nofarm = atlas.image("icons.nofarm", &mut images);
    let (farm_w, farm_h) = atlas.size_or("icons.nofarm", (53.0, 52.0));
    // Картинка и её размер — заготовка спрайта до спавна ноды.
    type Sprite = (Option<Handle<Image>>, (f32, f32));
    let idle: Vec<(IdleKind, Sprite)> = [
        (IdleKind::Peasants, "idlepeasants"),
        (IdleKind::Mines, "idlemines"),
    ]
    .into_iter()
    .map(|(kind, n)| {
        let m = format!("icons.control.{n}");
        let img = atlas.image(&m, &mut images);
        (kind, (img, atlas.size_or(&m, (46.0, 46.0))))
    })
    .collect();
    let menu_img = atlas.button_image("btn.menu", ".normal", &mut images);
    let (menu_w, menu_h) = atlas
        .button_material("btn.menu", ".normal")
        .map(|m| atlas.size_or(&m, (204.0, 41.0)))
        .unwrap_or((204.0, 41.0));
    let menu_label = atlas.gui_text("menu.gamemenu", "Меню игры");

    commands
        .spawn((
            ResourceBarRoot,
            GameEnt,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Px(bg_h),
                ..default()
            },
        ))
        .with_children(|p| {
            // Фон с впечатанными иконками ресурсов.
            let mut node = p.spawn((
                HudUi,
                CenteredX {
                    pos_x: 0.0,
                    width: bg_w,
                },
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::Px(RES_OFF_Y),
                    width: Val::Px(bg_w),
                    height: Val::Px(bg_h),
                    ..default()
                },
            ));
            match bg {
                Some(h) => {
                    node.insert(ImageNode::new(h));
                }
                None => {
                    node.insert(BackgroundColor(Color::srgba(0.08, 0.07, 0.06, 0.9)));
                }
            }
            // Шесть чисел: собственные элементы КОРНЯ (не фона) — так задано
            // в скрипте, и при xoff они едут вместе с фоном. Родной растровый
            // serif13: перо = левый край узла (= 558 у первого слота после
            // центрирования), ячейка кладётся в pen − OffsX, тень (1,1).
            for (slot, res) in RES_DISPLAY.iter().enumerate() {
                p.spawn((
                    HudUi,
                    ResValue(*res),
                    CenteredX {
                        pos_x: slot_pos_x(slot + 1),
                        width: SLOT_W,
                    },
                    BitText::new("serif13", "0", DIGIT_COLOR).with_shadow(Vec2::splat(1.0)),
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::Px(NUM_TOP),
                        width: Val::Px(SLOT_W),
                        height: Val::Px(BAR_H),
                        ..default()
                    },
                ));
                // Отдельная активная зона, центр по Y тот же, что у родителя
                // (showresourcepanel.inc:141–144). Смещение X считает layout.
                p.spawn((
                    ResourceHint,
                    GuiHint::Explicit(resource_hint(&atlas, *res)),
                    HudUi,
                    CenteredX {
                        pos_x: slot_pos_x(slot + 1),
                        width: SLOT_W - 10.0,
                    },
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::Px(RES_OFF_Y - 10.0),
                        width: Val::Px(SLOT_W - 10.0),
                        height: Val::Px(bg_h),
                        ..default()
                    },
                ));
            }
            // Население: хит-зона 142×58 в (0,5); внутри иконка (0,3) и текст
            // (64,0) с вертикальным центром зоны.
            p.spawn((
                HudUi,
                GuiHint::Explicit("gui|resourcepanel.populationlimit".into()),
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(5.0),
                    width: Val::Px(142.0),
                    height: Val::Px(BAR_H),
                    ..default()
                },
            ))
            .with_children(|pop| {
                let mut icon = pop.spawn((
                    HudUi,
                    NoFarmIcon,
                    GuiHint::Explicit("gui|resourcepanel.populationlimit".into()),
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(0.0),
                        top: Val::Px(3.0),
                        width: Val::Px(farm_w),
                        height: Val::Px(farm_h),
                        ..default()
                    },
                ));
                if let Some(h) = nofarm {
                    icon.insert(ImageNode::new(h));
                }
                pop.spawn(Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(POP_TEXT_X),
                    // Скриптовый Y текста населения — 0 внутри зоны;
                    // поправка — плата за подменный шрифт.
                    top: Val::Px(SANS_BASELINE_FIX),
                    height: Val::Px(BAR_H),
                    align_items: AlignItems::Center, // valMiddle
                    ..default()
                })
                .with_children(|row| {
                    row.spawn((
                        PopUsed,
                        Text::new("0"),
                        sans12.clone(),
                        TextColor(LIMIT_RED),
                        shadow(),
                    ))
                    .with_child((
                        PopRest,
                        TextSpan::new(" из 0"),
                        sans12.clone(),
                        TextColor(DIGIT_COLOR),
                    ));
                });
            });
            // Кнопки «свободные крестьяне» и «свободные шахты» (3,64)/(3,114).
            // Кнопка оригинала — прозрачный `gc_gui_material_blank` РОВНО по
            // иконке (`:223, 236`; на `:221, 234` создаются сами картинки,
            // а `:219, 232` — чтение счётчиков gPlayer[..].counter.idle*),
            // поэтому хит-зона у нас — сама иконка. Срабатывает она по
            // НАЖАТИЮ (`press='d'`, eventresourcepanel.inc:31-42), как и
            // `Interaction::Pressed`.
            //
            // Маркера [`crate::ui::UiButton`] здесь намеренно НЕТ: `btnclick`
            // играется мышиным хуком только у кнопки с НЕПУСТЫМ материалом
            // (`mat<>gc_gui_material_blank`, onmousehook.inc:24-26), а у этих
            // двух он как раз blank — они молчат.
            for (kind, (img, (w, h))) in idle {
                let Some(handle) = img else { continue };
                p.spawn((
                    HudUi,
                    IdleIcon(kind),
                    // showresourcepanel.inc:35–36,219–243. Без дописки клавиши.
                    GuiHint::Explicit(
                        match kind {
                            IdleKind::Peasants => "gui|control.btn.idlepeasants",
                            IdleKind::Mines => "gui|control.btn.idlemines",
                        }
                        .into(),
                    ),
                    Button,
                    Interaction::default(),
                    ImageNode::new(handle),
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(3.0),
                        top: Val::Px(IDLE_TOP[kind.ind()]),
                        width: Val::Px(w),
                        height: Val::Px(h),
                        ..default()
                    },
                ))
                .with_children(|icon| {
                    // Число — ДОЧЕРНИЙ элемент иконки (`:224, 237`), смещение
                    // (3,0), выравнивание влево-вверх, цвет — тот же `color`
                    // полосы (#DDBB94, `:70-72`). На светлом портрете крестьянина
                    // добавляем тень, как у чисел ресурсов.
                    let mut label = BitText::new(IDLE_FONT, "", DIGIT_COLOR);
                    if kind == IdleKind::Peasants {
                        label = label.with_shadow(Vec2::ONE);
                    }
                    icon.spawn((
                        IdleCount(kind),
                        label,
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(IDLE_TEXT_X),
                            top: Val::Px(0.0),
                            width: Val::Px(w),
                            height: Val::Px(h),
                            ..default()
                        },
                    ));
                });
            }
            // «Меню игры»: halParentRightWidth/valParentTop, (−1, 1).
            let mut btn = p.spawn((
                HudUi,
                GameMenuBtn,
                // showresourcepanel.inc:425. Явный hint пуст.
                GuiHint::Named {
                    name: "btnmenu".into(),
                    material: "btn.menu".into(),
                },
                Button,
                Interaction::default(),
                Node {
                    position_type: PositionType::Absolute,
                    right: Val::Px(1.0),
                    top: Val::Px(1.0),
                    width: Val::Px(menu_w),
                    height: Val::Px(menu_h),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
            ));
            match menu_img {
                Some(h) => {
                    btn.insert(ImageNode::new(h));
                }
                None => {
                    btn.insert(BackgroundColor(Color::srgba(0.15, 0.12, 0.09, 0.9)));
                }
            }
            // Смещение подписи (4,0) относительно центра кнопки (`:426-427`).
            btn.with_children(|b| {
                b.spawn((
                    Text::new(menu_label),
                    serif13.clone(),
                    TextColor(DIGIT_COLOR),
                    shadow(),
                    Node {
                        margin: UiRect::left(Val::Px(8.0)),
                        ..default()
                    },
                ));
            });
        });
}

/// Пересчёт X центрированных элементов: зависит от ширины окна и `xoff`.
pub fn layout(windows: Query<&Window>, elems: Query<(&CenteredX, &mut Node, Has<ResourceHint>)>) {
    let Ok(win) = windows.single() else {
        return;
    };
    let (w, h) = (win.width(), win.height());
    // Winit can report a zero-sized surface while minimized. Keep the last
    // valid layout: dpi_scale then yields zero, and w / s would produce NaN.
    if w == 0.0 || h == 0.0 {
        return;
    }
    let (_, s) = dpi_scale(w, h);
    let parent_w = (w / s).round();
    let xoff = x_offset(w, h);
    for (c, mut node, hint) in elems {
        // halParentMiddle: целочисленные div 2, как в движке.
        let left = (parent_w / 2.0).floor() - (c.width / 2.0).floor() + c.pos_x + xoff;
        let offset = if !hint {
            0.0
        } else if s == 2.0 {
            160.0
        } else {
            60.0
        };
        let want = Val::Px(left - offset);
        if node.left != want {
            node.left = want;
        }
    }
}

/// Курсор над HUD — общий признак для матча и редактора; он же учитывает
/// модальный экран (маска меню помечена [`HudUi`], но её мало — см.
/// [`UiHover::modal`]).
#[allow(clippy::type_complexity)] // сигнатуры Query — идиома Bevy
pub fn hover(
    mut hover: ResMut<UiHover>,
    pause: Res<PauseRes>,
    trade: Res<pause::trade::Dialog>,
    settings: Res<crate::settings::SettingsScreen>,
    windows: Query<&Window>,
    dialogs: Query<&crate::modal::Dialog>,
    nodes: Query<
        (&ComputedNode, &UiGlobalTransform, &InheritedVisibility),
        Or<(With<HudUi>, With<crate::editor::EditorUi>)>,
    >,
) {
    let _s = crate::perfprobe::span("  resbar: hover");
    // contains_point работает в физических пикселях (как focus.rs bevy_ui).
    let cursor = windows
        .single()
        .ok()
        .and_then(|w| w.physical_cursor_position());
    let over_node = cursor.is_some_and(|p| {
        nodes
            .iter()
            .any(|(node, tf, vis)| vis.get() && node.contains_point(*tf, p))
    });
    // Экран настроек модален так же, как меню матча: пока он открыт,
    // `gbool_gui_ignoreonshortcut` глушит игровые шорткаты
    // (`eventsettings.inc:14`, `onshortcut.inc:4-5`), а мышь съедает его
    // полноэкранная маска (`showsettings.inc:683`).
    hover.modal = pause.open
        || settings.open
        || trade.is_open()
        || dialogs
            .iter()
            .any(|d| *d == crate::modal::Dialog::MigrateHost);
    hover.over = hover.modal || over_node;
}

/// Число ресурса строкой (`:101-103`).
fn amount_text(v: i64, lots: &str) -> String {
    if v > LOTS_OF_RESOURCES {
        lots.to_string()
    } else {
        v.to_string()
    }
}

/// Обновление чисел на месте (`bGetUpdate = True` оригинала: элементы не
/// пересоздаются, а переписываются каждый прогресс-тик).
#[allow(clippy::type_complexity)] // сигнатуры Query — идиома Bevy
pub fn update(
    game: Res<Game>,
    atlas: Res<HudAtlasRes>,
    time: Res<Time>,
    idle: Res<IdleRes>,
    mut texts: ParamSet<(
        Query<(&ResValue, &mut BitText)>,
        Query<(&mut Text, &mut TextColor), With<PopUsed>>,
        Query<&mut TextSpan, With<PopRest>>,
        Query<(&IdleCount, &mut BitText)>,
    )>,
    mut icons: ParamSet<(
        Query<&mut ImageNode, With<NoFarmIcon>>,
        Query<(&IdleIcon, &mut ImageNode)>,
    )>,
) {
    let lots = atlas.gui_text("resourcepanel.lotofresources", "9999999+");
    for (r, mut bt) in &mut texts.p0() {
        // Значение цветом #DDBB94, серая скобка прихода через разметку.
        // resconsume в ядре нет, поэтому income2 = 0 и скобка всегда серая
        // (в оригинале краснеет только у золота/железа/угля при перерасходе).
        let val = amount_text(game.resources[r.0.min(5)], &lots);
        let income = game.workers_on_res[r.0.min(5)];
        let s = format!("{val}%color({INCOME_GREY_HEX})%  ({income})");
        if bt.text != s {
            bt.text = s;
        }
    }

    // Население: «N из M», N краснеет при достигнутом лимите (`:180-189`).
    let (used, cap) = (game.pop_used, game.pop_cap);
    let limit = used >= cap;
    let template = atlas.misc_text(
        if limit {
            "resourcepanel.farmsnotenough"
        } else {
            "resourcepanel.farms"
        },
        "%farmused% из %farmexist%",
    );
    let (_pre, post) = template.split_once("%farmused%").unwrap_or(("", &template));
    let rest = post.replace("%farmexist%", &cap.to_string());
    if let Ok((mut t, mut color)) = texts.p1().single_mut() {
        let s = used.to_string();
        if t.0 != s {
            t.0 = s;
        }
        let want = if limit { LIMIT_RED } else { DIGIT_COLOR };
        if color.0 != want {
            color.0 = want;
        }
    }
    if let Ok(mut span) = texts.p2().single_mut() {
        if span.0 != rest {
            span.0 = rest;
        }
    }

    // Иконка жилья мигает при достигнутом лимите (`:165-178`, 0.85 с).
    let blink = if limit {
        let phase = (time.elapsed_secs() / BLINK_SEC).fract();
        // fade in/out + freeze: треугольник с полкой у полной яркости.
        (1.0 - (phase * 2.0 - 1.0).abs()).max(0.15)
    } else {
        1.0
    };
    for mut img in &mut icons.p0() {
        img.color = Color::srgba(1.0, 1.0, 1.0, blink);
    }
    // Незанятые крестьяне и шахты: иконка горит при ненуле и гаснет при нуле
    // (UserBlend 1 / 0.4 / 0.5, `:227-229, 240-242`).
    for (icon, mut img) in &mut icons.p1() {
        let a = idle_blend(icon.0, idle.count(icon.0));
        img.color = Color::srgba(1.0, 1.0, 1.0, a);
    }
    for (c, mut bt) in &mut texts.p3() {
        let s = idle_text(c.0, idle.count(c.0), game.play_side().is_some());
        if bt.text != s {
            bt.text = s;
        }
    }
}

/// Пересчёт счётчиков незанятых — каждый второй тик GUI
/// (`if ((gint_gui_progresstick mod 2) = 0)`, doprogress.inc:282). Наш счёт
/// дешевле оригинального (у него на каждый объект идёт вызов движка), но
/// каденс сохранён: по нему сверяются отклики кнопок.
///
/// Наблюдатель и клиент без слота не считают ничего: счётчики оригинала живут
/// у `gPlayer[myPlInd]`, а его нет.
pub fn idle_scan(net: Res<NetRes>, game: Res<Game>, mut idle: ResMut<IdleRes>) {
    let _s = crate::perfprobe::span("  resbar: незанятые");
    idle.tick = idle.tick.wrapping_add(1);
    if !idle.tick.is_multiple_of(2) {
        return;
    }
    let Some(side) = game.play_side() else {
        idle.peasants = 0;
        idle.mines = 0;
        return;
    };
    let (p, m) = idle_counts(&game.units, net.world(), side, |c| {
        crate::input::is_peasant(&game, c)
    });
    idle.peasants = p;
    idle.mines = m;
}

/// Кнопки незанятых полосы: срабатывают по НАЖАТИЮ (`press='d'`,
/// eventresourcepanel.inc:31-42) и делают ровно то же, что хоткеи `Ctrl+P` и
/// `Ctrl+M`, — потому что ничего сами не делают, а поднимают их шорткат
/// (`EmulateGUIShortcut`, `:35-36`). Заявка живёт до конца кадра и разбирается
/// в нём же: система стои́т ПЕРЕД [`crate::input::select_system`].
pub fn idle_buttons(
    btns: Query<(&IdleIcon, &Interaction), Changed<Interaction>>,
    hover: Res<UiHover>,
    mut fired: ResMut<FiredShortcuts>,
) {
    if hover.modal_mouse {
        return;
    }
    for (icon, inter) in &btns {
        if *inter != Interaction::Pressed {
            continue;
        }
        fired.emulate(icon.0.shortcut());
    }
}

/// «Меню игры» открывает ту же панель, что F10 (`eventresourcepanel.inc:19-27`)
/// — у оригинала это второй и последний вход в меню, а у нас третий: Esc его
/// тоже открывает, но только с пустых рук (отступления `escape-opens-menu` и
/// `escape-cancels-before-menu`, решения владельца 2026-08-21; в оригинале
/// ветка Escape меню не открывает, `onshortcut.inc:865-883`). Решение на все
/// три входа одно — [`pause::entry_effect`].
///
/// Кнопка делает РОВНО ДВА действия и в том же порядке, что оригинал:
/// `if (gint_gui_pickedbldhnd<>0) then _misc_GUICancelBuilding(True, False)`
/// (`:23-24`) и затем `EventMenu(tagShow)` (`:25`). Отмена — общая
/// [`pause::cancel_modes`], та же, что у клавиш: иначе «взял здание в руку →
/// кнопка меню → закрыл меню» оставляло призрак в руке, чего у оригинала нет.
///
/// Маска меню блокирует фокус, но `Interaction` рассчитан до переключения
/// F10/Escape. Общий захват мыши защищает также переходные кадры и удержание.
pub fn menu_button(
    btn: Query<&Interaction, (Changed<Interaction>, With<GameMenuBtn>)>,
    hover: Res<UiHover>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut panel: ResMut<crate::unitpanel::PanelRes>,
    mut modes: ResMut<crate::input::OrderModes>,
    mut paused: ResMut<PauseRes>,
    mut vis: Query<&mut Visibility, With<pause::PausePanel>>,
) {
    if paused.open || hover.captures_mouse(&buttons) {
        return;
    }
    if btn.iter().any(|it| *it == Interaction::Pressed) {
        // Третий аргумент — «есть что гасить»; кнопка открывает меню в любом
        // случае (`eventresourcepanel.inc:25` без условий), он ей безразличен.
        let eff = pause::entry_effect(
            pause::MenuEntry::ResourceBarButton,
            paused.open,
            pause::has_active(&panel, &modes),
        );
        if eff.cancel_modes {
            pause::cancel_modes(&mut panel, &mut modes);
        }
        if let Some(open) = eff.menu {
            pause::set_open(open, &mut paused, &mut vis);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Числа §6 спеки: левые края шести текстов при 1920×1027.
    #[test]
    fn slot_left_edges_1920() {
        let (w, h) = (1920.0, 1027.0);
        assert_eq!(x_offset(w, h), 0.0);
        let left = |i: usize| (w / 2.0).floor() - (SLOT_W / 2.0).floor() + slot_pos_x(i);
        let got: Vec<f32> = (1..=6).map(left).collect();
        assert_eq!(got, vec![558.0, 720.0, 882.0, 1043.0, 1205.0, 1367.0]);
        // фон полосы: 960 − 579 + 0
        assert_eq!((w / 2.0).floor() - (1159.0f32 / 2.0).floor(), 381.0);
    }

    /// §9.5: при 1280×720 полоса уезжает влево на 100 px.
    #[test]
    fn shift_at_1280() {
        let (w, h) = (1280.0, 720.0);
        assert_eq!(x_offset(w, h), -100.0);
        let bg_left = (w / 2.0).floor() - (1159.0f32 / 2.0).floor() + x_offset(w, h);
        assert_eq!(bg_left, -39.0);
    }

    #[test]
    fn shift_below_1280() {
        // 1024×768: dpiscale = 1024/1260, xoff = round(−45·dpiscale) = −37
        assert_eq!(x_offset(1024.0, 768.0), -37.0);
    }

    #[test]
    fn resource_bar_layout_survives_minimize_and_restore() {
        let mut app = App::new();
        app.add_systems(Update, layout);
        let window = app
            .world_mut()
            .spawn(Window {
                resolution: bevy::window::WindowResolution::new(1280, 720),
                ..default()
            })
            .id();
        let background = app
            .world_mut()
            .spawn((
                CenteredX {
                    pos_x: 0.,
                    width: 1159.,
                },
                Node::default(),
            ))
            .id();
        app.update();
        assert_eq!(app.world().get::<Node>(background).unwrap().left, px(-39.));

        app.world_mut()
            .get_mut::<Window>(window)
            .unwrap()
            .resolution
            .set_physical_resolution(0, 0);
        app.update();
        assert_eq!(app.world().get::<Node>(background).unwrap().left, px(-39.));

        app.world_mut()
            .get_mut::<Window>(window)
            .unwrap()
            .resolution
            .set_physical_resolution(1920, 1080);
        app.update();
        assert_eq!(app.world().get::<Node>(background).unwrap().left, px(381.));
    }

    /// Мир для счётчиков: класс крестьянина, класс солдата и шахта на 5 мест.
    fn idle_world() -> sim::World {
        use sim::building::{BuildingClass, Footprint};
        let mut db = sim::classgen::SpecDb::default();
        let mut peasant = sim::classgen::UnitSpec {
            sid: "peasant".into(),
            maxhp: 100,
            ..Default::default()
        };
        peasant
            .extra
            .insert("usage".into(), sim::class::USAGE_PEASANT);
        let mut soldier = sim::classgen::UnitSpec {
            sid: "soldier".into(),
            maxhp: 100,
            ..Default::default()
        };
        // `usage = gc_obj_usage_lightinfantry` (dmscript.global): любой
        // не-крестьянин, доезжающий до `World::classes`.
        soldier.extra.insert("usage".into(), 20);
        db.units.insert("peasant".into(), peasant);
        db.units.insert("soldier".into(), soldier);
        let mut mine = BuildingClass::simple("eurgol", 2500, Footprint::rect(2, 2));
        mine.usage = sim::building::USAGE_MINE;
        mine.peasant_absorber = 5;
        sim::World::new(2, sim::Map::open(64, 64), sim::classgen::build(&db))
            .with_building_classes(vec![mine])
    }

    /// Индекс класса по sid: порядок, которым их разложил `classgen::build`,
    /// не наше дело.
    fn class_of(w: &sim::World, sid: &str) -> u16 {
        w.classes
            .iter()
            .position(|c| c.sid == sid)
            .unwrap_or_else(|| panic!("класс {sid}")) as u16
    }

    #[test]
    fn idle_peasant_label_tracks_usage_orders_and_player_slot() {
        let mut w = idle_world();
        let pea = class_of(&w, "peasant");
        let soldier = class_of(&w, "soldier");
        w.classes[pea as usize].sid = "worker".into();
        w.classes[soldier as usize].sid = "peasant_guard".into();
        for (x, class) in [(10, pea), (11, soldier)] {
            w.spawn(
                0,
                class,
                sim::V2::new(sim::Fx::from_num(x), sim::Fx::from_num(10)),
            );
        }
        let mut game = Game::new();
        game.side = Some(0);
        game.units = client::logic::view_units(&w);
        game.class_sids = w.classes.iter().map(|c| c.sid.clone()).collect();
        game.peasants = w.classes.iter().map(|c| c.is_peasant()).collect();
        let mut app = App::new();
        app.insert_resource(game)
            .insert_resource(NetRes::for_test_world(w))
            .init_resource::<IdleRes>()
            .init_resource::<HudAtlasRes>()
            .init_resource::<Time>()
            .add_systems(Update, (idle_scan, update).chain());
        let label = app
            .world_mut()
            .spawn((
                IdleCount(IdleKind::Peasants),
                BitText::new(IDLE_FONT, "", DIGIT_COLOR),
            ))
            .id();
        for (side, idle, expected) in [
            (Some(0), true, "1"),
            (Some(0), false, "0"),
            (Some(0), true, "1"),
            (Some(net::SIDE_OBSERVER), true, ""),
            (None, true, ""),
        ] {
            let mut game = app.world_mut().resource_mut::<Game>();
            game.side = side;
            game.units[0].idle = idle;
            app.update();
            app.update();
            assert_eq!(app.world().get::<BitText>(label).unwrap().text, expected);
        }
    }

    #[test]
    fn idle_glyphs_fit_the_icon_at_window_and_high_dpi_sizes() {
        use bevy::camera::{ComputedCameraValues, RenderTargetInfo};
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let mut app = App::new();
        let mut game = Game::new();
        game.side = Some(0);
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            bevy::input::InputPlugin,
            WindowPlugin::default(),
            AssetPlugin::default(),
            ImagePlugin::default(),
            bevy::mesh::MeshPlugin,
            bevy::camera::CameraPlugin,
            bevy::text::TextPlugin,
            bevy::ui::UiPlugin,
            DefaultPickingPlugins,
        ))
        .init_resource::<Assets<TextureAtlasLayout>>()
        .insert_resource(game)
        .insert_resource(UiFont(default()))
        .insert_resource(UiSerif(None))
        .insert_resource(HudAtlasRes::load(Some(&dir)))
        .init_resource::<IdleRes>()
        .add_systems(Startup, setup)
        .add_systems(Update, (layout, update, crate::bitfont::rebuild).chain());
        crate::bitfont::insert_fonts(&mut app, Some(&dir));
        let camera = app.world_mut().spawn(Camera2d).id();
        for (w, h, dpi, count) in [
            (1280, 720, 1.0, 0),
            (1920, 1080, 1.5, 18),
            (3840, 2160, 2.0, 123),
        ] {
            let world = app.world_mut();
            let mut resolution = bevy::window::WindowResolution::new(w, h);
            resolution.set_scale_factor_override(Some(dpi));
            world
                .query::<&mut Window>()
                .single_mut(world)
                .unwrap()
                .resolution = resolution;
            world.get_mut::<Camera>(camera).unwrap().computed = ComputedCameraValues {
                target_info: Some(RenderTargetInfo {
                    physical_size: UVec2::new(w, h),
                    scale_factor: dpi,
                }),
                ..default()
            };
            world.resource_mut::<IdleRes>().peasants = count;
            app.update();
            app.update();
            let world = app.world_mut();
            let (_, children) = world
                .query::<(&IdleCount, &Children)>()
                .iter(world)
                .find(|(kind, _)| kind.0 == IdleKind::Peasants)
                .unwrap();
            assert_eq!(children.len(), count.to_string().len() * 2);
            for glyph in children.iter() {
                let size = world.get::<ComputedNode>(glyph).unwrap().size();
                let pos = world
                    .get::<UiGlobalTransform>(glyph)
                    .unwrap()
                    .transform_point2(Vec2::ZERO);
                assert!(size.min_element() > 0.0);
                assert!((pos / dpi).cmpge(Vec2::new(3., 64.)).all());
                assert!((pos / dpi).cmplt(Vec2::new(49., 110.)).all());
            }
        }
    }

    #[test]
    fn idle_counts_candidates_before_squad_expansion() {
        let mut w = idle_world();
        let pea = class_of(&w, "peasant");
        for x in 10..13 {
            w.spawn(
                0,
                pea,
                sim::V2::new(sim::Fx::from_num(x), sim::Fx::from_num(10)),
            );
        }
        let mut units = client::logic::view_units(&w);
        units[1].squad = Some(0);
        units[2].squad = Some(0);
        units[2].idle = false;
        assert_eq!(idle_counts(&units, Some(&w), 0, |c| c == pea), (2, 0));
        assert_eq!(select::peasants(&units, 0, true, |c| c == pea).len(), 3);
    }

    /// На одиночках счёт и итоговая выборка совпадают.
    #[test]
    fn idle_counts_match_the_selection() {
        let mut w = idle_world();
        let pea = class_of(&w, "peasant");
        let sol = class_of(&w, "soldier");
        let at = |x: i32, y: i32| sim::V2::new(sim::Fx::from_num(x), sim::Fx::from_num(y));
        // Тот же предикат, что у клиента (`input::is_peasant` по
        // `Game::class_sids`), только снятый с мира заранее — иначе замыкание
        // держало бы `w` на весь тест.
        let sids: Vec<String> = w.classes.iter().map(|c| c.sid.clone()).collect();
        let is_pea = |c: u16| sids.get(c as usize).is_some_and(|s| s.starts_with("pea"));
        // Шахты: одна набрана под завязку (5/5), вторая держит 4/5.
        let full = w.place_building_forced(0, 0, at(30, 30)).expect("шахта 1");
        let short = w.place_building_forced(0, 0, at(40, 40)).expect("шахта 2");
        let seat = |n: u32| {
            (0..n)
                .map(|i| sim::UnitId {
                    index: i,
                    generation: 0,
                })
                .collect::<Vec<_>>()
        };
        w.buildings[full.index as usize].inside = seat(5);
        w.buildings[short.index as usize].inside = seat(4);
        // Крестьяне: стоящий без приказа считается, идущий и сидящий внутри —
        // нет; солдат и чужой крестьянин тоже.
        let stand = w.spawn(0, pea, at(10, 10));
        let walking = w.spawn(0, pea, at(12, 10));
        w.units[walking.index as usize].walking = true;
        let hidden = w.spawn(0, pea, at(14, 10));
        w.units[hidden.index as usize].inside = Some(full);
        w.spawn(0, sol, at(16, 10));
        w.spawn(1, pea, at(18, 10));

        let units = client::logic::view_units(&w);
        assert_eq!(
            select::peasants(&units, 0, true, is_pea),
            vec![stand],
            "незанятый ровно один"
        );
        assert_eq!(
            select::idle_mines(&w, 0),
            vec![short],
            "недобор только у второй"
        );
        assert_eq!(idle_counts(&units, Some(&w), 0, is_pea), (1, 1));
        // У соседа свой счёт: его крестьянин простаивает, шахт у него нет.
        assert_eq!(idle_counts(&units, Some(&w), 1, is_pea), (1, 0));

        // Пятый идёт внутрь: место зарезервировано (`insidereserved`,
        // doprogress.inc:364), и шахта из счёта уходит.
        let walker = w.spawn(0, pea, at(41, 41));
        w.units[walker.index as usize].order = sim::Order::GoInside {
            target: short,
            goal: at(40, 40),
            index: 0,
            entry_latched: None,
        };
        let units = client::logic::view_units(&w);
        assert_eq!(
            idle_counts(&units, Some(&w), 0, is_pea).1,
            0,
            "резерв закрывает недобор"
        );
        // Недострой не считается (`bbuilt`, :356) — даже пустой.
        w.buildings[short.index as usize].built = false;
        w.buildings[short.index as usize].inside.clear();
        assert_eq!(idle_counts(&units, Some(&w), 0, is_pea).1, 0);
        // Мира нет (лобби, наблюдатель) — шахты не считаются вовсе.
        assert_eq!(idle_counts(&units, None, 0, is_pea), (1, 0));
    }

    /// §4.2: яркость иконки — 1 при ненуле, иначе 0.4 у крестьян и 0.5 у шахт
    /// (`:227-229, 240-242`); число видно только при ненуле (`:225, 238`).
    #[test]
    fn icon_blend_and_count_text() {
        assert_eq!(idle_blend(IdleKind::Peasants, 0), 0.4);
        assert_eq!(idle_blend(IdleKind::Mines, 0), 0.5);
        assert_eq!(idle_blend(IdleKind::Peasants, 1), 1.0);
        assert_eq!(idle_blend(IdleKind::Mines, 7), 1.0);
        assert_eq!(idle_text(IdleKind::Mines, 0, true), "");
        assert_eq!(idle_text(IdleKind::Mines, 12, true), "12");
        assert_eq!(idle_text(IdleKind::Peasants, 0, true), "0");
        assert_eq!(idle_text(IdleKind::Peasants, 12, false), "");
        // Раскладка кнопок: (3, 64) и (3, 64+50), смещение числа (3, 0).
        assert_eq!(IDLE_TOP, [64.0, 114.0]);
        assert_eq!(IDLE_TEXT_X, 3.0);
    }

    /// §4.2: кнопка ничего не выделяет сама — она поднимает ТОТ ЖЕ шорткат,
    /// что `Ctrl+P` и `Ctrl+M` (`EmulateGUIShortcut('select|idlepeasants')`,
    /// eventresourcepanel.inc:35-36). Отсюда и «второе нажатие ведёт камеру»:
    /// ветка `bDouble` живёт в разборе шорткатов (`onshortcut.inc:531-548`).
    #[test]
    fn button_fires_the_same_shortcut_as_the_hotkey() {
        assert_eq!(
            IdleKind::Peasants.shortcut(),
            Action::SelectPeasants { idle: true }
        );
        assert_eq!(IdleKind::Mines.shortcut(), Action::SelectIdleMines);
        // Те же действия стоят у `Ctrl+P`/`` ` `` и `Ctrl+M` в раскладке.
        let by = |name: &str| {
            client::logic::hotkeys::HOTKEYS_CFG
                .iter()
                .find(|e| e.action == name)
                .and_then(|e| e.ours)
        };
        assert_eq!(
            by("select|idlepeasants"),
            Some(IdleKind::Peasants.shortcut())
        );
        assert_eq!(by("select|idlemines"), Some(IdleKind::Mines.shortcut()));
    }

    #[test]
    fn hud_buttons_respect_modal_mouse_capture() {
        for key in [KeyCode::F10, KeyCode::Escape] {
            for idle in [Some(IdleKind::Peasants), Some(IdleKind::Mines), None] {
                let mut app = App::new();
                app.insert_resource(Game::new())
                    .init_resource::<ButtonInput<KeyCode>>()
                    .init_resource::<ButtonInput<MouseButton>>()
                    .init_resource::<crate::settings::SettingsStore>()
                    .init_resource::<crate::settings::SettingsScreen>()
                    .init_resource::<pause::trade::Dialog>()
                    .init_resource::<PauseRes>()
                    .init_resource::<crate::stats_flow::StatsFlow>()
                    .init_resource::<crate::hud::BannerRes>()
                    .init_resource::<crate::minimap::MinimapRes>()
                    .init_resource::<UiHover>()
                    .init_resource::<crate::unitpanel::PanelRes>()
                    .init_resource::<crate::input::OrderModes>()
                    .init_resource::<crate::input::SelRes>()
                    .init_resource::<FiredShortcuts>()
                    .init_resource::<crate::order_feedback::OrderBrush>()
                    .add_systems(PreUpdate, crate::input::shortcuts)
                    .add_systems(
                        Update,
                        (
                            crate::game_input_gate(),
                            pause::toggle,
                            crate::game_modal_input_gate(),
                            idle_buttons,
                        )
                            .chain(),
                    );
                let button = if let Some(kind) = idle {
                    app.world_mut()
                        .spawn((IdleIcon(kind), Interaction::None))
                        .id()
                } else {
                    app.world_mut().spawn((GameMenuBtn, Interaction::None)).id()
                };
                let key_down = |app: &mut App| {
                    app.world_mut()
                        .resource_mut::<ButtonInput<KeyCode>>()
                        .press(key);
                    app.update();
                };
                let key_up = |app: &mut App| {
                    app.world_mut()
                        .resource_mut::<ButtonInput<KeyCode>>()
                        .release(key);
                    app.update();
                };
                key_down(&mut app);
                app.world_mut()
                    .resource_mut::<ButtonInput<MouseButton>>()
                    .press(MouseButton::Left);
                *app.world_mut().get_mut::<Interaction>(button).unwrap() = Interaction::Pressed;
                key_up(&mut app);
                assert!(app.world().resource::<PauseRes>().open);
                assert!(!app
                    .world()
                    .resource::<FiredShortcuts>()
                    .iter()
                    .any(|a| idle.is_some_and(|kind| a == kind.shortcut())));
                app.world_mut()
                    .resource_mut::<ButtonInput<MouseButton>>()
                    .release(MouseButton::Left);
                *app.world_mut().get_mut::<Interaction>(button).unwrap() = Interaction::None;
                key_down(&mut app);
                app.world_mut()
                    .resource_mut::<ButtonInput<MouseButton>>()
                    .press(MouseButton::Left);
                app.world_mut()
                    .resource_mut::<ButtonInput<MouseButton>>()
                    .press(MouseButton::Right);
                *app.world_mut().get_mut::<Interaction>(button).unwrap() = Interaction::Pressed;
                key_up(&mut app);
                assert!(!app.world().resource::<PauseRes>().open, "{key:?} {idle:?}");
                assert!(!app
                    .world()
                    .resource::<FiredShortcuts>()
                    .iter()
                    .any(|a| idle.is_some_and(|kind| a == kind.shortcut())));
                // A fresh LMB press after closing the menu still belongs to
                // the captured RMB gesture until both buttons are released.
                app.world_mut()
                    .resource_mut::<ButtonInput<MouseButton>>()
                    .release(MouseButton::Left);
                *app.world_mut().get_mut::<Interaction>(button).unwrap() = Interaction::None;
                app.update();
                app.world_mut()
                    .resource_mut::<ButtonInput<MouseButton>>()
                    .press(MouseButton::Left);
                *app.world_mut().get_mut::<Interaction>(button).unwrap() = Interaction::Pressed;
                app.update();
                assert!(app.world().resource::<UiHover>().modal_mouse);
                assert!(!app.world().resource::<PauseRes>().open);
                assert_eq!(app.world().resource::<FiredShortcuts>().iter().count(), 0);
                app.world_mut()
                    .resource_mut::<ButtonInput<MouseButton>>()
                    .release(MouseButton::Left);
                app.world_mut()
                    .resource_mut::<ButtonInput<MouseButton>>()
                    .release(MouseButton::Right);
                *app.world_mut().get_mut::<Interaction>(button).unwrap() = Interaction::None;
                app.update();
                app.world_mut()
                    .resource_mut::<ButtonInput<MouseButton>>()
                    .clear();
                app.update();
                app.world_mut()
                    .resource_mut::<ButtonInput<MouseButton>>()
                    .press(MouseButton::Left);
                *app.world_mut().get_mut::<Interaction>(button).unwrap() = Interaction::Pressed;
                app.update();
                assert_eq!(app.world().resource::<PauseRes>().open, idle.is_none());
                assert_eq!(
                    app.world()
                        .resource::<FiredShortcuts>()
                        .iter()
                        .collect::<Vec<_>>(),
                    idle.map(IdleKind::shortcut).into_iter().collect::<Vec<_>>()
                );
            }
        }
    }

    #[test]
    fn lots_of_resources() {
        assert_eq!(amount_text(1_000_000, "9999999+"), "1000000");
        assert_eq!(amount_text(99_999_999, "9999999+"), "99999999");
        assert_eq!(amount_text(100_000_000, "9999999+"), "9999999+");
    }
}
