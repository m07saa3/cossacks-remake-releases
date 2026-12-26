//! Статистика матча. ShowEndGameStatistics заново читает мир только при
//! открытии, смене страницы и выборе игрока (eventendgamestatistics.inc:20–62).
mod chart;
mod tables;
#[cfg(test)]
pub(crate) mod tests;

use crate::{
    bitfont::BitFonts,
    game::{Game, NetRes},
    hostctl::HostGuard,
    hudatlas::HudAtlasRes,
    resbar::HudUi,
    stats_flow::{StatsAction, StatsFlow},
    ui::{self, UiFont},
    widgets, GameEnt,
};
use bevy::{ecs::system::SystemParam, prelude::*, ui::FocusPolicy};
use std::{collections::BTreeMap, sync::OnceLock};

const W: f32 = 1238.;
const H: f32 = 750.;
const TEXT: Color = widgets::BTN_LABEL_COLOR;
const FONT: &str = "serif12";

// В World классы и улучшения индексируются не по порядку в gCountry.
// Возвращаем порядок прототипов один раз, без построения 24 наций на клик.
#[derive(Default)]
struct Catalogue {
    units: BTreeMap<String, Vec<(u8, usize)>>,
    upgrades: Vec<BTreeMap<String, usize>>,
}

fn catalogue() -> &'static Catalogue {
    static INDEX: OnceLock<Catalogue> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut index = Catalogue::default();
        for nation in data::nation::all() {
            for (id, member) in nation.members.into_iter().enumerate().skip(1) {
                index
                    .units
                    .entry(member.sid)
                    .or_default()
                    .push((nation.cid, id));
            }
            index.upgrades.push(
                nation
                    .upgrades
                    .into_iter()
                    .enumerate()
                    .map(|(id, up)| (up.id, id))
                    .collect(),
            );
        }
        index
    })
}

#[derive(Component, Clone, Copy, PartialEq)]
pub(crate) struct Screen {
    page: u8,
    player: usize,
    scale: f32,
    // Гость мог открыть страницу до последнего тика хоста.
    host_closed: bool,
}

fn fit_scale(width: f32, height: f32) -> f32 {
    // Выступает плашка заголовка, остальная часть MAIN_WINDOW_BORDER —
    // тень. Равные поля сохраняют центр, масштаб общий с областями ввода.
    let border = 2. * widgets::MAIN_WINDOW_HEADER_DY.abs();
    widgets::dpi_scale(height)
        .min(width / (W + border))
        .min(height / (H + border))
}

