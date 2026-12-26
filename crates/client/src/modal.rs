//! Подтверждения поверх экрана-владельца. Игровое меню остаётся открытым
//! и продолжает удерживать паузу, пока нет положительного ответа.

use crate::bitfont::{BitFonts, BitText};
use crate::hudatlas::HudAtlasRes;
use crate::{paperwin, resbar::HudUi, ui, widgets};
use bevy::{ecs::system::SystemParam, prelude::*, ui::FocusPolicy};

/// eventmodalmessage.inc:12-19, dmscript.global:1179-1180.
/// У сети и сохранений пока нет вызывающих экранов.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
#[allow(dead_code)]
pub enum Tag {
    Disconnect = 102,
    ResolutionApprove = 401,
    ResolutionRevert = 402,
    Save = 501,
    Load = 502,
    Delete = 503,
    MainMenu = 510,
    Surrender = 511,
    MigrateHost = 512,
    Hide = 8002,
    Close = 8003,
}

/// Один корень на показ. В настройках это ребёнок SettingsRoot, в игре
/// самостоятельный GameEnt. Удаление владельца удаляет и диалог.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialog {
    MainMenu,
    Surrender,
    Resolution,
    HotkeyConflict,
    MigrateHost,
}

impl Dialog {
    // eventmenu.inc:56-61,99-105, docreate.inc:378, hotkeysettings.inc:286,315.
    fn buttons(self) -> [Option<Tag>; 2] {
        match self {
            Self::MainMenu => [Some(Tag::MainMenu), Some(Tag::Close)],
            Self::Surrender => [Some(Tag::Surrender), Some(Tag::Close)],
            Self::Resolution => [Some(Tag::ResolutionApprove), Some(Tag::ResolutionRevert)],
            Self::HotkeyConflict => [Some(Tag::Close), None],
            Self::MigrateHost => [Some(Tag::MigrateHost), Some(Tag::Close)],
        }
    }

    fn text(self, atlas: &HudAtlasRes) -> (String, String, [String; 2]) {
        let yes_no = || {
            [
                atlas.misc_text("menu.exittomainmenu.yes", "Да"),
                atlas.misc_text("menu.exittomainmenu.no", "Нет"),
            ]
        };
        match self {
            Self::MainMenu => (
                atlas.misc_text("menu.exittomainmenu.header", "Главное меню"),
                atlas.misc_text(
                    "menu.exittomainmenu",
                    "Покинуть матч и выйти в главное меню?",
                ),
                yes_no(),
            ),
            Self::Surrender => (
                atlas.new_text("menu.btn.surrender", "Сдаться"),
                atlas.new_text(
                    "menu.btn.surrender.approve",
                    "Вы уверены, что хотите сдаться?",
                ),
                yes_no(),
            ),
            Self::Resolution => (
                atlas.gui_text("menu.resolution.header", "Смена разрешения"),
                atlas.gui_text(
                    "menu.resolution.text",
                    "Сохранить новое разрешение? Через 10 секунд вернётся прежнее.",
                ),
                [
                    atlas.gui_text("btn.approve", "Принять"),
                    atlas.gui_text("btn.revert", "Отменить изменения"),
                ],
            ),
            Self::MigrateHost => (
                "Перенос хоста".into(),
                "После переноса партия продолжится с последнего полученного состояния. Если прежний хост ещё работает, завершите старую партию. Он сможет подключиться к новому адресу.".into(),
                ["Продолжить".into(), "Ждать восстановления связи".into()],
            ),
            Self::HotkeyConflict => (
                atlas.new_text("hotkey.error", "Ошибка"),
                atlas.new_text("hotkey.alreadyset", "Эта клавиша уже используется"),
                [atlas.misc_text("btn.closewindow", "Закрыть"), String::new()],
            ),
        }
    }
}

#[derive(SystemParam)]
pub struct Clicks<'w, 's> {
    mouse: Option<Res<'w, ButtonInput<MouseButton>>>,
    pressed: Local<'s, Option<Entity>>,
    held: Local<'s, [bool; 2]>,
    fields: Query<'w, 's, &'static ui::TextField>,
    fired: Option<Res<'w, crate::input::FiredShortcuts>>,
    buttons: Query<'w, 's, (Entity, &'static Interaction, &'static Tag)>,
}

