//! Общий слой виджетов оригинала (`docs/spec/gui-widgets.md`): переиспользуемые
//! кнопка / чекбокс / комбобокс / список со скроллером / тултип / поле ввода /
//! рамка-окно, собранные из прямоугольников атласа интерфейса
//! ([`crate::hudatlas`], запись `client.ui-atlas`) и растрового шрифта
//! ([`crate::bitfont`]).
//!
//! Это ФУНДАМЕНТ под будущее MP-лобби и панели HUD, а не конкретные экраны:
//! здесь только виджеты как таковые. Раскладочная математика вынесена в чистые
//! функции (тесты внизу) — движковую часть (Bevy-узлы) видно, а числа сверяются
//! без рантайма. Потребители появятся вместе с лобби, поэтому спавн-хелперы
//! помечены `dead_code`-разрешением на уровне модуля (`main.rs`).
//!
//! Курсор при наведении на кнопку НЕ меняется: в оригинале у `crPress`
//! подставлена `default.bmp` (`cursors.lib:113-114`, спека §3.6) — поэтому
//! никакой логики смены курсора здесь нет.

use crate::bitfont::{BitFonts, BitText};
use crate::hudatlas::HudAtlasRes;
use bevy::prelude::*;
use client::logic::guicolor;

/// Полуинтервал с левой и верхней границами (onmousewheel.inc:109–115).
/// Строгая проверка contains_point потеряла бы верхний пиксель бегунка,
/// который выступает за линию (showsettings.inc:16).
pub fn rect_hit(node: &ComputedNode, tf: &UiGlobalTransform, cursor: Vec2) -> bool {
    tf.try_inverse().is_some_and(|inv| {
        let xy = inv.transform_point2(cursor) + node.size() * 0.5;
        xy.cmpge(Vec2::ZERO).all() && xy.cmplt(node.size()).all()
    })
}

// ======================================================================
// Кнопка на пять состояний (gui.script:388-436, спека §4.5)
// ======================================================================

/// Пять состояний кнопки. `Checked` рисуется тем же прямоугольником, что
/// `Hover` (`hud.mat:667-674` и родня): «выбранная вкладка выглядит как
/// наведённая» — в атласе `<база>.checked` указывает на `<база>.hover`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ButtonState {
    Normal,
    Hover,
    Pressed,
    Disabled,
    Checked,
}

impl ButtonState {
    /// Суффикс материала атласа (`BUTTON_STATES`, importer::hud): с точкой.
    pub fn suffix(self) -> &'static str {
        match self {
            ButtonState::Normal => ".normal",
            ButtonState::Hover => ".hover",
            ButtonState::Pressed => ".pressed",
            ButtonState::Disabled => ".disabled",
            ButtonState::Checked => ".checked",
        }
    }

    /// Итоговое состояние по флагам. Приоритет: недоступность старше всего
    /// (`DisableProperty`), затем нажатие, наведение, «отмечено», иначе обычное.
    /// Наведение включает нажатие (Bevy держит `Pressed` во время удержания ЛКМ,
    /// см. CLAUDE.md), поэтому `pressed ⇒ hovered` считается вызывающим.
    pub fn resolve(enabled: bool, checked: bool, hovered: bool, pressed: bool) -> ButtonState {
        if !enabled {
            ButtonState::Disabled
        } else if pressed {
            ButtonState::Pressed
        } else if hovered {
            ButtonState::Hover
        } else if checked {
            ButtonState::Checked
        } else {
            ButtonState::Normal
        }
    }
}

/// Кнопка виджет-слоя: базовый материал (`btn.large`, `btn.medium`, …) и флаги
/// доступности/отметки. Красит её [`update_buttons`] по `Interaction`.
#[derive(Component)]
pub struct WidgetButton {
    /// Базовое имя материала без суффикса состояния.
    pub base: String,
    pub enabled: bool,
    /// «Отмечено» (вкладка): рисуется `<база>.checked`.
    pub checked: bool,
    /// Последнее нарисованное состояние — чтобы не переставлять картинку зря.
    drawn: Option<ButtonState>,
}

impl WidgetButton {
    pub fn new(base: impl Into<String>) -> Self {
        WidgetButton {
            base: base.into(),
            enabled: true,
            checked: false,
            drawn: None,
        }
    }
}

/// Подпись кнопки — шрифт по умолчанию (`serif15`, спека §4.5) цветом песчаного
/// оттенка меню (`(255,220,170)`, `showmainmenu.inc:15`).
pub const BTN_LABEL_FONT: &str = "serif15";
/// Цвет подписи кнопки — `_gui_SetupTColorInteger(255, 220, 170, 255, 0.9,
/// btncolor)` (`showmainmenu.inc:15`).
///
/// Множитель `0.9` относится НЕ только к тону: `brightness` умножает все
/// четыре канала, включая альфу (`gui.script:87-92`), поэтому подпись у
/// оригинала ещё и полупрозрачная. Прежняя запись брала `srgb` вместо `srgba`
/// и теряла эту альфу целиком (кирпич N-C61).
///
/// Считается общей [`client::logic::guicolor::setup_tcolor_integer`], чтобы
/// подпись не разъехалась с меню матча, где та же пара чисел
/// (`showmenu.inc:35`).
pub const BTN_LABEL_RGBA: (u8, u8, u8, u8) = (255, 220, 170, 255);
pub const BTN_LABEL_BRIGHT: f32 = 0.9;
const BTN_LABEL: (f32, f32, f32, f32) = guicolor::setup_tcolor_integer(
    BTN_LABEL_RGBA.0,
    BTN_LABEL_RGBA.1,
    BTN_LABEL_RGBA.2,
    BTN_LABEL_RGBA.3,
    BTN_LABEL_BRIGHT,
);
pub const BTN_LABEL_COLOR: Color = Color::srgba(BTN_LABEL.0, BTN_LABEL.1, BTN_LABEL.2, BTN_LABEL.3);

/// Узел растрового текста с ИЗМЕРЕННЫМ размером.
///
/// [`BitText`] раскладывает глифы абсолютными детьми и сам остаётся нулевого
/// размера — во flex-контейнере такой узел не отцентрировать (подпись уезжает
/// вправо-вниз от середины). Здесь узлу проставлены ширина строки и высота
/// шрифта, поэтому `justify_content`/`align_items` работают как ожидается.
pub fn bit_label(fonts: &BitFonts, font: &str, text: &str, color: Color) -> impl Bundle {
    (
        BitText::new(font, text, color),
        Node {
            width: Val::Px(fonts.text_width(font, text)),
            height: Val::Px(fonts.char_height(font)),
            ..default()
        },
    )
}

/// UserBlend узла поверх готового множителя родителя (N-C141,
/// cossacks.exe:0x00869179–0x008691bc, 0x0086927c–0x00869288).
/// Передаём итог по дереву при сборке UI. Повторная установка заменяет
/// локальное значение. Все известные дробные значения далеки от единицы,
/// точный порог округления движка неизвестен (спека §7).
fn user_blend(parent: f32, local: f32) -> f32 {
    parent * local.clamp(0.0, 1.0)
}

/// Вид подписи кнопки. Шрифт задаёт ЭКРАН, а не виджет: `_gui_CreateButton`
/// подписи не рисует вовсе, её создаёт вызывающий своим `_gui_CreateText`
/// (в лобби это `serif12`, `showcustomgame.inc:423`, `:430`, `:438`).
/// `blend` — `SetGUIElementUserBlend`: 0.7 у постоянно приглушённых кнопок
/// нижнего ряда (`:431`, `:439`) и у недоступной «Начать игру» (`:425`).
pub struct ButtonLabel<'a> {
    enabled: bool,
    pub text: &'a str,
    pub font: &'a str,
    pub blend: f32,
    /// `SetGUIElementUserColor` + `UseUserColor` — RGBA-МНОЖИТЕЛЬ материала
    /// кнопки, третий механизм цвета рядом с подписью и блендом
    /// ([`client::logic::mainmenu`]). Умолчание — белый, то есть «тона нет»:
    /// меню матча и настройки его не ставят вовсе, лобби ставит белый с
    /// пониженной альфой, а тёплый тон бывает только у главного меню
    /// (`showmainmenu.inc:22-23`).
    pub tint: (f32, f32, f32, f32),
}

impl<'a> ButtonLabel<'a> {
    pub fn new(text: &'a str) -> Self {
        ButtonLabel {
            enabled: true,
            text,
            font: BTN_LABEL_FONT,
            blend: 1.0,
            tint: (1.0, 1.0, 1.0, 1.0),
        }
    }
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Тон материала (`SetGUIElementUserColor`).
    pub fn with_tint(mut self, tint: (f32, f32, f32, f32)) -> Self {
        self.tint = tint;
        self
    }
    pub fn with_font(mut self, font: &'a str) -> Self {
        self.font = font;
        self
    }
    pub fn with_blend(mut self, blend: f32) -> Self {
        self.blend = user_blend(1.0, blend);
        self
    }
}

/// Создать кнопку: узел `Button` с картинкой состояния и подписью-BitText
/// по центру. `marker` — компонент-обработчик конкретного экрана. Размер берётся
/// из материала `.normal` (спека §4.5). Без копии игры картинка не ставится —
/// узел остаётся с размером-фолбэком.
pub fn spawn_button(
    parent: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    fonts: &BitFonts,
    base: &str,
    label: &ButtonLabel<'_>,
    marker: impl Bundle,
) {
    spawn_button_checked(parent, atlas, images, fonts, base, label, false, marker);
}

