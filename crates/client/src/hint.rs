//! Общее окно OnHint. Источники и допущения — gui-common.md §14.
use crate::bitfont::{BitFonts, BitText};
use crate::game::{Game, NetRes};
use crate::hudatlas::HudAtlasRes;
use crate::minimap::MinimapBody;
use crate::resbar::{HudUi, UiHover};
use crate::unitpanel::{self, GridSlot};
use crate::widgets;
use bevy::prelude::*;
use bevy::ui::{CalculatedClip, ComputedStackIndex, LayoutConfig};
use std::borrow::Cow;

/// Явный текст (или ключ) имеет приоритет даже на misc.blank.
/// Named — вариант для узла без явной подсказки (onhint.inc:7–29).
#[derive(Component)]
pub enum GuiHint {
    Explicit(String),
    Named {
        name: String,
        material: String,
    },
    /// У уже существующих подсказок панели сохраняем их рамку.
    Panel(String),
}

// misc.script:732–758, dmscript.global:1166–1170. Первые два поля,
// разделитель внутри кавычек относится к ID.
fn resolve<'a>(raw: &'a str, atlas: &'a HudAtlasRes) -> &'a str {
    if !raw.contains('|') {
        return raw;
    }
    let mut quoted = false;
    let mut parts = raw
        .split(|c| {
            if c == '"' {
                quoted = !quoted;
            }
            c == '|' && !quoted
        })
        .map(|s| {
            s.strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(s)
        });
    match (parts.next(), parts.next()) {
        (Some(table), Some(id)) if !table.is_empty() && !id.is_empty() => atlas
            .locale_value(table, id)
            .filter(|value| !value.is_empty())
            .map_or(raw, String::as_str),
        _ => raw,
    }
}

impl GuiHint {
    fn text<'a>(&'a self, atlas: &'a HudAtlasRes) -> Option<Cow<'a, str>> {
        match self {
            Self::Explicit(raw) | Self::Panel(raw) => {
                (!raw.is_empty()).then(|| Cow::Borrowed(resolve(raw, atlas)))
            }
            Self::Named { name, material } => {
                if name.is_empty() || material.eq_ignore_ascii_case("misc.blank") {
                    return None;
                }
                let key = format!("tooltip|{name}");
                let text = resolve(&key, atlas);
                (text != key).then(|| Cow::Owned(text.to_owned()))
            }
        }
    }
}

/// Поправка к экранной привязке OnHint в физических пикселях.
#[derive(Component)]
pub struct HintAnchorOffset(pub Vec2);

const FADE: f32 = 0.1; // dmscript.global:1161

#[derive(Clone, Copy, PartialEq, Eq)]
enum Owner {
    Node(Entity),
    // Панель может пересобрать дерево при неизменной клетке.
    Cell((i8, u8)),
}

#[derive(PartialEq)]
struct Placement {
    anchor: Rect,
    screen: Vec2,
    os: f32,
    map: Option<Rect>,
}

fn bounds(node: &ComputedNode, tf: &UiGlobalTransform) -> Rect {
    let half = node.size() * 0.5;
    Rect::from_corners(
        tf.transform_point2(-half).round(),
        tf.transform_point2(half).round(),
    )
}

impl Placement {
    fn layout(&self, tw: f32, th: f32) -> (Node, UiTransform) {
        let dpi = widgets::dpi_scale(self.screen.y);
        let (w, h) = widgets::tooltip_window_size(tw, th);
        let logical = Vec2::new(w, h);
        let physical = (logical * dpi).round();
        let pos = widgets::tooltip_position(self.anchor.min.x, self.anchor.min.y, th, dpi);
        let (x, y) = widgets::tooltip_restrict(
            pos,
            physical.into(),
            self.screen.into(),
            self.anchor.max.y,
            self.map,
        );
        // UiTransform масштабирует относительно центра. Привязка остаётся
        // в физических пикселях независимо от системных 125% и т.п.
        let origin = (Vec2::new(x, y) + physical * 0.5) / self.os - logical * 0.5;
        (
            Node {
                position_type: PositionType::Absolute,
                left: px(origin.x),
                top: px(origin.y),
                width: px(w),
                height: px(h),
                ..default()
            },
            UiTransform::from_scale(Vec2::splat(dpi / self.os)),
        )
    }
}

