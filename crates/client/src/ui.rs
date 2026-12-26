//! Общий UI-слой: вшитый OFL-шрифт с кириллицей, кнопки и текстовые поля.
//! Содержательная логика экранов — в menu.rs (меню) и pause.rs (меню матча).

use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;
use bevy::text::FontSize;

/// Fira Sans Regular — SIL OFL 1.1 (© Mozilla Foundation / Telefónica S.A.,
/// лицензия рядом: assets/fonts/OFL.txt). Вшит в exe: у дефолтного шрифта
/// Bevy нет кириллицы, а файл с диска потребовал бы assets-папку у бинарника.
const FONT_BYTES: &[u8] = include_bytes!("../assets/fonts/FiraSans-Regular.ttf");

#[derive(Resource)]
pub struct UiFont(pub Handle<Font>);

/// Засечковый шрифт для UI редактора (эталон C3 рисует serif). Берётся из
/// системных шрифтов Windows в рантайме (в exe и репо не кладём); нет — None,
/// редактор рисует Fira.
#[derive(Resource)]
pub struct UiSerif(pub Option<Handle<Font>>);

/// Вставка шрифта ПРИ СБОРКЕ App (не Startup-системой): OnEnter стартового
/// состояния исполняется раньше Startup, а setup-системы экранов уже ждут
/// `Res<UiFont>`.
pub fn insert_font(app: &mut App) {
    let handle = app
        .world_mut()
        .resource_mut::<Assets<Font>>()
        .add(Font::from_bytes(FONT_BYTES.to_vec()));
    app.insert_resource(UiFont(handle));
    let serif = [
        r"C:\Windows\Fonts\georgia.ttf",
        r"C:\Windows\Fonts\times.ttf",
    ]
    .iter()
    .find_map(|p| std::fs::read(p).ok())
    .map(|bytes| {
        app.world_mut()
            .resource_mut::<Assets<Font>>()
            .add(Font::from_bytes(bytes))
    });
    app.insert_resource(UiSerif(serif));
}

/// TextFont засечкового шрифта (фолбэк — вшитый Fira).
pub fn serif(ui: &UiFont, serif: &UiSerif, px: f32) -> TextFont {
    TextFont {
        font: serif.0.clone().unwrap_or_else(|| ui.0.clone()).into(),
        font_size: FontSize::Px(px),
        ..default()
    }
}

/// TextFont вшитого шрифта нужного размера.
pub fn font(ui: &UiFont, px: f32) -> TextFont {
    TextFont {
        font: ui.0.clone().into(),
        font_size: FontSize::Px(px),
        ..default()
    }
}

pub const TEXT_MAIN: Color = Color::srgb(0.92, 0.96, 0.90);
pub const TEXT_DIM: Color = Color::srgb(0.62, 0.67, 0.58);
pub const TEXT_ERROR: Color = Color::srgb(1.00, 0.45, 0.35);
pub const TEXT_ACCENT: Color = Color::srgb(0.60, 0.90, 0.50);
pub const BTN_BG: Color = Color::srgb(0.16, 0.19, 0.14);
const BTN_BG_HOVER: Color = Color::srgb(0.24, 0.28, 0.20);
const BTN_BG_PRESS: Color = Color::srgb(0.32, 0.38, 0.26);
/// Фон НЕДОСТУПНОЙ кнопки (`ShowButton(..., bEnabled = False)`): у оригинала
/// это отдельная картинка `<база>.disabled` атласа (см. [`crate::widgets`]);
/// у служебных кнопок этого слоя — просто темнее обычного.
pub const BTN_BG_DISABLED: Color = Color::srgb(0.11, 0.12, 0.10);
const FIELD_BG: Color = Color::srgb(0.08, 0.09, 0.07);
const FIELD_BG_FOCUS: Color = Color::srgb(0.11, 0.13, 0.10);

/// Маркер наших кнопок — только их красит [`button_colors`]
/// (текстовые поля тоже носят Interaction, но не перекрашиваются как кнопки).
#[derive(Component)]
pub struct UiButton;

/// Кнопка недоступна: ни ховера, ни нажатия — как `bEnabled = False` у
/// `ShowButton` оригинала (`showmenu.inc:102`), где недоступная кнопка меняет
/// картинку на `.disabled` и перестаёт слать тег. Ставит и снимает этот маркер
/// ЭКРАН (у меню матча — [`crate::pause::trade_availability`]); обработчики
/// кликов обязаны его проверять.
#[derive(Component)]
pub struct UiDisabled;