/// То же с отметкой `SetGUIElementChecked` — «выбранная вкладка выглядит как
/// наведённая» (`showsettings.inc:706-710`, спека `menu-screens.md`:564).
/// Картинку `<base>.checked` подставит [`update_buttons`] в тот же кадр.
#[allow(clippy::too_many_arguments)] // кнопке нужны атлас, шрифты, вид и отметка
pub fn spawn_button_checked(
    parent: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    fonts: &BitFonts,
    base: &str,
    label: &ButtonLabel<'_>,
    checked: bool,
    marker: impl Bundle,
) {
    let (w, h) = atlas.size_or(&normal_of(atlas, base), (205.0, 45.0));
    let mut btn = parent.spawn((
        Button,
        WidgetButton {
            enabled: label.enabled,
            checked,
            ..WidgetButton::new(base)
        },
        marker,
        Node {
            width: Val::Px(w),
            height: Val::Px(h),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
    ));
    let state = ButtonState::resolve(label.enabled, false, false, false);
    if let Some(img) = atlas.button_image(base, state.suffix(), images) {
        // Два множителя на один узел: `UserColor` красит материал целиком
        // (`showmainmenu.inc:22-23`), `UserBlend` гасит его альфу (спека §4.5).
        // Складываются они умножением — у Bevy `ImageNode.color` ровно такой
        // же множитель картинки. [`update_buttons`] переставляет только
        // картинку и цвет не трогает.
        let (tr, tg, tb, ta) = label.tint;
        btn.insert(ImageNode {
            color: Color::srgba(tr, tg, tb, ta * label.blend),
            ..ImageNode::new(img)
        });
        // Звук только у кнопок с непустым материалом (onmousehook.inc:15–27).
        // Убираем заливку после ImageNode, иначе Bevy добавит её снова.
        if label.enabled && !matches!(base, "misc.blank" | "misc.color.black") {
            btn.insert(crate::ui::UiButton).remove::<BackgroundColor>();
        }
    }
    // `UserBlend` элемента — МНОЖИТЕЛЬ альфы, а не её замена (спека §4.5):
    // у оригинала итог = альфа цвета (0.9) × блендинг элемента. Прежняя
    // запись подменяла альфу блендом и теряла 0.9 (кирпич N-C61).
    let color = BTN_LABEL_COLOR.with_alpha(BTN_LABEL.3 * label.blend);
    btn.with_children(|p| {
        p.spawn(bit_label(fonts, label.font, label.text, color));
    });
}

/// Имя материала `.normal` кнопки (с фолбэком на сам `base`, как в оригинале).
fn normal_of(atlas: &HudAtlasRes, base: &str) -> String {
    atlas
        .button_material(base, ".normal")
        .unwrap_or_else(|| base.to_string())
}

/// Перекрасить кнопки виджет-слоя по `Interaction` и флагам. Картинку
/// переставляем только на смене состояния.
pub fn update_buttons(
    mut atlas: ResMut<HudAtlasRes>,
    mut images: ResMut<Assets<Image>>,
    mut q: Query<(&mut WidgetButton, &Interaction, &mut ImageNode)>,
) {
    let _s = crate::perfprobe::span("  widgets");
    for (mut btn, interaction, mut node) in &mut q {
        let hovered = matches!(interaction, Interaction::Hovered | Interaction::Pressed);
        let pressed = matches!(interaction, Interaction::Pressed);
        let want = ButtonState::resolve(btn.enabled, btn.checked, hovered, pressed);
        if btn.drawn == Some(want) {
            continue;
        }
        if let Some(img) = atlas.button_image(&btn.base, want.suffix(), &mut images) {
            node.image = img;
        }
        btn.drawn = Some(want);
    }
}

// ======================================================================
// Чекбокс (gui.script:993-1029, спека §4.7)
// ======================================================================

/// Материал чекбокса и его размер (`hud.mat:772-811`).
pub const CHECKBOX_MATERIAL: &str = "checkbox";
pub const CHECKBOX_SIZE: (f32, f32) = (22.0, 21.0);
/// Смещение подписи в настройках (showsettings.inc:658–659,811).
pub const CHECKBOX_LABEL_DX: f32 = 28.0;
pub const CHECKBOX_LABEL_DY: f32 = 1.0;
/// cCheckboxOffset (showsettings.inc:741,809), включая зазор за текстом.
pub const CHECKBOX_OFFSET: f32 = 32.0;

/// Ширина зоны попадания чекбокса: под квадрат И под подпись
/// (`SetGUIElementLogicWidth(text_width + cCheckboxOffset)`, спека §4.7).
pub fn checkbox_hitbox_width(text_width: f32) -> f32 {
    text_width + CHECKBOX_OFFSET
}

#[derive(Component)]
pub struct WidgetCheckbox {
    pub on: bool,
}

/// Один получатель события на всю строку. У квадрата остаётся собственный размер.
pub fn spawn_checkbox(
    parent: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    fonts: &BitFonts,
    label: &str,
    on: bool,
    marker: impl Bundle,
) {
    spawn_optional_checkbox(parent, atlas, images, fonts, label, on, Some(marker));
}

/// При недоступной опции остаётся только изображение и подпись.
pub fn spawn_optional_checkbox(
    parent: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    fonts: &BitFonts,
    label: &str,
    on: bool,
    marker: Option<impl Bundle>,
) {
    let (w, h) = atlas.size_or(&normal_of(atlas, CHECKBOX_MATERIAL), CHECKBOX_SIZE);
    let text_w = fonts.text_width(COMBOBOX_FONT, label);
    let mut root = parent.spawn(Node {
        width: Val::Px(checkbox_hitbox_width(text_w)),
        height: Val::Px(h),
        flex_shrink: 0.0,
        ..default()
    });
    let enabled = marker.is_some();
    if let Some(marker) = marker {
        root.insert((Button, WidgetCheckbox { on }, crate::ui::UiButton, marker))
            .remove::<BackgroundColor>();
    }
    root.with_children(|row| {
        let mut square = row.spawn(Node {
            width: Val::Px(w),
            height: Val::Px(h),
            ..default()
        });
        let state = ButtonState::resolve(enabled, on, false, false);
        if let Some(img) = atlas.button_image(CHECKBOX_MATERIAL, state.suffix(), images) {
            square.insert(ImageNode::new(img));
        }
        row.spawn((
            BitText::new(
                COMBOBOX_FONT,
                label,
                if enabled {
                    BTN_LABEL_COLOR
                } else {
                    BTN_LABEL_COLOR.with_alpha(BTN_LABEL.3 * crate::lobby::BTN_DIM_BLEND)
                },
            ),
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(CHECKBOX_LABEL_DX),
                top: Val::Px(CHECKBOX_LABEL_DY),
                width: Val::Px(text_w),
                height: Val::Px(fonts.char_height(COMBOBOX_FONT)),
                ..default()
            },
        ));
    });
}

/// Одно переключение по тому же фронту, что и в settings::buttons.
pub fn checkbox_toggle(
    mut commands: Commands,
    mut atlas: ResMut<HudAtlasRes>,
    mut images: ResMut<Assets<Image>>,
    mut q: Query<(&mut WidgetCheckbox, &Interaction, &Children), Changed<Interaction>>,
) {
    for (mut cb, interaction, children) in &mut q {
        let pressed = *interaction == Interaction::Pressed;
        if pressed {
            cb.on = !cb.on;
        }
        let state =
            ButtonState::resolve(true, cb.on, *interaction == Interaction::Hovered, pressed);
        let mut square = commands.entity(children[0]);
        if let Some(img) = atlas.button_image(CHECKBOX_MATERIAL, state.suffix(), &mut images) {
            square.try_insert(ImageNode::new(img));
        } else {
            square.try_insert(BackgroundColor(if cb.on {
                BTN_LABEL_COLOR
            } else {
                Color::srgb(0.15, 0.13, 0.10)
            }));
        }
    }
}

// ======================================================================
// Ползунок (showsettings.inc:4-20 + eventsettings.inc:197-226, спека §4.13)
// ======================================================================

/// Материалы ползунка: линия 229×7 и бегунок 16×23 (`hud.mat:708-747`).
pub const SLIDER_LINE: &str = "slider.line";
pub const SLIDER_BTN: &str = "slider.btn";
pub const SLIDER_LINE_SIZE: (f32, f32) = (229.0, 7.0);
pub const SLIDER_BTN_SIZE: (f32, f32) = (16.0, 23.0);
/// Отступ при ОТРИСОВКЕ бегунка (`sliderXOffset = 11`, `showsettings.inc:17`).
pub const SLIDER_DRAW_OFFSET: f32 = 11.0;
/// Отступ при ПЕРЕТАСКИВАНИИ (`sliderXOffset = 3`, `eventsettings.inc:209`).
/// Расхождение оригинала само с собой (спека `profile-settings.md` §6): на
/// значение не влияет, только на положение бегунка — воспроизводим как есть.
pub const SLIDER_DRAG_OFFSET: f32 = 3.0;
/// Вычет из ширины линии, одинаковый в обеих формулах, но записанный
/// по-разному: при отрисовке это `sliderWidth − sliderXOffset*2` при
/// `sliderXOffset = 11` (`showsettings.inc:17-18`), при перетаскивании —
/// литерал `22` (`eventsettings.inc:208`).
pub const SLIDER_SPAN_INSET: f32 = 22.0;

/// Размеры материалов ползунка из атласа: линия и бегунок. Экран спрашивает их
/// один раз при сборке и кладёт в свои компоненты — чтобы обработчики
/// перетаскивания считали по НАСТОЯЩИМ размерам, а не по константам спеки.
pub fn slider_sizes(atlas: &HudAtlasRes) -> ((f32, f32), (f32, f32)) {
    (
        atlas.size_or(SLIDER_LINE, SLIDER_LINE_SIZE),
        atlas.size_or(&normal_of(atlas, SLIDER_BTN), SLIDER_BTN_SIZE),
    )
}

/// Позиция бегунка от ЛЕВОГО края линии (`showsettings.inc:17-18`):
/// `x = −ширина_бегунка div 2 + 11 + round(value·(ширина_линии − 22))`.
pub fn slider_button_x(value: f32, line_w: f32, btn_w: f32) -> f32 {
    let span = (line_w - SLIDER_SPAN_INSET).max(0.0);
    -(btn_w / 2.0).floor() + SLIDER_DRAW_OFFSET + (value.clamp(0.0, 1.0) * span).round()
}

/// Значение по координате мыши ВНУТРИ линии (`ModifySliderValueByMouseCoord`,
/// `eventsettings.inc:197-226`): `value = (mX − minPosX)/(maxPosX − minPosX)`,
/// где `mX` уменьшен на половину ширины бегунка и на смещение захвата
/// `gint_gui_sliderdragx`, `minPosX = левый край + 3`, длина хода — `ширина − 22`.
/// Координата и смещение захвата физические. Поправка 3 не масштабируется.
pub fn slider_value_at(local_x: f32, line_w: f32, btn_w: f32, drag_dx: f32, dpi: f32) -> f32 {
    let span = ((line_w - SLIDER_SPAN_INSET) * dpi).round();
    if span <= 0.0 {
        return 0.0;
    }
    let mx = local_x - (btn_w * dpi / 2.0).round() - drag_dx;
    ((mx - SLIDER_DRAG_OFFSET) / span).clamp(0.0, 1.0)
}

/// Создать ползунок: рамка-приёмник событий `sliderline` шириной линии и
/// высотой `высота бегунка − 1`, внутри — плиточная линия по центру и бегунок
/// на позиции [`slider_button_x`]. `track` вешается на рамку (по ней экран
/// ловит перетаскивание геометрией), `handle` — на бегунок (его двигает экран).
pub fn spawn_slider(
    parent: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    (x, y): (f32, f32),
    value: f32,
    track: impl Bundle,
    handle: impl Bundle,
) {
    let ((line_w, line_h), (btn_w, btn_h)) = slider_sizes(atlas);
    let line = atlas.image(SLIDER_LINE, images);
    let knob = atlas.button_image(SLIDER_BTN, ".normal", images);
    parent
        .spawn((
            track,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(x),
                top: Val::Px(y),
                width: Val::Px(line_w),
                height: Val::Px(btn_h - 1.0),
                ..default()
            },
        ))
        .with_children(|p| {
            match &line {
                // Линия по центру рамки (`gc_valParentMiddle`).
                Some(img) => spawn_crop(
                    p,
                    img,
                    0.0,
                    (btn_h - 1.0 - line_h) / 2.0,
                    line_w,
                    line_h,
                    1.0,
                ),
                None => {
                    p.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(0.0),
                            top: Val::Px((btn_h - 1.0 - line_h) / 2.0),
                            width: Val::Px(line_w),
                            height: Val::Px(line_h),
                            ..default()
                        },
                        BackgroundColor(SKIN_FALLBACK_BG),
                    ));
                }
            }
            let mut b = p.spawn((
                handle,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(slider_button_x(value, line_w, btn_w)),
                    // `posY = −1` у кнопки бегунка (`showsettings.inc:16`).
                    top: Val::Px(-1.0),
                    width: Val::Px(btn_w),
                    height: Val::Px(btn_h),
                    ..default()
                },
            ));
            match &knob {
                Some(img) => {
                    b.insert(ImageNode::new(img.clone()));
                }
                None => {
                    b.insert(BackgroundColor(BTN_LABEL_COLOR));
                }
            }
        });
}

