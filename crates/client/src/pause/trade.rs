//! Передача союзнику. После Escape форма остаётся над идущей партией.
//! Остаток и зачисление определит хост на тике исполнения (ADR-0009).

use super::{Game, GameEnt, HudAtlasRes, HudUi, NetRes, UiFont, MENU_Z, TRADE_LABEL};
use crate::{lobby::LobbyState, ui};
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use client::logic::playercolor;
use sim::economy::{RES_COAL, RES_FOOD, RES_GOLD, RES_IRON, RES_STONE, RES_WOOD};
use sim::Command;

#[cfg(test)]
mod tests;

// Две колонки, индексы ядра отличаются от порядка кнопок
// (showtraderesources.inc:109–135, economy.rs:71–76).
const RESOURCES: [[(u8, &str); 2]; 3] = [
    [(RES_FOOD, "Еда"), (RES_IRON, "Железо")],
    [(RES_WOOD, "Дерево"), (RES_COAL, "Уголь")],
    [(RES_STONE, "Камень"), (RES_GOLD, "Золото")],
];

#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Action {
    Recipients,
    Select(u8),
    Resource(u8),
    Adjust(i64),
    Clear,
    Accept,
    Exit,
}

#[derive(Default, Resource, Clone, Copy, PartialEq, Eq)]
pub struct Dialog {
    pub(super) open: bool,
    sender: Option<u8>,
    expanded: bool,
    to: Option<u8>,
    resource: u8,
    amount: i64,
    allies: u16,
    root: Option<Entity>,
}

// Bevy проверяет вложенный run_if даже в меню, до game_enter.
// Разрешаем ввод только при наличии закрытой формы.
pub(crate) fn closed(dialog: Option<Res<Dialog>>) -> bool {
    dialog.is_some_and(|d| !d.is_open())
}

// Список хранит номера сторон, а не порядковые номера строк. Учитываются
// и боты. У игрока без команды ядро уже исключает остальных через is_enemy.
// Фильтр и порядок слотов — showtraderesources.inc:220–253.
fn allies(w: &sim::World, from: u8) -> u16 {
    let mut mask = 0;
    if w.stage() == sim::MatchStage::Running
        && (from as usize) < sim::MAX_PLAYERS
        && w.player(from).present()
        && w.ally_trade_allowed(from)
    {
        for to in 0..sim::MAX_PLAYERS as u8 {
            if to != from && w.player(to).present() && !w.is_enemy(from, to) {
                mask |= 1 << to;
            }
        }
    }
    mask
}

impl Dialog {
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    #[cfg(test)]
    pub(crate) fn set_open_for_test(&mut self, open: bool) {
        self.open = open;
    }

    fn allows(&self, to: u8) -> bool {
        (to as usize) < sim::MAX_PLAYERS && self.allies & (1 << to) != 0
    }

    fn refresh(&mut self, mask: u16) {
        self.allies = mask;
        if mask == 0 {
            self.open = false;
        } else if self.to.is_some_and(|to| !self.allows(to)) {
            // Нельзя перенаправить уже начатую передачу другому игроку.
            self.to = None;
        } else if self.root.is_none() && self.to.is_none() {
            // Первая строка списка в showtraderesources.inc:251–252.
            self.to = Some(mask.trailing_zeros() as u8);
        }
    }

    // eventtraderesources.inc:31–94. Сумма общая для всех шести ресурсов.
    fn press(&mut self, action: Action, shift: bool, from: u8) -> Option<Command> {
        if !self.open {
            return None;
        }
        match action {
            Action::Recipients => self.expanded = !self.expanded,
            Action::Select(to) => {
                if self.allows(to) {
                    self.to = Some(to);
                    self.expanded = false;
                }
            }
            Action::Resource(res) => self.resource = res,
            Action::Adjust(step) => {
                let delta = if shift { step * 100 } else { step };
                self.amount = self.amount.saturating_add(delta).max(0);
            }
            Action::Clear => self.amount = 0,
            Action::Exit => self.open = false,
            Action::Accept => {
                let to = self.to.filter(|&to| self.allows(to))?;
                return Some(Command::TransferResources {
                    from,
                    to,
                    res: self.resource,
                    amount: self.amount,
                });
            }
        }
        None
    }