impl Clicks<'_, '_> {
    /// registershortcuts.inc:31-33, FUN_007704c8:440712-440726. spiUp
    /// приходит при распаде сочетания, в том числе при нажатии Shift.
    /// Состояние ведём и до показа диалога, адресата выбираем на отпускании
    /// (onshortcut.inc:144-145,157-184).
    pub fn released_keys(&mut self, keys: &ButtonInput<KeyCode>) -> [bool; 2] {
        if self.fired.as_ref().is_some_and(|f| f.chat_typing()) {
            *self.held = [false; 2];
            return [false; 2];
        }
        let pressed =
            |key| keys.pressed(key) && !self.fired.as_ref().is_some_and(|f| f.chat_consumes(key));
        let plain = ![
            KeyCode::ControlLeft,
            KeyCode::ControlRight,
            KeyCode::ShiftLeft,
            KeyCode::ShiftRight,
            KeyCode::AltLeft,
            KeyCode::AltRight,
        ]
        .into_iter()
        .any(pressed);
        // Обратный порядок регистрации, как у hotkeys::Shortcuts.
        let active = [
            plain
                && [KeyCode::Enter, KeyCode::NumpadEnter]
                    .into_iter()
                    .any(pressed),
            plain && pressed(KeyCode::Escape),
        ];
        let typing = active.contains(&true) && self.fields.iter().any(|field| field.focused);
        std::array::from_fn(|i| {
            let was = self.held[i];
            self.held[i] = active[i] && (was || !typing);
            was && !active[i]
        })
    }

    /// Новое нажатие на маске тоже начинает жест. Иначе после протяжки
    /// с кнопки наружу обратная протяжка могла бы подтвердить ответ.
    pub fn begin(&mut self) {
        if self
            .mouse
            .as_ref()
            .is_some_and(|m| m.just_pressed(MouseButton::Left))
        {
            *self.pressed = None;
        }
    }

    pub fn released_on(&mut self, entity: Entity, state: Interaction) -> bool {
        let Some(mouse) = self.mouse.as_ref() else {
            return false;
        };
        if mouse.just_pressed(MouseButton::Left) && state == Interaction::Pressed {
            *self.pressed = Some(entity);
        }
        if mouse.just_released(MouseButton::Left) && *self.pressed == Some(entity) {
            *self.pressed = None;
            return state != Interaction::None;
        }
        false
    }

    /// eventmodalmessage.inc:21-45, registershortcuts.inc:31-33.
    /// Берём тег именно существующей кнопки. Отпускание вне неё, клик
    /// по маске и Escape при отсутствующей второй кнопке ничего не делают.
    pub fn answer(&mut self, dialog: Dialog, released: [bool; 2]) -> Option<Tag> {
        self.begin();
        let tags = dialog.buttons();
        if let Some(index) = released.iter().position(|&up| up) {
            return tags[index];
        }
        let (entity, &state, &tag) = self
            .buttons
            .iter()
            .find(|(_, it, _)| **it != Interaction::None)?;
        (self.released_on(entity, state) && tags.contains(&Some(tag))).then_some(tag)
    }
}

// showmodalmessage.inc:18-29,38-55,64-82. У текста два шага отступа,
// у заголовка и каждой кнопки четыре, снизу семь, по бокам восемь.
const MARGIN: f32 = 6.0;
const WRAP: f32 = 300.0;