/// Ховер/нажатие для всех ДОСТУПНЫХ [`UiButton`].
#[allow(clippy::type_complexity)] // сигнатуры Query — идиома Bevy
pub fn button_colors(
    mut q: Query<
        (&Interaction, &mut BackgroundColor),
        (With<UiButton>, Without<UiDisabled>, Changed<Interaction>),
    >,
) {
    let _s = crate::perfprobe::span("  ui: кнопки");
    for (it, mut bg) in &mut q {
        bg.0 = match it {
            Interaction::Pressed => BTN_BG_PRESS,
            Interaction::Hovered => BTN_BG_HOVER,
            Interaction::None => BTN_BG,
        };
    }
}

/// Кнопка меню: фон + подпись; `marker` — компонент-обработчик экрана.
pub fn spawn_button(
    parent: &mut ChildSpawnerCommands,
    tf: TextFont,
    label: &str,
    width: f32,
    marker: impl Bundle,
) {
    parent
        .spawn((
            Button,
            UiButton,
            marker,
            Node {
                width: Val::Px(width),
                height: Val::Px(46.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(BTN_BG),
        ))
        .with_children(|p| {
            p.spawn((Text::new(label), tf, TextColor(TEXT_MAIN)));
        });
}

/// Роль текстового поля на экране (поиск значения по id).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FieldId {
    Name,
    Chat,
    Seed,
    Addr,
    Password,
    Invitation,
    GamePath,
}

/// Однострочное текстовое поле (свой минимальный виджет: фокус по клику,
/// ввод — печатаемые символы KeyboardInput.text, Backspace, Esc/Enter/Tab —
/// расфокус). IME/автоповтор Backspace работают через события winit.
#[derive(Component)]
pub struct TextField {
    pub id: FieldId,
    pub value: String,
    pub focused: bool,
    pub max_len: usize,
    /// Только цифры (per-side, seed).
    pub numeric: bool,
}

/// Ребёнок поля с текстом (value + каретка).
#[derive(Component)]
pub struct FieldGlyphs;

/// Поле со стартовым значением; ширина в px.
pub fn spawn_field(
    parent: &mut ChildSpawnerCommands,
    tf: TextFont,
    id: FieldId,
    initial: &str,
    numeric: bool,
    width: f32,
) {
    // Оставляем место для первого лишнего символа, чтобы отклонить
    // слишком длинный пароль целиком, а не принять усечённый.
    let max_len = if id == FieldId::Password {
        129
    } else if numeric {
        10
    } else {
        96
    };
    parent
        .spawn((
            TextField {
                id,
                value: initial.to_string(),
                focused: false,
                max_len,
                numeric,
            },
            Interaction::default(),
            Node {
                width: Val::Px(width),
                height: Val::Px(40.0),
                padding: UiRect::horizontal(Val::Px(10.0)),
                align_items: AlignItems::Center,
                overflow: Overflow::clip_x(),
                ..default()
            },
            BackgroundColor(FIELD_BG),
        ))
        .with_children(|p| {
            p.spawn((FieldGlyphs, Text::new(initial), tf, TextColor(TEXT_MAIN)));
        });
}

/// Значение поля по id (пробелы по краям срезаны).
pub fn field_value(fields: &Query<&TextField>, id: FieldId) -> Option<String> {
    fields
        .iter()
        .find(|f| f.id == id)
        .map(|f| f.value.trim().to_string())
}

/// Клик по полю — фокус ему, расфокус остальным (клик мимо ничего не снимает:
/// расфокус — Esc/Enter/Tab, этого достаточно для v0).
#[allow(clippy::type_complexity)] // сигнатуры Query — идиома Bevy
pub fn field_click(
    clicked: Query<(Entity, &Interaction), (With<TextField>, Changed<Interaction>)>,
    mut fields: Query<(Entity, &mut TextField)>,
) {
    let Some(target) = clicked
        .iter()
        .find(|(_, it)| **it == Interaction::Pressed)
        .map(|(e, _)| e)
    else {
        return;
    };
    for (e, mut f) in &mut fields {
        let want = e == target;
        if f.focused != want {
            f.focused = want;
        }
    }
}

impl TextField {
    pub(crate) fn edit(&mut self, ev: &KeyboardInput) {
        match &ev.logical_key {
            Key::Backspace => {
                self.value.pop();
            }
            Key::Escape | Key::Enter | Key::Tab => self.focused = false,
            _ => {
                if let Some(text) = &ev.text {
                    for c in text.chars() {
                        if c.is_control() || (self.numeric && !c.is_ascii_digit()) {
                            continue;
                        }
                        if self.value.chars().count() < self.max_len {
                            self.value.push(c);
                        }
                    }
                }
            }
        }
    }
}

/// Ctrl может успеть отпуститься в том же кадре, что и нажатие C или V.
pub fn paste_modifier(keys: &ButtonInput<KeyCode>) -> bool {
    let control = [KeyCode::ControlLeft, KeyCode::ControlRight];
    keys.any_pressed(control) || keys.any_just_released(control)
}

/// Чат использует тот же редактор в room_chat, где Enter ещё и отправляет текст.
pub fn field_input(
    mut keys: MessageReader<KeyboardInput>,
    keyboard: Option<Res<ButtonInput<KeyCode>>>,
    mut fields: Query<&mut TextField>,
    menu: Option<Res<crate::menu::MenuState>>,
    settings: Option<Res<crate::settings::SettingsScreen>>,
    lobby: Option<Res<crate::lobby::LobbyState>>,
) {
    for ev in keys.read() {
        if ev.state.is_pressed() {
            if let Some(menu) = menu.as_deref() {
                if crate::menu::address::is_form(menu.screen)
                    && (!menu.showing(menu.screen)
                        || menu.starting
                        || settings.as_ref().is_some_and(|s| s.open)
                        || lobby.as_ref().is_some_and(|l| l.internet() && !l.online))
                {
                    continue;
                }
            }
            // На адресных формах сочетания обрабатываются по физической клавише
            // в menu::buttons, включая автоповтор при другой раскладке.
            if matches!(ev.key_code, KeyCode::KeyC | KeyCode::KeyV)
                && keyboard.as_deref().is_some_and(paste_modifier)
                && fields.iter().any(|f| f.id == FieldId::Addr)
            {
                continue;
            }
            // На экране интернета Tab и Enter обрабатываются вместе с кнопками.
            if matches!(ev.logical_key, Key::Tab | Key::Enter)
                && fields
                    .iter()
                    .any(|f| matches!(f.id, FieldId::Invitation | FieldId::Password))
            {
                continue;
            }
            if let Some(mut f) = fields
                .iter_mut()
                .find(|f| f.focused && f.id != FieldId::Chat)
            {
                if f.id == FieldId::Invitation {
                    if ev.logical_key == Key::Backspace {
                        f.value.clear();
                    }
                } else {
                    f.edit(ev);
                }
            }
        }
    }
}

/// Отрисовка значения и каретки + подсветка фокуса.
pub fn field_render(
    fields: Query<(&TextField, &Children, &mut BackgroundColor), Changed<TextField>>,
    mut texts: Query<&mut Text, With<FieldGlyphs>>,
) {
    for (f, children, mut bg) in fields {
        bg.0 = if f.focused { FIELD_BG_FOCUS } else { FIELD_BG };
        let shown = if f.id == FieldId::Password {
            let mut mask = "•".repeat(f.value.chars().count().min(24));
            if f.focused {
                mask.push('_');
            }
            mask
        } else if f.id == FieldId::Invitation && !f.value.is_empty() {
            format!("Вставлено · {} знаков", f.value.chars().count())
        } else if f.focused {
            format!("{}_", f.value)
        } else {
            f.value.clone()
        };
        for child in children {
            if let Ok(mut t) = texts.get_mut(*child) {
                if t.0 != shown {
                    t.0 = shown.clone();
                }
            }
        }
    }
}

/// Кнопка, ОДЕТАЯ материалами атласа: у оригинала состояние кнопки — это
/// разные материалы `<base>.normal|hover|pressed|disabled`
/// (`_gui_CreateButton` + `hud.mat:636-670`), а не подкраска одного спрайта.
///
/// Держит готовые хэндлы, потому что атлас за ними лезть каждый кадр не
/// должен: [`button_skins`] только переставляет картинку по [`Interaction`].
/// Общий слой: та же одежда нужна меню матча, окну итога и статистике.
#[derive(Component)]
pub struct SkinnedButton {
    pub normal: Option<Handle<Image>>,
    pub hover: Option<Handle<Image>>,
    pub pressed: Option<Handle<Image>>,
    pub disabled: Option<Handle<Image>>,
}

/// Смена картинки одетой кнопки по состоянию.
///
/// `UiDisabled` перебивает наведение: у оригинала выключенная кнопка не
/// реагирует вовсе (`SetGUIElementEnabled(..., False)`), поэтому её материал
/// не меняется ни на ховере, ни на нажатии.
#[allow(clippy::type_complexity)] // сигнатуры Query — идиома Bevy
pub fn button_skins(
    mut q: Query<
        (
            &Interaction,
            &SkinnedButton,
            Option<&UiDisabled>,
            &mut ImageNode,
        ),
        Or<(Changed<Interaction>, Added<SkinnedButton>)>,
    >,
) {
    let _s = crate::perfprobe::span("  ui: кнопки");
    for (it, skin, off, mut img) in &mut q {
        let want = if off.is_some() {
            skin.disabled.as_ref().or(skin.normal.as_ref())
        } else {
            match it {
                Interaction::Pressed => skin.pressed.as_ref().or(skin.normal.as_ref()),
                Interaction::Hovered => skin.hover.as_ref().or(skin.normal.as_ref()),
                Interaction::None => skin.normal.as_ref(),
            }
        };
        if let Some(h) = want {
            if img.image != *h {
                img.image = h.clone();
            }
        }
    }
}