// ======================================================================
// Комбобокс (gui.script:1033-1184, спека §4.8)
// ======================================================================

/// Фон закрытого поля — `combobox.background.N`, N ∈ 1..6 (`gui.script:1044`).
pub fn combobox_background(n: u8) -> String {
    let n = n.clamp(1, 6);
    format!("combobox.background.{n}")
}

/// Высота закрытого поля = высота материала фона + 3 (`gui.script:1055`,
/// спека §4.8 п. 3): 21 + 3 = 24.
pub fn combobox_field_height(bg_height: f32) -> f32 {
    bg_height + 3.0
}

/// Высота строки выпадающего списка = высота `combobox.list.selected` − 4
/// (`gui.script:1054`, спека §4.8 п. 6): 29 − 4 = 25.
pub fn combobox_row_height(selected_height: f32) -> f32 {
    selected_height - 4.0
}

/// Смещение выпадающего списка вниз от поля (`cListOffY = 5`, спека §4.8 п. 9).
pub const COMBOBOX_LIST_OFFSET_Y: f32 = 5.0;

/// Шрифт комбобокса: `gc_font_none` → `serif12` (`gui.script:1039-1041`).
pub const COMBOBOX_FONT: &str = "serif12";
// gui.script:1074–1075,1090. Яркость применяется также к альфе.
const fn combo_text(brightness: f32) -> Color {
    let (r, g, b, a) = guicolor::setup_tcolor_integer(255, 220, 170, 255, brightness);
    Color::srgba(r, g, b, a)
}
pub const COMBOBOX_TEXT: Color = combo_text(0.875);
pub const COMBOBOX_TEXT_HOVER: Color = combo_text(1.0);
pub const COMBOBOX_ARROW: &str = "combobox.btn.pressed";
pub const COMBOBOX_ARROW_DX: f32 = 2.0;
/// Фон выпадающего списка и подложки строк (`gui.script:1103`, §4.8 п. 8-9).
pub const COMBOBOX_LIST_BG: &str = "combobox.list.background";
pub const COMBOBOX_LIST_SELECTED: &str = "combobox.list.selected";
pub const COMBOBOX_LIST_HOVER: &str = "combobox.list.hover";
/// Слой раскрытого списка по умолчанию — выше соседних строк экрана, но ниже
/// модальных слоёв (меню матча 100, экран настроек 200).
pub const COMBOBOX_LIST_Z: i32 = 30;
/// Заливки на случай отсутствия копии игры (панель не должна пропадать).
const COMBOBOX_FALLBACK_BG: Color = Color::srgb(0.157, 0.098, 0.051);
const COMBOBOX_FALLBACK_LIST: Color = Color::srgb(0.078, 0.063, 0.043);
const COMBOBOX_FALLBACK_SELECTED: Color = Color::srgb(0.235, 0.176, 0.098);

/// Описание комбобокса для [`spawn_combobox`]: поле + (если `items` не пуст)
/// раскрытый список.
pub struct ComboBox<'a> {
    /// Ширина поля (0 — ширина материала фона, 222).
    pub width: f32,
    /// tOffX и gc_halMiddle для столбца команды.
    pub text_dx: f32,
    pub centered: bool,
    /// minScrollCount. Ноль открывает все строки.
    pub visible: usize,
    /// Подпись закрытого поля.
    pub text: &'a str,
    /// Строки раскрытого списка; пусто — список закрыт.
    pub items: &'a [String],
    /// Индекс выбранной строки (подложка `combobox.list.selected`).
    pub selected: usize,
    /// `bshowbtn` (`gui.script:1170-1180`): рисовать ли стрелку справа. У
    /// комбобокса имени игрока оффлайн и у колонки «Ком.» её нет
    /// (`showcustomgame.inc:580`, `:685-687`).
    pub arrow: bool,
    /// Разрешены ли события (`SetGUIAllowEvents`). Заблокированный комбобокс
    /// не кликается и стрелку прячет — так выглядит «Сезон» без DLC
    /// (`showcustomgame.inc:766`, `:769-772`).
    pub enabled: bool,
    /// Номер фона `combobox.background.N`, 1..6 (`gui.script:1044`; оригинал
    /// тянет его из потока ГПСЧ с фиксированным ключом 260 — спека
    /// `game-lobby.md` §3.3).
    pub background: u8,
    /// Слой раскрытого списка ([`COMBOBOX_LIST_Z`] по умолчанию). Список
    /// вылезает за границы соседних строк, поэтому у него СВОЙ глобальный
    /// слой — и он обязан быть выше слоя экрана-хозяина: на экране настроек
    /// (`GlobalZIndex(200)`) список со слоем 30 ушёл бы ПОД панель.
    pub list_z: i32,
}

impl Default for ComboBox<'_> {
    fn default() -> Self {
        ComboBox {
            width: 0.0,
            text_dx: 5.0,
            centered: false,
            visible: 0,
            text: "",
            items: &[],
            selected: 0,
            arrow: true,
            enabled: true,
            background: 1,
            list_z: COMBOBOX_LIST_Z,
        }
    }
}

/// Создать комбобокс: поле с растровым градиентом-фоном, подписью и стрелкой,
/// а при раскрытии — список строк под ним (`cListOffY = 5`).
///
/// `field` — маркер поля (клик по нему раскрывает/закрывает список),
/// `row(i)` — маркер i-й строки списка (клик выбирает значение). Состояние
/// «раскрыт» держит вызывающий экран: список существует только пока в `items`
/// что-то есть.
pub fn spawn_combobox<M: Bundle>(
    parent: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    fonts: &BitFonts,
    cb: &ComboBox<'_>,
    field: impl Bundle,
    row: impl Fn(usize) -> M,
) {
    let (bg_w, bg_h) = atlas.size_or(&combobox_background(cb.background), (222.0, 21.0));
    let width = if cb.width > 0.0 { cb.width } else { bg_w };
    let height = combobox_field_height(bg_h);
    let row_h = combobox_row_height(atlas.size_or(COMBOBOX_LIST_SELECTED, (248.0, 29.0)).1);
    let bg = atlas.image(&combobox_background(cb.background), images);
    let arrow = cb
        .arrow
        .then(|| atlas.image(COMBOBOX_ARROW, images))
        .flatten();
    let arrow_size = atlas.size_or(COMBOBOX_ARROW, (16.0, 16.0));
    let label = |text: &str, h: f32, dy: f32| {
        let (w, text_h) = fonts.measure(COMBOBOX_FONT, text);
        let x = if cb.centered {
            ((width - w) / 2.0).floor()
        } else {
            0.0
        };
        (
            BitText::new(COMBOBOX_FONT, text, COMBOBOX_TEXT),
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(x + cb.text_dx),
                top: Val::Px(((h - text_h) / 2.0).floor() + dy),
                width: Val::Px(w),
                height: Val::Px(text_h),
                ..default()
            },
        )
    };

    let mut f = parent.spawn((
        field,
        Node {
            width: Val::Px(width),
            height: Val::Px(height),
            align_items: AlignItems::Center,
            ..default()
        },
    ));
    if cb.enabled {
        f.insert(Button);
    }
    match &bg {
        Some(h) => {
            f.insert(ImageNode {
                image_mode: bevy::ui::widget::NodeImageMode::Stretch,
                ..ImageNode::new(h.clone())
            });
            if cb.enabled {
                f.insert(crate::ui::UiButton).remove::<BackgroundColor>();
            }
        }
        None => {
            f.insert(BackgroundColor(COMBOBOX_FALLBACK_BG));
        }
    }
    f.with_children(|p| {
        // Только у поля к tOffY−1 (gui.script:1091) нужна поправка +2
        // по чернилам. Замеры «Австрия», «Случайно» и строк списка в N-C18.
        p.spawn(label(cb.text, height, -1.0 + 2.0));
        if let Some(h) = &arrow {
            p.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    right: Val::Px(COMBOBOX_ARROW_DX),
                    top: Val::Px(((height - arrow_size.1) / 2.0).floor() + 1.0),
                    width: Val::Px(arrow_size.0),
                    height: Val::Px(arrow_size.1),
                    ..default()
                },
                ImageNode::new(h.clone()),
            ));
        }
        if cb.items.is_empty() {
            return;
        }
        let count = cb.items.len();
        let list_h = combobox_dropdown_height(row_h, count, cb.visible);
        let scroll = cb.visible > 0 && count > cb.visible;
        let mut list = p.spawn((
            bevy::ui::FocusPolicy::Block,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(height + COMBOBOX_LIST_OFFSET_Y),
                width: Val::Px(width),
                height: Val::Px(list_h),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            GlobalZIndex(cb.list_z),
        ));
        if let Some(h) = atlas.image(COMBOBOX_LIST_BG, images) {
            list.insert(ImageNode {
                image_mode: bevy::ui::widget::NodeImageMode::Stretch,
                ..ImageNode::new(h)
            });
        } else {
            list.insert(BackgroundColor(COMBOBOX_FALLBACK_LIST));
        }
        let tile_w = atlas.size_or(SCROLLER_TILE, SCROLLER_TILE_SIZE).0;
        let arrow_h = atlas.size_or(SCROLLER_BTN_UP, SCROLLER_ARROW_SIZE).1;
        let down_h = atlas.size_or(SCROLLER_BTN_DOWN, SCROLLER_ARROW_SIZE).1;
        let thumb_h = atlas.size_or(SCROLLER_BTN, SCROLLER_THUMB_SIZE).1;
        // gui.script:1043,1139–1140. К логической высоте прибавлена
        // верхняя стрелка. Рисунок и ход бегунка используют видимую высоту.
        let track_h = list_h - 2.0 * down_h;
        if scroll {
            list.insert(ComboScroll {
                start: 0,
                count,
                visible: cb.visible,
                arrow_h,
                track_h,
                thumb_h,
            });
        }
        list.with_children(|l| {
            for (i, item) in cb.items.iter().enumerate() {
                l.spawn((
                    Button,
                    row(i),
                    ComboRow {
                        index: i,
                        selected: i == cb.selected,
                    },
                    Node {
                        width: Val::Px(if scroll { width - tile_w } else { width }),
                        height: Val::Px(row_h),
                        display: if scroll && i >= cb.visible {
                            Display::None
                        } else {
                            Display::Flex
                        },
                        ..default()
                    },
                ))
                .with_children(|rp| {
                    rp.spawn(label(item, row_h, 0.0));
                });
            }
            if scroll {
                spawn_scroller_parts(
                    l,
                    atlas,
                    images,
                    (width - tile_w, arrow_h),
                    ScrollerLayout {
                        track_h,
                        logic_h: track_h + arrow_h,
                        // gui.script:1168–1169. Только halParentMiddle.
                        thumb_dx: 0.0,
                        thumb_dy: 0.0,
                    },
                    (Button, ComboStep(false)),
                    (Button, ComboStep(true)),
                );
            }
        });
    });
}

