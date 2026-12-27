//! HUD матча: строка состояния сети, счётчик живых, сводка выделения,
//! подсказка управления и журнал событий; крупные оверлеи по центру —
//! не-Live состояния, прогресс VAT-бейка и баннер итога матча
//! (VICTORY / DEFEAT / SIDE N WINS — баннер не блокирует наблюдение).
//! Шрифт — вшитый Fira Sans (см. ui.rs).

use crate::game::{Game, NetRes};
use crate::input::SelRes;
use crate::render::VatRes;
use crate::ui::{self, UiFont};
use crate::GameEnt;
use bevy::diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::prelude::*;
use client::logic::outcome::{self, Outcome};
use net::{ClientState, SIDE_OBSERVER};
use sim::UnitId;

#[derive(Component)]
pub struct HudText;

#[cfg(test)]
mod fog_tests;

#[derive(Component)]
pub struct BigStateText;

#[derive(Component)]
pub struct OutcomeText;

#[derive(Component)]
pub struct BakeText;

const GOLD: Color = Color::srgb(1.00, 0.84, 0.30);

/// Полоса на всю ширину: ребёнок-текст центрируется по горизонтали.
fn overlay_strip(commands: &mut Commands, top_percent: f32) -> Entity {
    commands
        .spawn((
            GameEnt,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Percent(top_percent),
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                ..default()
            },
        ))
        .id()
}

pub fn setup(mut commands: Commands, ui_font: Res<UiFont>) {
    commands.spawn((
        HudText,
        GameEnt,
        Text::new("connecting..."),
        ui::font(&ui_font, 16.0),
        TextColor(ui::TEXT_MAIN),
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(8.0),
            // Ниже полосы ресурсов и её кнопок «свободные крестьяне/шахты»
            // (`resbar`: полоса 0..58, иконки до y = 160): отладочная строка
            // не должна лезть на панель оригинала.
            top: Val::Px(170.0),
            ..default()
        },
    ));
    // Крупная индикация не-Live состояний: догон и лечение видны глазами.
    let strip = overlay_strip(&mut commands, 42.0);
    commands.entity(strip).with_children(|p| {
        p.spawn((
            BigStateText,
            Text::new(""),
            ui::font(&ui_font, 44.0),
            TextColor(GOLD),
            Visibility::Hidden,
        ));
    });
    // Баннер итога матча.
    let strip = overlay_strip(&mut commands, 27.0);
    commands.entity(strip).with_children(|p| {
        p.spawn((
            OutcomeText,
            Text::new(""),
            ui::font(&ui_font, 58.0),
            TextColor(GOLD),
            Visibility::Hidden,
        ));
    });
    // Прогресс холодного VAT-бейка.
    let strip = overlay_strip(&mut commands, 12.0);
    commands.entity(strip).with_children(|p| {
        p.spawn((
            BakeText,
            Text::new(""),
            ui::font(&ui_font, 19.0),
            TextColor(ui::TEXT_MAIN),
            Visibility::Hidden,
        ));
    });
}

fn side_str(side: Option<u8>) -> String {
    match side {
        None => "no slot".into(),
        Some(SIDE_OBSERVER) => "observer".into(),
        Some(s) => format!("side {s}"),
    }
}

