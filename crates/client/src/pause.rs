//! Внутриигровое меню матча (`ShowMenu`): Продолжить / Сдаться / Покинуть
//! матч / Выйти из игры. Спека — `docs/spec/editor-panel-and-menu-modality.md`
//! (тема B). Отдельного меню у редактора и повтора нет: экран один на все
//! режимы, различаются только доступные кнопки (§9.6).
//!
//! Экран МОДАЛЬНЫЙ, и модальность сделана ровно тем механизмом, что в
//! оригинале: корень — полноэкранная маска, которая ПРИНИМАЕТ МЫШЬ
//! (`_gui_CreateImageActive` строит её по шаблону `btn.dummy`, у которого
//! `Events.ceMouse = True` — showmenu.inc:52-58, gui.script:240, hud.lib:19-23),
//! а весь остальной ввод гейтится одним условием «под курсором есть элемент
//! GUI» (`GetGUIElementUnderMouse<>0`: приказы и выделение — onmousemove.inc:71,
//! дерево курсоров — doupdatecursor.inc:6, краевая прокрутка —
//! oncamera.inc:15-16). У нас это условие живёт в [`crate::resbar::UiHover`],
//! поэтому маска помечена [`HudUi`] и попадает в тот же геометрический расчёт,
//! а флаг `UiHover::modal` добивает случаи, где геометрии мало (курсор вне
//! окна — оригинал его отпускает, `SetClipCursor(False)`, eventmenu.inc:31, и
//! клавиатура: видимый модальный экран съедает встроенные шорткаты,
//! onshortcut.inc:157-191).
//!
//! Разница с оверлеем «ПАУЗА» намеренная: его маску строит `_gui_CreateImage`,
//! который явно снимает события (`SetGUIAllowEvents(False,False,False)`,
//! gui.script:230) — пауза мышь НЕ блокирует, меню блокирует (§9.1).
//!
//! «Сдаться» — та же кнопка меню оригинала (`showmenu.inc:85-120`):
//! видна только при `victorystate = none` (иначе на её месте «Статистика»,
//! :115-118), шлёт `Command::Surrender` — единственный добровольный путь
//! проиграть (`_misc_Surrender`, miscext2.script:3849-3896). Сдача и выход
//! в меню требуют подтверждения (eventmenu.inc:56-67,99-109).

use crate::game::{Game, NetRes};
use crate::hostctl::HostGuard;
use crate::hudatlas::HudAtlasRes;
use crate::modal::{self, Dialog, Tag};
use crate::resbar::HudUi;
use crate::stats_flow::StatsFlow;
use crate::ui::{self, UiFont, UiSerif};
use crate::{AppState, GameEnt};
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use client::logic::guicolor;
use client::logic::pausemenu as pm;
use sim::Command;

pub mod trade;

/// Слой меню: у оригинала `ShowMenu` добавляется в `top` ПОЗЖЕ полосы
/// ресурсов, палитры редактора и миникарты (`doinitialize.inc:82-118`), то
/// есть лежит выше них всех. У нас самый высокий занятый слой — выпадающий
/// список наций палитры (`GlobalZIndex(10)`), поэтому меню уходит заведомо
/// выше: равные слои Bevy разводит порядком спавна корней, а он лотерея.
const MENU_Z: i32 = 100;

/// `gc_font_serif_21` заголовка (`showmenu.inc:97`) и `gc_font_serif_15`
/// подписей (`:48`). Кегли пересчитаны от откалиброванного `serif13 = 14.7`
/// (`resbar.rs:63`); точная калибровка — за сверкой планки `pixel`.
const FONT_SERIF_21: f32 = 23.7;
const FONT_SERIF_15: f32 = 17.0;

/// Затемнение маски: `SetGUIElementUserBlend(elmMask, 0.325)`
/// (`showmenu.inc:57`) — та же величина, что у оверлея паузы
/// (`showpause.inc:48`).
const MASK_ALPHA: f32 = 0.325;

/// Прозрачность маски меню, когда поверх него открыт экран настроек.
///
/// Оригинал при входе в настройки из игрового меню ПРЯЧЕТ его `blackmask`
/// (`eventmenu.inc:72-74`) и возвращает на выходе, если окно `Menu` всё ещё
/// видимо (`eventsettings.inc:791-797`). Своей маски экран настроек в матче не
/// добавляет — там она прозрачная (`showsettings.inc:700`), так что фон партии
/// под настройками НЕ затемнён вовсе. Сама панель меню при этом остаётся на
/// месте: прячется только затемнение.
pub fn menu_mask_alpha(settings_open: bool) -> f32 {
    if settings_open {
        0.0
    } else {
        MASK_ALPHA
    }
}

/// `menu.btn.traderesources` (ru/new.txt:640).
const TRADE_LABEL: &str = "Передать ресурсы";

/// `traderesource.btn.disabled.hint` (ru/new.txt:959) — подсказка недоступной
/// кнопки. Подсказок у этого слоя кнопок ещё нет (долг), поэтому текст пока
/// лежит здесь константой и уходит в отладочную строку по клику.
const TRADE_DISABLED_HINT: &str =
    "Передача ресурсов доступна если есть союзные игроки и прошло больше 15 минут игры.";

#[derive(Resource, Default)]
pub struct PauseRes {
    pub open: bool,
}

#[derive(Component)]
pub struct PausePanel;

/// Только индикация. Мышь и приказы доступны и при остановленных часах.
#[derive(Component)]
pub struct ManualNotice;

#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub enum PauseButton {
    Resume,
    /// «Настройки» (тег 102 игрового меню, `showmenu.inc:111`): кнопка активна
    /// безусловно, открывает экран настроек ([`crate::settings`],
    /// `eventmenu.inc:68-77`).
    Settings,
    /// «Передать ресурсы» (`btraderesources`, тег 111, showmenu.inc:102).
    /// Видна там же, где «Сдаться», а ДОСТУПНА по гейту союзной торговли
    /// (`btradeallowed`, :95 = [`sim::World::ally_trade_allowed`]).
    TradeResources,
    /// `_misc_Surrender(False)`: `bleave := True`, `victorystate := lose`.
    /// Армию не убивает мгновенно — она тает пачками по квотам (спека §7.2).
    Surrender,
    /// Вместо сдачи у наблюдателя и после итога (showmenu.inc:115-118).
    Statistics,
    /// В главное меню; у host & play — остановка хост-потока стоп-флагом.
    Leave,
    Quit,
}