#[derive(Component)]
pub struct ComboRow {
    index: usize,
    selected: bool,
}

/// Наведение и выбор задаются разными материалами (gui.script:1103–1105).
pub fn combo_hover(
    mut commands: Commands,
    mut atlas: ResMut<HudAtlasRes>,
    mut images: ResMut<Assets<Image>>,
    rows: Query<(Entity, &ComboRow, &Interaction, &Children), Changed<Interaction>>,
    mut labels: Query<&mut BitText>,
) {
    for (id, row, interaction, children) in &rows {
        let hover = *interaction != Interaction::None;
        if let Ok(mut label) = labels.get_mut(children[0]) {
            let color = if hover {
                COMBOBOX_TEXT_HOVER
            } else {
                COMBOBOX_TEXT
            };
            if label.color != color {
                label.color = color;
            }
        }
        if hover || row.selected {
            let material = if hover {
                COMBOBOX_LIST_HOVER
            } else {
                COMBOBOX_LIST_SELECTED
            };
            if let Some(img) = atlas.image(material, &mut images) {
                commands.entity(id).try_insert(ImageNode {
                    image_mode: bevy::ui::widget::NodeImageMode::Stretch,
                    ..ImageNode::new(img)
                });
            } else {
                commands
                    .entity(id)
                    .try_insert(BackgroundColor(COMBOBOX_FALLBACK_SELECTED));
            }
        } else {
            commands
                .entity(id)
                .try_remove::<(ImageNode, BackgroundColor)>();
        }
    }
}

#[derive(Component)]
pub struct ComboScroll {
    start: usize,
    count: usize,
    visible: usize,
    arrow_h: f32,
    track_h: f32,
    thumb_h: f32,
}
#[derive(Component)]
pub struct ComboStep(bool);
#[derive(Component)]
pub struct ScrollThumb;

/// onmousewheel.inc:254–284. Положительная дельта сдвигает к началу.
fn list_wheel(start: usize, count: usize, positive: bool, ctrl: bool) -> usize {
    let step = if ctrl { (count / 20).max(1) } else { 1 };
    if positive {
        start.saturating_sub(step)
    } else {
        start.saturating_add(step).min(count.saturating_sub(1))
    }
}

mod wheel;
pub use wheel::{scroll_widgets, LayerContent, LayerPosition, LayerStep, ScrollBar, ScrollLayer};

/// Высота развёрнутого списка: `row_height × min(count, visible)`
/// (`gui.script:1130`, спека §4.8 п. 9). `visible = 0` — показать все.
pub fn combobox_dropdown_height(row_height: f32, count: usize, visible: usize) -> f32 {
    let shown = if visible == 0 {
        count
    } else {
        count.min(visible)
    };
    row_height * shown as f32
}

// ======================================================================
// Список со скроллером (gui.script:1188-1254, 726-821, спека §4.9-4.10)
// ======================================================================

/// Ширина полосы прокрутки — материал `scroller.tile` (21 px, спека §4.10).
pub const SCROLLER_WIDTH: f32 = 21.0;

/// Высота строки списка = высота шрифта + 4 (`gui.script:1201`, спека §4.9).
pub fn list_row_height(font_height: f32) -> f32 {
    font_height + 4.0
}

/// Ширина текстовой части списка: полная минус полоса прокрутки справа
/// (`gui.script:1212`, спека §4.9) — скроллер живёт за пределами текста.
pub fn list_text_width(width: f32) -> f32 {
    (width - SCROLLER_WIDTH).max(0.0)
}

/// Нужна ли прокрутка: строк больше, чем помещается в высоту
/// (`_gui_SetListBoxHeight`, спека §4.9).
pub fn list_needs_scroll(count: usize, height: f32, row_height: f32) -> bool {
    if row_height <= 0.0 {
        return false;
    }
    (count as f32) * row_height > height
}

/// Материалы вертикального скроллера (`_gui_AddScroller`,
/// `gui.script:726-820`; координаты в атласе — `hud.mat:677-707`).
pub const SCROLLER_TILE: &str = "scroller.tile";
pub const SCROLLER_BTN: &str = "scroller.btn";
pub const SCROLLER_BTN_UP: &str = "scroller.btn.up";
pub const SCROLLER_BTN_DOWN: &str = "scroller.btn.down";

/// Габариты материалов скроллера (`hud.mat:677-707`) — они же запасные
/// размеры, когда атлас игры не подключён.
pub const SCROLLER_TILE_SIZE: (f32, f32) = (21.0, 468.0);
pub const SCROLLER_THUMB_SIZE: (f32, f32) = (18.0, 29.0);
pub const SCROLLER_ARROW_SIZE: (f32, f32) = (22.0, 21.0);

/// Сдвиг бегунка по горизонтали внутри дорожки: `SetGUIElementPositionX(tmpElm,
/// 1)` при выравнивании `halParentMiddle` (`gui.script:786-788`).
pub const SCROLLER_THUMB_DX: f32 = 1.0;

/// Запасные тона, когда материалов нет (атлас без игры): дорожка тёмная,
/// бегунок чуть светлее. Ярких пятен здесь быть не должно — в оригинале
/// скроллер тонально сливается с рамкой.
const SCROLLER_FALLBACK_TRACK: Color = Color::srgb(0.075, 0.055, 0.043);
const SCROLLER_FALLBACK_THUMB: Color = Color::srgb(0.235, 0.176, 0.098);

/// Положение бегунка по дорожке. У оригинала бегунок ФИКСИРОВАННОГО размера
/// (`SetGUIElementAllRect(tmpElm, GetGUITextureWidth(mat),
/// GetGUITextureHeight(mat))`, `gui.script:775`) — он ездит, а не растягивается
/// по доле видимого, поэтому здесь только смещение.
pub fn scroller_thumb_y(
    track_h: f32,
    thumb_h: f32,
    start: usize,
    total: usize,
    visible: usize,
) -> f32 {
    let span = (track_h - thumb_h).max(0.0);
    let max_start = total.saturating_sub(visible);
    if max_start == 0 {
        return 0.0;
    }
    span * (start.min(max_start) as f32) / (max_start as f32)
}

/// Одна стрелка скроллера: картинка материала (или тусклый прямоугольник, если
/// атласа нет) плюс бандл-тег клика.
fn spawn_scroller_arrow(
    p: &mut ChildSpawnerCommands,
    img: Option<Handle<Image>>,
    x: f32,
    y: f32,
    (w, h): (f32, f32),
    tag: impl Bundle,
) {
    let node = Node {
        position_type: PositionType::Absolute,
        left: Val::Px(x),
        top: Val::Px(y),
        width: Val::Px(w),
        height: Val::Px(h),
        ..default()
    };
    match img {
        Some(img) => {
            p.spawn((node, ImageNode::new(img), Interaction::default(), tag));
        }
        None => {
            p.spawn((
                node,
                BackgroundColor(SCROLLER_FALLBACK_THUMB),
                Interaction::default(),
                tag,
            ));
        }
    }
}

/// Вертикальный скроллер `_gui_AddScroller` (`gui.script:726-820`): дорожка
/// `scroller.tile`, бегунок `scroller.btn` и две стрелки `scroller.btn.up`/
/// `scroller.btn.down` НАД дорожкой и ПОД ней (`SetGUIElementPositionY(tmpElm,
/// -GetGUITextureHeight(mat))`, `:783` и `:794`).
///
/// `(x, y)` — левый верхний угол ДОРОЖКИ; стрелки вылезают за неё сверху и
/// снизу, как в оригинале. Бегунок тащить мышью нельзя (долг-таблица в шапке
/// [`crate::settings`]) — стрелки кликабельны, им отдаются бандлы `up`/`down`.
#[allow(clippy::too_many_arguments)] // сборка дерева: атлас, картинки, теги
pub fn spawn_scroller(
    p: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    (x, y): (f32, f32),
    track_h: f32,
    thumb_dy: f32,
    up: impl Bundle,
    down: impl Bundle,
) {
    spawn_scroller_parts(
        p,
        atlas,
        images,
        (x, y),
        ScrollerLayout {
            track_h,
            logic_h: track_h,
            thumb_dx: SCROLLER_THUMB_DX,
            thumb_dy,
        },
        up,
        down,
    );
}

struct ScrollerLayout {
    track_h: f32,
    logic_h: f32,
    thumb_dx: f32,
    thumb_dy: f32,
}

fn spawn_scroller_parts(
    p: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    (x, y): (f32, f32),
    layout: ScrollerLayout,
    up: impl Bundle,
    down: impl Bundle,
) {
    let track_h = layout.track_h;
    if track_h <= 0.0 {
        return;
    }
    let (tile_w, tile_h) = atlas.size_or(SCROLLER_TILE, SCROLLER_TILE_SIZE);
    let (thumb_w, thumb_h) = atlas.size_or(SCROLLER_BTN, SCROLLER_THUMB_SIZE);
    let (up_w, up_h) = atlas.size_or(SCROLLER_BTN_UP, SCROLLER_ARROW_SIZE);
    let (down_w, down_h) = atlas.size_or(SCROLLER_BTN_DOWN, SCROLLER_ARROW_SIZE);

    // Дорожка: материал высокий (468 px), короткая дорожка берёт его верх —
    // движок так же сажает картинку в прямоугольник элемента, а не тиражирует.
    match atlas.image(SCROLLER_TILE, images) {
        Some(img) => spawn_crop(p, &img, x, y, tile_w, track_h.min(tile_h), 1.0),
        None => {
            p.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(x),
                    top: Val::Px(y),
                    width: Val::Px(tile_w),
                    height: Val::Px(track_h),
                    ..default()
                },
                BackgroundColor(SCROLLER_FALLBACK_TRACK),
            ));
        }
    }

    // Стрелки, левым краем по дорожке (`halParentLeft`, `gui.script:783-796`).
    // Верхняя — НАД дорожкой (`valParentTop` + `posY = −h`), нижняя — прижата к
    // её низу ИЗНУТРИ (`valParentBottomHeight` + `posY = −h`). Асимметрия
    // сверена по кадру оригинала (`menu.settings.hotkeys.table`): стрелки и
    // бегунок попадают в те же строки 504-510/526-539/873-880, что у нас.
    spawn_scroller_arrow(
        p,
        atlas.image(SCROLLER_BTN_UP, images),
        x,
        y - up_h,
        (up_w, up_h),
        up,
    );
    spawn_scroller_arrow(
        p,
        atlas.image(SCROLLER_BTN_DOWN, images),
        x,
        y + layout.logic_h - down_h,
        (down_w, down_h),
        down,
    );

    // Сдвиг +1 только у обычной полосы (`gui.script:786-788`).
    let mut t = p.spawn(Node {
        position_type: PositionType::Absolute,
        left: Val::Px(x + (tile_w - thumb_w) / 2.0 + layout.thumb_dx),
        top: Val::Px(y + layout.thumb_dy),
        width: Val::Px(thumb_w),
        height: Val::Px(thumb_h),
        ..default()
    });
    t.insert(ScrollThumb);
    match atlas.image(SCROLLER_BTN, images) {
        Some(img) => {
            t.insert(ImageNode::new(img));
        }
        None => {
            t.insert(BackgroundColor(SCROLLER_FALLBACK_THUMB));
        }
    }
}

