//! Стартовый экран shell-own-art. Оформление средствами Bevy.
use super::*;
use crate::{bitfont::BitFonts, widgets};
use std::io::{BufRead, BufReader};

#[derive(Clone, Copy)]
enum Row {
    Network,
    StartGroup,
    Regular,
    Exit,
}

impl Row {
    // Размер видимой области и нажатия один (hud.mat:595–674, gui.script:388–436).
    fn dimensions(self) -> (f32, f32) {
        match self {
            Self::Network | Self::Exit => (235., 51.),
            Self::StartGroup | Self::Regular => (205., 45.),
        }
    }
}

// Порядок действий — showmainmenu.inc:130-144. Нет кампаний и обучения,
// строка bcredits закомментирована. Для отсутствующих экранов нет обработчика.
const ITEMS: &[(&str, Option<MenuButton>, Row)] = &[
    ("Сетевая игра", Some(MenuButton::OpenNetwork), Row::Network),
    (
        "Случайная карта",
        Some(MenuButton::OpenCustom),
        Row::StartGroup,
    ),
    ("Загрузить игру", Some(MenuButton::OpenGame), Row::Regular),
    (
        "Загрузить повтор",
        Some(MenuButton::OpenReplay),
        Row::Regular,
    ),
    ("Энциклопедия", None, Row::StartGroup),
    ("Настройки", Some(MenuButton::OpenSettings), Row::Regular),
    ("Мастерская модов", None, Row::Regular),
    ("Редактор", Some(MenuButton::OpenEditor), Row::Regular),
    ("Выход", Some(MenuButton::Quit), Row::Exit),
];

const COLUMN: f32 = 290.;

struct Layout {
    scale: f32,
    left: f32,
    first: f32,
    gap: f32,
    extra: f32,
    version_bottom: f32,
}

impl Layout {
    fn new(view: Vec2, serif12: f32, version_height: f32) -> Self {
        let (w, h) = (view.x, view.y);
        let scale = widgets::dpi_scale(h);
        // showmainmenu.inc:46–61,85–93. x задан в пикселях окна,
        // содержимое колонки и высота рамки — в единицах интерфейса.
        let x = (0.89 * w - scale * COLUMN / 2.)
            .floor()
            .min(w - ((COLUMN + 60.) * scale).round())
            .min(w - COLUMN - 58.);
        let left = (x / scale).round().max(0.);
        let logo_shift = ((902. * scale - h).max(0.) / 2.).floor();
        // showmainmenu.inc:97–121,173. Первую позицию занимает сеть.
        let (gap, extra, adjust, version_offset) = if h > 1060. {
            (14., 28., 44., 10.)
        } else if h > 899. {
            (14., 2., 0., 10.)
        } else {
            (10., 0., -10., 16.)
        };
        let compact = if h / scale < 700. { 32. } else { 0. };
        // Высота logo_small — 193 пикселя (hud.mat:6399, CoordH).
        let first = 43. - logo_shift - compact + 193. - 30. + adjust;
        let mut layout = Self {
            scale,
            left,
            first: 0.,
            gap,
            extra,
            version_bottom: (serif12 - version_offset).max(0.),
        };
        // В узкой по высоте рамке (в т.ч. сразу после перехода на 2×)
        // оставляем место для версии, сдвигая весь список вверх.
        let rows: f32 = ITEMS
            .iter()
            .map(|&(_, _, kind)| layout.margin(kind) + kind.dimensions().1)
            .sum();
        let space = h / scale - rows - layout.version_bottom - version_height - gap;
        layout.first = first.min(space).max(0.);
        layout
    }

    fn margin(&self, row: Row) -> f32 {
        match row {
            Row::Network => self.first,
            Row::Regular => self.gap,
            Row::StartGroup => self.gap + self.extra,
            Row::Exit => self.gap + self.extra * 2.,
        }
    }
}

