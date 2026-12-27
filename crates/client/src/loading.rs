//! Экран загрузки партии (`_gui_ProcessProgressBar`, `lib/gui.script:2445-2498`).
//!
//! Закрывает известную дыру, а не добавляет сущность: первые ~0.3 с матча
//! сцена стоит без земли, деревьев и камней — «чёрный провал» под юнитами,
//! которым оплачен кирпич N-P20 (`perf-plan.md` §10.8). У оригинала на этом
//! месте стоит полноэкранная картинка с бумажной плашкой и подписью.
//!
//! Числа и правила — в [`client::logic::loading`]; здесь только сущности:
//!
//! * `background` — `progressbar<N>` во весь экран (`:2463`), номер выбран
//!   один раз за запуск (`docreate.inc:151`);
//! * `paper_background` — `header.paper.large` × 1.25 у нижней кромки фона
//!   (`:2465`);
//! * `txt` — подпись `gui|progress.pleasewait` (`:2474`).
//!
//! Экран живёт от входа в партию до того, как СОБРАНА ВСЯ КАРТИНКА партии:
//! залита земля ([`crate::scene::SceneRes::ground_ready`]) И выставлено
//! окружение целиком ([`crate::envnodes::EnvRes::env_complete`]). Курсор на
//! это время — `crWait` (`:2493`), как требует таблица курсоров
//! ([`crate::cursors`], строка «долгая операция»).
//!
//! Почему ждём ещё и деревья. У оригинала мир строится ДО партии и целиком:
//! `LoadPatterns` и расстановка штампов идут под полосой
//! `progressbar.loadingenvironment` (`dogenerate.inc:1284-1288`), актёры и
//! материалы — под `progressbar.loadingtextures` (`_misc_PreloadTextures`,
//! `miscext2.script:749-897`), и только после этого движок пишет в лог
//! `Generation finished`. Догрузки на ходу у него нет: в TIMER-логах живых
//! партий владельца этап `Adding patterns` занимает до 2 мин 41 с — и всё это
//! время игрок смотрит на полосу, а не на лес, вырастающий под камерой.
//! Пока экран показан, обход окружения берёт кадр целиком
//! ([`crate::envnodes`], `SPAWN_BUDGET_LOADING_MS`).

use crate::hudatlas::HudAtlasRes;
use crate::ui::{self, UiFont, UiSerif};
use bevy::prelude::*;
use client::logic::loading as load;

/// `gc_font_serif_15` (`:2490`). Кегль пересчитан от откалиброванного
/// `serif13 = 14.7` (`resbar.rs:63`) в той же пропорции; точная калибровка по
/// эталонному кадру — за сверкой планки `pixel`.
const FONT_SERIF_15: f32 = 17.0;

/// Материал бумажной плашки (`:2465`) и запасной размер, если копии игры нет.
const PAPER: &str = "header.paper.large";
const PAPER_FALLBACK: (f32, f32) = (444.0, 93.0);

/// Корень экрана — снимается целиком, когда картинка партии собрана.
#[derive(Component)]
pub struct LoadingRoot;

/// Подпись на бумажной плашке: этап и проценты. Обновляется каждый кадр
/// ([`progress`]).
#[derive(Component)]
pub struct LoadingText;

#[derive(Resource)]
pub struct LoadingRes {
    /// Номер картинки фона 1..8, выбранный ОДИН раз за запуск
    /// (`docreate.inc:145-152`): две партии подряд показывают одну картинку.
    pic: u8,
    /// Экран сейчас на экране — по нему курсор становится `crWait`.
    pub shown: bool,
    /// В массовых сценариях начальный снимок пуст, Spawn приходят
    /// командами тика 0 (sim::scenario::battle, archer_volley_sized).
    pub scripted_army: bool,
    /// Когда его показали: по этой отметке в лог уходит длительность
    /// загрузки. Число нужно глазами — «сколько партия собирается» проверяют
    /// им, а не секундомером.
    since: Option<std::time::Instant>,
}