// ======================================================================
// Всплывающая подсказка (common.inc/onhint.inc, спека §4.14)
// ======================================================================

/// Паддинги окна подсказки: слева 9, справа 8, сверху 5, снизу 12
/// (`onhint.inc:44-47`).
pub const TOOLTIP_PAD_L: f32 = 9.0;
pub const TOOLTIP_PAD_R: f32 = 8.0;
pub const TOOLTIP_PAD_T: f32 = 5.0;
pub const TOOLTIP_PAD_B: f32 = 12.0;
/// Шрифт подсказки и перенос по ширине (`onhint.inc:4-5,35`).
pub const TOOLTIP_FONT: &str = "serif13";
pub const TOOLTIP_WRAP: f32 = 700.0;

/// Размер окна подсказки: `(text_w + 9 + 8) × (text_h + 12)`
/// (`onhint.inc:44-47`, спека §4.14 п. 4).
pub fn tooltip_window_size(text_w: f32, text_h: f32) -> (f32, f32) {
    (
        text_w + TOOLTIP_PAD_L + TOOLTIP_PAD_R,
        text_h + TOOLTIP_PAD_B,
    )
}

/// Позиция окна подсказки: левый верхний угол элемента, поднятый на
/// `(text_h + 1 + 12) × dpiscale` (`onhint.inc:49`).
///
/// Вычитается высота ТЕКСТА, а не окна: окно как раз на `12` выше текста, и
/// вместе получается «нижняя кромка окна на 1 px выше верхней кромки
/// элемента». Раньше здесь стоял параметр `win_h` — подсказка уезжала бы вверх
/// на лишние 12 px.
pub fn tooltip_position(elem_x: f32, elem_y: f32, text_h: f32, dpiscale: f32) -> (f32, f32) {
    (
        elem_x,
        elem_y - ((text_h + 1.0 + TOOLTIP_PAD_B) * dpiscale).round(),
    )
}

/// Поля прижатия окна к экрану (`onhint.inc:57-59`): слева/справа/снизу 13,
/// сверху 1.
pub const TOOLTIP_MARGIN: f32 = 13.0;
pub const TOOLTIP_MARGIN_TOP: f32 = 1.0;

/// gui.script:578–608. Сначала проверка перекрытия тела миникарты
/// в экранных пикселях, затем прижатие. При пересечении ограничений
/// последняя проверка побеждает. flip_y — низ владельца (onhint.inc:61).
pub fn tooltip_restrict(
    pos: (f32, f32),
    size: (f32, f32),
    screen: (f32, f32),
    flip_y: f32,
    minimap: Option<Rect>,
) -> (f32, f32) {
    let (mut x, mut y) = pos;
    let mut right = screen.0 - (size.0 + TOOLTIP_MARGIN);
    let gap = 20.0 * dpi_scale(screen.1);
    if let Some(map) = minimap {
        if x + size.0 > (map.min.x - gap).round() && y + size.1 > (map.min.y - gap).round() {
            right -= (map.width() + gap).round();
        }
    }
    let bottom = screen.1 - (size.1 + TOOLTIP_MARGIN);
    if x < TOOLTIP_MARGIN {
        x = TOOLTIP_MARGIN;
    }
    if x > right {
        x = right;
    }
    if y < TOOLTIP_MARGIN_TOP {
        y = TOOLTIP_MARGIN_TOP + flip_y;
    }
    if y > bottom {
        y = bottom;
    }
    (x, y)
}

// ======================================================================
// Поле ввода (gui.script:1574-1646, спека §4.12)
// ======================================================================

/// Крышки и середина поля ввода (`hud.mat`, спека §4.12).
pub const INPUTBOX_LEFT: &str = "inputbox.l";
pub const INPUTBOX_MID: &str = "inputbox.m";
pub const INPUTBOX_RIGHT: &str = "inputbox.r";
/// Ширина правой крышки (`inputbox.r` 18×26, спека §4.12).
pub const INPUTBOX_RIGHT_W: f32 = 18.0;
/// Ширина левой крышки (`inputbox.l` 104×26, спека §4.12).
pub const INPUTBOX_LEFT_W: f32 = 104.0;

/// Высота контейнера поля ввода = `floor(высота 'inputbox.m' × 1.5)`
/// (`gui.script:1576`, спека §4.12): floor(26 × 1.5) = 39.
pub fn inputbox_height(mid_height: f32) -> f32 {
    (mid_height * 1.5).floor()
}

// ======================================================================
// Рамки-окна: плиточная нарезка (gui.script:462-498, спека §4.3, §4.15)
// ======================================================================

/// Плитка нарезки: смещение вдоль стороны и масштаб материала
/// (`SetGUIElementTileScales`). Все плитки, кроме последней, во всю ширину
/// материала (`scale = 1`), у последней `scale = остаток/размер ≤ 1`
/// (`_gui_CreateTileScaleImage`, спека §4.3).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tile {
    pub offset: f32,
    pub scale: f32,
}

/// Разложить длину `length` в плитки материала размера `tile` вдоль оси
/// (спека §4.3): целые плитки по `tile`, последняя — обрезанная. `tile ≤ 0`
/// или `length ≤ 0` — пусто.
pub fn tile_layout(length: f32, tile: f32) -> Vec<Tile> {
    if tile <= 0.0 || length <= 0.0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut offset = 0.0;
    while offset < length - 1e-4 {
        let remain = length - offset;
        let scale = (remain / tile).min(1.0);
        out.push(Tile { offset, scale });
        offset += tile;
    }
    out
}

/// Материал фона рамки-окна (`gui.script:1650-1783`, §4.15). Плитка 1878×1277
/// крупнее любого нашего окна, поэтому единственная плитка КАДРИРУЕТСЯ
/// (`scale = остаток/размер < 1`), а не растягивается.
pub const MAIN_WINDOW_BG: &str = "mainframe.background";
/// Заливка окна без копии игры.
const WINDOW_FALLBACK_BG: Color = Color::srgb(0.086, 0.071, 0.055);

/// Шрифт шапки окна — `serif16`, цвет `(255,220,170)×0.925`
/// (`showcustomgame.inc:352-356`).
pub const TITLE_FONT: &str = "serif16";
pub const TITLE_COLOR: Color = Color::srgb(0.925, 0.798, 0.617);
/// Шрифт подписей колонок и меток настроек — `serif12`, цвет `(255,220,170)`.
pub const CAPTION_FONT: &str = "serif12";
pub const CAPTION_COLOR: Color = Color::srgb(1.0, 0.863, 0.667);

/// Шапка окна.
pub fn title(text: &str) -> BitText {
    BitText::new(TITLE_FONT, text, TITLE_COLOR)
}

/// Подпись колонки/настройки.
pub fn caption(text: &str) -> BitText {
    BitText::new(CAPTION_FONT, text, CAPTION_COLOR)
}

/// Материалы рамки главного окна (`gui.script:1668-1678`). Углы 334×360,
/// боковины 230/231×768, верх/низ 1421/1422×231/230, плашка заголовка 546×46.
pub const MAIN_WINDOW_CORNERS: [&str; 4] = [
    "mainframe.corner_lt",
    "mainframe.corner_rt",
    "mainframe.corner_lb",
    "mainframe.corner_rb",
];
pub const MAIN_WINDOW_LEFT: &str = "mainframe.left";
pub const MAIN_WINDOW_RIGHT: &str = "mainframe.right";
pub const MAIN_WINDOW_TOP: &str = "mainframe.top";
pub const MAIN_WINDOW_BOTTOM: &str = "mainframe.bottom";
pub const MAIN_WINDOW_HEADER: &str = "mainframe.header";
/// Смещение плашки заголовка от верха окна (`gui.script:1780`,
/// `halParentMiddle/valParentTop`, `posY = −25`).
pub const MAIN_WINDOW_HEADER_DY: f32 = -25.0;

/// Размеры материалов рамки, прочитанные из атласа.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct MainFrameSizes {
    pub corner: (f32, f32),
    pub left: (f32, f32),
    pub right: (f32, f32),
    pub top: (f32, f32),
    pub bottom: (f32, f32),
    pub header: (f32, f32),
}

/// Прямоугольники рамки в координатах ОКНА. Отрицательные координаты — не
/// ошибка: рамка свисает наружу на `bordersize = 106`, поэтому арт углов и
/// сторон заходит и внутрь окна, и за его край.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct MainFrame {
    /// lt, rt, lb, rb — каждый угол целиком, без обрезки (`:1771-1777`).
    pub corners: [(f32, f32, f32, f32); 4],
    /// Полосы МЕЖДУ углами: left, right, top, bottom. Ширина/высота вдоль
    /// стороны — это ПРОЛЁТ, который заполняется плитками материала
    /// (`:1753-1768`).
    pub sides: [(f32, f32, f32, f32); 4],
    /// Плашка заголовка — только при ширине > 845 (`:1721`).
    pub header: Option<(f32, f32, f32, f32)>,
}

/// Раскладка рамки главного окна (`_gui_CreateMainWindow`, `gui.script:1712-1780`).
///
/// Пролёт стороны считается по формуле оригинала
/// `tmp = размер − угол − угол + bordersize·2` (`:1753-1754`), контейнеры
/// сторон стоят на `∓bordersize` (у левой `−bordersize+1`, у нижней
/// `+bordersize−1` — асимметрия оригинала, `:1714`, `:1717`), а правая и
/// нижняя полосы прижаты к дальнему краю своего контейнера
/// (`halParentRightWidth` / `valParentBottomHeight`).
pub fn main_window_frame(w: f32, h: f32, s: MainFrameSizes) -> MainFrame {
    let b = MAIN_WINDOW_BORDER;
    let (cw, ch) = s.corner;
    let span_h = (w - cw * 2.0 + b * 2.0).max(0.0);
    let span_v = (h - ch * 2.0 + b * 2.0).max(0.0);
    MainFrame {
        corners: [
            (-b, -b, cw, ch),
            (w + b - cw, -b, cw, ch),
            (-b, h + b - ch, cw, ch),
            (w + b - cw, h + b - ch, cw, ch),
        ],
        sides: [
            (-b + 1.0, -b + ch, s.left.0, span_v),
            (b + w - s.right.0, -b + ch, s.right.0, span_v),
            (-b + cw, -b, span_h, s.top.1),
            (-b + cw, b - 1.0 + h - s.bottom.1, span_h, s.bottom.1),
        ],
        header: main_window_header_visible(w).then(|| {
            (
                ((w - s.header.0) / 2.0).floor(),
                MAIN_WINDOW_HEADER_DY,
                s.header.0,
                s.header.1,
            )
        }),
    }
}