    fn close(&mut self, commands: &mut Commands) {
        self.open = false;
        self.sender = None;
        self.expanded = false;
        if let Some(root) = self.root.take() {
            commands.entity(root).despawn();
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn update(
    mut commands: Commands,
    mut dialog: ResMut<Dialog>,
    net: Res<NetRes>,
    game: Res<Game>,
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Query<(&Action, &Interaction), Changed<Interaction>>,
    font: Res<UiFont>,
    lobby: Res<LobbyState>,
    atlas: Res<HudAtlasRes>,
) {
    if !dialog.open {
        return;
    }
    // N-R2-c, кадры esc/postesc. Закрытие меню снимает паузу, но не
    // разрешение на передачу. При смене стороны черновик не отправляем.
    let Some((from, world)) = game.play_side().zip(net.world()).filter(|(from, _)| {
        game.victory == sim::Victory::None
            && net.state() == net::ClientState::Live
            && net.side() == Some(*from)
            && dialog.sender.is_none_or(|sender| sender == *from)
    }) else {
        dialog.close(&mut commands);
        return;
    };

    let before = *dialog;
    dialog.sender = Some(from);
    dialog.refresh(allies(world, from));
    for (&action, interaction) in &buttons {
        if *interaction == Interaction::Pressed {
            let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
            if let Some(command) = dialog.press(action, shift, from) {
                net.send_commands(vec![command]);
            }
        }
    }
    if !dialog.open {
        dialog.close(&mut commands);
    } else if dialog.root.is_none() || before != *dialog {
        if let Some(old) = dialog.root.take() {
            commands.entity(old).despawn();
        }
        let view = View {
            font: &font,
            game: &game,
            world,
            lobby: &lobby,
            atlas: &atlas,
        };
        dialog.root = Some(view.draw(&mut commands, &dialog));
    }
}

struct View<'a> {
    font: &'a UiFont,
    game: &'a Game,
    world: &'a sim::World,
    lobby: &'a LobbyState,
    atlas: &'a HudAtlasRes,
}

fn row(parent: &mut ChildSpawnerCommands, children: impl FnOnce(&mut ChildSpawnerCommands)) {
    parent
        .spawn(Node {
            column_gap: px(8),
            ..default()
        })
        .with_children(children);
}

const W: f32 = 376.;
const HALF: f32 = (W - 8.) / 2.;

impl View<'_> {
    // Строка слота и подпись бота — showtraderesources.inc:220–253.
    fn recipient(&self, side: u8) -> String {
        let player = self.world.player(side);
        let name = if player.is_bot() {
            let level = i16::from(player.difficulty()) + 1;
            let unknown = self.atlas.new_text("mods.unknown", "Неизвестный");
            let name = self
                .atlas
                .gui_text(&format!("difficulty.{level}"), &unknown);
            format!("Бот · {}", if name.is_empty() { unknown } else { name })
        } else {
            self.lobby
                .slots
                .get(side as usize)
                .filter(|s| s.exists && !s.ai && !s.name.is_empty())
                .map_or("Игрок", |s| s.name.as_str())
                .to_owned()
        };
        format!("№{}   {name}", side + 1)
    }

    fn button(
        &self,
        p: &mut ChildSpawnerCommands,
        action: Action,
        label: &str,
        width: f32,
        d: &Dialog,
    ) {
        let side = match action {
            Action::Recipients => d.to,
            Action::Select(side) => Some(side),
            _ => None,
        };
        let selected = action == Action::Resource(d.resource)
            || d.to.is_some_and(|to| action == Action::Select(to));
        let enabled = action != Action::Accept || d.to.is_some();
        let text_color = if !enabled {
            ui::TEXT_DIM
        } else if selected || action == Action::Accept {
            ui::TEXT_ACCENT
        } else {
            ui::TEXT_MAIN
        };
        let mut b = p.spawn((
            Button,
            ui::UiButton,
            action,
            Node {
                width: px(width),
                height: px(34),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                column_gap: px(8),
                overflow: Overflow::clip(),
                border: UiRect::all(px(1)),
                ..default()
            },
            BorderColor::all(if selected {
                ui::TEXT_ACCENT
            } else {
                Color::NONE
            }),
            BackgroundColor(if enabled {
                ui::BTN_BG
            } else {
                ui::BTN_BG_DISABLED
            }),
        ));
        if !enabled {
            b.insert(ui::UiDisabled);
        }
        b.with_children(|p| {
            if let Some(side) = side {
                let [r, g, b] = playercolor::key_color(self.game.color_of(side))
                    .map(|v| (v * playercolor::LOBBY_FLAG_KOEF).min(1.0));
                p.spawn((
                    Node {
                        width: px(13),
                        height: px(13),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(r, g, b)),
                ));
            }
            p.spawn((
                Text::new(label),
                ui::font(self.font, 16.),
                TextColor(text_color),
            ));
        });
    }

    fn draw(&self, commands: &mut Commands, d: &Dialog) -> Entity {
        commands
            .spawn((
                GameEnt,
                HudUi,
                FocusPolicy::Block,
                GlobalZIndex(MENU_Z + 1),
                Node {
                    position_type: PositionType::Absolute,
                    width: percent(100),
                    height: percent(100),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BackgroundColor(Color::srgba(0., 0., 0., 0.52)),
            ))
            .with_children(|p| {
                p.spawn((
                    Node {
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        row_gap: px(7),
                        padding: UiRect::all(px(18)),
                        border: UiRect::all(px(1)),
                        ..default()
                    },
                    BorderColor::all(Color::srgb(0.65, 0.57, 0.36)),
                    BackgroundColor(Color::srgb(0.075, 0.09, 0.065)),
                ))
                .with_children(|p| {
                    p.spawn((
                        Text::new(TRADE_LABEL),
                        ui::font(self.font, 23.),
                        TextColor(ui::TEXT_MAIN),
                    ));
                    let selected =
                        d.to.map(|side| self.recipient(side))
                            .unwrap_or_else(|| "Выберите союзника".into());
                    let arrow = if d.expanded { "–" } else { "+" };
                    self.button(
                        p,
                        Action::Recipients,
                        &format!("{selected}    {arrow}"),
                        W,
                        d,
                    );
                    if d.expanded {
                        for side in 0..sim::MAX_PLAYERS as u8 {
                            if d.allows(side) {
                                self.button(p, Action::Select(side), &self.recipient(side), W, d);
                            }
                        }
                    } else {
                        for pair in RESOURCES {
                            row(p, |p| {
                                for (res, label) in pair {
                                    self.button(p, Action::Resource(res), label, HALF, d);
                                }
                            });
                        }
                        p.spawn((
                            Text::new(d.amount.to_string()),
                            ui::font(self.font, 24.),
                            // Цвет суммы — showtraderesources.inc:104–107.
                            TextColor(Color::srgb_u8(255, 225, 185)),
                        ));
                        for sign in [1, -1] {
                            row(p, |p| {
                                // Шаги — showtraderesources.inc:170, Shift и нижняя
                                // граница — eventtraderesources.inc:61–69.
                                for amount in [10, 100, 1000, 10000] {
                                    let step = sign * amount;
                                    self.button(
                                        p,
                                        Action::Adjust(step),
                                        &format!("{step:+}"),
                                        (W - 24.) / 4.,
                                        d,
                                    );
                                }
                            });
                        }
                        p.spawn((
                            Text::new("Shift ×100"),
                            ui::font(self.font, 14.),
                            TextColor(ui::TEXT_DIM),
                        ));
                        row(p, |p| {
                            self.button(p, Action::Clear, "Сбросить", HALF, d);
                            self.button(p, Action::Accept, "Передать", HALF, d);
                        });
                    }
                    self.button(p, Action::Exit, "Закрыть", W, d);
                });
            })
            .id()
    }
}