impl Default for LoadingRes {
    fn default() -> Self {
        // «Случайно один раз за запуск» без зависимости от `rand`: наносекунды
        // старта процесса. Детерминизма здесь не требуется ни от кого —
        // картинка ни на что не влияет.
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| u64::from(d.subsec_nanos()))
            .unwrap_or(0);
        LoadingRes {
            pic: load::pic_number(seed),
            shown: false,
            scripted_army: false,
            since: None,
        }
    }
}

impl LoadingRes {
    pub(crate) fn wait_for_army(&self) -> bool {
        self.scripted_army
            && self
                .since
                .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2))
    }
}

/// Показать экран на входе в партию.
pub fn show(
    mut commands: Commands,
    mut res: ResMut<LoadingRes>,
    mut atlas: ResMut<HudAtlasRes>,
    mut images: ResMut<Assets<Image>>,
    windows: Query<&Window>,
    ui_font: Res<UiFont>,
    ui_serif: Res<UiSerif>,
) {
    let Ok(win) = windows.single() else {
        return;
    };
    res.shown = true;
    res.since = Some(std::time::Instant::now());
    let (bw, bh) = load::bar_size(win.height());
    let bg = atlas.image(&format!("progressbar{}", res.pic), &mut images);
    let paper = atlas.image(PAPER, &mut images);
    let (pw, ph) = atlas.size_or(PAPER, PAPER_FALLBACK);
    let (pw, ph) = (pw * load::PAPER_SCALE, ph * load::PAPER_SCALE);
    let text = atlas.gui_text("progress.pleasewait", "Please wait...");
    let caption = load::caption(&text, "", 0, 0);
    let (cr, cg, cb, ca) = load::TEXT_COLOR;
    let serif15 = ui::serif(&ui_font, &ui_serif, FONT_SERIF_15);

    // Фон центрируется на экране (`halMiddle`/`valMiddle`, `:2463`), поэтому
    // корень — во весь экран, а картинка внутри выравнивается по центру.
    commands
        .spawn((
            LoadingRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            // Пока картинки нет (копии игры нет или материал не прочитался),
            // экран всё равно закрывает провал — чёрным полем, как у
            // оригинала под картинкой.
            BackgroundColor(Color::BLACK),
            GlobalZIndex(i32::MAX),
        ))
        .with_children(|p| {
            let mut node = p.spawn(Node {
                width: Val::Px(bw),
                height: Val::Px(bh),
                position_type: PositionType::Absolute,
                ..default()
            });
            if let Some(bg) = bg {
                node.insert(ImageNode::new(bg));
            }
            // Бумага выравнивается `gc_valBottomHeight` (`:2465`), а он у
            // оригинала считает от нижней кромки ЭКРАНА, а не родителя:
            // `абс. y = viewerHeight - height + PositionY` (замерено на
            // эталоне в `unitpanel::tree`, нижняя рамка панели). Поэтому
            // бумага — ребёнок КОРНЯ, а не картинки: на экране выше ведра
            // (картинка 1024 при окне 1440) она обязана остаться внизу.
            let mut paper_node = p.spawn(Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(-load::PAPER_Y),
                width: Val::Px(pw),
                height: Val::Px(ph),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            });
            if let Some(paper) = paper {
                paper_node.insert(ImageNode::new(paper));
            }
            paper_node.with_children(|t| {
                t.spawn((
                    Node {
                        position_type: PositionType::Relative,
                        top: Val::Px(load::TEXT_Y),
                        ..default()
                    },
                    Text::new(caption),
                    // Подпись двухстрочная (этап и проценты под ним), и обе
                    // строки центрируются: у оригинала элемент выровнен
                    // `halMiddle` (`gui.script:2490`), а не прижат влево.
                    TextLayout::justify(Justify::Center),
                    serif15.clone(),
                    TextColor(Color::srgba(cr, cg, cb, ca)),
                    LoadingText,
                ));
            });
        });
}

/// Ключи локали этапов (`data/locale/ru/misc.txt`): у оригинала полоса
/// называет, ЧТО именно сейчас делается.
const STAGE_TERRAIN: (&str, &str) = ("progressbar.generatingterrain", "Создание ландшафта...");
const STAGE_TEXTURES: (&str, &str) = ("progressbar.loadingtextures", "Загрузка текстур...");