/// Рамка-окно целиком (`_gui_CreateMainWindow`): плиточный фон, четыре стороны
/// между углами, четыре угла и плашка заголовка. Порядок спавна = порядок
/// оригинала (`:1713-1780`), то есть углы ложатся поверх сторон, а плашка —
/// поверх всего. Без копии игры — заливка вместо фона.
///
/// `origin` — левый верх ОКНА в координатах `parent`. Рамка кладётся в
/// собственный контейнер, раздутый на `bordersize` во все стороны: арт свисает
/// наружу окна на 106 px, и держать его отдельным узлом надёжнее, чем
/// полагаться на правила `Overflow` у окна-родителя.
///
/// Возвращает прямоугольник плашки заголовка в координатах `parent`: подпись
/// оригинала живёт ВНУТРИ неё (`showcustomgame.inc:356` создаёт `thead`
/// ребёнком `head.head`), а не на фоне окна, и висит ВЫШЕ верхнего края окна.
pub fn spawn_frame(
    commands: &mut Commands,
    parent: Entity,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    origin: (f32, f32),
    (w, h): (f32, f32),
) -> Option<(f32, f32, f32, f32)> {
    // gui.script:1653-1666. Ограничение применяется и к заливке, и к рамке.
    if w < MAIN_WINDOW_MIN.0 || h < MAIN_WINDOW_MIN.1 {
        error!("main window too small: {w}×{h}");
    }
    let (w, h) = (w.max(MAIN_WINDOW_MIN.0), h.max(MAIN_WINDOW_MIN.1));
    let (tw, th) = atlas.size_or(MAIN_WINDOW_BG, (w, h));
    let sizes = MainFrameSizes {
        corner: atlas.size_or(MAIN_WINDOW_CORNERS[0], (334.0, 360.0)),
        left: atlas.size_or(MAIN_WINDOW_LEFT, (230.0, 768.0)),
        right: atlas.size_or(MAIN_WINDOW_RIGHT, (231.0, 768.0)),
        top: atlas.size_or(MAIN_WINDOW_TOP, (1421.0, 231.0)),
        bottom: atlas.size_or(MAIN_WINDOW_BOTTOM, (1422.0, 230.0)),
        header: atlas.size_or(MAIN_WINDOW_HEADER, (546.0, 46.0)),
    };
    let frame = main_window_frame(w, h, sizes);
    let img = atlas.image(MAIN_WINDOW_BG, images);
    let side_imgs = [
        atlas.image(MAIN_WINDOW_LEFT, images),
        atlas.image(MAIN_WINDOW_RIGHT, images),
        atlas.image(MAIN_WINDOW_TOP, images),
        atlas.image(MAIN_WINDOW_BOTTOM, images),
    ];
    let side_mats = [sizes.left, sizes.right, sizes.top, sizes.bottom];
    let corner_imgs: Vec<Option<Handle<Image>>> = MAIN_WINDOW_CORNERS
        .iter()
        .map(|m| atlas.image(m, images))
        .collect();
    let header_img = atlas.image(MAIN_WINDOW_HEADER, images);
    // Контейнер рамки: окно плюс bordersize со всех сторон. Внутри него все
    // координаты раскладки сдвинуты на +bordersize и неотрицательны.
    let b = MAIN_WINDOW_BORDER;
    commands.entity(parent).with_children(|outer| {
        outer
            .spawn(Node {
                position_type: PositionType::Absolute,
                left: Val::Px(origin.0 - b),
                top: Val::Px(origin.1 - b),
                width: Val::Px(w + b * 2.0),
                height: Val::Px(h + b * 2.0),
                ..default()
            })
            .with_children(|p| {
                let mut back = p.spawn(Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(b),
                    top: Val::Px(b),
                    width: Val::Px(w),
                    height: Val::Px(h),
                    ..default()
                });
                let Some(img) = &img else {
                    back.insert(BackgroundColor(WINDOW_FALLBACK_BG));
                    return;
                };
                let img = img.clone();
                back.with_children(|bg| spawn_tiled(bg, &img, (tw, th), (0.0, 0.0), (w, h), 1.0));
                // Стороны: плитки материала вдоль пролёта, последняя обрезана.
                for (k, (x, y, sw, sh)) in frame.sides.iter().copied().enumerate() {
                    let Some(i) = &side_imgs[k] else { continue };
                    spawn_tiled(p, i, side_mats[k], (x + b, y + b), (sw, sh), 1.0);
                }
                // Углы — целиком, без обрезки.
                for (k, (x, y, cw, ch)) in frame.corners.iter().copied().enumerate() {
                    if let Some(Some(i)) = corner_imgs.get(k) {
                        spawn_crop(p, i, x + b, y + b, cw, ch, 1.0);
                    }
                }
                // Плашка заголовка.
                if let (Some((x, y, hw, hh)), Some(i)) = (frame.header, &header_img) {
                    spawn_crop(p, i, x + b, y + b, hw, hh, 1.0);
                }
            });
    });
    frame
        .header
        .map(|(x, y, hw, hh)| (origin.0 + x, origin.1 + y, hw, hh))
}

// ======================================================================
// Панели-секции: SkinWindow / SkinHead / MetalLine (gui.script:1787-2090)
// ======================================================================

/// Материалы `_gui_CreateSkinWindow` (`gui.script:1787-1901`, §4.15):
/// плиточный фон, четыре стороны и четыре угла 64×64. `bordersize = 0`.
pub const SKIN_BG: &str = "skin.background";
pub const SKIN_LEFT: &str = "skin.left";
pub const SKIN_RIGHT: &str = "skin.right";
pub const SKIN_TOP: &str = "skin.top";
pub const SKIN_BOTTOM: &str = "skin.bottom";
pub const SKIN_CORNERS: [&str; 4] = [
    "skin.corner_lt",
    "skin.corner_rt",
    "skin.corner_lb",
    "skin.corner_rb",
];
/// Материалы шапки секции (`_gui_CreateSkinHeadWindow`, `gui.script:1905-1909`):
/// левая часть режется до нужной ширины, правая (19×32) прижата к правому краю.
pub const SKIN_HEADER_L: &str = "skin.header.l";
pub const SKIN_HEADER_R: &str = "skin.header.r";
/// Материалы разделительной линии (`_gui_CreateMetalLine`, `gui.script:2040-2090`):
/// горизонтальные `top`/`bottom` (540×3), вертикальные `left`/`right` (4×396).
pub const METAL_TOP: &str = "metalframe.top";
pub const METAL_BOTTOM: &str = "metalframe.bottom";
pub const METAL_LEFT: &str = "metalframe.left";
pub const METAL_RIGHT: &str = "metalframe.right";
/// Заливка панели-секции без копии игры.
const SKIN_FALLBACK_BG: Color = Color::srgb(0.055, 0.047, 0.039);

/// Обрезанная плитка материала: узел размера `w×h` с картинкой, срезанной по
/// `rect` (аналог `SetGUIElementTileScales` — последняя плитка укорочена, а не
/// растянута). `blend` — `SetGUIElementUserBlend` родителя: у Bevy тот же
/// смысл даёт альфа `ImageNode.color` (как у кнопок, §4.5).
fn spawn_crop(
    p: &mut ChildSpawnerCommands,
    img: &Handle<Image>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    blend: f32,
) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    p.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(x),
            top: Val::Px(y),
            width: Val::Px(w),
            height: Val::Px(h),
            ..default()
        },
        ImageNode {
            rect: Some(Rect::new(0.0, 0.0, w, h)),
            color: Color::WHITE.with_alpha(user_blend(blend, 1.0)),
            ..ImageNode::new(img.clone())
        },
    ));
}

/// Заполнить прямоугольник `w×h` плитками материала `tw×th` (последняя по
/// каждой оси обрезана) — общий приём всех рамок оригинала (§4.3).
fn spawn_tiled(
    p: &mut ChildSpawnerCommands,
    img: &Handle<Image>,
    (tw, th): (f32, f32),
    (x, y): (f32, f32),
    (w, h): (f32, f32),
    blend: f32,
) {
    for tx in tile_layout(w, tw) {
        for ty in tile_layout(h, th) {
            spawn_crop(
                p,
                img,
                x + tx.offset,
                y + ty.offset,
                tw * tx.scale,
                th * ty.scale,
                blend,
            );
        }
    }
}

/// Панель-секция `_gui_CreateSkinWindow` (`gui.script:1787-1901`): плиточный
/// фон, стороны между углами, четыре угла. Позиция — абсолютная в родителе.
/// `blend` — унаследованный `SetGUIElementUserBlend` (множитель альфы всех
/// плиток панели; 1.0 — «бленда нет»).
pub fn spawn_skin_window(
    parent: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    (x, y): (f32, f32),
    (w, h): (f32, f32),
    blend: f32,
) {
    let bg_size = atlas.size_or(SKIN_BG, (746.0, 554.0));
    let corner = atlas.size_or(SKIN_CORNERS[0], (64.0, 64.0));
    let side_lr = atlas.size_or(SKIN_LEFT, (8.0, 396.0));
    let side_tb = atlas.size_or(SKIN_TOP, (540.0, 8.0));
    let bg = atlas.image(SKIN_BG, images);
    let left = atlas.image(SKIN_LEFT, images);
    let right = atlas.image(SKIN_RIGHT, images);
    let top = atlas.image(SKIN_TOP, images);
    let bottom = atlas.image(SKIN_BOTTOM, images);
    let corners: Vec<Option<Handle<Image>>> = SKIN_CORNERS
        .iter()
        .map(|m| atlas.image(m, images))
        .collect();

    let mut panel = parent.spawn(Node {
        position_type: PositionType::Absolute,
        left: Val::Px(x),
        top: Val::Px(y),
        width: Val::Px(w),
        height: Val::Px(h),
        ..default()
    });
    let Some(bg) = bg else {
        panel.insert(BackgroundColor(SKIN_FALLBACK_BG.with_alpha(blend)));
        return;
    };
    panel.with_children(|p| {
        spawn_tiled(p, &bg, bg_size, (0.0, 0.0), (w, h), blend);
        // Стороны идут МЕЖДУ углами (`:1873-1888`).
        let mid_w = (w - corner.0 * 2.0).max(0.0);
        let mid_h = (h - corner.1 * 2.0).max(0.0);
        if let Some(i) = &left {
            spawn_tiled(p, i, side_lr, (0.0, corner.1), (side_lr.0, mid_h), blend);
        }
        if let Some(i) = &right {
            spawn_tiled(
                p,
                i,
                side_lr,
                (w - side_lr.0, corner.1),
                (side_lr.0, mid_h),
                blend,
            );
        }
        if let Some(i) = &top {
            spawn_tiled(p, i, side_tb, (corner.0, 0.0), (mid_w, side_tb.1), blend);
        }
        if let Some(i) = &bottom {
            spawn_tiled(
                p,
                i,
                side_tb,
                (corner.0, h - side_tb.1),
                (mid_w, side_tb.1),
                blend,
            );
        }
        let cw = corner.0.min(w);
        let ch = corner.1.min(h);
        for (k, pos) in [
            (0usize, (0.0, 0.0)),
            (1, (w - cw, 0.0)),
            (2, (0.0, h - ch)),
            (3, (w - cw, h - ch)),
        ] {
            if let Some(Some(i)) = corners.get(k) {
                spawn_crop(p, i, pos.0, pos.1, cw, ch, blend);
            }
        }
    });
}

