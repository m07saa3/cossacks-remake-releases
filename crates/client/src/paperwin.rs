//! Бумажная рама `_gui_CreatePaperWindow` (`gui.script:1913-2037`) — общий
//! виджет десяти экранов оригинала (не менее 22 вызовов).
//!
//! Раскладка живёт в [`client::logic::paperwin`]; здесь — сущности Bevy и
//! пересборка рамы, когда окно поменяло размер. Пересборка нужна потому, что
//! рама у оригинала строится ПО РАЗМЕРУ окна, а размер окна итога считается по
//! метрике текста (`showendgame.inc:54`, `:71`): у нас его знает только
//! раскладка UI, и знает уже ПОСЛЕ кадра.
//!
//! Куски кладутся в том же порядке, что у оригинала: тайлы фона, левый и
//! правый края, верх и низ, четыре угла. Блик (`bShowBlick`) не переносится:
//! окно итога зовёт виджет с `False` (`showendgame.inc:71`), а других
//! вызывающих у нас пока нет.

use crate::hudatlas::HudAtlasRes;
use bevy::prelude::*;
use client::logic::paperwin as pw;

/// Узел, в который кладётся рама: растянут на всё окно-родителя.
#[derive(Component)]
pub struct PaperFrame {
    /// Размер, под который рама уже собрана: пересобираем только при смене.
    built: Option<(f32, f32)>,
}

impl PaperFrame {
    pub fn new() -> Self {
        PaperFrame { built: None }
    }
}

impl Default for PaperFrame {
    fn default() -> Self {
        Self::new()
    }
}

/// Узел рамы: absolute на весь родитель, мышь не ловит.
pub fn frame_node() -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(0.0),
        top: Val::Px(0.0),
        width: Val::Percent(100.0),
        height: Val::Percent(100.0),
        ..default()
    }
}

/// Размеры кусков: у текстур, с числами поставки как запасным вариантом.
pub fn parts(atlas: &HudAtlasRes) -> pw::Parts {
    let d = pw::Parts::default();
    pw::Parts {
        bg: atlas.size_or("paper.background", d.bg),
        left: atlas.size_or("paper.left", d.left),
        right: atlas.size_or("paper.right", d.right),
        top: atlas.size_or("paper.top", d.top),
        bottom: atlas.size_or("paper.bottom", d.bottom),
        clt: atlas.size_or("paper.corner_lt", d.clt),
        crt: atlas.size_or("paper.corner_rt", d.crt),
        clb: atlas.size_or("paper.corner_lb", d.clb),
        crb: atlas.size_or("paper.corner_rb", d.crb),
    }
}

/// Картинка куска: вырезка нужного размера из текстуры (обрезка последнего
/// тайла, `:1980`), без хэндла — прозрачная заглушка.
fn cut(handle: Option<Handle<Image>>, w: f32, h: f32) -> ImageNode {
    match handle {
        Some(handle) => ImageNode {
            rect: Some(Rect::new(0.0, 0.0, w.max(1.0), h.max(1.0))),
            ..ImageNode::new(handle)
        },
        None => ImageNode::solid_color(Color::NONE),
    }
}