/// Подпись экрана: этап и проценты (`_gui_ProcessProgressBar`,
/// `gui.script:2473-2482` — правило подписи в [`load::caption`]).
///
/// Два этапа, и оба названы словами оригинала:
///
/// 1. пока печётся земля — «Создание ландшафта...» без процентов: работа
///    одна, делить её не на что;
/// 2. дальше — «Загрузка текстур...» с процентами по объектам окружения.
///    Считаются они от `выставлено / (выставлено + ждут)`
///    ([`crate::envnodes::EnvRes::progress`]): узкое место здесь ровно то же,
///    что у оригинала под этой же подписью, — разбор моделей и текстур.
pub fn progress(
    res: Res<LoadingRes>,
    scene: Option<Res<crate::scene::SceneRes>>,
    env: Option<Res<crate::envnodes::EnvRes>>,
    atlas: Res<HudAtlasRes>,
    mut txt: Query<&mut Text, With<LoadingText>>,
) {
    if !res.shown {
        return;
    }
    let ground = scene.is_some_and(|s| s.ground_ready());
    let (stage, cur, max) = if ground {
        let (cur, max) = env.map_or((0, 0), |e| e.progress());
        (STAGE_TEXTURES, cur, max)
    } else {
        (STAGE_TERRAIN, 0, 0)
    };
    let wait = atlas.gui_text("progress.pleasewait", "Please wait...");
    let caption = load::caption(&wait, &atlas.misc_text(stage.0, stage.1), cur, max);
    for mut t in &mut txt {
        if t.0 != caption {
            t.0 = caption.clone();
        }
    }
}

/// Снять экран после сборки сцены или окончательного отказа загрузки.
pub fn hide(
    commands: Commands,
    res: ResMut<LoadingRes>,
    game: Res<crate::game::Game>,
    // `Option`, а не `Res`: сцена заводится командой в том же `OnEnter`, что и
    // экран (`main.rs`, `game_enter`), и на первом же кадре её может ещё не
    // быть — система, падающая на старте партии, дороже одной проверки.
    scene: Option<Res<crate::scene::SceneRes>>,
    env: Option<Res<crate::envnodes::EnvRes>>,
    roots: Query<Entity, With<LoadingRoot>>,
) {
    if !res.shown {
        return;
    }
    // При первом входе без снимка сцены не будет. Открываем HUD ошибки и F10.
    if game.state.is_terminal() || game.host_closed {
        clear(commands, res, roots);
        return;
    }
    if !scene.is_some_and(|scene| scene.ground_ready() && scene.units_ready()) {
        return;
    }
    // Деревья, камни и трава — часть той же картинки: без этого условия лес
    // дорастал бы уже в партии, на глазах у игрока (жалоба владельца
    // 2026-08-29).
    let Some(env) = env.filter(|e| e.env_complete()) else {
        return;
    };
    if let Some(t) = res.since {
        let (nodes, decor) = env.placed();
        info!(
            "загрузка партии: {:.1} с, окружение выставлено (узлов {nodes}, декора {decor})",
            t.elapsed().as_secs_f32()
        );
    }
    clear(commands, res, roots);
}