/// Шапка секции `_gui_CreateSkinHeadWindow` (`gui.script:1905-1909`): левая
/// часть режется до `w`, правая (19×32) прижата к правому краю. Возвращает
/// высоту шапки — по ней экран центрирует свой текст. `blend` — множитель
/// альфы, как у [`spawn_skin_window`].
pub fn spawn_skin_head(
    parent: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    (x, y): (f32, f32),
    w: f32,
    blend: f32,
) -> f32 {
    let (_, hl) = atlas.size_or(SKIN_HEADER_L, (942.0, 32.0));
    let (rw, rh) = atlas.size_or(SKIN_HEADER_R, (19.0, 32.0));
    let left = atlas.image(SKIN_HEADER_L, images);
    let right = atlas.image(SKIN_HEADER_R, images);
    let mut head = parent.spawn(Node {
        position_type: PositionType::Absolute,
        left: Val::Px(x),
        top: Val::Px(y),
        width: Val::Px(w),
        height: Val::Px(hl),
        ..default()
    });
    if left.is_none() {
        head.insert(BackgroundColor(SKIN_FALLBACK_BG.with_alpha(blend)));
        return hl;
    }
    head.with_children(|p| {
        if let Some(i) = &left {
            spawn_crop(p, i, 0.0, 0.0, w, hl, blend);
        }
        if let Some(i) = &right {
            spawn_crop(p, i, w - rw, 0.0, rw, rh, blend);
        }
    });
    hl
}

/// Разделительная линия `_gui_CreateMetalLine` (`gui.script:2040-2090`):
/// `w <> 0` — горизонтальная плитками `metalframe.top/bottom`, иначе
/// вертикальная плитками `left/right`. `lefttop` выбирает верхний/левый
/// материал против нижнего/правого. `blend` — множитель альфы, как у
/// [`spawn_skin_window`].
#[allow(clippy::too_many_arguments)] // линии нужны атлас, картинки, место, вид и бленд
pub fn spawn_metal_line(
    parent: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    (x, y): (f32, f32),
    (w, h): (f32, f32),
    lefttop: bool,
    blend: f32,
) {
    let horizontal = w != 0.0;
    let name = match (horizontal, lefttop) {
        (true, true) => METAL_TOP,
        (true, false) => METAL_BOTTOM,
        (false, true) => METAL_LEFT,
        (false, false) => METAL_RIGHT,
    };
    let size = atlas.size_or(
        name,
        if horizontal {
            (540.0, 3.0)
        } else {
            (4.0, 396.0)
        },
    );
    let Some(img) = atlas.image(name, images) else {
        return;
    };
    let (bw, bh) = if horizontal { (w, size.1) } else { (size.0, h) };
    parent
        .spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(x),
            top: Val::Px(y),
            width: Val::Px(bw),
            height: Val::Px(bh),
            ..default()
        })
        .with_children(|p| spawn_tiled(p, &img, size, (0.0, 0.0), (bw, bh), blend));
}

/// Числа `_gui_CreateMainWindow` (`gui.script:1650-1783`, спека §4.15):
/// минимальный размер и толщина бордюра.
pub const MAIN_WINDOW_MIN: (f32, f32) = (457.0, 509.0);
pub const MAIN_WINDOW_BORDER: f32 = 106.0;
/// Шапка `mainframe.header` (546×46) видна только при ширине окна > 845
/// (`gui.script`, спека §4.15).
pub const MAIN_WINDOW_HEADER_MIN_W: f32 = 845.0;

/// Видна ли шапка окна при данной ширине (спека §4.15).
pub fn main_window_header_visible(width: f32) -> bool {
    width > MAIN_WINDOW_HEADER_MIN_W
}