pub fn build(
    mut commands: Commands,
    dialogs: Query<(Entity, &Dialog), Added<Dialog>>,
    fonts: Res<BitFonts>,
    fallback: Res<ui::UiFont>,
    mut atlas: ResMut<HudAtlasRes>,
    mut images: ResMut<Assets<Image>>,
) {
    for (root, dialog) in &dialogs {
        let (header, message, labels) = dialog.text(&atlas);
        let body = fonts.wrap("serif13", &message, WRAP);
        let paper = atlas.has("paper.background");
        let native = fonts.is_ready();
        commands
            .entity(root)
            .insert((
                HudUi,
                FocusPolicy::Block,
                GlobalZIndex(1000), // выше настроек с их списками и итога
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                BackgroundColor(Color::srgba(0., 0., 0., 0.65)),
            ))
            .with_children(|mask| {
                mask.spawn((
                    WindowBody,
                    Node {
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        width: Val::Px(WRAP.max(fonts.text_width("serif13", &body)) + 16. * MARGIN),
                        min_height: Val::Px(140.),
                        padding: UiRect::new(
                            Val::Px(8. * MARGIN),
                            Val::Px(8. * MARGIN),
                            Val::ZERO,
                            Val::Px(7. * MARGIN),
                        ),
                        flex_shrink: 0.,
                        ..default()
                    },
                    BackgroundColor(if paper {
                        Color::NONE
                    } else {
                        Color::srgb_u8(230, 206, 178)
                    }),
                ))
                .with_children(|panel| {
                    if paper {
                        panel.spawn((paperwin::PaperFrame::new(), paperwin::frame_node()));
                    }
                    let ink = Color::srgb_u8(48, 32, 32);
                    for (font, text, gap) in [("serif21", &header, 4.), ("serif13", &body, 2.)] {
                        if text.is_empty() {
                            continue;
                        }
                        let mut node = Node {
                            margin: UiRect::top(Val::Px(gap * MARGIN)),
                            ..default()
                        };
                        if native {
                            let (w, h) = fonts.measure(font, text);
                            node.width = Val::Px(w);
                            // _gui_GetBottomPos (gui.script:71-76) берёт высоту
                            // самого блока без VSpace последней строки. В обоих
                            // шрифтах VSpace=1 (1251/reffontserif.lib:10007,33352).
                            // На menu.modal эталонные сдвиги при полном шаге:
                            // текст +1, обе кнопки +2 по Y.
                            node.height =
                                Val::Px(h - fonts.line_step(font) + fonts.char_height(font));
                            let mut label = BitText::new(font, text, ink);
                            if font == "serif21" {
                                label.shadow = Some(Vec2::new(1., 2.));
                                label.shadow_color = Color::srgba_u8(255, 238, 223, 168);
                            }
                            panel.spawn((label, node));
                        } else {
                            panel.spawn((
                                node,
                                Text::new(text),
                                ui::font(&fallback, if font == "serif21" { 24. } else { 16. }),
                                TextColor(ink),
                            ));
                        }
                    }
                    for (tag, text) in dialog.buttons().into_iter().zip(labels) {
                        let Some(tag) = tag else {
                            continue;
                        };
                        panel
                            .spawn(Node {
                                margin: UiRect::top(Val::Px(4. * MARGIN)),
                                ..default()
                            })
                            .with_children(|p| {
                                if native && atlas.has("btn.medium.normal") {
                                    widgets::spawn_button(
                                        p,
                                        &mut atlas,
                                        &mut images,
                                        &fonts,
                                        "btn.medium",
                                        &widgets::ButtonLabel::new(&text).with_font("serif15"),
                                        tag,
                                    );
                                } else {
                                    ui::spawn_button(p, ui::font(&fallback, 17.), &text, 205., tag);
                                }
                            });
                    }
                });
            });
    }
}

#[derive(Component)]
pub struct WindowBody;