/// Снять экран и сбросить ожидание, в том числе при выходе в меню.
pub fn clear(
    mut commands: Commands,
    mut res: ResMut<LoadingRes>,
    roots: Query<Entity, With<LoadingRoot>>,
) {
    for e in &roots {
        commands.entity(e).despawn();
    }
    res.shown = false;
    res.scripted_army = false;
    res.since = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_snapshot_waits_only_for_scripted_armies_and_has_a_deadline() {
        let mut res = LoadingRes {
            shown: true,
            since: Some(std::time::Instant::now()),
            ..default()
        };
        assert!(!res.wait_for_army());
        res.scripted_army = true;
        assert!(res.wait_for_army());
        res.since = Some(std::time::Instant::now() - std::time::Duration::from_secs(2));
        assert!(!res.wait_for_army());
    }

    #[test]
    fn terminal_failure_unblocks_hud_before_scene_exists() {
        use net::{client::SnapshotError, ClientState};

        for (state, closed) in [
            (ClientState::SnapshotFailed(SnapshotError::Timeout), false),
            (ClientState::SnapshotFailed(SnapshotError::Invalid), false),
            (ClientState::Refused("slot occupied".into()), false),
            (ClientState::Live, true),
        ] {
            let mut app = App::new();
            let mut game = crate::game::Game::new();
            game.state = ClientState::Loading;
            app.insert_resource(game)
                .insert_resource(LoadingRes {
                    shown: true,
                    since: Some(std::time::Instant::now()),
                    ..default()
                })
                .add_systems(Update, hide);
            let root = app.world_mut().spawn(LoadingRoot).id();
            app.update();
            assert!(app.world().get::<LoadingRoot>(root).is_some());

            {
                let mut game = app.world_mut().resource_mut::<crate::game::Game>();
                game.state = state;
                game.host_closed = closed;
            }
            app.update();
            assert!(app.world().get_entity(root).is_err());
            let res = app.world().resource::<LoadingRes>();
            assert!(!res.shown);
            assert!(res.since.is_none());
        }
    }

    /// Бумажная плашка: запасной размер и множитель обязаны давать РОВНО те
    /// числа, что лежат в поставке. `header.paper.large` — 444×93
    /// (`hud.mat:487-488`), × 1.25 (`gui.script:2465`) = 555×116, и это
    /// Width/Height элемента `paper_background` в
    /// `hud/progressbar/bar.load.game.1024.1.cfg`. Разъедется — значит
    /// разъехались либо множитель, либо запасной размер.
    #[test]
    fn paper_size_matches_the_shipped_config() {
        let (w, h) = PAPER_FALLBACK;
        assert_eq!(w * load::PAPER_SCALE, 555.0, "Width = 555 в cfg");
        assert_eq!((h * load::PAPER_SCALE).round(), 116.0, "Height = 116 в cfg");
    }

    /// Сторож проводки (урок N-C30): экран показывается на входе в партию,
    /// гаснет ПО ГОТОВНОСТИ ЗЕМЛИ (а не по таймеру и не по кадру) и снимается
    /// при выходе в меню. Порвётся любая нить — вернётся чёрный провал или,
    /// наоборот, экран останется висеть поверх партии.
    #[test]
    fn loading_screen_is_wired_to_the_ground_stage() {
        let main = include_str!("main.rs");
        let me = include_str!("loading.rs");
        assert!(
            main.contains("loading::show,"),
            "экран не показывается на входе в партию"
        );
        assert!(
            main.contains("(loading::progress, loading::hide, perfprobe::restart)")
                && main.contains("run_if(in_state(AppState::Game))"),
            "экран некому гасить и некому подписывать"
        );
        assert!(
            main.contains("loading::clear,"),
            "экран не снимается при выходе в меню"
        );
        assert!(
            me.contains("scene.ground_ready()"),
            "гаснуть экран обязан по готовности ЗЕМЛИ — это и есть провал"
        );
        // ...и по готовности ОКРУЖЕНИЯ: без этого лес дорастает уже в партии,
        // на глазах у игрока (жалоба владельца 2026-08-29).
        assert!(
            me.contains("e.env_complete()"),
            "экран обязан ждать и деревья с травой, а не только землю"
        );
        let env = include_str!("envnodes.rs");
        assert!(
            env.contains("SPAWN_BUDGET_LOADING_MS"),
            "под экраном загрузки обход обязан брать кадр целиком"
        );
        // Курсор долгой операции — `crWait` (`gui.script:2493`), и его ветка
        // обязана стоять ПЕРВОЙ в дереве курсоров.
        let cur = include_str!("cursors.rs");
        let wait = cur.find("if loading.shown {").expect("ветки crWait нет");
        let edge = cur
            .find("if crate::camera::edge_active(")
            .expect("ветка края");
        let hover = cur
            .find("if hover.over || pause.open || hover.modal || hover.modal_mouse {")
            .expect("ветка GUI на месте");
        assert!(
            wait < edge && wait < hover,
            "долгая операция перебивает все ветки"
        );
    }
}