/// Одетая кнопка меню: материал `btn.large` со всеми состояниями и подпись
/// `serif15` цветом `(255, 220, 170, 255)` при множителе 0.9
/// (`showmenu.inc:35`, `:48`). Множитель гасит ВСЕ четыре канала, включая
/// альфу (`gui.script:89-92`), — «отдельного бленда» здесь нет, см.
/// [`crate::logic::guicolor::setup_tcolor_integer`].
fn menu_button(
    p: &mut ChildSpawnerCommands,
    skin: &MenuSkin,
    tf: TextFont,
    label: &str,
    gap: f32,
    marker: impl Bundle,
) {
    let (r, g, b, a) = pm::BTN_TEXT;
    // Цвет считает общая `_gui_SetupTColorInteger`: множитель гасит и альфу
    // (`gui.script:87-92`), поэтому «отдельного бленда» тут нет.
    let (cr, cg, cb, ca) = guicolor::setup_tcolor_integer(r, g, b, a, pm::BTN_TEXT_BRIGHT);
    p.spawn((
        Button,
        ui::UiButton,
        ui::SkinnedButton {
            normal: skin.normal.clone(),
            hover: skin.hover.clone(),
            pressed: skin.pressed.clone(),
            disabled: skin.disabled.clone(),
        },
        marker,
        ImageNode::solid_color(Color::NONE),
        Node {
            width: Val::Px(pm::BTN_SIZE.0),
            height: Val::Px(pm::BTN_SIZE.1),
            margin: UiRect::top(Val::Px(gap)),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
    ))
    .with_children(|t| {
        t.spawn((
            Text::new(label),
            tf,
            TextColor(Color::srgba(cr, cg, cb, ca)),
        ));
    });
}

/// Хэндлы четырёх состояний `btn.large`.
struct MenuSkin {
    normal: Option<Handle<Image>>,
    hover: Option<Handle<Image>>,
    pressed: Option<Handle<Image>>,
    disabled: Option<Handle<Image>>,
}

pub fn setup(
    mut commands: Commands,
    ui_font: Res<UiFont>,
    ui_serif: Res<UiSerif>,
    mut atlas: ResMut<HudAtlasRes>,
    mut images: ResMut<Assets<Image>>,
) {
    let skin = MenuSkin {
        normal: atlas.button_image(pm::BTN_MATERIAL, "normal", &mut images),
        hover: atlas.button_image(pm::BTN_MATERIAL, "hover", &mut images),
        pressed: atlas.button_image(pm::BTN_MATERIAL, "pressed", &mut images),
        disabled: atlas.button_image(pm::BTN_MATERIAL, "disabled", &mut images),
    };
    let paper_ready = atlas.has("paper.background");
    let header = atlas.gui_text(pm::HEADER_KEY, "Меню игры");
    let serif21 = ui::serif(&ui_font, &ui_serif, FONT_SERIF_21);
    let serif15 = ui::serif(&ui_font, &ui_serif, FONT_SERIF_15);
    // showpause.inc:9–23,43–54. Плашка вне меню и ниже него.
    commands
        .spawn((
            ManualNotice,
            GameEnt,
            FocusPolicy::Pass,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, MASK_ALPHA)),
            Visibility::Hidden,
            GlobalZIndex(MENU_Z - 1),
        ))
        .with_children(|mask| {
            mask.spawn((
                Node {
                    min_width: Val::Px(209.0),
                    min_height: Val::Px(100.0),
                    padding: UiRect::axes(Val::Px(32.0), Val::Px(16.0)),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                BackgroundColor(if paper_ready {
                    Color::NONE
                } else {
                    Color::srgb_u8(240, 225, 188)
                }),
            ))
            .with_children(|p| {
                p.spawn((
                    crate::paperwin::PaperFrame::new(),
                    crate::paperwin::frame_node(),
                ));
                p.spawn((
                    Text::new(atlas.gui_text("text.pause", "Пауза")),
                    serif21.clone(),
                    TextColor(Color::srgb_u8(64, 0, 0)),
                ));
            });
        });
    commands
        .spawn((
            PausePanel,
            GameEnt,
            // Маска — обычный элемент GUI, ПРИНИМАЮЩИЙ мышь (`btn.dummy`,
            // `ceMouse = True`): она попадает в `GetGUIElementUnderMouse`
            // (у нас — в геометрию `resbar::hover`) и тем самым гасит мир,
            // HUD, миникарту и краевую прокрутку одним механизмом.
            HudUi,
            // Явный `Block` вместо умолчания: клики по кнопкам НИЖЕ маски
            // (полоса ресурсов, палитра редактора) не должны доезжать до них,
            // как не доезжают в оригинале.
            FocusPolicy::Block,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, MASK_ALPHA)),
            Visibility::Hidden,
            GlobalZIndex(MENU_Z),
        ))
        .with_children(|p| {
            p.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    // Ширина окна — `max(200, самый широкий текст) + 96`
                    // (`showmenu.inc:124`); у нас самый широкий элемент —
                    // кнопка 235, поэтому окно берёт минимум и растёт по ней.
                    min_width: Val::Px(pm::MIN_WIDTH + pm::MARGIN * 8.0 * 2.0),
                    min_height: Val::Px(pm::MIN_HEIGHT),
                    // Поле снизу `cmargin7` есть, сверху нет: заголовок сам
                    // отступает на `cmargin4` (`:97`, `:123`).
                    padding: UiRect::new(
                        Val::Px(pm::MARGIN * 8.0),
                        Val::Px(pm::MARGIN * 8.0),
                        Val::Px(pm::HEADER_Y),
                        Val::Px(pm::MARGIN * 7.0),
                    ),
                    ..default()
                },
                // Заливка — только когда бумаги нет (нет копии игры).
                BackgroundColor(if paper_ready {
                    Color::NONE
                } else {
                    Color::srgb(0.10, 0.12, 0.09)
                }),
            ))
            .with_children(|p| {
                // Рама — первым ребёнком, под содержимым: общий виджет
                // ([`crate::paperwin`]), тот же, что у окна итога.
                p.spawn((
                    crate::paperwin::PaperFrame::new(),
                    crate::paperwin::frame_node(),
                ));
                // Заголовок с тенью (`_gui_CreateTextShadowed`, `:97`).
                let (hr, hg, hb, ha) = pm::HEADER_COLOR;
                let (hr, hg, hb, ha) =
                    guicolor::setup_tcolor_integer(hr, hg, hb, ha, pm::HEADER_BRIGHT);
                let (sr, sg, sb, sa) = pm::HEADER_SHADOW;
                let (sr, sg, sb, sa) =
                    guicolor::setup_tcolor_integer(sr, sg, sb, sa, pm::HEADER_SHADOW_BRIGHT);
                p.spawn((
                    Text::new(header),
                    serif21.clone(),
                    TextColor(Color::srgba(hr, hg, hb, ha)),
                    TextShadow {
                        offset: Vec2::new(pm::HEADER_SHADOW_OFFSET.0, pm::HEADER_SHADOW_OFFSET.1),
                        // Тень полупрозрачная: альфа 168/255 (`showmenu.inc:33`).
                        color: Color::srgba(sr, sg, sb, sa),
                    },
                ));
                // Отступы — по таблице оригинала ([`pm::gap`]): у «Продолжить»
                // `cmargin2`, у отделяющих группу — плюс `cSmallOffset`, у
                // «Настроек» — плюс 25 (`showmenu.inc:99-120`).
                menu_button(
                    p,
                    &skin,
                    serif15.clone(),
                    "Продолжить",
                    pm::gap(pm::Item::Continue),
                    PauseButton::Resume,
                );
                // Порядок оригинала: «Продолжить», «Передать ресурсы»,
                // «Сдаться» (showmenu.inc:100-102, :110-118).
                menu_button(
                    p,
                    &skin,
                    serif15.clone(),
                    TRADE_LABEL,
                    pm::gap(pm::Item::TradeResources),
                    PauseButton::TradeResources,
                );
                menu_button(
                    p,
                    &skin,
                    serif15.clone(),
                    "Сдаться",
                    pm::gap(pm::Item::SurrenderOrStatistics),
                    PauseButton::Surrender,
                );
                menu_button(
                    p,
                    &skin,
                    serif15.clone(),
                    "Статистика",
                    pm::gap(pm::Item::SurrenderOrStatistics),
                    PauseButton::Statistics,
                );
                // «Настройки» стоит там же, где в оригинале: между «Сдаться»
                // и выходом (`showmenu.inc:111`), доступна всегда.
                menu_button(
                    p,
                    &skin,
                    serif15.clone(),
                    "Настройки",
                    pm::gap(pm::Item::Settings),
                    PauseButton::Settings,
                );
                menu_button(
                    p,
                    &skin,
                    serif15.clone(),
                    "Покинуть матч",
                    pm::gap(pm::Item::ExitToMainMenu),
                    PauseButton::Leave,
                );
                // «Выйти из игры» — НАША кнопка: у оригинала выход из
                // приложения живёт в главном меню, а не в меню матча
                // (`showmenu.inc:99-120` её не знает). Отступ взят как у
                // соседней «Покинуть матч».
                menu_button(
                    p,
                    &skin,
                    serif15.clone(),
                    "Выйти из игры",
                    pm::gap(pm::Item::ExitToMainMenu),
                    PauseButton::Quit,
                );
            });
        });
}