/// Версия данных из локальной установки (showmainmenu.inc:151-154,
/// docreate.inc:148-150, project.main.prj:2-3, serial.script:27).
/// Оба файла могут содержать комментарии в однобайтной кодировке.
fn data_version(root: &Path) -> Option<String> {
    fn number(file: &Path, key: &str) -> Option<String> {
        let reader = BufReader::new(std::fs::File::open(file).ok()?);
        reader
            .split(b'\n')
            .take(40)
            .map_while(Result::ok)
            .find_map(|line| {
                let text = std::str::from_utf8(&line).ok()?.trim();
                let (_, value) = text.strip_prefix(key)?.split_once('=')?;
                let value = value.trim().trim_end_matches(';');
                (!value.is_empty() && value.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
                    .then(|| value.to_owned())
            })
    }
    let project = root.join("data/projects/project.main.prj");
    let build = number(&project, "BuildVersion")?;
    let revision = number(&project, "SVNVersion")?;
    let data = number(&root.join("data/scripts/lib/serial.script"), "gDataVersion")?;
    Some(format!("{build}.{data}.{revision}"))
}

const GOLD: Color = Color::srgb(0.93, 0.79, 0.49);

pub(super) fn build(
    commands: &mut Commands,
    font: &UiFont,
    fonts: &BitFonts,
    root: Option<&Path>,
    view: Vec2,
) {
    let layout = Layout::new(
        view,
        fonts.char_height("serif12"),
        fonts.char_height("serif10"),
    );
    // Масштаб вокруг центра общего корня распространяется и на глифы,
    // и на зоны попадания. При ресайзе sync_screen пересчитывает размеры.
    let size = 100. / layout.scale;
    commands
        .spawn((
            MenuEnt,
            ScreenRoot,
            UiTransform::from_scale(Vec2::splat(layout.scale)),
            Node {
                position_type: PositionType::Absolute,
                width: percent(size),
                height: percent(size),
                left: percent((100. - size) / 2.),
                top: percent((100. - size) / 2.),
                align_items: AlignItems::Center,
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundGradient::from(LinearGradient::to_bottom_right(vec![
                Color::srgb_u8(102, 139, 128).into(),
                Color::srgb_u8(49, 88, 99).into(),
                Color::srgb_u8(36, 52, 71).into(),
            ])),
        ))
        .with_children(|p| {
            // Роза ветров и заголовок на отдельной части экрана.
            p.spawn(Node {
                width: px(layout.left),
                flex_shrink: 0.,
                height: percent(100),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                overflow: Overflow::clip(),
                ..default()
            })
            .with_children(|p| {
                for i in 0..4 {
                    p.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            width: px(if i % 2 == 0 { 382 } else { 316 }),
                            aspect_ratio: Some(1.),
                            border: UiRect::all(px(1)),
                            ..default()
                        },
                        UiTransform::from_rotation(Rot2::degrees(i as f32 * 22.5)),
                        BorderColor::all(Color::srgba(0.94, 0.79, 0.48, 0.30)),
                    ));
                }
                p.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: px(10),
                    ..default()
                })
                .with_children(|p| {
                    p.spawn((
                        Text::new("COSSACKS"),
                        ui::font(font, 52.),
                        TextColor(ui::TEXT_MAIN),
                    ));
                    p.spawn((
                        Text::new("R  E  M  A  K  E"),
                        ui::font(font, 23.),
                        TextColor(GOLD),
                    ));
                    status_line(p, font);
                });
            });
            p.spawn((
                Node {
                    width: px(COLUMN),
                    height: percent(100),
                    flex_shrink: 0.,
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    border: UiRect::horizontal(px(1)),
                    ..default()
                },
                BorderColor::all(GOLD),
                BackgroundColor(Color::srgba(0.025, 0.044, 0.056, 0.74)),
            ))
            .with_children(|p| {
                for &(name, action, kind) in ITEMS {
                    let (width, height) = kind.dimensions();
                    let mut row = p.spawn((
                        Node {
                            width: px(width),
                            height: px(height),
                            margin: UiRect::top(px(layout.margin(kind))),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        BackgroundColor(if action.is_some() {
                            ui::BTN_BG
                        } else {
                            ui::BTN_BG_DISABLED
                        }),
                    ));
                    if let Some(button) = action {
                        row.insert((Button, ui::UiButton, button));
                    } else {
                        row.insert(ui::UiDisabled);
                    }
                    let color = match action {
                        Some(MenuButton::OpenNetwork) => Color::srgb(1., 0.9, 0.7),
                        Some(_) => widgets::BTN_LABEL_COLOR,
                        None => Color::srgb(0.52, 0.55, 0.51),
                    };
                    row.with_children(|p| {
                        if fonts.is_ready() {
                            p.spawn(widgets::bit_label(
                                fonts,
                                widgets::BTN_LABEL_FONT,
                                name,
                                color,
                            ));
                        } else {
                            p.spawn((Text::new(name), ui::font(font, 20.), TextColor(color)));
                        }
                    });
                }
                let mut version = root
                    .and_then(data_version)
                    .map(|v| format!("Данные {v}"))
                    .unwrap_or_else(|| format!("Клиент {}", env!("CARGO_PKG_VERSION")));
                if let Some(build) = option_env!("REMAKE_BUILD") {
                    version.push_str(&format!("   Сборка {build}"));
                }
                // showmainmenu.inc:150,173. Привязка к рамке, независимо
                // от длины списка действий и высоты последней кнопки.
                p.spawn(Node {
                    position_type: PositionType::Absolute,
                    right: px(8),
                    bottom: px(layout.version_bottom),
                    ..default()
                })
                .with_children(|p| {
                    if fonts.is_ready() {
                        p.spawn(widgets::bit_label(fonts, "serif10", &version, Color::WHITE));
                    } else {
                        p.spawn((
                            Text::new(version),
                            ui::font(font, 14.),
                            TextColor(ui::TEXT_DIM),
                        ));
                    }
                });
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_fit_the_frame_at_both_capture_sizes() {
        let large = Layout::new(Vec2::new(2560., 1369.), 20., 16.);
        assert_eq!(
            (large.left, large.first, large.version_bottom),
            (2133., 250., 10.)
        );
        assert_eq!(large.margin(Row::StartGroup), 42.);
        assert_eq!(large.margin(Row::Regular), 14.);
        assert_eq!(large.margin(Row::Exit), 70.);
        let small = Layout::new(Vec2::new(1280., 720.), 20., 16.);
        assert_eq!(
            (small.left, small.first, small.version_bottom),
            (930., 105., 4.)
        );
        assert_eq!(small.margin(Row::Exit), 10.);
        assert_eq!(Row::Network.dimensions(), (235., 51.));
        assert_eq!(Row::Regular.dimensions(), (205., 45.));
    }

    #[test]
    fn exit_stays_above_version_across_dpi_and_group_spacing_changes() {
        for h in [
            600., 699., 700., 720., 899., 900., 1060., 1061., 1369., 1535., 1536., 1804., 2160.,
        ] {
            let layout = Layout::new(Vec2::new(2560., h), 20., 16.);
            assert_eq!(layout.scale, if h > 1535. { 2. } else { 1. });
            let bottom: f32 = ITEMS
                .iter()
                .map(|&(_, _, row)| layout.margin(row) + row.dimensions().1)
                .sum();
            assert!(
                bottom < h / layout.scale - layout.version_bottom - 16.,
                "h={h}"
            );
        }
    }
}

#[cfg(test)]
mod picking_tests;