pub fn scale(windows: Query<&Window>, mut bodies: Query<&mut UiTransform, With<WindowBody>>) {
    let Some(window) = windows.iter().next() else {
        return;
    };
    let height = window.height();
    let scale = Vec2::splat(widgets::dpi_scale(height));
    // showmodalmessage.inc:84: ViewerHeight div 2 до центрирования.
    let half = height * 0.5;
    // Flex уже округлил центр к пикселю. Дробный перенос повторно
    // фильтровал бы все глифы и узор бумаги при нечётной высоте.
    let offset = Val::Px(half.floor() - half.round());
    for mut body in &mut bodies {
        if body.scale != scale || body.translation.y != offset {
            body.scale = scale;
            body.translation.y = offset;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{input, pause, settings, unitpanel, AppState};

    fn menu() -> App {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<input::FiredShortcuts>()
            .init_resource::<settings::SettingsStore>()
            .init_resource::<settings::SettingsScreen>()
            .init_resource::<unitpanel::PanelRes>()
            .init_resource::<input::OrderModes>()
            .insert_resource(pause::PauseRes { open: true })
            .init_resource::<pause::trade::Dialog>()
            .init_resource::<NextState<AppState>>()
            .init_resource::<HudAtlasRes>()
            .init_resource::<BitFonts>()
            .init_resource::<Assets<Image>>()
            .insert_resource(ui::UiFont(default()))
            .add_message::<AppExit>()
            .add_systems(PreUpdate, input::shortcuts)
            .add_systems(Update, (pause::toggle, pause::buttons, build).chain());
        app
    }

    fn current(app: &mut App) -> Option<Dialog> {
        let world = app.world_mut();
        world.query::<&Dialog>().single(world).ok().copied()
    }

    fn click(app: &mut App, button: Entity, release: Interaction) {
        let world = app.world_mut();
        let mut mouse = world.resource_mut::<ButtonInput<MouseButton>>();
        mouse.clear();
        mouse.press(MouseButton::Left);
        world.entity_mut(button).insert(Interaction::Pressed);
        app.update();
        assert!(app.world().resource::<pause::PauseRes>().open);
        let world = app.world_mut();
        let mut mouse = world.resource_mut::<ButtonInput<MouseButton>>();
        mouse.clear();
        mouse.release(MouseButton::Left);
        world.entity_mut(button).insert(release);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .clear();
    }

    fn key(app: &mut App, code: KeyCode) {
        let before = current(app);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(code);
        app.update();
        assert_eq!(current(app), before);
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.clear();
        keys.release(code);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();
    }

    #[test]
    fn modal_routes_release_once_and_keeps_the_menu_after_cancel() {
        let mut app = menu();
        let leave = app.world_mut().spawn(pause::PauseButton::Leave).id();
        click(&mut app, leave, Interaction::None);
        assert_eq!(current(&mut app), None);
        click(&mut app, leave, Interaction::Hovered);
        assert_eq!(current(&mut app), Some(Dialog::MainMenu));
        key(&mut app, KeyCode::F10);
        assert_eq!(current(&mut app), Some(Dialog::MainMenu));
        key(&mut app, KeyCode::Escape);
        assert_eq!(current(&mut app), None);
        assert!(app.world().resource::<pause::PauseRes>().open);
        assert!(matches!(
            app.world().resource::<NextState<AppState>>(),
            NextState::Unchanged
        ));
        click(&mut app, leave, Interaction::Hovered);
        key(&mut app, KeyCode::Enter);
        assert_eq!(current(&mut app), None);
        assert!(!app.world().resource::<pause::PauseRes>().open);
        assert!(matches!(
            app.world().resource::<NextState<AppState>>(),
            NextState::Pending(AppState::Menu)
        ));
    }

    #[test]
    fn modal_shift_releases_escape_or_enter_once_without_reaching_the_menu() {
        for (code, approve) in [(KeyCode::Escape, false), (KeyCode::Enter, true)] {
            let mut app = menu();
            let leave = app.world_mut().spawn(pause::PauseButton::Leave).id();
            click(&mut app, leave, Interaction::Hovered);
            let update = |app: &mut App, key, down| {
                let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                keys.clear();
                if down {
                    keys.press(key);
                } else {
                    keys.release(key);
                }
                app.update();
            };
            update(&mut app, code, true);
            assert_eq!(current(&mut app), Some(Dialog::MainMenu));
            update(&mut app, KeyCode::ShiftLeft, true);
            assert_eq!(current(&mut app), None);
            assert_eq!(app.world().resource::<pause::PauseRes>().open, !approve);
            assert_eq!(
                matches!(
                    app.world().resource::<NextState<AppState>>(),
                    NextState::Pending(AppState::Menu)
                ),
                approve
            );

            // Следующий диалог обнаружит повторный ответ при отпускании.
            app.world_mut().resource_mut::<pause::PauseRes>().open = true;
            click(&mut app, leave, Interaction::Hovered);
            update(&mut app, code, false);
            update(&mut app, KeyCode::ShiftLeft, false);
            assert_eq!(current(&mut app), Some(Dialog::MainMenu));
            assert!(app.world().resource::<pause::PauseRes>().open);
        }
    }

    #[test]
    fn modal_drag_off_and_underlying_buttons_do_not_confirm() {
        let mut app = menu();
        let surrender = app.world_mut().spawn(pause::PauseButton::Surrender).id();
        click(&mut app, surrender, Interaction::Hovered);
        let world = app.world_mut();
        let buttons: Vec<_> = world
            .query::<(Entity, &Tag)>()
            .iter(world)
            .map(|(e, t)| (e, *t))
            .collect();
        assert_eq!(buttons.len(), 2);
        let button = |tag| buttons.iter().find(|(_, t)| *t == tag).unwrap().0;
        click(&mut app, button(Tag::Surrender), Interaction::None);
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .clear();
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .release(MouseButton::Left);
        app.world_mut()
            .entity_mut(button(Tag::Surrender))
            .insert(Interaction::Hovered);
        app.update();
        assert_eq!(current(&mut app), Some(Dialog::Surrender));
        app.world_mut()
            .entity_mut(button(Tag::Surrender))
            .insert(Interaction::None);
        let resume = app.world_mut().spawn(pause::PauseButton::Resume).id();
        click(&mut app, resume, Interaction::Hovered);
        assert_eq!(current(&mut app), Some(Dialog::Surrender));
        click(&mut app, button(Tag::Close), Interaction::Hovered);
        assert_eq!(current(&mut app), None);
        assert!(app.world().resource::<pause::PauseRes>().open);
    }

    #[test]
    fn modal_conflict_has_no_escape_button() {
        let mut app = App::new();
        let store = settings::SettingsStore::default();
        let mut screen = settings::SettingsScreen::default();
        screen.enter(&store, false);
        screen.hotkey_conflict = true;
        app.insert_resource(store)
            .insert_resource(screen)
            .init_resource::<ButtonInput<KeyCode>>()
            .add_systems(Update, settings::keys);
        key(&mut app, KeyCode::Escape);
        assert!(
            app.world()
                .resource::<settings::SettingsScreen>()
                .hotkey_conflict
        );
        key(&mut app, KeyCode::Enter);
        let screen = app.world().resource::<settings::SettingsScreen>();
        assert!(!screen.hotkey_conflict && screen.open);
    }
}