#[cfg(test)]
mod paper_tests {
    /// Сторож проводки части 4: меню одето БУМАГОЙ и общими кнопками, а не
    /// своим прямоугольником. Порвётся — вернётся наш вид, а числа
    /// (`logic::pausemenu`) останутся лежать без дела.
    #[test]
    fn menu_wears_the_shared_paper_and_skins() {
        // Код ДО этого модуля: иначе сторож ловит собственные образцы —
        // ловушка, стоившая круга в N-C30.
        let full = include_str!("pause.rs");
        let me = full
            .split("mod paper_tests")
            .next()
            .expect("код до сторожа");
        assert!(
            me.contains("crate::paperwin::PaperFrame::new()"),
            "меню обязано брать ОБЩУЮ раму, а не рисовать фон само"
        );
        assert!(
            me.contains("ui::SkinnedButton"),
            "кнопки обязаны одеваться материалами btn.large"
        );
        assert!(
            !me.contains("ui::spawn_button("),
            "плоских кнопок в меню матча больше не осталось"
        );
        // Числа берутся из чистого модуля, а не переписаны заново.
        for needle in ["pm::gap(", "pm::MIN_WIDTH", "pm::HEADER_Y", "pm::BTN_SIZE"] {
            assert!(
                me.contains(needle),
                "{needle} обязан идти из logic::pausemenu"
            );
        }
        // Маска и её якорь на месте.
        assert!(me.contains("MASK_ALPHA: f32 = 0.325"), "маска меню — 0.325");
        // Цвета считает общий помощник, а не арифметика по месту: круг 2
        // краснел ровно на том, что подпись `_gui_SetupTColorInteger`
        // прочитали в двух местах и оба раза неверно.
        // Считаем ВЫЗОВЫ, а не упоминания: докстринг, ссылающийся на помощник,
        // сторожа не обязан ни ломать, ни удовлетворять.
        let code_only: String = me
            .lines()
            .filter(|l| !l.trim_start().starts_with("///"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            code_only.matches("guicolor::setup_tcolor_integer").count(),
            3,
            "все три цвета меню обязаны идти через общий помощник"
        );
        assert!(
            !me.contains("BTN_TEXT_BLEND"),
            "отдельного бленда в этой подписи нет"
        );
    }
}

/// Открыть/закрыть панель. Публична: «Меню игры» в полосе ресурсов
/// (`resbar::menu_button`) открывает ровно её — как тег 8001 оригинала.
pub fn set_open(
    open: bool,
    pause: &mut PauseRes,
    vis: &mut Query<&mut Visibility, With<PausePanel>>,
) {
    pause.open = open;
    for mut v in vis {
        *v = if open {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }
}

/// Всё, что в матче может тронуть меню. Клавиш, которые оригинал доводит до
/// модального экрана тегом, пять (`Escape`, `Return`, `F10`, `F4`, `Back` —
/// `onshortcut.inc:142-155`), но смысл в меню имеют две: остальные доезжают до
/// `EventMenu` и там не обработаны (§9.7 п. 2). Третий вход — не клавиша, а
/// кнопка «Меню игры» полосы ресурсов.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuEntry {
    F10,
    Escape,
    /// Кнопка «Меню игры» ([`crate::resbar::menu_button`], тег `tagShow`
    /// `eventresourcepanel.inc:22-27`).
    ResourceBarButton,
}

/// Что вход делает в матче: снимать ли режим постановки/приказа и в какое
/// состояние привести меню (`None` — не трогать).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KeyEffect {
    /// `_misc_GUICancelBuilding` и сброс режимов атаки/точки/охраны.
    pub cancel_modes: bool,
    /// `Some(true)` — открыть, `Some(false)` — закрыть.
    pub menu: Option<bool>,
}

/// Решение «что делает вход» одной чистой функцией — правила оригинала, каждое
/// со своей строкой скрипта. Таблица общая для клавиш и для кнопки полосы
/// НАРОЧНО: у оригинала все три входа зовут одну и ту же
/// `_misc_GUICancelBuilding` и один и тот же `EventMenu`, и стоило нам развести
/// их по разным местам, как кнопка перестала гасить призрак постройки.
///
/// 0. **Кнопка полосы ресурсов** — не клавиша: перехват шорткатов
///    (правило 1) её не касается, а при открытом меню она физически
///    недостижима, её накрывает мышь-активная маска (`showmenu.inc:52-58`).
///    Делает ровно две вещи в порядке `eventresourcepanel.inc:23-25`: отмена
///    постройки, затем `EventMenu(tagShow)`. Не тумблер — только показ.
/// 1. **Меню открыто — клавиша до игровой логики не доходит вовсе.** Видимый
///    ребёнок `top` с непустым `PressState` перехватывает шорткат, шлёт ему
///    тег и делает `exit` ДО `case name of` (`onshortcut.inc:157-184`). Меню
///    такой `PressState` выставляет (`showmenu.inc:58`), а по тегам
///    `hotkey_btnEscape` и `hotkey_btnF10` закрывается (`eventmenu.inc:36`).
///    Значит при открытом меню обе клавиши только закрывают его и режимы НЕ
///    трогают.
/// 2. **`Escape` — сначала отмена, меню только на пустых руках: ОТСТУПЛЕНИЯ
///    `escape-opens-menu` + `escape-cancels-before-menu`** (решение владельца
///    2026-08-21: П28 «оба отступления», затем ответ «Б» на вопрос N-C33). В
///    оригинале ветка Escape (`onshortcut.inc:865-883`) снимает паузу, гасит
///    режимы атаки/точки/охраны, сбрасывает выбранный в палитре объект и
///    отменяет постройку — и всё; слова `EventMenu` в ней нет, меню открывают
///    только F10 и кнопка полосы (`:157-191`). У нас Escape делает ту же отмену
///    тем же порядком, а меню открывает ТОЛЬКО если гасить было нечего
///    (`active = false`): игрок, взявший здание в руку, первым нажатием
///    возвращает руку пустой и матч не прерывает, вторым — открывает меню. При
///    открытом меню Escape его закрывает (правило 1), то есть на пустых руках
///    он остаётся тумблером. Цена — расхождение в хоткеях, видное при сверке
///    `controls.md` §3.2, и разъезд с F10, который гасит и открывает ВСЕГДА;
///    строки-отступления живут в [`crate::logic::hotkeys::DEPARTURES`].
/// 3. **`F10` — тумблер меню и заодно отмена режимов**
///    (`onshortcut.inc:904-926`): сначала `_misc_GUICancelBuilding(True, True)`
///    (`:915-916`), потом `EventMenu(tagShow)`, если элемента `menu` нет или он
///    невидим (`:919-921`). Отмена призрака на F10 — не наше расширение, а
///    возврат к оригиналу: строки `:915-916` делают ровно это. Второй вход в
///    меню — кнопка «Меню игры» полосы ресурсов
///    ([`crate::resbar::menu_button`]), и она отменяет постройку тем же
///    порядком «сначала отмена, потом открытие» (`eventresourcepanel.inc:23-25`).
///
/// Оговорка `querywindow` (`:920`, F10 не открывает меню поверх окна запроса)
/// у нас беспредметна: модальных окон запроса ещё нет.
///
/// Чего в [`cancel_modes`] НЕТ и почему:
///
/// * `WritePause` (`onshortcut.inc:866-868`) — Escape снимает ручную паузу
///   только с пустых рук. Этот случай обрабатывает [`toggle`] до открытия меню.
/// * сброс кисти палитры редактора (`gint_editor_selectedunitid := 0`) — он
///   есть в ОБЕИХ ветках, и у Escape (`:874-879`), и у F10 (`:908-913`), но у
///   нас Escape и F10 кисть палитры не трогают: обработки этих клавиш в
///   `editor.rs` нет ни строки. Долг записи `client.editor-palette`.
pub fn entry_effect(entry: MenuEntry, menu_open: bool, active: bool) -> KeyEffect {
    // Правило 0: кнопка мимо перехвата шорткатов.
    if entry == MenuEntry::ResourceBarButton {
        return KeyEffect {
            cancel_modes: true,
            menu: Some(true),
        };
    }
    if menu_open {
        // Правило 1: перехват модальным экраном, игровая ветка не работает.
        return KeyEffect {
            cancel_modes: false,
            menu: Some(false),
        };
    }
    match entry {
        // Правило 2: Escape гасит всегда, а меню открывает только с пустых рук.
        // `None` — «меню не трогать»: нажатие целиком ушло на отмену.
        MenuEntry::Escape => KeyEffect {
            cancel_modes: true,
            menu: (!active).then_some(true),
        },
        // Правило 3: F10 (и кнопка полосы) — дословно по оригиналу: гасит И
        // открывает одним нажатием, было там что гасить или нет.
        MenuEntry::F10 | MenuEntry::ResourceBarButton => KeyEffect {
            cancel_modes: true,
            menu: Some(true),
        },
    }
}

