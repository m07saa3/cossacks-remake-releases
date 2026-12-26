//! Результат партии. Маска перехватывает ввод, пока видна. Поверх неё
//! остаются доступными ранее открытые меню матча и диалог подтверждения.
//! Итог выставляет hud::outcome_pause после game::pump, а фактическую
//! паузу только для Solo включает pause::sim_pause.

use crate::bitfont::{BitFonts, BitText};
use crate::game::Game;
use crate::hostctl::{HostGuard, HostMode};
use crate::hudatlas::HudAtlasRes;
use crate::resbar::HudUi;
use crate::ui::{self, UiFont, UiSerif};
use crate::widgets;
use crate::GameEnt;
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use client::logic::endgame as eg;

// showendgame.inc:51-55. Кегль 23.7 используется только без растровых шрифтов.
const FONT: &str = "serif21";
const ENDGAME_Z: i32 = 90;

/// Заливка на случай, когда копии игры нет и рама пустая.
const PAPER_FILL: Color = Color::srgb(0.78, 0.71, 0.55);

#[derive(Component)]
pub struct EndgameRoot;
#[derive(Component)]
pub struct EndgameText(Option<(eg::EndText, f32)>);
/// Крестик окна: шлёт тот же тег, что Escape (`showendgame.inc:73`).
#[derive(Component)]
pub struct EndgameClose;