#[derive(SystemParam)]
pub(crate) struct Screens<'w, 's> {
    windows: Query<'w, 's, &'static Window>,
    roots: Query<'w, 's, (Entity, &'static Screen)>,
    icons: chart::Hover<'w, 's>,
    rows: tables::Hover<'w, 's>,
}

impl Screens<'_, '_> {
    fn refresh(
        &mut self,
        commands: &mut Commands,
        flow: &StatsFlow,
        host_closed: bool,
    ) -> Option<Screen> {
        if !flow.open || flow.save_open {
            for (id, _) in &self.roots {
                commands.entity(id).despawn();
            }
            return None;
        }
        let state = Screen {
            page: flow.page,
            player: flow.player,
            host_closed,
            scale: self
                .windows
                .single()
                .map_or(1., |w| fit_scale(w.width(), w.height())),
        };
        for (id, old) in &self.roots {
            if *old == state {
                if state.page == 2 {
                    self.rows.update();
                } else {
                    self.icons.update();
                }
                return None;
            }
            commands.entity(id).despawn();
        }
        Some(state)
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw(
    mut commands: Commands,
    flow: Res<StatsFlow>,
    game: Res<Game>,
    net: Res<NetRes>,
    host: Option<Res<HostGuard>>,
    mut atlas: ResMut<HudAtlasRes>,
    mut images: ResMut<Assets<Image>>,
    fonts: Res<BitFonts>,
    fallback: Res<UiFont>,
    mut screens: Screens,
) {
    let Some(state) = screens.refresh(&mut commands, &flow, game.host_closed) else {
        return;
    };
    let Some(world) = net.world() else { return };
    View {
        world,
        game: &game,
        local_name: &net.name,
        atlas: &mut atlas,
        images: &mut images,
        fonts: &fonts,
        fallback: &fallback,
    }
    .build(
        &mut commands,
        state,
        host.is_some_and(|h| h.0.restart_args().is_some()),
        !net.is_replay(),
    );
}

struct View<'a> {
    world: &'a sim::World,
    game: &'a Game,
    local_name: &'a str,
    atlas: &'a mut HudAtlasRes,
    images: &'a mut Assets<Image>,
    fonts: &'a BitFonts,
    fallback: &'a UiFont,
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: px(x),
        top: px(y),
        width: px(w),
        height: px(h),
        ..default()
    }
}

fn visible(world: &sim::World) -> Vec<u8> {
    (0..sim::MAX_PLAYERS as u8)
        .filter(|&side| {
            let p = world.player(side);
            p.in_game() || (p.present() && p.victory() != sim::Victory::None)
        })
        .collect()
}

impl View<'_> {
    fn build(&mut self, commands: &mut Commands, state: Screen, restart: bool, save: bool) {
        let mask = commands
            .spawn((
                state,
                GameEnt,
                HudUi,
                FocusPolicy::Block,
                GlobalZIndex(110),
                Node {
                    position_type: PositionType::Absolute,
                    width: percent(100),
                    height: percent(100),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BackgroundColor(Color::srgba(0., 0., 0., 0.65)),
            ))
            .id();
        let root = commands
            .spawn((
                ChildOf(mask),
                Node {
                    width: px(W),
                    height: px(H),
                    flex_shrink: 0.,
                    ..default()
                },
                UiTransform::from_scale(Vec2::splat(state.scale)),
                BackgroundColor(if self.atlas.is_ready() {
                    Color::NONE
                } else {
                    ui::BTN_BG
                }),
            ))
            .id();
        let head = widgets::spawn_frame(commands, root, self.atlas, self.images, (0., 0.), (W, H));
        let players = visible(self.world);
        commands.entity(root).with_children(|p| {
            if let Some((x, y, w, h)) = head {
                self.text(
                    p,
                    rect(x + 9., y + 3., w, h),
                    self.label("header", "Статистика"),
                    widgets::TITLE_FONT,
                    widgets::TITLE_COLOR,
                    JustifyContent::Center,
                );
            }
            if state.page == 2 {
                self.tables(p, &players, state.player);
            } else {
                self.chart(p, &players, state.page == 1);
            }
            self.controls(p, state.page, restart, save);
        });
    }

    fn label(&self, key: &str, default: &str) -> String {
        self.atlas
            .misc_text(&format!("endgamestatistics.{key}"), default)
    }

    fn name(&self, side: u8) -> String {
        if let Some(name) = self.game.player_name(side) {
            return name.to_owned();
        }
        let player = self.world.player(side);
        if self.game.play_side() == Some(side) && !self.local_name.is_empty() {
            return self.local_name.to_owned();
        }
        let unknown = self.atlas.new_text("mods.unknown", "Неизвестно");
        if player.is_bot() {
            self.atlas
                .gui_text(&format!("difficulty.{}", player.difficulty() + 1), &unknown)
        } else {
            unknown
        }
    }

    fn text(
        &self,
        p: &mut ChildSpawnerCommands,
        mut node: Node,
        s: String,
        font: &str,
        color: Color,
        align: JustifyContent,
    ) -> Entity {
        node.justify_content = align;
        node.align_items = AlignItems::Center;
        let parent = ChildOf(p.spawn(node).id());
        let mut commands = p.commands();
        if self.fonts.is_ready() {
            commands
                .spawn((parent, widgets::bit_label(self.fonts, font, &s, color)))
                .id()
        } else {
            commands
                .spawn((
                    parent,
                    Text::new(s),
                    ui::font(self.fallback, 16.),
                    TextColor(color),
                ))
                .id()
        }
    }

    fn key_color(&mut self, side: u8) -> ImageNode {
        let color = self.game.color_of(side);
        let key = format!("icons.keycolor.{}", u16::from(color) + 1);
        self.atlas.image(&key, self.images).map_or_else(
            || {
                let (r, g, b) = crate::minimap::palette_color(color);
                ImageNode::solid_color(Color::srgb_u8(r, g, b))
            },
            |image| ImageNode {
                // Auto оставляет от длинной горизонтали один квадрат в центре.
                image_mode: bevy::ui::widget::NodeImageMode::Stretch,
                ..ImageNode::new(image)
            },
        )
    }

    // showendgamestatistics.inc:586–625. У стрелок blank, без звука.
    fn controls(&mut self, p: &mut ChildSpawnerCommands, page: u8, restart: bool, save: bool) {
        use StatsAction::*;
        for (mat, prev, action) in [
            (
                "icons.control.hideobjectives",
                true,
                (page > 0).then_some(Prev),
            ),
            (
                "icons.control.showobjectives",
                false,
                (page < 2).then_some(Next),
            ),
        ] {
            let (w, h) = self.atlas.size_or(mat, (36., 36.));
            let x = if prev { 136. } else { W - 136. - w };
            let mut button = p.spawn(rect(x, H - 43. - h, w, h));
            let alpha = if action.is_some() { 1. } else { 0.35 };
            if let Some(image) = self.atlas.image(mat, self.images) {
                button.insert(ImageNode {
                    color: Color::WHITE.with_alpha(alpha),
                    ..ImageNode::new(image)
                });
            } else {
                button.with_children(|t| {
                    self.text(
                        t,
                        rect(0., 0., w, h),
                        if prev { "<" } else { ">" }.into(),
                        FONT,
                        TEXT.with_alpha(alpha),
                        JustifyContent::Center,
                    );
                });
            }
            if let Some(a) = action {
                button.insert((Button, a));
            }
        }
        for (dx, small, key, label, action) in [
            (-306., false, "backtogame", "Вернуться в игру", Some(Resume)),
            (
                -93.,
                true,
                "replay",
                "Переиграть игру",
                restart.then_some(Restart),
            ),
            (
                94.,
                true,
                "savereplay",
                "Записать повтор",
                save.then_some(SaveReplay),
            ),
            (306., false, "exittomenu", "Выйти в меню", Some(Exit)),
        ] {
            let skin = if small { "btn.small" } else { "btn.medium" };
            let (w, h) = self.atlas.size_or(
                &format!("{skin}.normal"),
                if small { (185., 40.) } else { (238., 45.) },
            );
            let y = H - h - if small { 46. } else { 43. };
            let mut button = p.spawn(rect(W / 2. + dx - w / 2., y, w, h));
            let state = if action.is_some() {
                ".normal"
            } else {
                ".disabled"
            };
            if let Some(img) = self.atlas.button_image(skin, state, self.images) {
                button.insert(ImageNode::new(img));
            } else {
                button.insert(BackgroundColor(ui::BTN_BG));
            }
            if let Some(a) = action {
                button
                    .insert((Button, widgets::WidgetButton::new(skin), ui::UiButton, a))
                    .remove::<BackgroundColor>();
            }
            let color = if action.is_some() {
                TEXT
            } else {
                TEXT.with_alpha(0.45)
            };
            button.with_children(|t| {
                self.text(
                    t,
                    rect(0., 0., w, h),
                    self.label(key, label),
                    "serif13",
                    color,
                    JustifyContent::Center,
                );
            });
        }
    }
}