/// `_misc_GUICancelBuilding` — ЕДИНСТВЕННЫЙ писатель отмены режима постановки
/// со стороны меню. У оригинала эта процедура одна на все три входа в него
/// (Escape `onshortcut.inc:881-882`, F10 `:915-916`, кнопка полосы
/// `eventresourcepanel.inc:23-24`), и повторять её по копии на вход — верный
/// способ развести их поведение, что у нас уже случилось: кнопка меню призрак
/// не гасила.
///
/// Проверка перед записью — чтобы не дёргать детектор изменений `PanelRes`
/// (по нему пересобирается панель) на каждый холостой Escape.
/// Второй аргумент — режимы-защёлки ввода ([`crate::input::OrderModes`]):
/// ветка `Escape` гасит `goinattackmode`, `attackpointmode` и `guardmode`
/// ПЕРЕД отменой постройки (`onshortcut.inc:870-873`), F10 — там же (`:905`).
/// «Есть что гасить» — условие, по которому `Escape` решает, тратить нажатие
/// на отмену или открывать меню (правило 2, отступление
/// `escape-cancels-before-menu`). Считается ДО [`cancel_modes`] и по тем же
/// трём источникам, что она обнуляет: режимы-защёлки, призрак здания, режим
/// стены. Разъедутся списки — Escape начнёт открывать меню поверх живого
/// режима, поэтому источник правды один на обе функции.
pub fn has_active(panel: &crate::unitpanel::PanelRes, modes: &crate::input::OrderModes) -> bool {
    modes.any() || panel.placing.is_some() || panel.wall.is_some()
}

pub fn cancel_modes(panel: &mut crate::unitpanel::PanelRes, modes: &mut crate::input::OrderModes) {
    modes.cancel();
    if panel.placing.is_some() {
        panel.placing = None;
    }
    if panel.wall.is_some() {
        panel.wall = None;
    }
}

/// Открытие и закрытие меню клавишей — обёртка [`entry_effect`] над состоянием.
///
/// Один кадр допускает один переход меню. При одновременном отпускании
/// F10 и Escape приоритет у F10: он открывает меню даже при активном режиме.
#[allow(clippy::too_many_arguments)]
pub fn toggle(
    keys: Res<ButtonInput<KeyCode>>,
    dialogs: Query<&Dialog>,
    banner: Option<Res<crate::hud::BannerRes>>,
    stats: Option<Res<StatsFlow>>,
    trade: Option<Res<trade::Dialog>>,
    fired: Option<Res<crate::input::FiredShortcuts>>,
    mut accepted: Local<[bool; 2]>,
    mut watching: Option<ResMut<crate::replay_menu::Watching>>,
    game: Option<Res<Game>>,
    mut host: Option<ResMut<HostGuard>>,
    mut panel: ResMut<crate::unitpanel::PanelRes>,
    mut modes: ResMut<crate::input::OrderModes>,
    mut pause: ResMut<PauseRes>,
    mut vis: Query<&mut Visibility, With<PausePanel>>,
) {
    let _s = crate::perfprobe::span("  pause");
    use client::logic::hotkeys::Action;
    // Даже на кадре закрытия итог владеет Escape/F10 (onshortcut.inc:157-191).
    if !dialogs.is_empty()
        || stats.is_some_and(|s| s.open)
        || (!pause.open && banner.is_some_and(|b| b.sim_paused()))
    {
        *accepted = [false; 2];
        return;
    }
    // Машинка в PreUpdate видит нажатие раньше settings::keys и endgame::keys.
    // Если модалка забрала фронт, её отпускание не должно тронуть меню под ней.
    // Сам момент spiUp задаёт машинка (registershortcuts.inc:31,38), в том
    // числе при разрыве сочетания запрещённым модификатором.
    let [escape, f10] = *accepted;
    for (allow, code) in accepted.iter_mut().zip([KeyCode::Escape, KeyCode::F10]) {
        *allow = keys.pressed(code) && (*allow || keys.just_pressed(code));
    }
    let f10_requested = f10
        && fired
            .iter()
            .flat_map(|s| s.iter())
            .any(|a| a == Action::F10);
    let mut menu_entry_consumed = false;
    for action in fired.iter().flat_map(|s| s.iter()) {
        let key = match action {
            Action::Escape if escape && !f10_requested && !menu_entry_consumed => MenuEntry::Escape,
            Action::F10 if f10 && !menu_entry_consumed => MenuEntry::F10,
            // onshortcut.inc:951–958. Меню поглощает Pause. У гостя
            // нет HostGuard, у редактора и загружающегося клиента нет партии.
            Action::Speed(increase) if !pause.open => {
                if watching.is_none() {
                    if let Some(host) = &mut host {
                        if game.as_ref().is_some_and(|g| {
                            g.stage == sim::MatchStage::Running
                                && g.play_side().is_some()
                                && g.victory == sim::Victory::None
                        }) {
                            host.0.change_speed(increase);
                        }
                    }
                }
                continue;
            }
            Action::Pause if !pause.open => {
                if let Some(w) = watching.as_mut() {
                    w.manual = !w.manual;
                    continue;
                }
                if let Some(host) = &mut host {
                    if game.as_ref().is_some_and(|g| {
                        g.stage == sim::MatchStage::Running
                            && g.play_side().is_some()
                            && g.victory == sim::Victory::None
                    }) {
                        host.0.toggle_manual_pause();
                    }
                }
                continue;
            }
            _ => continue,
        };
        menu_entry_consumed = true;
        // N-R2-c: второй Escape после закрытия меню оставляет форму
        // открытой над партией и не ставит хост обратно на паузу.
        if key == MenuEntry::Escape && !pause.open && trade.as_ref().is_some_and(|t| t.open) {
            continue;
        }
        // Активность считается ДО отмены: `cancel_modes` её обнулит.
        let active = has_active(&panel, &modes);
        if let Some(w) = watching
            .as_mut()
            .filter(|w| key == MenuEntry::Escape && !pause.open && !active && w.manual)
        {
            w.manual = false;
            continue;
        }
        if let Some(host) = host
            .as_mut()
            .filter(|h| key == MenuEntry::Escape && !pause.open && !active && h.0.manual_paused())
        {
            host.0.toggle_manual_pause();
            continue;
        }
        let eff = entry_effect(key, pause.open, active);
        // Порядок оригинала: сначала отмена постройки, потом меню.
        if eff.cancel_modes {
            cancel_modes(&mut panel, &mut modes);
        }
        if let Some(open) = eff.menu {
            set_open(open, &mut pause, &mut vis);
        }
    }
}