/// Собрать раму размера `w x h` детьми узла `frame`.
///
/// Прежние дети сносятся: у оригинала окно создаётся заново каждым показом
/// (`RemoveGUIChildren` у зовущих экранов), и пересборка тут дешевле правки на
/// месте — кусков от единиц до десятков.
pub fn build(
    commands: &mut Commands,
    frame: Entity,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    w: f32,
    h: f32,
) {
    let p = parts(atlas);
    let img =
        |atlas: &mut HudAtlasRes, images: &mut Assets<Image>, name: &str| atlas.image(name, images);
    let bg = img(atlas, images, "paper.background");
    let left = img(atlas, images, "paper.left");
    let right = img(atlas, images, "paper.right");
    let top = img(atlas, images, "paper.top");
    let bottom = img(atlas, images, "paper.bottom");
    let clt = img(atlas, images, "paper.corner_lt");
    let crt = img(atlas, images, "paper.corner_rt");
    let clb = img(atlas, images, "paper.corner_lb");
    let crb = img(atlas, images, "paper.corner_rb");

    commands.entity(frame).despawn_related::<Children>();
    commands.entity(frame).with_children(|f| {
        for t in pw::background(p, w, h) {
            f.spawn((
                cut(bg.clone(), t.w, t.h),
                abs(Val::Px(t.x), Val::Auto, Val::Px(t.y), Val::Auto, t.w, t.h),
            ));
        }
        for t in pw::left_edge(p, h) {
            f.spawn((
                cut(left.clone(), t.w, t.h),
                abs(Val::Px(t.x), Val::Auto, Val::Px(t.y), Val::Auto, t.w, t.h),
            ));
        }
        for t in pw::right_edge(p, h) {
            f.spawn((
                cut(right.clone(), t.w, t.h),
                abs(Val::Auto, Val::Px(t.x), Val::Px(t.y), Val::Auto, t.w, t.h),
            ));
        }
        for t in pw::top_edge(p, w) {
            f.spawn((
                cut(top.clone(), t.w, t.h),
                abs(Val::Px(t.x), Val::Auto, Val::Px(t.y), Val::Auto, t.w, t.h),
            ));
        }
        for t in pw::bottom_edge(p, w) {
            f.spawn((
                cut(bottom.clone(), t.w, t.h),
                abs(Val::Px(t.x), Val::Auto, Val::Auto, Val::Px(t.y), t.w, t.h),
            ));
        }
        // Углы поверх краёв, ширина зажата шириной окна (`:2021`, `:2026`).
        let (lw, rw) = (pw::corner_width(p.clt, w), pw::corner_width(p.crt, w));
        f.spawn((
            cut(clt, lw, p.clt.1),
            abs(
                Val::Px(0.0),
                Val::Auto,
                Val::Px(0.0),
                Val::Auto,
                lw,
                p.clt.1,
            ),
        ));
        f.spawn((
            cut(clb, lw, p.clb.1),
            abs(
                Val::Px(0.0),
                Val::Auto,
                Val::Auto,
                Val::Px(0.0),
                lw,
                p.clb.1,
            ),
        ));
        f.spawn((
            cut(crt, rw, p.crt.1),
            abs(
                Val::Auto,
                Val::Px(0.0),
                Val::Px(0.0),
                Val::Auto,
                rw,
                p.crt.1,
            ),
        ));
        f.spawn((
            cut(crb, rw, p.crb.1),
            abs(
                Val::Auto,
                Val::Px(0.0),
                Val::Auto,
                Val::Px(0.0),
                rw,
                p.crb.1,
            ),
        ));
    });
}

/// Абсолютный узел с явными кромками.
fn abs(left: Val, right: Val, top: Val, bottom: Val, w: f32, h: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left,
        right,
        top,
        bottom,
        width: Val::Px(w),
        height: Val::Px(h),
        ..default()
    }
}

/// Пересборка рамы по ИЗМЕРЕННОМУ размеру окна.
///
/// Раму строит размер, а размер знает только раскладка UI и только после
/// кадра, поэтому система читает `ComputedNode` родителя и пересобирает раму,
/// когда он изменился. Порог в полпикселя — чтобы дрожание раскладки не
/// пересобирало раму каждый кадр.
pub fn sync(
    mut commands: Commands,
    mut atlas: ResMut<HudAtlasRes>,
    mut images: ResMut<Assets<Image>>,
    mut frames: Query<(Entity, &mut PaperFrame, &ChildOf)>,
    nodes: Query<&ComputedNode>,
) {
    for (e, mut frame, parent) in &mut frames {
        let Ok(node) = nodes.get(parent.parent()) else {
            continue;
        };
        let size = node.size();
        let (w, h) = (size.x, size.y);
        if w < 1.0 || h < 1.0 {
            continue;
        }
        if frame
            .built
            .is_some_and(|(bw, bh)| (bw - w).abs() < 0.5 && (bh - h).abs() < 0.5)
        {
            continue;
        }
        frame.built = Some((w, h));
        build(&mut commands, e, &mut atlas, &mut images, w, h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Сторож проводки (урок N-C30): раму собирает измеренный размер, а не
    /// догадка о нём, и пересборка идёт только при СМЕНЕ размера — иначе
    /// девять кусков пересоздавались бы каждый кадр.
    #[test]
    fn frame_is_rebuilt_by_measured_size_only_on_change() {
        let me = include_str!("paperwin.rs");
        let main = include_str!("main.rs");
        assert!(
            me.contains("nodes.get(parent.parent())") && me.contains("node.size()"),
            "размер обязан браться у раскладки, а не у константы"
        );
        assert!(
            me.contains("frame.built"),
            "рама обязана помнить, под какой размер собрана"
        );
        assert!(
            main.contains("paperwin::sync"),
            "пересборку рамы некому запускать"
        );
        // Виджет общий: окно итога зовёт его, а не рисует своё.
        let eg = include_str!("endgame.rs");
        assert!(
            eg.contains("crate::paperwin::PaperFrame::new()"),
            "окно итога обязано брать общую раму"
        );
    }

    /// Размеры кусков берутся у атласа, а без копии игры — числа поставки.
    #[test]
    fn parts_fall_back_to_the_shipped_numbers() {
        let atlas = HudAtlasRes::default();
        let p = parts(&atlas);
        assert_eq!(p, pw::Parts::default(), "пустой атлас — запасные числа");
        assert_eq!(p.bg, (845.0, 593.0), "hud.mat:308-309");
        assert_eq!(p.clt, (96.0, 95.0), "hud.mat:324-325");
    }
}