/// Сводка выделения: «pikeman x40, officer x1» по убыванию количества.
fn selection_summary(sel: &[UnitId], game: &Game) -> String {
    let mut counts: Vec<(usize, usize)> = Vec::new(); // (класс, сколько)
    for id in sel {
        if let Some(u) = game.units.get(id.index as usize) {
            if u.alive && u.id == *id {
                let c = u.class as usize;
                match counts.iter_mut().find(|(cc, _)| *cc == c) {
                    Some((_, n)) => *n += 1,
                    None => counts.push((c, 1)),
                }
            }
        }
    }
    if counts.is_empty() {
        return "-".into();
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    counts
        .iter()
        .map(|(c, n)| {
            let sid = game
                .class_sids
                .get(*c)
                .map(String::as_str)
                .unwrap_or("unit");
            format!("{sid} x{n}")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Состояние баннера итога: как его закрыл игрок и стоит ли пауза
/// оффлайнового итога.
///
/// В оригинале это `SetProgressingPauseMode(True)` при показе окна `EndGame` и
/// `False` при его закрытии (doprogress.inc:555-556, eventendgame.inc:59-66);
/// пауза ставится ТОЛЬКО в оффлайне (в сети партия продолжается, спека §5.1).
/// У нас баннер останавливает расписание только в режиме
/// [`crate::hostctl::HostMode::Solo`]. Хост LAN продолжает матч.
///
/// Саму паузу ставит не эта система, а [`crate::pause::sim_pause`]: писатель
/// на `SetProgressingPauseMode` должен быть один, иначе меню матча, закрываясь,
/// снимало бы паузу баннера (у оригинала её на закрытии ВОЗВРАЩАЮТ,
/// `eventmenu.inc:40`). Здесь остаётся только ЖЕЛАЕМОЕ состояние.
#[derive(Resource, Default)]
pub struct BannerRes {
    /// Окно итога закрыто игроком и БОЛЬШЕ НЕ ПОКАЗЫВАЕТСЯ.
    ///
    /// Это наш эквивалент `gInterface.gamemode := gc_gamemode_spectator`
    /// (`eventendgame.inc:61`): у оригинала смена режима не отбирает
    /// управление — все её читатели проверяют `game OR spectator`, а приказы
    /// гасит другой флаг, `gbool_gui_bspectator`, который ставится только при
    /// генерации карты (`initmapgen.inc:192-212`). Единственное наблюдаемое
    /// действие `:61` — окно не показывается снова, потому что его показ
    /// требует СТРОГО `gamemode = game` (`doprogress.inc:539`). Разбор — у
    /// [`client::logic::endgame::Close`] (кирпич N-C16c часть 5).
    pub dismissed: Option<client::logic::endgame::Close>,
    /// Окно видно. Только локальный хост применяет его запрос на паузу.
    paused: bool,
}

impl BannerRes {
    /// Баннер итога просит паузу симуляции.
    pub fn sim_paused(&self) -> bool {
        self.paused
    }
}

/// Итог посчитан ДЛЯ НАС — то же условие, что у `ShowEndGame`
/// (doprogress.inc:541-546): режим ИГРЫ (не редактор), партия объявлена,
/// у нас есть слот и `victorystate <> none`.
///
/// Гейт «не редактор» здесь не косметика. Наша песочница редактора — это с
/// точки зрения ядра НАСТОЯЩАЯ партия: `scenario::sandbox_with` кладёт в реплей
/// `start` со слотами `[0, 1]`, значит `start_match` зовётся и рамка матча
/// работает. Через две секунды после входа у обоих слотов население ноль, и
/// оба честно получают `victorystate = lose`. У оригинала ровно то же
/// состояние, и прячет баннер именно `gamemode = editor`.
pub(crate) fn decided_for_me(game: &Game, editor: bool) -> bool {
    !editor
        && game.stage != sim::MatchStage::Sandbox
        && game.play_side().is_some()
        && game.victory != sim::Victory::None
}

/// Уход хоста не назначает победителя. Если ядро уже объявило итог
/// игроку, оставляем его баннер и статистику без сетевой плашки.
pub(crate) fn host_closed_notice(game: &Game) -> Option<&'static str> {
    if !game.host_closed {
        None
    } else if game.state == ClientState::SnapshotFailed(net::client::SnapshotError::Timeout) {
        Some("Не получен итоговый снимок или хвост партии. F10 — меню")
    } else if game.state.is_terminal() {
        Some("Не совпал итоговый тик или хеш партии. F10 — меню")
    } else if decided_for_me(game, false) || game.stage == sim::MatchStage::Over {
        None
    } else {
        Some("Хост вышел из игры. F10 — меню")
    }
}

/// После game::pump знаем итог текущего кадра. Снимаем защёлку при смене партии.
pub fn outcome_pause(
    game: Res<Game>,
    editor: Option<Res<crate::editor::EditorRes>>,
    mut stats: Option<ResMut<crate::stats_flow::StatsFlow>>,
    pause: Option<ResMut<crate::pause::PauseRes>>,
    mut panels: Query<&mut Visibility, With<crate::pause::PausePanel>>,
    mut res: ResMut<BannerRes>,
) {
    if game.host_closed && game.state.is_terminal() {
        // Статистика могла открыться поверх меню. Снять оба слоя один
        // раз, чтобы показать ошибку и не мешать следующему нажатию F10.
        if let Some(flow) = stats.as_deref_mut().filter(|s| s.open) {
            *flow = default();
            if let Some(mut pause) = pause.filter(|p| p.open) {
                crate::pause::set_open(false, &mut pause, &mut panels);
            }
        }
    }
    let decided = decided_for_me(&game, editor.is_some());
    // В сети итог мог прийти, пока сверху было меню. Тег 109 в таком
    // случае уже переводит в статистику, баннер под ней больше не нужен.
    if decided && res.dismissed.is_none() && stats.is_some_and(|s| s.open) {
        res.dismissed = Some(client::logic::endgame::Close::Statistics);
    }
    if !decided && res.dismissed.is_some() {
        res.dismissed = None;
    }
    let want = decided && res.dismissed.is_none();
    if res.paused != want {
        res.paused = want;
    }
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)] // сигнатуры Query — идиома Bevy
pub fn update(
    net: Res<NetRes>,
    game: Res<Game>,
    sel: Res<SelRes>,
    vat: Res<VatRes>,
    editor: Option<Res<crate::editor::EditorRes>>,
    stats: Option<Res<crate::stats_flow::StatsFlow>>,
    pause: Option<Res<crate::pause::PauseRes>>,
    diag: Res<DiagnosticsStore>,
    mut texts: ParamSet<(
        Query<&mut Text, With<HudText>>,
        Query<(&mut Text, &mut Visibility), With<BigStateText>>,
        Query<(&mut Text, &mut Visibility, &mut TextColor), With<OutcomeText>>,
        Query<(&mut Text, &mut Visibility), With<BakeText>>,
    )>,
) {
    let tick = game
        .tick
        .map(|t| t.to_string())
        .unwrap_or_else(|| "-".into());
    // Сглаженный wall-FPS (критерий вехи «60 на 2×5000» виден прямо в HUD).
    let fps = diag
        .get(&FrameTimeDiagnosticsPlugin::FPS)
        .and_then(|d| d.smoothed())
        .unwrap_or(0.0);
    let mut s = format!(
        "{:?} | tick {} | lag {} | delay {:.0} ms | {} | {} | fps {:.0}\n",
        game.state,
        tick,
        game.lag,
        game.rtt_ms,
        side_str(game.side),
        net.name,
        fps,
    );
    match game.play_side() {
        Some(side) => {
            let own = game
                .units
                .iter()
                .filter(|u| u.alive && u.owner == side)
                .count();
            // В снимке lockstep есть весь мир, включая найм и выстрелы
            // за туманом. Игроку доступен только счётчик своей стороны.
            s.push_str(&format!("own {own}\n"));
        }
        None if matches!(game.side, Some(SIDE_OBSERVER)) || net.is_replay() => {
            let s0 = game
                .units
                .iter()
                .filter(|u| u.alive && u.owner == 0)
                .count();
            let s1 = game
                .units
                .iter()
                .filter(|u| u.alive && u.owner != 0)
                .count();
            s.push_str(&format!(
                "side0 {s0} / side1 {s1} | proj {}\n",
                game.projectiles
            ));
        }
        None => {}
    }
    s.push_str(&format!(
        "sel: {}\n",
        selection_summary(&sel.current, &game)
    ));
    s.push_str(
        "LMB select | RMB move/attack | Shift+RMB queue | A+RMB attack-move | S stop | G ground | Q/E rotate\n\
         R+LMB artillery point fire | wall: icon, LMB vertices, 2xLMB build, RMB undo | Ctrl+1-9 groups | F10/Esc menu (Esc also cancels)\n",
    );
    if let Some(label) = net.migration().host_label() {
        s.push_str(&label);
        s.push('\n');
    }
    for line in &game.log {
        s.push_str("> ");
        s.push_str(line);
        s.push('\n');
    }
    if let Ok(mut t) = texts.p0().single_mut() {
        if t.0 != s {
            t.0 = s;
        }
    }

    let (big_text, show) = match &game.state {
        _ if game.host_closed => {
            let message = host_closed_notice(&game);
            let covered = stats.is_some_and(|s| s.open) || pause.is_some_and(|p| p.open);
            (
                message.unwrap_or_default().into(),
                message.is_some() && !covered,
            )
        }
        _ if net.closing() => ("Получение итога партии…".to_string(), true),
        ClientState::Refused(reason) => (format!("REFUSED: {reason} - F10: MENU"), true),
        ClientState::Connecting => ("CONNECTING...".to_string(), true),
        ClientState::Loading => ("LOADING SNAPSHOT...".to_string(), true),
        ClientState::SnapshotFailed(reason) => {
            let message = match reason {
                net::client::SnapshotError::Timeout => "SNAPSHOT TIMEOUT",
                net::client::SnapshotError::Invalid => "INVALID SNAPSHOT",
            };
            (format!("{message} - F10: MENU"), true)
        }
        ClientState::CatchingUp => (format!("CATCHING UP... {} ticks behind", game.lag), true),
        ClientState::Live => (String::new(), false),
    };
    if let Ok((mut t, mut v)) = texts.p1().single_mut() {
        if t.0 != big_text {
            t.0 = big_text;
        }
        *v = if show {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }

    // В партии есть модальное окно endgame. Второй баннер под маской не нужен.
    let decided = (!net.is_replay()
        && editor.is_none()
        && (!game.host_closed || game.stage == sim::MatchStage::Over)
        && (game.stage == sim::MatchStage::Sandbox || game.play_side().is_none()))
    .then(|| outcome::outcome(&game.units))
    .flatten();
    if let Ok((mut t, mut v, mut c)) = texts.p2().single_mut() {
        if let Some(result) = decided {
            c.0 = match (result, game.play_side()) {
                (Outcome::Win { side }, Some(my)) if my == side => ui::TEXT_ACCENT,
                (Outcome::Win { .. }, Some(_)) => ui::TEXT_ERROR,
                _ => GOLD,
            };
            let text = outcome::banner(result, game.play_side());
            if t.0 != text {
                t.0 = text;
            }
            *v = Visibility::Visible;
        } else {
            *v = Visibility::Hidden;
        }
    }

    // Прогресс холодного VAT-бейка (по классу за кадр, см. render::setup_vat).
    let total = game.class_sids.len();
    let baked = vat.baked().min(total);
    if let Ok((mut t, mut v)) = texts.p3().single_mut() {
        if total > 0 && baked < total {
            let line = format!("Подготовка моделей юнитов... {baked}/{total}");
            if t.0 != line {
                t.0 = line;
            }
            *v = Visibility::Visible;
        } else {
            *v = Visibility::Hidden;
        }
    }
}