/// Единственный писатель паузы симуляции для меню, итога и ручной паузы.
///
/// У оригинала это одна переменная движка (`SetProgressingPauseMode`), и меню
/// ЗАПОМИНАЕТ её состояние на открытии (`gbool_gui_pausestate`,
/// `eventmenu.inc:30`), а на закрытии возвращает (`:40`) — «Продолжить» на уже
/// стоявшей паузе паузу не снимает (§11 п. 7). Здесь то же самое выражено
/// суммой: меню добавляет свою паузу к чужой, а снимая её, возвращает ровно то
/// состояние, что было до него.
///
/// Пауза ставится только в ОФФЛАЙНЕ (`if (_net_IsOffline)`,
/// `eventmenu.inc:33-34`; в сети матч за спиной у меню продолжается).
/// Гость не имеет [`HostGuard`]. У владельца хост-поток есть в обоих
/// режимах, но он принимает запросы на паузу только в одиночной игре.
pub fn sim_pause(
    pause: Res<PauseRes>,
    banner: Res<crate::hud::BannerRes>,
    stats: Res<StatsFlow>,
    host: Option<Res<HostGuard>>,
    mut notice: Query<&mut Visibility, With<ManualNotice>>,
) {
    let _s = crate::perfprobe::span("  pause");
    let manual = host.as_ref().is_some_and(|h| h.0.manual_paused());
    let modal = banner.sim_paused() || pause.open || stats.open;
    for mut vis in &mut notice {
        vis.set_if_neq(if manual && !modal {
            Visibility::Visible
        } else {
            Visibility::Hidden
        });
    }
    if let Some(host) = host {
        // Состояние предыдущего матча не переносим даже при замене
        // HostGuard между двумя соседними кадрами системы.
        host.0.set_paused(manual || modal);
    }
}

/// Видимость кнопки «Сдаться»: `not спектатор and not реплей and
/// victorystate = none` (`showmenu.inc:115-118`). В песочнице сдаваться некому
/// — рамки матча там нет вовсе ([`sim::MatchStage::Sandbox`]).
#[allow(clippy::type_complexity)]
pub fn surrender_visibility(
    game: Option<Res<Game>>,
    net: Option<Res<NetRes>>,
    editor: Option<Res<crate::editor::EditorRes>>,
    mut q: Query<(&PauseButton, &mut Node), Without<PausePanel>>,
) {
    let _s = crate::perfprobe::span("  pause");
    // В редакторе сдаваться некому: `gamemode = editor` (см. `hud::decided_for_me`
    // — рамка матча там формально есть, но игрой это не является).
    let show = editor.is_none()
        && !net.as_ref().is_some_and(|n| n.is_replay())
        && game.as_deref().is_some_and(|g| {
            g.play_side().is_some()
                && g.stage != sim::MatchStage::Sandbox
                && g.victory == sim::Victory::None
        });
    let statistics = editor.is_none() && can_show_stats(game.as_deref(), net.as_deref());
    for (btn, mut node) in &mut q {
        // «Передать ресурсы» показывается ПОЧТИ по тем же условиям
        // (`showmenu.inc:100`): к общим `not bspectator and not IsReplay and
        // victorystate = none` там добавлен четвёртый конъюнкт
        // `not gScenario.bexists` — в КАМПАНИИ кнопки нет вовсе, а у «Сдаться»
        // (`:115`) этого конъюнкта нет. Конъюнкт не перенесён: кампаний у нас
        // нет вовсе (out_of_scope, спека `capture-ally-army.md` §8 п. 6) —
        // появятся, гейт придётся дописать. Доступность (серый вид) считает
        // [`trade_availability`].
        let visible = match btn {
            PauseButton::Surrender | PauseButton::TradeResources => show,
            PauseButton::Statistics => statistics,
            _ => continue,
        };
        let want = if visible {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != want {
            node.display = want;
        }
    }
}

fn can_show_stats(game: Option<&Game>, net: Option<&NetRes>) -> bool {
    net.and_then(NetRes::world).is_some()
        && (net.is_some_and(NetRes::is_replay)
            || game.is_some_and(|g| {
                g.side == Some(net::SIDE_OBSERVER) || crate::hud::decided_for_me(g, false)
            }))
}

/// При 102 результат записи нужен даже после перехода в меню.
pub(crate) fn leave(
    commands: &mut Commands,
    host: Option<&mut HostGuard>,
    next: &mut NextState<AppState>,
) -> Result<(), String> {
    if let Some(host) = host
        .as_ref()
        .filter(|h| h.0.mode() == crate::hostctl::HostMode::Multiplayer)
    {
        crate::hostctl::request_stop(commands, host, false);
        return Ok(());
    }
    let finished = finish_host(commands, host);
    next.set(AppState::Menu);
    finished
}

pub(crate) fn finish_host(
    commands: &mut Commands,
    host: Option<&mut HostGuard>,
) -> Result<(), String> {
    let finished = host.map_or(Ok(()), |h| {
        let result = h.0.stop();
        if let Some(entry) =
            h.0.local_host
                .as_ref()
                .and_then(net::udp::LocalHostLink::take_match_return)
        {
            commands.queue(move |world: &mut World| {
                if let Some(mut menu) = world.get_resource_mut::<crate::menu::MenuState>() {
                    menu.remember_return(entry);
                }
            });
        }
        result
    });
    commands.remove_resource::<HostGuard>();
    finished
}

/// Гашение и возврат чёрной маски меню на время экрана настроек
/// ([`menu_mask_alpha`]): единственный писатель фона [`PausePanel`].
pub fn mask_under_settings(
    settings: Res<crate::settings::SettingsScreen>,
    mut q: Query<&mut BackgroundColor, With<PausePanel>>,
) {
    let _s = crate::perfprobe::span("  pause");
    let want = Color::srgba(0.0, 0.0, 0.0, menu_mask_alpha(settings.open));
    for mut bg in &mut q {
        if bg.0 != want {
            bg.0 = want;
        }
    }
}

/// Доступность кнопки «Передать ресурсы» (`btradeallowed`, showmenu.inc:95):
/// у меня есть ПРИСУТСТВУЮЩИЙ союзник по команде (команда не 0) и игровое
/// время больше 15 минут. Оба условия считает ядро — [`sim::World::ally_trade_allowed`],
/// та же функция, по которой исполнитель отвергает команду
/// (`docs/design/nk12-capture-trade.md`), поэтому кнопка гаснет ровно тогда,
/// когда передача не пройдёт.
///
/// Недоступная кнопка у оригинала не просто серая: она не шлёт тег вовсе и
/// получает подсказку `traderesource.btn.disabled.hint` (`:104-107`). У нас
/// маркер [`ui::UiDisabled`] делает то же самое — гасит перекраску по ховеру
/// ([`ui::button_colors`]) и обработку клика ([`buttons`]).
pub fn trade_availability(
    mut commands: Commands,
    game: Option<Res<Game>>,
    net: Option<Res<NetRes>>,
    mut q: Query<(
        Entity,
        &PauseButton,
        &mut BackgroundColor,
        &Children,
        &Interaction,
    )>,
    mut labels: Query<(&mut TextColor, &mut Text)>,
) {
    let _s = crate::perfprobe::span("  pause");
    let allowed = trade_allowed_now(game.as_deref(), net.as_deref());
    for (e, btn, mut bg, children, interaction) in &mut q {
        if *btn != PauseButton::TradeResources {
            continue;
        }
        let mut label = TRADE_LABEL;
        if !allowed && *interaction != Interaction::None {
            if let (Some(side), Some(w)) = (
                game.as_deref().and_then(Game::play_side),
                net.as_deref()
                    .filter(|n| !n.is_replay())
                    .and_then(NetRes::world),
            ) {
                label = trade_hint(w, side);
            }
        }
        let (want_bg, want_text) = if allowed {
            (ui::BTN_BG, ui::TEXT_MAIN)
        } else {
            (ui::BTN_BG_DISABLED, ui::TEXT_DIM)
        };
        if bg.0 != want_bg {
            bg.0 = want_bg;
        }
        if allowed {
            commands.entity(e).remove::<ui::UiDisabled>();
        } else {
            commands.entity(e).insert(ui::UiDisabled);
        }
        for c in children.iter() {
            if let Ok((mut color, mut text)) = labels.get_mut(c) {
                if text.0 != label {
                    text.0 = label.to_owned();
                }
                if color.0 != want_text {
                    color.0 = want_text;
                }
            }
        }
    }
}

fn trade_hint(w: &sim::World, side: u8) -> &'static str {
    if !sim::ally_trade::has_ally(w, side) {
        "Нет союзников"
    } else if w.tick <= sim::ally_trade::DELAY_TICKS {
        "После 15 минут игры"
    } else {
        TRADE_LABEL
    }
}