struct WindowInfo {
    entity: Entity,
    placement: Placement,
    raw: String,
}

#[derive(Resource)]
pub struct HintRes {
    owner: Option<Owner>,
    elapsed: f32,
    active: Option<WindowInfo>,
    /// menu.cfg:34. У графика статистики задержка 0.
    pub wait: f32,
    /// showaiassistantadvices.inc:390–395. Сбрасывается при уходе.
    pub keep: bool,
}

impl Default for HintRes {
    fn default() -> Self {
        Self {
            owner: None,
            elapsed: 0.,
            active: None,
            wait: 0.1,
            keep: false,
        }
    }
}

impl HintRes {
    fn advance(&mut self, owner: Option<Owner>, dt: f32) -> Option<f32> {
        if self.owner != owner {
            if self.owner.is_some() {
                self.keep = false;
            }
            self.owner = owner;
            self.elapsed = 0.;
        } else {
            self.elapsed += dt;
        }
        if owner.is_none() || (!self.keep && self.elapsed < self.wait) {
            return None;
        }
        Some(if self.keep || self.wait <= 0. {
            1.
        } else {
            ((self.elapsed - self.wait) / FADE).min(1.)
        })
    }
}

#[derive(Component)]
pub struct Popup {
    alpha: f32,
    outgoing: Option<(f32, std::time::Duration)>,
    panel: bool,
}

type OwnerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static ComputedNode,
        &'static UiGlobalTransform,
        &'static InheritedVisibility,
        &'static ComputedStackIndex,
        Option<&'static CalculatedClip>,
        Has<HudUi>,
        Option<&'static HintAnchorOffset>,
        Option<&'static GuiHint>,
        Option<&'static GridSlot>,
    ),
    Or<(With<GuiHint>, With<GridSlot>)>,
>;