/// Окно строится один раз на партию и живёт скрытым.
pub fn setup(
    mut commands: Commands,
    mut atlas: ResMut<HudAtlasRes>,
    mut images: ResMut<Assets<Image>>,
    ui_font: Res<UiFont>,
) {
    let paper_ready = atlas.has("paper.background");
    let close = atlas.button_image("btn.close", ".normal", &mut images);
    let (cw, ch) = atlas.size_or("btn.close.normal", (54.0, 28.0));
    commands
        .spawn((
            EndgameRoot,
            GameEnt,
            // Маска у оригинала — активный элемент (`_gui_CreateImageActive`,
            // `:43`), то есть ловит мышь и гасит мир: у нас это `HudUi` плюс
            // `FocusPolicy::Block`, как у меню матча.
            HudUi,
            FocusPolicy::Block,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, eg::MASK_ALPHA)),
            Visibility::Hidden,
            GlobalZIndex(ENDGAME_Z),
        ))
        .with_children(|p| {
            // Окно: `max(tw, 200) + 96` по ширине и `max(th, 140)` по высоте
            // (`:71`). Горизонтальные поля по 48 дают ровно `+96`, а флекс
            // растит окно под длинный текст — как считает оригинал по метрике.
            p.spawn((
                Node {
                    flex_shrink: 0.,
                    min_width: Val::Px(eg::MIN_WIDTH + eg::MARGIN * 8.0 * 2.0),
                    min_height: Val::Px(eg::MIN_HEIGHT),
                    padding: UiRect::horizontal(Val::Px(eg::MARGIN * 8.0)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                // Заливка — ТОЛЬКО когда бумаги нет (нет копии игры): рама
                // рисует себя сама, а сплошной цвет под ней вылезал бы в
                // прозрачных углах.
                EndgameText(None),
                BackgroundColor(if paper_ready { Color::NONE } else { PAPER_FILL }),
            ))
            .with_children(|w| {
                // Рама — первым ребёнком, под текстом и крестиком; собирает её
                // [`crate::paperwin::sync`] по измеренному размеру окна.
                w.spawn((
                    crate::paperwin::PaperFrame::new(),
                    crate::paperwin::frame_node(),
                ));
                // Крестик `btn.close` (`:73`) шлёт тег `btnEscape`, то есть
                // делает ровно то же, что клавиша ([`keys`]).
                let mut cross = w.spawn((
                    EndgameClose,
                    Button,
                    Node {
                        position_type: PositionType::Absolute,
                        right: Val::Px(-eg::CLOSE_OFFSET.0),
                        top: Val::Px(eg::CLOSE_OFFSET.1),
                        width: Val::Px(cw),
                        height: Val::Px(ch),
                        ..default()
                    },
                ));
                if let Some(close) = close {
                    cross
                        .insert((
                            ui::UiButton,
                            widgets::WidgetButton::new("btn.close"),
                            ImageNode::new(close),
                        ))
                        .remove::<BackgroundColor>();
                } else {
                    cross.insert(ui::UiButton).with_child((
                        Text::new("×"),
                        ui::font(&ui_font, 20.),
                        TextColor(Color::WHITE),
                    ));
                }
            });
        });
}

/// Клиент без своего хоста подключён к чужой партии. При наличии хоста
/// решает его режим, а не привязка UDP и не текущее число соединений.
fn online(host: Option<&HostGuard>) -> bool {
    host.is_none_or(|host| host.0.mode() == HostMode::Multiplayer)
}

#[derive(Component)]
pub struct Label;

fn message(atlas: &HudAtlasRes, key: eg::EndText, verdict: eg::Verdict) -> String {
    let fallback = match verdict {
        eg::Verdict::Win => "Победа!",
        eg::Verdict::Lose => "Поражение",
    };
    match key {
        eg::EndText::Single(k) => atlas
            .loc_endgame
            .get(k)
            .cloned()
            .unwrap_or_else(|| atlas.gui_text(k, fallback)),
        eg::EndText::Multiplayer(k) => atlas.new_text_multiline(k, fallback),
        eg::EndText::Campaign => atlas.misc_text("endgame.campaign.victory", fallback),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn sync(
    mut commands: Commands,
    game: Res<Game>,
    host: Option<Res<HostGuard>>,
    banner: Res<crate::hud::BannerRes>,
    atlas: Res<HudAtlasRes>,
    fonts: Res<BitFonts>,
    ui_font: Res<UiFont>,
    ui_serif: Res<UiSerif>,
    windows: Query<&Window>,
    mut root: Query<&mut Visibility, With<EndgameRoot>>,
    mut paper: Query<(Entity, &mut Node, &mut EndgameText)>,
    labels: Query<Entity, With<Label>>,
) {
    let show = banner.sim_paused();
    for mut v in &mut root {
        v.set_if_neq(if show {
            Visibility::Visible
        } else {
            Visibility::Hidden
        });
    }
    if !show {
        return;
    }
    let Ok((body, mut node, mut last)) = paper.single_mut() else {
        return;
    };
    let verdict = if game.victory == sim::Victory::Win {
        eg::Verdict::Win
    } else {
        eg::Verdict::Lose
    };
    let key = eg::end_text(verdict, online(host.as_deref()), false);
    let scale = windows
        .single()
        .map_or(1., |w| widgets::dpi_scale(w.height()));
    if last.0 == Some((key, scale)) {
        return;
    }
    last.0 = Some((key, scale));
    for e in &labels {
        commands.entity(e).despawn();
    }

    // showendgame.inc:45-55,71-73. Увеличивается только текстовый слой.
    // Рама получает готовый размер и сохраняет пиксельные углы и крестик.
    let text = message(&atlas, key, verdict);
    let (r, g, b) = eg::TEXT_HEX;
    let color = Color::srgb_u8(r, g, b);
    let (tw, th) = fonts.measure(FONT, &text);
    let (w, h) = eg::window_rect(tw, th, scale);
    node.min_width = Val::Px(w);
    node.min_height = Val::Px(h);
    node.padding = UiRect::horizontal(Val::Px(eg::MARGIN * 8. * scale));
    commands.entity(body).with_children(|panel| {
        if fonts.is_ready() {
            panel
                .spawn((
                    Label,
                    Node {
                        width: Val::Px(tw),
                        height: Val::Px(th),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    UiTransform::from_scale(Vec2::splat(scale)),
                ))
                .with_children(|block| {
                    for line in text.lines() {
                        block.spawn((
                            BitText::new(FONT, line, color),
                            Node {
                                width: Val::Px(fonts.text_width(FONT, line)),
                                height: Val::Px(fonts.line_step(FONT)),
                                ..default()
                            },
                        ));
                    }
                });
        } else {
            panel.spawn((
                Label,
                Text::new(text),
                TextLayout::justify(Justify::Center),
                ui::serif(&ui_font, &ui_serif, 23.7 * scale),
                TextColor(color),
            ));
        }
    });
}

pub fn closed(banner: Res<crate::hud::BannerRes>) -> bool {
    !banner.sim_paused()
}

/// registershortcuts.inc:31,93. Escape — spiUp из общей машинки,
/// Back — spiDown с пустым фильтром (модификаторы не мешают).
#[allow(clippy::too_many_arguments)]
pub fn keys(
    dialogs: Query<&crate::modal::Dialog>,
    keys: Res<ButtonInput<KeyCode>>,
    fired: Res<crate::input::FiredShortcuts>,
    mut host: Option<ResMut<HostGuard>>,
    game: Res<Game>,
    mut stats: ResMut<crate::stats_flow::StatsFlow>,
    mut banner: ResMut<crate::hud::BannerRes>,
    mut hover: ResMut<crate::resbar::UiHover>,
    mut selection: ResMut<crate::input::SelRes>,
    mut minimap: ResMut<crate::minimap::MinimapRes>,
    mut clicks: crate::modal::Clicks,
    cross: Query<(Entity, &Interaction), With<EndgameClose>>,
) {
    if !banner.sim_paused() || hover.modal {
        return;
    }
    hover.modal = true;
    hover.over = true;
    // Захваченная до появления итога рамка иначе доходит до мира даже над HUD.
    selection.drag = None;
    if !dialogs.is_empty() {
        return;
    }
    clicks.begin();
    let clicked = cross
        .iter()
        .any(|(entity, state)| clicks.released_on(entity, *state));
    let escape = fired
        .iter()
        .any(|a| a == client::logic::hotkeys::Action::Escape);
    if clicked || escape || keys.just_pressed(KeyCode::Backspace) {
        // eventendgame.inc:39-46,59-76,105-116.
        let action = eg::close_action(!clicked && !escape, online(host.as_deref()));
        banner.dismissed = Some(action);
        minimap.visible = action == eg::Close::Spectate;
        match action {
            eg::Close::Statistics => stats.open_for_player(game.play_side().unwrap_or_default()),
            eg::Close::Spectate => {
                if let Some(h) = host.as_mut().filter(|h| h.0.manual_paused()) {
                    h.0.toggle_manual_pause();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endgame_uses_both_lines_and_the_network_table() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let atlas = HudAtlasRes::load(Some(&dir));
        for verdict in [eg::Verdict::Win, eg::Verdict::Lose] {
            for online in [false, true] {
                let key = eg::end_text(verdict, online, false);
                let text = message(&atlas, key, verdict);
                let lines: Vec<_> = text.lines().collect();
                assert_eq!(lines.len(), 2, "{key:?}");
                assert!(lines[0].contains("ESC"));
                assert!(lines[1].contains("BACKSPACE"));
                assert_eq!(lines[1].contains("для выхода"), online);
            }
        }
    }
}