/// Гейт кнопки одной строкой: сторона наблюдателя есть, мир есть, ядро
/// разрешает. Без мира и без слота — недоступна (у оригинала кнопки в этих
/// режимах нет вовсе, см. [`surrender_visibility`]).
fn trade_allowed(side: Option<u8>, world: Option<&sim::World>) -> bool {
    let (Some(side), Some(w)) = (side, world) else {
        return false;
    };
    w.ally_trade_allowed(side)
}

/// Аргументы гейта из ресурсов кадра.
fn trade_allowed_now(game: Option<&Game>, net: Option<&NetRes>) -> bool {
    !net.is_some_and(NetRes::is_replay)
        && trade_allowed(
            game.and_then(|g| g.play_side()),
            net.and_then(|n| n.world()),
        )
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)] // ресурсы и запрос кнопок меню
pub fn buttons(
    mut commands: Commands,
    mut trade: ResMut<trade::Dialog>,
    interactions: Query<
        (Entity, &Interaction, &PauseButton, Has<ui::UiDisabled>),
        Changed<Interaction>,
    >,
    mut host: Option<ResMut<HostGuard>>,
    mut pause: ResMut<PauseRes>,
    mut vis: Query<&mut Visibility, With<PausePanel>>,
    mut next: ResMut<NextState<AppState>>,
    mut exit: MessageWriter<AppExit>,
    mut game: Option<ResMut<Game>>,
    mut net: Option<ResMut<NetRes>>,
    mut settings: ResMut<crate::settings::SettingsScreen>,
    store: Res<crate::settings::SettingsStore>,
    dialogs: Query<(Entity, &Dialog)>,
    keys: Res<ButtonInput<KeyCode>>,
    mut clicks: modal::Clicks,
    mut stats: Option<ResMut<StatsFlow>>,
) {
    let _s = crate::perfprobe::span("  pause");
    if host.as_ref().is_some_and(|h| h.0.stopping()) {
        return;
    }
    let released = clicks.released_keys(&keys);
    if !pause.open || trade.open || settings.open || stats.as_ref().is_some_and(|s| s.open) {
        return;
    }
    // eventmodalmessage.inc:137-145 → eventmenu.inc:63-67,107-109.
    if let Some((root, dialog)) = dialogs.iter().next() {
        let Some(tag) = clicks.answer(*dialog, released) else {
            return;
        };
        commands.entity(root).despawn();
        match tag {
            Tag::Surrender if !net.as_ref().is_some_and(|n| n.is_replay()) => {
                let side = game
                    .as_deref()
                    .filter(|g| g.victory == sim::Victory::None)
                    .and_then(|g| g.play_side());
                if let (Some(owner), Some(net)) = (side, net.as_mut()) {
                    // Выход в том же кадре может опередить обработку команды сервером.
                    if let Some(link) = host.as_ref().and_then(|h| h.0.local_host.as_ref()) {
                        link.suppress_migration();
                    }
                    net.send_commands(vec![Command::Surrender { owner }]);
                }
            }
            Tag::MainMenu => {
                if let Err(err) = leave(&mut commands, host.as_deref_mut(), &mut next) {
                    warn!("Ошибка завершения партии: {err}");
                }
            }
            _ => return,
        }
        set_open(false, &mut pause, &mut vis);
        return;
    }
    // Тот же гейт, что красит кнопку ([`trade_availability`]), спрошен здесь
    // ещё раз: маркер `UiDisabled` ставится командой и виден клику лишь со
    // следующей точки синхронизации, а нажатие терять нельзя ни в какую сторону.
    let allowed = trade_allowed_now(game.as_deref(), net.as_deref());
    clicks.begin();
    for (entity, it, btn, disabled) in &interactions {
        let activate = match btn {
            PauseButton::Surrender | PauseButton::Leave | PauseButton::Statistics => {
                clicks.released_on(entity, *it)
            }
            _ => *it == Interaction::Pressed,
        };
        if !activate
            || (*btn == PauseButton::Surrender && net.as_ref().is_some_and(|n| n.is_replay()))
        {
            continue;
        }
        let disabled = disabled || (*btn == PauseButton::TradeResources && !allowed);
        // Недоступная кнопка тега не шлёт (`ShowButton(..., bEnabled)`,
        // showmenu.inc:102): серая «Передать ресурсы» молчит. Вместо
        // подсказки оригинала (`SetGUIElementHint`, :104-107) — та же строка
        // локали в отладочный журнал: всплывающих подсказок у этого слоя
        // кнопок ещё нет (долг).
        if disabled {
            if let (PauseButton::TradeResources, Some(g)) = (btn, game.as_mut()) {
                g.push_log(TRADE_DISABLED_HINT);
            }
            continue;
        }
        match btn {
            PauseButton::Resume => set_open(false, &mut pause, &mut vis),
            // Экран настроек ложится ПОВЕРХ меню, само меню остаётся открытым:
            // у оригинала оно прячет только свою чёрную маску и возвращает её
            // на выходе (`eventmenu.inc:68-77`, `eventsettings.inc:783-786`).
            PauseButton::Settings => settings.enter(&store, true),
            PauseButton::TradeResources => trade.open = true,
            PauseButton::Statistics => {
                // eventmenu.inc:52-55. Меню остаётся, страница и игрок тоже.
                if let Some(s) = stats
                    .as_mut()
                    .filter(|_| can_show_stats(game.as_deref(), net.as_deref()))
                {
                    if net.as_ref().is_some_and(|n| n.is_replay()) {
                        s.open_for_player(game.as_ref().and_then(|g| g.play_side()).unwrap_or(0));
                    } else {
                        s.open = true;
                    }
                }
            }
            PauseButton::Surrender | PauseButton::Leave => {
                // showmenu.inc:119-120, profile.script:45 (bNewMapOnMainMenu).
                let dialog = if *btn == PauseButton::Surrender {
                    Dialog::Surrender
                } else {
                    Dialog::MainMenu
                };
                commands.spawn((GameEnt, dialog));
                return;
            }
            PauseButton::Quit => {
                if let Some(h) = host.as_ref() {
                    crate::hostctl::request_stop(&mut commands, h, true);
                } else {
                    exit.write(AppExit::Success);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handoff_surrender_suppresses_transfer_before_live_command() {
        let mut app = App::new();
        let mut game = Game::new();
        game.side = Some(0);
        let world = sim::World::new(1, sim::Map::open(64, 64), Vec::new());
        app.insert_resource(game)
            .insert_resource(NetRes::for_test_world(world))
            .insert_resource(PauseRes { open: true })
            .init_resource::<trade::Dialog>()
            .init_resource::<NextState<AppState>>()
            .init_resource::<crate::settings::SettingsScreen>()
            .init_resource::<crate::settings::SettingsStore>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_message::<AppExit>()
            .add_systems(Update, buttons);
        crate::hostctl::tests::install(&mut app, crate::hostctl::HostMode::Multiplayer);
        let link = net::udp::LocalHostLink::default();
        app.world_mut().resource_mut::<HostGuard>().0.local_host = Some(link.clone());
        app.world_mut().spawn(Dialog::Surrender);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Enter);
        app.update();
        assert!(!link.migration_suppressed());
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::Enter);
        app.update();
        assert!(link.migration_suppressed());
        let cmds = app.world().resource::<NetRes>().take_test_commands();
        assert!(matches!(cmds.as_slice(), [Command::Surrender { owner: 0 }]));
    }

    /// Кирпич N-C13b: кнопка «Передать ресурсы» серая ровно там, где ядро
    /// отвергнет команду (`btradeallowed`, showmenu.inc:92-95): нужен
    /// присутствующий союзник по НЕНУЛЕВОЙ команде и `GetGameTime > 15*60`.
    /// Сравнение строгое — на 900-й секунде кнопка ещё мертва.
    #[test]
    fn trade_button_follows_the_core_gate() {
        // 15 игровых минут в тиках: у нас тик = 50 мс (20 в секунду).
        const DELAY_TICKS: u64 = 15 * 60 * 20;
        let mut w = sim::World::new(7, sim::Map::open(64, 64), Vec::new());
        w.set_teams(&[1, 1, 2]); // 0 и 1 — союзники, 2 — враг
        w.start_match(&[0, 1, 2]);

        assert!(!trade_allowed(Some(0), Some(&w)), "первые 15 минут — серая");
        w.tick = DELAY_TICKS;
        assert_eq!(trade_hint(&w, 0), "После 15 минут игры");
        assert!(
            !trade_allowed(Some(0), Some(&w)),
            "ровно 900 с — ещё серая (сравнение строгое)"
        );
        w.tick = DELAY_TICKS + 1;
        assert_eq!(trade_hint(&w, 0), TRADE_LABEL);
        assert!(trade_allowed(Some(0), Some(&w)), "минутой позже — доступна");

        // Без союзника — мертва навсегда: «сам за себя» (команда 0) союзником
        // не считается.
        let mut alone = sim::World::new(7, sim::Map::open(64, 64), Vec::new());
        alone.set_teams(&[0, 0, 0]);
        alone.start_match(&[0, 1, 2]);
        alone.tick = DELAY_TICKS * 10;
        assert_eq!(trade_hint(&alone, 0), "Нет союзников");
        assert!(!trade_allowed(Some(0), Some(&alone)));

        // Наблюдатель (нет своей стороны) и «мира ещё нет» — тоже серая.
        assert!(!trade_allowed(None, Some(&w)));
        assert!(!trade_allowed(Some(0), None));
    }

    /// Отступления `escape-opens-menu` + `escape-cancels-before-menu` (решение
    /// владельца 2026-08-21, ответ «Б» на вопрос N-C33): `Escape` на ПУСТЫХ
    /// руках открывает меню и по эффекту равен `F10`, а при живом режиме тратит
    /// нажатие на отмену и меню не трогает. В оригинале его ветка
    /// (`onshortcut.inc:865-883`) слова `EventMenu` не содержит вовсе.
    #[test]
    fn escape_cancels_first_and_opens_menu_only_with_empty_hands() {
        // Гасить нечего — ведёт себя как F10.
        let idle = entry_effect(MenuEntry::Escape, false, false);
        assert_eq!(idle.menu, Some(true), "с пустых рук Escape открывает меню");
        assert!(idle.cancel_modes, "отмена зовётся всё равно — она no-op");
        assert_eq!(
            idle,
            entry_effect(MenuEntry::F10, false, false),
            "на пустых руках Escape и F10 не должны разъезжаться"
        );

        // Есть что гасить — только отмена, матч не прерывается.
        let busy = entry_effect(MenuEntry::Escape, false, true);
        assert!(busy.cancel_modes, "Escape гасит режим постановки/приказа");
        assert_eq!(
            busy.menu, None,
            "меню поверх отменённого режима не всплывает"
        );
        assert_ne!(
            busy,
            entry_effect(MenuEntry::F10, false, true),
            "F10 остаётся дословным: гасит И открывает"
        );
    }

    /// Второе нажатие после отмены доходит до меню: рука уже пуста, значит
    /// `active = false`. Это и есть обещанное владельцу «Escape сначала гасит».
    #[test]
    fn second_escape_after_cancel_opens_menu() {
        let mut panel = crate::unitpanel::PanelRes::default();
        panel.placing = Some(3);
        let mut modes = crate::input::OrderModes::default();

        let first = entry_effect(MenuEntry::Escape, false, has_active(&panel, &modes));
        assert_eq!(first.menu, None);
        cancel_modes(&mut panel, &mut modes);

        let second = entry_effect(MenuEntry::Escape, false, has_active(&panel, &modes));
        assert_eq!(second.menu, Some(true), "рука пуста — теперь меню");
    }

    /// [`has_active`] и [`cancel_modes`] обязаны смотреть на ОДИН список
    /// источников: иначе Escape откроет меню поверх невидимо живого режима.
    #[test]
    fn has_active_sees_every_source_cancel_modes_clears() {
        let mut modes = crate::input::OrderModes::default();
        let empty = crate::unitpanel::PanelRes::default();
        assert!(!has_active(&empty, &modes), "пустые руки");

        // Призрак здания и режим стены — по очереди.
        let mut panel = crate::unitpanel::PanelRes::default();
        panel.placing = Some(1);
        assert!(has_active(&panel, &modes), "призрак здания виден");
        cancel_modes(&mut panel, &mut modes);
        assert!(!has_active(&panel, &modes), "и погашен");

        // Режимы-защёлки.
        for m in [
            crate::input::OrderModes {
                attack: true,
                ..Default::default()
            },
            crate::input::OrderModes {
                guard: true,
                ..Default::default()
            },
            crate::input::OrderModes {
                attack_point: true,
                ..Default::default()
            },
        ] {
            let mut panel = crate::unitpanel::PanelRes::default();
            modes = m;
            assert!(has_active(&panel, &modes), "режим-защёлка виден");
            cancel_modes(&mut panel, &mut modes);
            assert!(!has_active(&panel, &modes), "и погашен");
        }
    }

    /// `F10` (`onshortcut.inc:919-921`) — меню плюс отмена постройки
    /// (`:915-916`); третий вход — кнопка полосы ресурсов.
    #[test]
    fn f10_opens_menu_and_cancels_modes() {
        for active in [false, true] {
            let eff = entry_effect(MenuEntry::F10, false, active);
            assert_eq!(eff.menu, Some(true), "F10 открывает меню всегда");
            assert!(eff.cancel_modes);
        }
    }

    /// Кнопка «Меню игры» полосы ресурсов = F10 по эффекту отмены:
    /// `eventresourcepanel.inc:23-24` зовёт ту же `_misc_GUICancelBuilding`
    /// ДО `EventMenu(tagShow)` (`:25`). Регресс, который это ловит: взял здание
    /// в руку → кнопка меню → закрыл меню → призрак всё ещё в руке.
    #[test]
    fn resource_bar_button_cancels_the_ghost_like_f10() {
        let btn = entry_effect(MenuEntry::ResourceBarButton, false, true);
        let f10 = entry_effect(MenuEntry::F10, false, true);
        assert!(btn.cancel_modes, "кнопка обязана гасить призрак постройки");
        assert_eq!(btn.cancel_modes, f10.cancel_modes, "кнопка = F10 по отмене");
        assert_eq!(btn.menu, Some(true), "tagShow, а не тумблер");
        // И отмена у них буквально одна и та же функция — писатель один.
        let mut modes = crate::input::OrderModes {
            attack: true,
            guard: true,
            attack_point: true,
        };
        let mut by_key = crate::unitpanel::PanelRes::default();
        by_key.placing = Some(7);
        cancel_modes(&mut by_key, &mut modes);
        let mut by_button = crate::unitpanel::PanelRes::default();
        by_button.placing = Some(7);
        cancel_modes(&mut by_button, &mut modes);
        assert_eq!(by_key.placing, None);
        assert_eq!(by_key.placing, by_button.placing);
        // И режимы-защёлки: Escape/F10/кнопка гасят и их
        // (`onshortcut.inc:870-873, 905`).
        assert_eq!(modes, crate::input::OrderModes::default());
    }

    /// Кирпич N-C22: `Escape` и `F10` гасят режим обстрела точки
    /// (`gbool_gui_attackpointmode := False`, `onshortcut.inc:871` и `:906`) —
    /// и делают это МОЛЧА: `_sound_PlaySound(gc_snd_ind_cancel)` есть только у
    /// ветки ПКМ (`onmousedown.inc:452`), в ветках Escape/F10 его нет ни
    /// строки. Поэтому звук отмены живёт в [`crate::input::orders_system`], а
    /// не здесь.
    #[test]
    fn escape_and_f10_cancel_attack_point_mode_silently() {
        for key in [MenuEntry::Escape, MenuEntry::F10] {
            let mut modes = crate::input::OrderModes {
                attack_point: true,
                ..crate::input::OrderModes::default()
            };
            let mut panel = crate::unitpanel::PanelRes::default();
            assert!(entry_effect(key, false, true).cancel_modes, "{key:?}");
            cancel_modes(&mut panel, &mut modes);
            assert!(!modes.attack_point, "{key:?} обязана погасить режим R");
            assert_eq!(modes, crate::input::OrderModes::default());
        }
        // При ОТКРЫТОМ меню клавиша до игровой ветки не доходит вовсе
        // (`onshortcut.inc:180-184`) — режим переживает закрытие меню.
        for key in [MenuEntry::Escape, MenuEntry::F10] {
            assert!(!entry_effect(key, true, true).cancel_modes, "{key:?}");
        }
        // В самом модуле паузы звука отмены нет — проверка «молча». Имя
        // собирается на лету, иначе тест найдёт собственный литерал.
        let sound = format!("uisnd.{}()", "cancel");
        assert!(
            !include_str!("pause.rs")
                .replace("\r\n", "\n")
                .contains(&sound),
            "у Escape/F10 звука отмены в оригинале нет"
        );
    }

    /// При открытом меню обе клавиши доезжают до него тегами
    /// `hotkey_btnEscape`/`hotkey_btnF10` и закрывают (`eventmenu.inc:36`).
    #[test]
    fn both_keys_close_open_menu() {
        for key in [MenuEntry::Escape, MenuEntry::F10] {
            assert_eq!(entry_effect(key, true, true).menu, Some(false), "{key:?}");
        }
    }

    /// Перехват шорткатов делает `exit` ДО `case name of`
    /// (`onshortcut.inc:180-184`), поэтому при открытом меню клавиша НЕ трогает
    /// режим постановки: закрыл меню — призрак здания остался в руке.
    #[test]
    fn open_menu_swallows_the_cancel_branch() {
        for key in [MenuEntry::Escape, MenuEntry::F10] {
            assert!(!entry_effect(key, true, true).cancel_modes, "{key:?}");
        }
    }

    /// На ПУСТЫХ руках Escape остаётся тумблером: нечётное число нажатий
    /// оставляет меню открытым, чётное — закрытым (правило 1 закрывает открытое
    /// меню, правило 2 открывает закрытое).
    #[test]
    fn escape_toggles_the_menu_with_empty_hands() {
        let mut open = false;
        for want in [true, false, true, false] {
            open = entry_effect(MenuEntry::Escape, open, false)
                .menu
                .expect("с пустых рук Escape решает судьбу меню");
            assert_eq!(open, want);
        }
        // И F10 ходит по тем же состояниям — два входа, одна таблица.
        let mut f10 = false;
        for _ in 0..3 {
            f10 = entry_effect(MenuEntry::F10, f10, false).menu.expect("F10");
            open = entry_effect(MenuEntry::Escape, open, false)
                .menu
                .expect("Escape");
            assert_eq!(open, f10);
        }
    }

    /// Отмена — no-op на пустых руках (и не дёргает `PanelRes` зря).
    #[test]
    fn cancel_modes_is_idempotent() {
        let mut panel = crate::unitpanel::PanelRes::default();
        let mut modes = crate::input::OrderModes::default();
        cancel_modes(&mut panel, &mut modes);
        assert_eq!(panel.placing, None);
        assert!(panel.wall.is_none());
        assert!(!modes.any());
    }
}