/// Опрашиваем геометрию и при неподвижной мыши — после прокрутки
/// или смещения предка владелец под курсором мог смениться.
#[allow(clippy::too_many_arguments)]
pub fn hover(
    mut commands: Commands,
    time: Res<Time<Real>>,
    windows: Query<&Window>,
    hover: Res<UiHover>,
    game: Option<Res<Game>>,
    net: Option<Res<NetRes>>,
    selection: Option<Res<crate::input::SelRes>>,
    fonts: Res<BitFonts>,
    mut atlas: ResMut<HudAtlasRes>,
    mut images: ResMut<Assets<Image>>,
    mut state: ResMut<HintRes>,
    owners: OwnerQuery,
    maps: Query<(&ComputedNode, &UiGlobalTransform, &InheritedVisibility), With<MinimapBody>>,
    mut popups: Query<&mut Popup>,
) {
    let window = windows.single().ok();
    let hit = window
        .and_then(Window::physical_cursor_position)
        .and_then(|cursor| {
            owners
                .iter()
                .filter(|(_, node, tf, vis, _, clip, hud, ..)| {
                    vis.get()
                        && !(*hud && hover.modal)
                        && clip.is_none_or(|c| c.clip.contains(cursor))
                        && node.contains_point(**tf, cursor)
                })
                .max_by_key(|(_, _, _, _, order, ..)| order.0)
        });
    let owner = hit
        .map(|(entity, .., slot)| slot.map_or(Owner::Node(entity), |s| Owner::Cell(s.hint_cell())));
    // onmouseleave.inc:21–27, gui.script:502–512. При keep оставляем
    // окно активным без угасания и автоудаления. Флаг сбросит advance.
    if state.owner.is_some() && owner != state.owner && !state.keep {
        if let Some(old) = state.active.take() {
            if let Ok(mut popup) = popups.get_mut(old.entity) {
                popup.outgoing = Some((popup.alpha, time.elapsed()));
            }
        }
    }
    let Some(alpha) = state.advance(owner, time.delta_secs()) else {
        return;
    };
    let (Some(window), Some((_, node, tf, .., offset, source, slot))) = (window, hit) else {
        return;
    };
    let raw = if let Some(slot) = slot {
        game.as_deref()
            .zip(net.as_deref())
            .and_then(|(g, n)| slot.hint(g, n, selection.as_deref(), &atlas))
            .map(Cow::Owned)
    } else {
        source.and_then(|s| s.text(&atlas))
    };
    let placement = Placement {
        screen: window.physical_size().as_vec2(),
        os: window.scale_factor(),
        anchor: bounds(node, tf).translate(offset.map_or(Vec2::ZERO, |offset| offset.0)),
        map: maps
            .single()
            .ok()
            .filter(|(_, _, v)| v.get())
            .map(|(n, t, _)| bounds(n, t)),
    };
    if let Some(old) = &state.active {
        if old.placement == placement && raw.as_deref() == Some(old.raw.as_str()) {
            if let Ok(mut popup) = popups.get_mut(old.entity) {
                if popup.alpha != alpha {
                    popup.alpha = alpha;
                }
            }
            return;
        }
        commands.entity(old.entity).despawn();
        state.active = None;
    }
    let Some(raw) = raw else { return };
    let raw = raw.into_owned();
    // onhint.inc:35–42. Перенос до выбора первого стиля для замера.
    let wrapped = fonts.wrap(widgets::TOOLTIP_FONT, &raw, widgets::TOOLTIP_WRAP);
    let style = wrapped
        .split_once("%style(")
        .and_then(|(_, s)| s.split_once(')'))
        .map(|(style, _)| style)
        .filter(|s| !s.is_empty() && *s != "normal")
        .unwrap_or(widgets::TOOLTIP_FONT);
    let (tw, th) = fonts.measure(style, &wrapped);
    if tw <= 0. || th <= 0. {
        return;
    }
    let th = th
        + slot
            .zip(net.as_deref())
            .map_or(0., |(s, n)| s.hint_extra_height(n));
    let panel = slot.is_some() || matches!(source, Some(GuiHint::Panel(_)));
    let entity = commands
        .spawn((
            Popup {
                alpha,
                outgoing: None,
                panel,
            },
            placement.layout(tw, th),
            LayoutConfig {
                use_rounding: false,
            },
            GlobalZIndex(if hover.modal { 101 } else { 25 }),
        ))
        .with_children(|p| {
            if panel {
                unitpanel::hint_frame(p, &mut atlas, &mut images);
            }
            p.spawn((
                // onhint.inc:52–55. Белый без тени, поле (w+9)×(h+5).
                BitText::new(widgets::TOOLTIP_FONT, wrapped, Color::WHITE),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(widgets::TOOLTIP_PAD_L),
                    top: px(widgets::TOOLTIP_PAD_T),
                    width: px(tw + widgets::TOOLTIP_PAD_L),
                    height: px(th + widgets::TOOLTIP_PAD_T),
                    ..default()
                },
            ));
        })
        .id();
    state.active = Some(WindowInfo {
        entity,
        placement,
        raw,
    });
}

#[derive(Component)]
pub struct BaseAlpha(f32);

/// После bitfont::rebuild. Меняем только альфу готовых глифов, сохраняя
/// цвета и собственный канал прозрачности %color(RRGGBBAA)%.
pub fn fade(
    mut commands: Commands,
    time: Res<Time<Real>>,
    mut popups: Query<(Entity, &mut Popup)>,
    children: Query<&Children>,
    mut sprites: Query<(&mut ImageNode, Option<&BaseAlpha>)>,
) {
    for (entity, mut popup) in &mut popups {
        if let Some((start, left_at)) = popup.outgoing {
            let t = (time.elapsed() - left_at).as_secs_f32();
            if t >= FADE {
                commands.entity(entity).despawn();
                continue;
            }
            popup.alpha = start * (1. - t / FADE);
        } else if !popup.is_changed() {
            continue;
        }
        let a = popup.alpha;
        if !popup.panel {
            // Фон оболочки. Диагональный градиент масштабируется по обеим осям.
            commands.entity(entity).insert(BackgroundGradient::from(
                LinearGradient::to_bottom_right(vec![
                    Color::srgb_u8(40, 76, 79).with_alpha(a).into(),
                    Color::srgb_u8(24, 39, 56).with_alpha(a).into(),
                ]),
            ));
        }
        for child in children.iter_descendants(entity) {
            if let Ok((mut image, base)) = sprites.get_mut(child) {
                let original = base.map_or_else(|| image.color.alpha(), |b| b.0);
                if base.is_none() {
                    commands.entity(child).insert(BaseAlpha(original));
                }
                image.color.set_alpha(original * a);
            }
        }
    }
}

#[cfg(test)]
mod tests;