/// Масштаб интерфейса под высокое разрешение: `GetViewerHeight > 1535 → 2`,
/// иначе `1` (`_gui_GetAbsScaleByDPI`, `gui.script:140-162`, спека §3.4).
pub fn dpi_scale(viewer_height: f32) -> f32 {
    if viewer_height > 1535.0 {
        2.0
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Раскладка рамки главного окна для лобби 1038×750 при настоящих
    /// размерах материалов (`hud.mat`: углы 334×360, боковины 230/231×768,
    /// верх 1421×231, низ 1422×230, плашка 546×46). Числа считаны с
    /// `gui.script:1712-1780`: рамка свисает наружу на bordersize = 106,
    /// пролёты сторон = `размер − угол·2 + 212`.
    #[test]
    fn main_window_frame_matches_the_script() {
        let s = MainFrameSizes {
            corner: (334.0, 360.0),
            left: (230.0, 768.0),
            right: (231.0, 768.0),
            top: (1421.0, 231.0),
            bottom: (1422.0, 230.0),
            header: (546.0, 46.0),
        };
        let f = main_window_frame(1038.0, 750.0, s);
        assert_eq!(
            f.corners,
            [
                (-106.0, -106.0, 334.0, 360.0),
                (810.0, -106.0, 334.0, 360.0),
                (-106.0, 496.0, 334.0, 360.0),
                (810.0, 496.0, 334.0, 360.0),
            ]
        );
        // Пролёты: по горизонтали 1038−668+212 = 582, по вертикали 750−720+212 = 242.
        assert_eq!(
            f.sides,
            [
                (-105.0, 254.0, 230.0, 242.0),
                (913.0, 254.0, 231.0, 242.0),
                (228.0, -106.0, 582.0, 231.0),
                (228.0, 625.0, 582.0, 230.0),
            ]
        );
        // Полосы стыкуются с углами без зазора: верх начинается там, где
        // кончается левый верхний угол, и кончается там, где начинается правый.
        assert_eq!(f.sides[2].0, f.corners[0].0 + f.corners[0].2);
        assert_eq!(f.sides[2].0 + f.sides[2].2, f.corners[1].0);
        assert_eq!(f.sides[0].1, f.corners[0].1 + f.corners[0].3);
        assert_eq!(f.sides[0].1 + f.sides[0].3, f.corners[2].1);
        // Плашка заголовка — по центру, на 25 px выше верха окна.
        assert_eq!(f.header, Some((246.0, -25.0, 546.0, 46.0)));
        // Узкому окну плашка не положена (`gui.script:1721`).
        assert!(main_window_frame(800.0, 750.0, s).header.is_none());
    }

    /// Приоритет состояний кнопки: недоступность старше нажатия, нажатие —
    /// наведения, наведение — отметки (спека §4.5).
    #[test]
    fn button_state_priority() {
        // Недоступна — всегда Disabled, что бы ни было.
        assert_eq!(
            ButtonState::resolve(false, true, true, true),
            ButtonState::Disabled
        );
        assert_eq!(
            ButtonState::resolve(true, false, true, true),
            ButtonState::Pressed
        );
        assert_eq!(
            ButtonState::resolve(true, true, true, false),
            ButtonState::Hover
        );
        assert_eq!(
            ButtonState::resolve(true, true, false, false),
            ButtonState::Checked
        );
        assert_eq!(
            ButtonState::resolve(true, false, false, false),
            ButtonState::Normal
        );
    }

    #[test]
    fn button_suffixes_match_atlas() {
        assert_eq!(ButtonState::Normal.suffix(), ".normal");
        assert_eq!(ButtonState::Checked.suffix(), ".checked");
        // Совпадает с таблицей суффиксов импортёра.
        for (s, exp) in [
            (ButtonState::Normal, ".normal"),
            (ButtonState::Hover, ".hover"),
            (ButtonState::Pressed, ".pressed"),
            (ButtonState::Disabled, ".disabled"),
            (ButtonState::Checked, ".checked"),
        ] {
            assert_eq!(s.suffix(), exp);
        }
    }

    #[test]
    fn checkbox_hitbox_covers_label() {
        assert_eq!(checkbox_hitbox_width(100.0), 132.0);
    }

    #[test]
    fn combobox_dimensions() {
        // Поле: фон 21 → высота 24; строка списка из 29 → 25.
        assert_eq!(combobox_field_height(21.0), 24.0);
        assert_eq!(combobox_row_height(29.0), 25.0);
        // Список: 25×min(count, visible).
        assert_eq!(combobox_dropdown_height(25.0, 10, 5), 125.0);
        assert_eq!(combobox_dropdown_height(25.0, 3, 5), 75.0);
        assert_eq!(
            combobox_dropdown_height(25.0, 8, 0),
            200.0,
            "0 = все строки"
        );
        // N зажат в 1..6.
        assert_eq!(combobox_background(0), "combobox.background.1");
        assert_eq!(combobox_background(9), "combobox.background.6");
        assert_eq!(combobox_background(3), "combobox.background.3");
    }

    #[test]
    fn list_layout() {
        // Строка = шрифт 21 + 4 = 25; текст = ширина − 21.
        assert_eq!(list_row_height(21.0), 25.0);
        assert_eq!(list_text_width(236.0), 215.0);
        assert_eq!(
            list_text_width(10.0),
            0.0,
            "уже скроллера — не отрицательна"
        );
        // Прокрутка нужна, когда строки не влезают.
        assert!(list_needs_scroll(10, 100.0, 25.0));
        assert!(!list_needs_scroll(4, 100.0, 25.0));
    }

    /// Геометрия скроллера — числа `_gui_AddScroller` (`gui.script:726-820`):
    /// бегунок ФИКСИРОВАННОЙ высоты 29 px ездит по дорожке от края до края,
    /// а не растягивается по доле видимого.
    #[test]
    fn scroller_thumb_travels_the_track() {
        let (_, thumb_h) = SCROLLER_THUMB_SIZE;
        assert_eq!(thumb_h, 29.0);
        assert_eq!(scroller_thumb_y(345.0, thumb_h, 0, 45, 9), 0.0);
        // Дно списка: бегунок упирается в нижний край дорожки.
        assert_eq!(scroller_thumb_y(345.0, thumb_h, 36, 45, 9), 345.0 - 29.0);
        // Середина хода — половина свободного места.
        let mid = scroller_thumb_y(345.0, thumb_h, 18, 45, 9);
        assert!((mid - (345.0 - 29.0) / 2.0).abs() < 0.01, "{mid}");
        // Контент влез целиком: делить не на что, бегунок наверху.
        assert_eq!(scroller_thumb_y(345.0, thumb_h, 0, 5, 9), 0.0);
        // Дорожка короче бегунка — хода нет, но и паники нет.
        assert_eq!(scroller_thumb_y(10.0, thumb_h, 3, 45, 9), 0.0);
    }

    #[test]
    fn tooltip_size_and_position() {
        // Текст 200×15 → окно (200+17)×(15+12) = 217×27.
        assert_eq!(tooltip_window_size(200.0, 15.0), (217.0, 27.0));
        // Поднято над элементом на (win_h + 1 + 12) × dpiscale.
        let (_, ty) = tooltip_position(50.0, 300.0, 27.0, 1.0);
        assert_eq!(ty, 300.0 - (27.0 + 1.0 + 12.0));
        let (_, ty2) = tooltip_position(50.0, 300.0, 27.0, 2.0);
        assert_eq!(ty2, 300.0 - (27.0 + 1.0 + 12.0) * 2.0);
    }

    #[test]
    fn inputbox_height_is_one_and_half_mid() {
        // floor(26 × 1.5) = 39.
        assert_eq!(inputbox_height(26.0), 39.0);
    }

    /// Нарезка стороны на плитки: целые по размеру материала, последняя —
    /// обрезанная (масштаб < 1) (спека §4.3).
    #[test]
    fn tile_layout_last_is_clipped() {
        // 250 длины плитками по 100: две целых + обрезок 0.5.
        let tiles = tile_layout(250.0, 100.0);
        assert_eq!(tiles.len(), 3);
        assert_eq!(
            tiles[0],
            Tile {
                offset: 0.0,
                scale: 1.0
            }
        );
        assert_eq!(
            tiles[1],
            Tile {
                offset: 100.0,
                scale: 1.0
            }
        );
        assert_eq!(tiles[2].offset, 200.0);
        assert!((tiles[2].scale - 0.5).abs() < 1e-6);
        // Ровно кратная длина — все плитки целые.
        let exact = tile_layout(200.0, 100.0);
        assert_eq!(exact.len(), 2);
        assert!(exact.iter().all(|t| (t.scale - 1.0).abs() < 1e-6));
        // Короче одной плитки — одна обрезанная.
        let short = tile_layout(40.0, 100.0);
        assert_eq!(short.len(), 1);
        assert!((short[0].scale - 0.4).abs() < 1e-6);
        // Вырожденное — пусто.
        assert!(tile_layout(0.0, 100.0).is_empty());
        assert!(tile_layout(100.0, 0.0).is_empty());
    }

    #[test]
    fn window_header_and_dpi() {
        assert!(!main_window_header_visible(800.0));
        assert!(main_window_header_visible(1038.0));
        assert_eq!(dpi_scale(1080.0), 1.0);
        assert_eq!(dpi_scale(2160.0), 2.0);
    }

    /// Ползунок: обе формулы оригинала на настоящих размерах материалов
    /// (линия 229×7, бегунок 16×23). Ход бегунка при отрисовке — от 3 до 210
    /// (`−8 + 11 + round(v·207)`), при перетаскивании точка отсчёта другая
    /// (отступ 3 против 11) — расхождение оригинала, спека §6.
    #[test]
    fn slider_draw_and_drag_formulas() {
        let (line_w, _) = SLIDER_LINE_SIZE;
        let (btn_w, _) = SLIDER_BTN_SIZE;
        assert_eq!(slider_button_x(0.0, line_w, btn_w), 3.0);
        assert_eq!(slider_button_x(1.0, line_w, btn_w), 210.0);
        // Середина: −8 + 11 + round(0.5·207) = 107 (round(103.5) = 104).
        assert_eq!(slider_button_x(0.5, line_w, btn_w), 107.0);
        // Клампы по обе стороны диапазона.
        assert_eq!(slider_button_x(-1.0, line_w, btn_w), 3.0);
        assert_eq!(slider_button_x(7.0, line_w, btn_w), 210.0);

        // Перетаскивание: mX = курсор − round(16/2) − dragx; ноль до отступа 3,
        // единица от 210, между — линейно по ходу 207.
        assert_eq!(slider_value_at(0.0, line_w, btn_w, 0.0, 1.0), 0.0);
        assert_eq!(slider_value_at(11.0, line_w, btn_w, 0.0, 1.0), 0.0);
        assert_eq!(slider_value_at(218.0, line_w, btn_w, 0.0, 1.0), 1.0);
        let mid = slider_value_at(8.0 + 3.0 + 103.5, line_w, btn_w, 0.0, 1.0);
        assert!((mid - 0.5).abs() < 1e-6, "середина линии = 0.5, а не {mid}");
        // Смещение захвата сдвигает значение ровно на себя.
        let grabbed = slider_value_at(8.0 + 3.0 + 103.5 + 20.7, line_w, btn_w, 20.7, 1.0);
        assert!((grabbed - mid).abs() < 1e-6);
        assert_eq!(slider_value_at(19.0, line_w, btn_w, 0.0, 2.0), 0.0);
        assert_eq!(slider_value_at(226.0, line_w, btn_w, 0.0, 2.0), 0.5);
        assert_eq!(slider_value_at(433.0, line_w, btn_w, 0.0, 2.0), 1.0);
    }

    #[test]
    fn list_wheel_steps_and_boundaries() {
        assert_eq!(list_wheel(0, 60, false, true), 3);
        assert_eq!(list_wheel(59, 60, false, true), 59);
        assert_eq!(list_wheel(1, 60, true, true), 0);
        assert_eq!(list_wheel(0, 0, false, true), 0);
    }

    #[test]
    fn native_materials_from_installation() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let mut data = importer::hud::HudSprites::load(&dir).unwrap();
        let atlas = data.atlas();
        assert_eq!(
            atlas.rect("btn.medium.checked").unwrap(),
            atlas.rect("btn.medium.hover").unwrap()
        );
        for (key, x, y) in [
            (COMBOBOX_ARROW, 1572, 10),
            (COMBOBOX_LIST_HOVER, 416, 169),
            (COMBOBOX_LIST_SELECTED, 416, 199),
        ] {
            let r = atlas.rect(key).unwrap();
            assert_eq!((r.x, r.y), (x, y));
        }
        for n in 1..=6 {
            let key = combobox_background(n);
            let r = data.atlas().rect(&key).unwrap();
            assert_eq!(
                (r.x, r.y, r.w, r.h),
                (1794, 63 + 22 * u32::from(n - 1), 222, 21)
            );
            let bmp = data.sprite(&key).unwrap();
            assert!(bmp.rgba.chunks_exact(4).all(|p| p[3] == 254));
            if n == 1 {
                // tex05.bmp (1794,63,222,21). Суммы вместо округлённых
                // средних из таблицы gui-widgets.md §6.
                let rgb = |pixels: &[u8]| {
                    [0, 1, 2].map(|i| pixels.chunks_exact(4).map(|p| u32::from(p[i])).sum::<u32>())
                };
                let stride = 222 * 4;
                assert_eq!(rgb(&bmp.rgba), [182193, 113512, 58981]);
                assert_eq!(rgb(&bmp.rgba[..stride]), [5014, 2442, 1108]);
                assert_eq!(
                    rgb(&bmp.rgba[17 * stride..18 * stride]),
                    [10935, 7248, 3906]
                );
            }
        }
    }

    /// Подпись кнопки главного меню и лобби: та же пара чисел, что у меню
    /// матча (`showmainmenu.inc:15` и `showmenu.inc:35`), и множитель `0.9`
    /// гасит ВСЕ каналы, включая альфу (`gui.script:87-92`).
    ///
    /// Круг N-C61 чинил ровно это: цвет брался `srgb` вместо `srgba`, и
    /// подпись выходила непрозрачной; тестов на цвет не было, потому промах и
    /// жил.
    #[test]
    fn button_label_keeps_the_alpha_of_the_multiplier() {
        let c = BTN_LABEL_COLOR.to_srgba();
        assert!((c.alpha - 0.9).abs() < 1e-6, "альфа обязана быть 0.9");
        assert!((c.red - 0.9).abs() < 1e-6, "255*0.9/255");
        assert!((c.green - 220.0 / 255.0 * 0.9).abs() < 1e-6);
        assert!((c.blue - 170.0 / 255.0 * 0.9).abs() < 1e-6);
        // Числа берутся общей формулой, а не переписаны руками.
        let want = guicolor::setup_tcolor_integer(
            BTN_LABEL_RGBA.0,
            BTN_LABEL_RGBA.1,
            BTN_LABEL_RGBA.2,
            BTN_LABEL_RGBA.3,
            BTN_LABEL_BRIGHT,
        );
        assert_eq!((c.red, c.green, c.blue, c.alpha), want);
        // Тот же цвет, что у подписи в меню матча: экраны делят одну строку
        // оригинала, и разъезжаться им нельзя.
        let menu = client::logic::pausemenu::BTN_TEXT;
        assert_eq!(
            (menu.0, menu.1, menu.2, menu.3),
            BTN_LABEL_RGBA,
            "showmainmenu.inc:15 и showmenu.inc:35 — одни числа"
        );
    }

    #[test]
    fn user_blend_replaces_local_and_inherits_once() {
        let label = ButtonLabel::new("x").with_blend(0.7).with_blend(0.7);
        assert_eq!(label.blend, 0.7);
        assert_eq!(user_blend(label.blend, 1.0), 0.7);
        assert_eq!(user_blend(label.blend, 0.5), 0.35);
        assert_eq!(user_blend(1.0, -1.0), 0.0);
        assert_eq!(user_blend(1.0, 2.0), 1.0);
    }

    /// `UserBlend` элемента МНОЖИТ альфу цвета, а не заменяет её (спека §4.5):
    /// приглушённая кнопка лобби (`blend = 0.7`) даёт 0.9 x 0.7, а не 0.7.
    #[test]
    fn element_blend_multiplies_the_label_alpha() {
        // Комментарии выбрасываются ДО поиска: «строка в комментарии» и
        // «строка в коде» для сторожа не одно и то же — слабина, на которой
        // сегодня краснел сторож меню матча.
        let src = include_str!("widgets.rs");
        let code: String = src
            .split("mod tests")
            .next()
            .expect("код до тестов")
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            code.contains("with_alpha(BTN_LABEL.3 * label.blend)"),
            "бленд элемента обязан УМНОЖАТЬ альфу подписи"
        );
        assert!(
            !code.contains("with_alpha(label.blend)"),
            "замены альфы блендом больше нет"
        );
        // Проверка числом: 0.9 x 0.7 = 0.63.
        let dim = BTN_LABEL_COLOR.with_alpha(BTN_LABEL.3 * crate::lobby::BTN_DIM_BLEND);
        assert!((dim.alpha() - 0.63).abs() < 1e-6);
    }

    /// Тон материала (`SetGUIElementUserColor`) и бленд элемента
    /// (`SetGUIElementUserBlend`) — РАЗНЫЕ множители, и на узле они
    /// складываются умножением: тон красит все каналы, бленд гасит альфу.
    ///
    /// Умолчание — белый: тона нет ни в меню матча, ни в настройках (`grep`
    /// по `showmenu.inc` и `showsettings.inc` даёт ноль `UseUserColor`), а
    /// лобби ставит белый с пониженной альфой. Тёплый тон бывает только у
    /// главного меню (`showmainmenu.inc:22-23`, таблица —
    /// [`client::logic::mainmenu`]).
    #[test]
    fn tint_defaults_to_white_and_multiplies_with_blend() {
        let plain = ButtonLabel::new("x");
        assert_eq!(plain.tint, (1.0, 1.0, 1.0, 1.0), "по умолчанию тона нет");
        assert_eq!(plain.blend, 1.0);
        let warm = ButtonLabel::new("x")
            .with_tint(client::logic::mainmenu::TINT_BASE)
            .with_blend(0.7);
        assert_eq!(warm.tint, (1.0, 0.85, 0.75, 1.0));
        // Итоговая альфа — произведение, а не замена.
        assert!((warm.tint.3 * warm.blend - 0.7).abs() < 1e-6);
        let accent = ButtonLabel::new("x").with_tint(client::logic::mainmenu::TINT_ACCENT);
        assert!(
            accent.tint.1 > accent.tint.2,
            "тон тёплый: зелёный выше синего"
        );
        // Проводка: узел кнопки обязан брать тон, а не белый.
        let src = include_str!("widgets.rs");
        let code: String = src
            .split("mod tests")
            .next()
            .expect("код до тестов")
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            code.contains("Color::srgba(tr, tg, tb, ta * label.blend)"),
            "тон обязан доходить до картинки и умножаться на бленд"
        );
        assert!(
            !code.contains("Color::srgba(1.0, 1.0, 1.0, label.blend)"),
            "белого множителя в кнопке больше нет"
        );
    }
}
