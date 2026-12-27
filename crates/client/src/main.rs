//! cossacks-remake — играбельный клиент (веха M3, агенты A+B+C).
//!
//! Один exe для игрока: главное меню → Host (host & play: хост-поток в этом
//! же процессе + self-connect) или Join (IP:порт) → матч с настоящими
//! моделями (крауд-VAT, ADR-0010). Победа/поражение — баннер по миру, матч
//! продолжается для наблюдения; F10 — панель Disconnect/Resume/Quit.
//! Первый запуск без Steam-копии — экран пути (конфиг: см. config.rs).
//!
//! Конвенция координат (контракт для следующих агентов):
//! - мир сима 2D (x, y) лежит на плоскости XZ Bevy: sim (x, y) →
//!   `Vec3::new(x, 0.0, y)`; 1 мировая единица = 1 тайл = 1.0; ось Y — вверх;
//! - yaw юнита — `Quat::from_rotation_y(yaw)`, «перёд» модели — −Z Bevy
//!   (стандарт glTF); yaw считает `logic::yaw_from_dir`;
//! - камера — перспектива сверху под ФИКСИРОВАННЫМ наклоном 32° от горизонта
//!   (camera.cfg), без вращения; зум — по высоте 20..58 тайла.
//!
//! CLI (обходит меню, для стендов):
//! `cossacks-remake --connect ADDR:PORT [--name STR] [--side N]` — join;
//! `cossacks-remake --host [--per-side N] [--seed S]
//!  [--scenario battle|formation|archer|sandbox|match] [--set N] [--port P]
//!  [--name STR] [--auto]` — host & play (сценарий по умолчанию formation).
//! `--auto` вливает скриптованные атаки сценария: бой начинается сам, без
//! приказов игрока — так снимаются стенды (например `archer` для снарядов).
//! `--host --no-fog` запускает локальный стенд без тумана (N-C84b). В обычной партии
//! `Ctrl+F`, как у оригинала (`onshortcut.inc:1187`), ничего не делает, а
//! съёмке сцен туман нужно снимать — у оригинала это консольная команда `fow`.
//! `--map-type N` (0..8, 9 — «Случайно») задаёт «Тип карты» лобби для
//! `--scenario match`: 0 Суша (умолчание, карта сухая), 3 Острова, 8 Реки —
//! им снимается сцена `game.water` (задача П9). Число вне диапазона
//! отвергается разбором (`server::check_map_type`).
//! `--scenario match` — НАСТОЯЩАЯ партия (`docs/spec/start-layout.md`):
//! стартовые точки из масок оригинала (`asset-cache/startpoints.ron`), нации и
//! ресурсы умолчаний одиночной игры, `--set 0..13` — набор расстановки
//! (`additional.startingunits`; 0 = «По умолчанию», 18 крестьян).
//!
//! Управление: ЛКМ — выделение (клик/рамка, Shift — добавить, Ctrl/двойной
//! клик — все того же типа в кадре, Z/Ctrl+Z — тип в кадре/по карте), ПКМ —
//! Move, ПКМ по врагу или A+ПКМ — attack-move, S — стоп, G — стойка guard,
//! Q/E — поворот выделенных отрядов на ±45° на месте, Ctrl+0..9 / 0..9 —
//! группы (двойное нажатие / Space — камера на центр масс). Пан — ТОЛЬКО
//! стрелки + край экрана (8 px, углы 24×24) + СКМ; колесо — зум по высоте.
//! WASD не прокручивают (в оригинале заняты постройками/приказами).
//! F10 и кнопка «Меню игры» полосы ресурсов открывают меню матча, гася попутно
//! режим постановки; Escape сначала гасит активное и открывает меню, только
//! если гасить было нечего; повторное нажатие клавиши меню закрывает. Escape
//! в оригинале меню НЕ открывает вовсе — отступления `escape-opens-menu` и
//! `escape-cancels-before-menu` (решения владельца 2026-08-21,
//! `onshortcut.inc:865-883`). Alt+M — миникарта, P — палитра редактора.
//! Пока меню открыто, ввод принадлежит только ему: его полноэкранная маска
//! принимает мышь и поднимает общий гейт `resbar::UiHover`
//! (`docs/spec/editor-panel-and-menu-modality.md` §9), а стрелки камеры гасит
//! `camera::rig` по `PauseRes::open`. Стрелки — отступление
//! `menu-blocks-camera-arrows`: у оригинала они идут состоянием `OnCamera`
//! мимо перехвата шорткатов и при открытом меню камеру двигают
//! (`oncamera.inc:4-5`, `registershortcuts.inc:9-12`).

mod ambient;
mod bitfont;
mod brushes;
mod buildings;
mod camera;
mod config;
mod craters;
mod cursors;
mod editor;
mod endgame;
mod envnodes;
mod fow;
mod game;
mod hint;
mod hostctl;
mod hud;
mod hudatlas;
mod input;
mod particles;
mod pointer;
// Экран «Своя игра»: старт настоящей партии с выбором нации и опций.
mod lobby;
// Лента системных сообщений `gLogMessages` — `docs/spec/log-messages.md`.
mod loading;
mod logmsg;
mod marker;
mod menu;
mod migration;
mod minimap;
mod modal;
mod music;
// Кисть протяжки ПКМ (предпросмотр приказа) — `docs/spec/order-feedback.md`.
mod order_feedback;
mod paperwin;
mod pause;
mod perfprobe;
mod replay_menu;
mod replay_writer;
// Видимость перемирия: столбы `ptborder` и строки под миникартой —
// `docs/spec/match-options.md` §2.6.
mod peacetime;
mod projectiles;
mod render;
mod resbar;
mod save_replay;
mod scene;
// Экран «Настройки» и единое хранилище настроек на диске —
// `docs/spec/profile-settings.md`, `docs/spec/menu-screens.md` §6.3.
mod settings;
#[cfg(all(test, feature = "shadow-series"))]
mod shadow_series;
mod simthread;
mod sound;
mod statistics;
mod stats_flow;
mod ui;
mod unitpanel;
// Общий слой виджетов (`client.widgets`): кнопка, чекбокс, комбобокс, рамка.
// Первый потребитель — экран «Своя игра» ([`lobby`]); часть раскладочной
// математики (список, тултип, поле ввода) ещё ждёт своих экранов, поэтому
// dead_code разрешён на весь модуль.
#[allow(dead_code)]
mod widgets;
mod worldfx;
mod worldhud;

use bevy::ecs::{schedule::ScheduleConfigs, system::ScheduleSystem};
use bevy::prelude::*;
use std::net::{SocketAddr, ToSocketAddrs};
use std::path::PathBuf;

#[derive(States, Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppState {
    #[default]
    Menu,
    Game,
}

/// Сущности матча — сносятся при выходе в меню (OnExit(Game)).
#[derive(Component)]
pub struct GameEnt;

/// Папка Cossacks 3 (None — модели заменяются дисками-фолбэками).
#[derive(Resource)]
pub struct GameDirRes(pub Option<PathBuf>);

struct Args {
    connect: Option<String>,
    host: bool,
    test_battle: bool,
    editor: bool,
    name: String,
    side: Option<u8>,
    per_side: u32,
    /// Набор стартовой расстановки партии (`--scenario match`), 0..13.
    set: u8,
    seed: Option<u64>,
    scenario: server::Scenario,
    port: u16,
    /// Влить скриптованные атаки сценария (иначе бой начинают игроки).
    auto: bool,
    /// «Тип карты» лобби 0..8 для `--host --scenario match` (0 — Суша).
    map_type: u8,
    /// «Сезон» карты (`gen.season`): 0 «Лето», 2 «Зима», 3 «Пустыня». Экран
    /// лобби задаёт его сам; ключ нужен стендам и съёмке сцен — зимний кадр
    /// иначе не снять (кирпич N-C43).
    season: i8,
    /// Погасить туман войны в партии флагом запуска (кирпич N-C84b, решение
    /// владельца 04.09). У оригинала это консольная команда `fow`
    /// (`miscext2.script:3009-3020`), которая эмулирует `Ctrl+F` под
    /// условием `onshortcut.inc:1187`; консоли у нас нет, а `Ctrl+F` в
    /// обычной партии, как и у оригинала, не делает ничего. Флаг локальный:
    /// в сетевую партию не течёт, в лог запуска пишется явно.
    no_fog: bool,
}

fn parse_args(mut it: impl Iterator<Item = String>) -> anyhow::Result<Args> {
    let mut args = Args {
        connect: None,
        host: false,
        test_battle: false,
        editor: false,
        name: "player".into(),
        side: None,
        per_side: 60,
        set: 0,
        seed: None,
        scenario: server::Scenario::Formation,
        port: 7777,
        auto: false,
        map_type: 0,
        season: sim::start::SEASON_SUMMER,
        no_fog: false,
    };
    while let Some(a) = it.next() {
        let mut take = |name: &str| -> anyhow::Result<String> {
            it.next()
                .ok_or_else(|| anyhow::anyhow!("ожидалось значение после {name}"))
        };
        match a.as_str() {
            "--connect" => args.connect = Some(take(&a)?),
            "--host" => args.host = true,
            "--test-battle" => args.test_battle = true,
            "--editor" => args.editor = true,
            "--name" => args.name = take(&a)?,
            "--side" => args.side = Some(take(&a)?.parse()?),
            "--per-side" => args.per_side = take(&a)?.parse()?,
            "--set" => args.set = server::check_set(take(&a)?.parse()?)?,
            "--seed" => args.seed = Some(take(&a)?.parse()?),
            "--scenario" => args.scenario = take(&a)?.parse()?,
            "--port" => args.port = take(&a)?.parse()?,
            "--auto" => args.auto = true,
            "--no-fog" => args.no_fog = true,
            // «Тип карты» (0..8, 9 — «Случайно») для host & play: экран лобби
            // задаёт его сам, а стендам и съёмке сцен нужен ключ (задача П9).
            // Диапазон проверяется здесь же: `terrain_folder` на числе вне
            // таблицы молча отдаёт «Сушу», и опечатка стоила бы кадра.
            "--map-type" => args.map_type = server::check_map_type(take(&a)?.parse()?)?,
            // «Сезон» (0/2/3, тег 1 не используется никогда —
            // `showcustomgame.inc:173-204`). «Случайно» ключом не даём: кадр
            // сцены обязан быть воспроизводимым.
            "--season" => {
                let v: i8 = take(&a)?.parse()?;
                anyhow::ensure!(
                    [
                        sim::start::SEASON_SUMMER,
                        sim::start::SEASON_WINTER,
                        sim::start::SEASON_DESERT,
                    ]
                    .contains(&v),
                    "--season: 0 лето, 2 зима, 3 пустыня (получено {v})"
                );
                args.season = v;
            }
            other => anyhow::bail!("неизвестный аргумент: {other}"),
        }
    }
    if args.test_battle {
        anyhow::ensure!(
            !args.editor && !args.host && args.connect.is_none(),
            "--test-battle запускает отдельную одиночную игру"
        );
        args.host = true;
    }
    anyhow::ensure!(
        !(args.host && args.connect.is_some()),
        "--host и --connect несовместимы"
    );
    anyhow::ensure!(
        !args.no_fog || (args.host && !args.editor),
        "--no-fog доступен только с --host для локальной съёмки"
    );
    Ok(args)
}

/// Только стартовая партия CLI. Обычный --host слушает все интерфейсы,
/// стенд без тумана — только 127.0.0.1 (UdpServerTransport::bind).
fn configure_capture(app: &mut App, host: &mut server::HostArgs, no_fog: bool) {
    if !no_fog {
        return;
    }
    host.lan = false;
    app.init_resource::<fow::FowRes>();
    app.world_mut().resource_mut::<fow::FowRes>().switch = Some(false);
    println!("туман войны: погашен флагом --no-fog (локальная съёмка, LAN отключена)");
}

fn resolve_addr(label: &str) -> anyhow::Result<SocketAddr> {
    label
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| anyhow::anyhow!("адрес {label} не разрешился"))
}

/// Назначение interface|minimap получает тег −1 и обходит PressState итога
/// (registershortcuts.inc:217, onshortcut.inc:157,197,504–508). Меню и настройки
/// уже учтены в hover. Для итога Alt+M нужен до его обработки клавиш.
/// Обычный Alt+M ждёт переключения меню матча в game_modal_input_gate.
fn game_input_gate() -> ScheduleConfigs<ScheduleSystem> {
    (
        resbar::hover,
        stats_flow::capture,
        minimap::hotkey
            .run_if(|banner: Option<Res<hud::BannerRes>>| banner.is_some_and(|b| b.sim_paused())),
        endgame::keys,
    )
        .chain()
}

/// Захват ввода на обоих переходах меню действует и на хоткей миникарты.
fn game_modal_input_gate() -> ScheduleConfigs<ScheduleSystem> {
    (
        migration::input.run_if(resource_exists::<game::NetRes>),
        resbar::menu_button
            .run_if(stats_flow::closed)
            .after(pause::toggle),
        input::modal_world_gate,
        minimap::hotkey
            .run_if(|banner: Option<Res<hud::BannerRes>>| banner.is_some_and(|b| !b.sim_paused())),
    )
        .chain()
}

fn main() -> anyhow::Result<()> {
    if replay_writer::worker()? {
        return Ok(());
    }
    let args = parse_args(std::env::args().skip(1))?;
    replay_writer::start(server::ReplayWriter::new()?)?;
    client_app(args, DefaultPlugins.build())?.run();
    // После возврата из runner уничтожены и HostGuard, и поток симуляции.
    replay_writer::shutdown()
}

fn client_app(args: Args, defaults: bevy::app::PluginGroupBuilder) -> anyhow::Result<App> {
    let game_dir = config::resolve_game_dir();
    match &game_dir {
        Some(d) => println!("папка Cossacks 3: {}", d.display()),
        None => println!(
            "папка Cossacks 3 не найдена: юниты будут дисками \
             (меню первого запуска подскажет путь; см. также COSSACKS3_DIR)"
        ),
    }
    let first_run = game_dir.is_none();
    // Настройки читаются с диска ДО сборки App: громкости и скорости
    // прокрутки должны быть на месте у первого же кадра — как
    // `_profile_LoadUserProfile` перед созданием интерфейса
    // (`profile.script:729-737`).
    let store = settings::load();
    perfprobe::configure_shadow_map(store.video.shadow_map.texels());

    let mut app = App::new();
    app.add_plugins(defaults.set(WindowPlugin {
        close_when_requested: false,
        primary_window: Some(Window {
            title: "Cossacks Remake".into(),
            // Стартовое состояние — вкладка «Видео» настроек (N-C20c,
            // `settings::VideoOptions`); рычаги замера (`CR_VSYNC`,
            // `CR_PRESENT`, `CR_WINDOW`, `CR_FRAME_LATENCY`) перебивают его
            // без пересборки, `settings::apply_video` держит эти же поля в
            // живой сессии.
            resolution: {
                // Размер окна не зависит от последнего эксклюзивного
                // видеорежима. Его запросит apply_video по списку монитора.
                let (w, h) = settings::DEFAULT_RESOLUTION;
                bevy::window::WindowResolution::new(w, h)
            },
            present_mode: perfprobe::present_mode(store.video.vsync),
            desired_maximum_frame_latency: perfprobe::frame_latency(),
            mode: perfprobe::window_mode(store.video.display_mode.window_mode()),
            ..default()
        }),
        primary_cursor_options: Some(bevy::window::CursorOptions {
            grab_mode: bevy::window::CursorGrabMode::None,
            ..default()
        }),
        ..default()
    }))
    .add_plugins(render::VatRenderPlugin)
    .add_plugins(render::tone::TonePlugin)
    // FPS в HUD: критерий вехи «60 FPS на 2×5000» должен быть виден глазами.
    .add_plugins(bevy::diagnostic::FrameTimeDiagnosticsPlugin::default())
    // Та же сторона, из которой специализация материалов выводит шаг тени.
    .insert_resource(bevy::light::DirectionalLightShadowMap {
        size: perfprobe::shadow_map_size().max(1) as usize,
    })
    .insert_resource(ClearColor(Color::srgb(0.10, 0.11, 0.09)))
    // Атлас HUD — один на процесс: он не зависит ни от матча, ни от
    // редактора, а системы OnEnter(Game) должны видеть его сразу.
    .insert_resource(hudatlas::HudAtlasRes::load(game_dir.as_deref()))
    .insert_resource(resbar::UiHover::default())
    // Счётчики незанятых крестьян и шахт полосы ресурсов: пересчёт каждый
    // второй кадр (`resbar::idle_scan`), читают кнопки полосы и `resbar::update`.
    .init_resource::<resbar::IdleRes>()
    // Поле высот карты для посадки объектов на землю: живёт с запуска, чтобы
    // системы редактора и меню не падали на отсутствующем ресурсе; матч
    // заводит его заново (`game_enter`) и заполняет в `scene::setup_field`.
    .init_resource::<scene::ReliefRes>()
    .insert_resource(minimap::MinimapRes::default())
    .init_resource::<minimap::AlarmWatch>()
    // Набор курсоров игры — один на процесс (грузится при входе в матч).
    .insert_resource(cursors::CursorSet::default())
    // Кисти под объектами (кольца принадлежности и выделения) — тоже один
    // набор на процесс, грузится при входе в матч.
    .insert_resource(brushes::BrushRes::default())
    // Опция профиля «Подсветка воинов» (`bbrushunderunit`, умолчание — Вкл):
    // гасит все кисти разом. Значение приезжает из хранилища настроек,
    // писатель один — `settings::apply`.
    .insert_resource(store.brush)
    // Кисть протяжки ПКМ: материалы `stretch.*` — тоже набор на процесс.
    .insert_resource(order_feedback::OrderBrush::default())
    // Режимы-защёлки ввода (`A` — атака по земле, `G` — охрана): их читают
    // ввод, курсор и меню (Escape/F10 гасят).
    .insert_resource(input::OrderModes::default())
    .init_resource::<pointer::PointerAvailability>()
    // Сработавшие шорткаты кадра: одна машинка сличения на процесс, как у
    // движка (`FUN_007704c8` крутит единственный список менеджера).
    .init_resource::<input::FiredShortcuts>()
    // Ползунки скоростей профиля (прокрутка стрелками, краем, СКМ, колесо):
    // приезжают из хранилища настроек, писатель один — `settings::apply`.
    .insert_resource(store.scroll)
    // «Игровые настройки» правой колонки вкладки «Управление» (скорость игры,
    // автосейв, непрерывное производство, Z по всем типам) — тот же путь.
    .insert_resource(store.game)
    // Панель выделения живёт с матча, но ресурс поднимаем сразу: системы
    // Update читают его через Res, а OnEnter(Game) отрабатывает позже.
    .insert_resource(unitpanel::PanelRes::default())
    .insert_resource(hint::HintRes::default())
    .insert_resource(music::MusicRes::load(game_dir.as_deref()))
    .insert_resource(ambient::AmbientRes::load(game_dir.as_deref()))
    .init_resource::<loading::LoadingRes>()
    // Очередь интерфейсных звуков команд (construct/cancel) — процессная.
    .insert_resource(sound::UiSoundQueue::default())
    // Банк интерфейсных звуков поднимаем ПУСТЫМ здесь, а наполняет его
    // `sound::ui_setup` в Startup. Причина — порядок Bevy: при CLI-запуске
    // (`--host`/`--editor`) стартовое состояние сразу Game, и OnEnter(Game)
    // отрабатывает РАНЬШЕ Startup. `sound::setup` берёт банк по `ResMut`, и без
    // этой строки он падал валидацией параметра («Resource does not exist»),
    // утаскивая за собой SoundBank и обе звуковые системы партии: клиент,
    // запущенный из командной строки, умирал на первом кадре.
    .insert_resource(sound::UiSoundBank::default())
    // Громкости профиля (`profile.script:11-16`) — применённые значения
    // «движка»; хранилище и экран настроек правят их через `settings::apply`.
    .insert_resource(store.sound)
    // Единое глобальное хранилище настроек на машину (improvements
    // `settings-global-single-store`) и состояние экрана «Настройки».
    .insert_resource(store)
    .insert_resource(settings::SettingsScreen::default())
    .insert_resource(GameDirRes(game_dir))
    .insert_resource(menu::MenuState::new(first_run))
    // Выбор экрана «Своя игра» переживает выход из партии в меню.
    .insert_resource(lobby::LobbyState::default())
    .insert_resource(pause::PauseRes::default())
    .insert_resource(hud::BannerRes::default())
    // Лента сообщений: ресурс поднимаем пустым здесь по той же причине, что и
    // банк звуков — при CLI-запуске OnEnter(Game) отрабатывает раньше Startup,
    // а систему `logmsg::tick` валидация параметров без ресурса убила бы.
    .insert_resource(logmsg::LogRes::default())
    .add_systems(
        OnEnter(AppState::Menu),
        (menu::enter, menu::restart).chain(),
    )
    .add_systems(
        OnExit(AppState::Menu),
        (menu::exit, music::clear_all, ambient::clear_all),
    )
    .add_systems(
        OnEnter(AppState::Game),
        (
            game_enter,
            camera::setup,
            hud::setup,
            migration::setup,
            input::setup_overlay,
            pause::setup,
            sound::setup,
            music::enter_game,
            resbar::setup,
            minimap::setup,
            (unitpanel::setup, unitpanel::setup_market),
            editor::setup.run_if(resource_exists::<menu::PendingSession>),
            cursors::setup,
            brushes::setup,
            order_feedback::setup,
            logmsg::setup,
            peacetime::setup,
            // Окно итога партии: строится скрытым, показывается по той же
            // связке, что пауза итога (`doprogress.inc:546`).
            endgame::setup,
            // Экран загрузки — последним в кортеже: он должен лечь ПОВЕРХ
            // всего, что заводит партия (у нас поверх — по `GlobalZIndex`).
            loading::show,
        ),
    )
    // Сличение раскладки — в PreUpdate и БЕЗ условия состояния: у движка эта
    // машинка крутится всегда, а экран и модальность гасят действие, а не
    // сличение (`onshortcut.inc:157-191`). После `InputSystems`, иначе уровень
    // клавиш был бы прошлокадровым; до всего Update — потребители читают
    // готовый список.
    .add_systems(
        PreUpdate,
        input::shortcuts
            .after(bevy::input::InputSystems)
            .after(bevy::ui::UiSystems::Focus),
    )
    .add_systems(
        PreUpdate,
        (pointer::update, input::cancel_pointer_on_blur)
            .chain()
            .after(bevy::input::InputSystems)
            .before(bevy::ui::UiSystems::Focus),
    )
    // Зонд кадра (N-P2): границы — в First и Last, чтобы окно накрывало ВЕСЬ
    // кадр, а не только цепочку партии, и чтобы конец гарантированно шёл
    // ПОСЛЕ всех отметок: кортежи внутри Update между собой не сцеплены, и
    // `end` в кортеже паузы уезжал вперёд трёх последних отметок.
    .add_systems(First, perfprobe::begin.run_if(in_state(AppState::Game)))
    .add_systems(
        First,
        (
            hostctl::close_window,
            hostctl::poll_stop.run_if(resource_exists::<hostctl::PendingStop>),
        )
            .chain(),
    )
    .add_systems(Last, perfprobe::end.run_if(in_state(AppState::Game)))
    .add_systems(Last, replay_writer::report_errors)
    .add_systems(
        OnExit(AppState::Game),
        (
            game_exit,
            music::clear_all,
            ambient::clear_all,
            loading::clear,
            perfprobe::report,
        ),
    )
    // Музыка живёт поверх состояний (меню/партия): один поток на процесс.
    .add_systems(
        Update,
        (music::drive.after(minimap::alarm_watch), music::ramp).chain(),
    )
    // Эмбиент считается и ведётся тем же порядком, что музыка: расчёт
    // громкостей, затем фейд (`doambientsound.inc` + `gui.script:3234`).
    .add_systems(Update, (ambient::drive, ambient::ramp).chain())
    // Снять заставку после проверки корней юнитов именно текущего снимка.
    .add_systems(
        Update,
        (loading::progress, loading::hide, perfprobe::restart)
            .chain()
            .after(perfprobe::mark_units)
            .run_if(in_state(AppState::Game)),
    )
    .add_systems(
        Update,
        endgame::sync
            .after(hud::outcome_pause)
            .before(bitfont::rebuild)
            .run_if(in_state(AppState::Game)),
    )
    .add_systems(
        Update,
        (save_replay::update, statistics::draw)
            .chain()
            .after(stats_flow::input)
            .before(bitfont::rebuild)
            .run_if(in_state(AppState::Game)),
    )
    // Бумажная рама пересобирается по ИЗМЕРЕННОМУ размеру окна, поэтому
    // отдельной системой и после раскладки предыдущего кадра.
    .add_systems(Update, paperwin::sync)
    .add_systems(
        Update,
        (modal::build, modal::scale)
            .chain()
            .after(settings::sync)
            .after(pause::buttons)
            .before(bitfont::rebuild),
    )
    // Интерфейсные звуки — процессные (клики есть и в меню).
    .add_systems(Startup, sound::ui_setup)
    .add_systems(Update, sound::ui_click.after(settings::slider_drag))
    // Звуки выделения/достройки/команд — только в партии.
    //
    // `sound::selection` — СТРОГО после ввода: заявку на звук взводит
    // отпускание ЛКМ в `input::select_system` (`onmousedown.inc:389, 440-441`),
    // и отыграть её нужно по набору, который эта же протяжка только что
    // поймала, тем же кадром (гаснет заявка в конце кадра, `doprogress.inc:215`).
    .add_systems(
        Update,
        (
            sound::selection.after(input::select_system),
            sound::building_done,
            sound::ui_queue,
        )
            .run_if(in_state(AppState::Game)),
    )
    // Экран настроек живёт ПОВЕРХ обоих состояний (главное меню и матч):
    // вход из меню — кнопка «Настройки», из матча — кнопка меню Esc/F10.
    // Порядок внутри: сборка дерева → клики → клавиши → ползунок → применение.
    .add_systems(
        Update,
        (
            settings::sync,
            widgets::scroll_widgets,
            settings::remember_hotkey_scroll,
            settings::buttons,
            // N-C20d: захват клавиши переназначения — ДО `settings::keys`,
            // иначе `Escape` во время ожидания заодно закрыл бы весь экран.
            settings::hotkey_capture,
            settings::hotkey_right_click,
            settings::keys,
            settings::resolution_timeout,
            settings::slider_drag,
            settings::slider_positions,
            settings::apply,
            settings::apply_video,
        )
            .chain(),
    )
    .add_systems(
        Update,
        (
            ui::button_colors,
            // Одетые кнопки (меню матча и далее статистика) меняют не цвет,
            // а материал состояния — `btn.<base>.<state>` оригинала.
            ui::button_skins,
            widgets::combo_hover.before(bitfont::rebuild),
            (
                hint::hover.after(unitpanel::update),
                bitfont::rebuild,
                hint::fade,
            )
                .chain(),
            // Слой виджетов: перекраска кнопок по состоянию и переключение
            // чекбоксов. Пустой запрос без виджетов — no-op (фундамент лобби).
            widgets::update_buttons,
            widgets::checkbox_toggle,
        ),
    )
    .add_systems(
        Update,
        (
            lobby::room_poll,
            menu::sync_screen,
            replay_menu::input,
            // Экран «Своя игра» строит себя сам: он пересобирается на каждую
            // правку выбора (раскрытый комбобокс — тоже правка).
            lobby::sync,
            ui::field_click,
            lobby::room_chat,
            ui::field_input,
            menu::buttons,
            menu::internet::button_focus,
            lobby::buttons,
            // Флажок цвета — не кнопка: ПКМ у него своё значение, поэтому
            // клик ловится геометрией (`eventcustomgame.inc:193-241`).
            lobby::color_clicks,
            menu::host_poll,
            ui::field_render,
            menu::status_text,
        )
            .chain()
            // Закрытие настроек в этом же кадре не пропускает ввод в меню.
            .before(settings::sync)
            .run_if(not(resource_exists::<hostctl::PendingStop>))
            .run_if(in_state(AppState::Menu)),
    )
    .add_systems(
        Update,
        (
            // Два кортежа вместо одного: у кортежа систем Bevy предел арности.
            (
                (
                    // Часы ленты сообщений — раньше всех, кто в неё пишет
                    // (клик по клетке панели, детектор мира): у строк кадра
                    // должно быть одно `now`. Гейт интерфейса считается сразу
                    // за ними: `UiHover` — один ответ на «ввод принадлежит
                    // GUI?» для мира, камеры, курсоров и хоткеев (как
                    // GetGUIElementUnderMouse).
                    // N-P25: отметка головы цепочки. Всё, что успело
                    // случиться в `Update` до неё (несцепленные системы
                    // музыки, настроек, шрифтов, паузы и сам разгон
                    // планировщика), уходит в отдельный отрезок — иначе оно
                    // сливается с «вводом» и виновника спайка не видно.
                    (perfprobe::mark_update_head, logmsg::tick, game_input_gate()).chain(),
                    game_modal_input_gate(),
                    editor::hover_system,
                    editor::palette_hotkey,
                    editor::palette_buttons,
                    editor::place_system.run_if(scene::unit_input_ready),
                    input::prune_selection,
                    // Клик по сетке — ДО мирового ввода: он же решает, ушёл
                    // ли ЛКМ/ПКМ в панель или в мир.
                    // У формы передачи своя полноэкранная маска даже после
                    // Escape. Геометрические клики обходят FocusPolicy.
                    (
                        (
                            unitpanel::click_market,
                            unitpanel::click,
                            unitpanel::place,
                            unitpanel::wall_input,
                        )
                            .chain()
                            .run_if(endgame::closed),
                        // Клавиатурный вход в постройку подчиняется тому же
                        // запрету приказов в повторе, что и мышь.
                        unitpanel::build_hotkey,
                    )
                        .chain()
                        .run_if(replay_menu::playing)
                        .run_if(stats_flow::closed)
                        .run_if(scene::unit_input_ready)
                        .run_if(pause::trade::closed),
                    // Миникарта сама сбрасывает захваченные модальным UI жесты.
                    // Нужен вызов и на кадрах модальных экранов, до мирового ввода.
                    minimap::click.run_if(scene::unit_input_ready),
                    // Счётчики незанятых и их кнопки — ДО разбора шорткатов:
                    // кнопка полосы поднимает шорткат (`EmulateGUIShortcut`),
                    // и он обязан сработать в ЭТОМ же кадре.
                    resbar::idle_scan,
                    resbar::idle_buttons
                        .run_if(stats_flow::closed)
                        .run_if(scene::unit_input_ready),
                    input::select_system.run_if(scene::unit_input_ready),
                    // Зонд кадра (N-P2): пары «система + отметка» собраны в
                    // подцепочки, потому что у кортежа систем Bevy предел
                    // арности, а цепочка партии и без зонда у него на грани.
                    (
                        input::orders_system
                            .run_if(scene::unit_input_ready)
                            .run_if(stats_flow::closed)
                            .run_if(replay_menu::playing),
                        replay_menu::control
                            .after(pause::toggle)
                            .run_if(resource_exists::<replay_menu::Watching>),
                        perfprobe::mark_input,
                        game::pump,
                        migration::adopt,
                        input::prune_selection,
                        perfprobe::mark_pump,
                    )
                        .chain(),
                    // Сначала установить новый рельеф и его полотно тумана.
                    (scene::setup_field, perfprobe::mark_field).chain(),
                    // Туман — сразу после поля и ДО рендер-систем: по нему
                    // они гасят объекты и правят интерфейс в этом же кадре.
                    // Маску в материалы раздаёт `render::sync_fog_veil` уже в
                    // `PostUpdate` — после всех, кто материалы рождает.
                    (fow::update, perfprobe::mark_fow).chain(),
                    // Сборка VAT — отдельным отрезком: она грузит и строит
                    // ассеты классов и стоит секунды на первом появлении.
                    (
                        render::setup_vat,
                        perfprobe::mark_vat,
                        camera::rig,
                        editor::camera_start,
                        perfprobe::mark_camera,
                    )
                        .chain(),
                )
                    .chain(),
                (
                    (
                        scene::sync_units,
                        render::wheels::roll,
                        // Отсечение теневых caster'ов — сразу за юнитами, в
                        // том же отрезке зонда: оно читает их слоты (N-P16).
                        scene::sync_unit_shadows,
                        perfprobe::mark_units,
                    )
                        .chain(),
                    // Теневой объём — по текущей высоте камеры (N-C75); до
                    // PostUpdate, где Bevy пересобирает каскады.
                    scene::sync_shadow_volume,
                    (scene::sync_corpses, scene::sync_shipyards).chain(),
                    projectiles::sync_projectiles,
                    projectiles::sync_bursts,
                    craters::sync,
                    marker::sync_markers,
                    marker::sync_rally,
                    // Столбы границ — по той же сетке владения, что и правила
                    // перемирия в ядре; исчезают в тик его истечения.
                    peacetime::sync_borders,
                    order_feedback::sync,
                    (
                        // Прогрев моделей построек вне потока кадра (N-P21) —
                        // ПЕРЕД синхронизацией и призраком: класс, который
                        // прогрев успел залить, они возьмут из кэша.
                        buildings::warm_buildings,
                        buildings::sync_buildings,
                        buildings::balloon::sync,
                        buildings::animate_building_details,
                        perfprobe::mark_buildings,
                    )
                        .chain(),
                    // Эффекты мира — сразу после зданий: взрыв ставит слот
                    // смерти этого же кадра, дым идёт по свежему hp.
                    (
                        worldfx::advance_debris,
                        particles::sync.after(buildings::sync_buildings),
                    )
                        .chain(),
                    worldfx::sync_building_smoke,
                    (envnodes::sync_env_nodes, perfprobe::mark_env).chain(),
                    buildings::sync_build_preview,
                    buildings::sync_wall_preview,
                    brushes::sync_building_brush,
                    worldhud::sync_hp_bars,
                    worldhud::sync_deposit_icons,
                    (render::upload_instances, perfprobe::mark_scene).chain(),
                )
                    .chain(),
                (
                    input::overlay_system,
                    editor::palette_sync,
                    resbar::layout,
                    resbar::update,
                    // Детектор тревоги — ДО перерисовки тела: вспышка садится
                    // на миникарту в том же кадре, что и просевшее hp.
                    minimap::alarm_watch,
                    (minimap::update, perfprobe::mark_minimap).chain(),
                    // Переназначения клавиш → подсказки панели (N-C114), до
                    // пересборки панели в этом же кадре.
                    unitpanel::sync_hotkey_hints,
                    (unitpanel::update, unitpanel::update_market).chain(),
                    editor::tooltip_system,
                    editor::hud_tweak,
                    hud::outcome_pause.run_if(replay_menu::playing),
                    hud::update,
                    // Лента: детектор переходов мира, затем отрисовка — обе
                    // после `game::pump` (снимок мира этого кадра) и после
                    // клика по панели (её отказы тоже идут строкой).
                    logmsg::detect,
                    (logmsg::render, perfprobe::mark_hud).chain(),
                    // Блок под миникартой: длительность партии и остаток
                    // перемирия (`showeditorinfo.inc:524-535`).
                    peacetime::sync_info,
                    cursors::update,
                    sound::play,
                    sound::footsteps,
                )
                    .chain(),
            )
                .chain(),
            (
                // Escape/F10 при открытом экране настроек до меню матча не
                // доходят: `gbool_gui_ignoreonshortcut` глушит шорткаты
                // (`eventsettings.inc:14`), а Escape там — «Отмена».
                // Порядок закреплён явно: `settings::keys` отрабатывает первой
                // и СЪЕДАЕТ клавишу, поэтому Escape, закрывший настройки, не
                // закрывает заодно меню матча под ними.
                // Окно итога модальное и съедает Escape раньше меню матча
                // (`eventendgame.inc:70`): порядок закреплён так же, как у
                // экрана настроек.
                pause::toggle
                    .run_if(settings::is_closed)
                    .after(settings::keys)
                    .after(endgame::keys)
                    .before(minimap::click)
                    .before(hud::outcome_pause),
                // Чёрная маска меню гаснет, пока поверх открыты настройки
                // (`eventmenu.inc:72-74` / `eventsettings.inc:791-797`).
                pause::mask_under_settings,
                pause::surrender_visibility,
                // Серость «Передать ресурсы» — ДО обработки кликов: маркер
                // `UiDisabled` этого кадра решает, съедается ли нажатие.
                pause::trade_availability,
                pause::buttons.run_if(not(resource_exists::<hostctl::PendingStop>)),
                // На кадре Exit сначала поглотить клик маской формы.
                pause::trade::update.after(input::orders_system),
                stats_flow::input
                    .after(hud::outcome_pause)
                    .run_if(not(resource_exists::<hostctl::PendingStop>)),
                minimap::visibility.after(resbar::menu_button),
                // Единственный писатель паузы симуляции (меню + баннер итога).
                pause::sim_pause.after(hud::outcome_pause),
                replay_menu::finish.run_if(resource_exists::<replay_menu::Watching>),
            )
                .chain(),
        )
            .run_if(in_state(AppState::Game)),
    );
    // Зонд кадра (N-P2/N-P2b): ресурс всегда, счётчик пайплайнов в
    // рендер-мире — только когда зонд включён переменной CR_FRAME_SPIKES.
    perfprobe::install(&mut app);
    // Шрифт — до первого StateTransition: OnEnter стартового состояния
    // исполняется раньше Startup-систем.
    ui::insert_font(&mut app);
    // Родные растровые шрифты (client.native-fonts): атласы строим сейчас,
    // пока Assets<Image> доступны через world_mut.
    let font_dir = app.world().resource::<GameDirRes>().0.clone();
    bitfont::insert_fonts(&mut app, font_dir.as_deref());

    // CLI-режимы обходят меню: стартовое состояние сразу Game.
    if args.editor {
        // Редактор с CLI (смоук-тесты): sandbox-хост + self-connect.
        editor::ensure_specs(&app.world().resource::<GameDirRes>().0.clone());
        let seed = args.seed.unwrap_or_else(menu::random_seed);
        let host_args = server::HostArgs {
            port: 7778,
            saves: None,
            scenario: server::Scenario::Sandbox,
            game_speed: 1,
            per_side: 0,
            set: 0,
            ticks: 0,
            seed,
            auto: false,
            record: PathBuf::from("matches"),
            lan: false,
            lobby: server::MatchLobby::default(),
        };
        println!("редактор: sandbox seed={seed} порт {}", host_args.port);
        let handle = hostctl::HostHandle::spawn(host_args, hostctl::HostMode::Solo);
        handle.wait_listening(std::time::Duration::from_secs(5))?;
        app.insert_resource(menu::PendingSession {
            addr: ([127, 0, 0, 1], 7778).into(),
            label: "127.0.0.1:7778".into(),
            name: "editor".into(),
            side: Some(0),
            editor: true,
            // Выбора цвета у редактора нет — умолчание карты
            // (`_map_ResetMapPlayer`, map.script:123, 136-137).
            colors: client::logic::playercolor::default_colors(),
        });
        app.insert_resource(hostctl::HostGuard(handle));
        app.insert_state(AppState::Game);
    } else if let Some(addr_label) = args.connect.clone() {
        let addr = resolve_addr(&addr_label)?;
        println!("подключаюсь к {addr_label} как {:?}", args.name);
        app.insert_resource(menu::PendingSession {
            addr,
            label: addr_label,
            name: args.name.clone(),
            side: args.side,
            editor: false,
            colors: client::logic::playercolor::default_colors(),
        });
        app.insert_state(AppState::Game);
    } else if args.host {
        let (mut host_args, mode) = if args.test_battle {
            (
                server::HostArgs::test_battle(args.seed.unwrap_or(42)),
                hostctl::HostMode::Solo,
            )
        } else {
            let seed = args.seed.unwrap_or_else(menu::random_seed);
            let host = server::HostArgs {
                port: args.port,
                saves: None,
                scenario: args.scenario,
                game_speed: server::DEFAULT_MATCH_SPEED,
                per_side: args.per_side,
                set: args.set,
                ticks: 0,
                seed,
                // По умолчанию бой начинают игроки (фильтр скриптованных Move);
                // --auto нужен стендам: сценарий отыгрывает себя сам.
                auto: args.auto,
                record: PathBuf::from("matches"),
                lan: true, // 0.0.0.0: друг заходит по IP хоста
                // CLI-стенду хватает умолчаний лобби (Австрия против Франции);
                // выбор наций живёт на экране «Своя игра» ([`lobby`]). Ключом
                // задаётся только «Тип карты» — им снимается сцена воды (П9).
                lobby: server::MatchLobby {
                    terrain_type: args.map_type,
                    season: args.season,
                    ..server::MatchLobby::default()
                },
            };
            (host, hostctl::HostMode::Multiplayer)
        };
        configure_capture(&mut app, &mut host_args, args.no_fog);
        let seed = host_args.seed;
        // У партии свои параметры: per_side ей не нужен (состав задаёт набор
        // расстановки), а набор — нужен.
        if host_args.scenario == server::Scenario::Match {
            lobby::prepare_match(app.world().resource::<GameDirRes>());
            println!(
                "host & play: партия (match) набор={} seed={} порт {}",
                host_args.set, seed, host_args.port,
            );
        } else {
            println!(
                "host & play: {} per_side={} seed={} порт {} auto={}",
                host_args.scenario.name(),
                host_args.per_side,
                seed,
                host_args.port,
                host_args.auto,
            );
        }
        app.world_mut()
            .resource_mut::<loading::LoadingRes>()
            .scripted_army = matches!(
            host_args.scenario,
            server::Scenario::Battle | server::Scenario::Archer
        ) && host_args.per_side as usize > scene::UNIT_BATCH / 2;
        let handle = hostctl::HostHandle::spawn(host_args, mode);
        let port = handle
            .wait_listening(std::time::Duration::from_secs(5))?
            .port();
        app.insert_resource(menu::PendingSession {
            addr: ([127, 0, 0, 1], port).into(),
            label: format!("127.0.0.1:{port}"),
            name: args.name.clone(),
            side: Some(0),
            editor: false,
            // CLI-стенд: экрана выбора цвета нет — умолчание карты.
            colors: client::logic::playercolor::default_colors(),
        });
        app.insert_resource(hostctl::HostGuard(handle));
        app.insert_state(AppState::Game);
    } else {
        app.init_state::<AppState>(); // меню
    }

    Ok(app)
}

/// Вход в матч или просмотр проверенной локальной записи.
fn game_enter(
    mut commands: Commands,
    game_dir: Option<Res<GameDirRes>>,
    pending: Option<Res<menu::PendingSession>>,
    replay: Option<Res<replay_menu::PendingReplay>>,
    mut link: Option<ResMut<lobby::RoomLink>>,
    host: Option<Res<hostctl::HostGuard>>,
) {
    // У гостя LAN и зрителя реплея нет локального хост-потока. Подготовить
    // спеки до первого Update, где их читают fow::update и render::setup_vat.
    editor::ensure_client_specs(game_dir.as_ref().and_then(|dir| dir.0.as_deref()));
    let mut g = game::Game::new();
    if replay.is_some() {
        commands.queue(|world: &mut World| {
            let replay = world
                .remove_resource::<replay_menu::PendingReplay>()
                .unwrap();
            world.insert_resource(replay.0);
        });
        commands.insert_resource(replay_menu::Watching::default());
        commands.insert_resource(fow::FowRes::default());
    } else {
        let pending = pending.expect("нет сессии для подключения");
        commands.insert_resource(game::NetRes::new(
            pending.addr,
            pending.label.clone(),
            pending.name.clone(),
            pending.side,
            host.and_then(|h| h.0.local_host.clone()),
            link.as_mut().and_then(|l| l.0.take()),
        ));
        // Цвета сторон приходят с экрана старта: цвет вне симуляции, в приветствии
        // хоста его нет и быть не должно (`docs/spec/player-color.md` §1).
        g.set_colors(pending.colors.clone());
    }
    commands.remove_resource::<lobby::RoomLink>();
    commands.insert_resource(g);
    commands.insert_resource(input::SelRes::default());
    commands.insert_resource(camera::CamRig::default());
    commands.insert_resource(scene::SceneRes::default());
    commands.insert_resource(scene::ReliefRes::default());
    commands.insert_resource(render::VatRes::default());
    commands.insert_resource(buildings::BuildingRes::default());
    commands.insert_resource(envnodes::EnvRes::default());
    commands.insert_resource(projectiles::ProjRes::default());
    commands.insert_resource(worldfx::WorldFxRes::default());
    commands.insert_resource(marker::MarkerRes::default());
    commands.insert_resource(peacetime::PeaceRes::default());
    commands.insert_resource(worldhud::WorldHudRes::default());
    // Сохранить стартовое положение --no-fog. При выходе game_exit
    // полностью сбрасывает FowRes перед следующей сессией.
    commands.init_resource::<fow::FowRes>();
    commands.insert_resource(unitpanel::PanelRes::default());
    commands.insert_resource(pause::PauseRes::default());
    commands.insert_resource(pause::trade::Dialog::default());
    commands.insert_resource(stats_flow::StatsFlow::default());
    commands.insert_resource(save_replay::Form::default());
    commands.insert_resource(hud::BannerRes::default());
    // Лента сообщений заводится своим `logmsg::setup` того же перехода: там
    // же, где спавнятся её восемь строк, и там же читаются имена ресурсов.
}

/// Выход в меню: снос сущностей матча и сетевой сессии. NetRes дропает
/// транспорт (Drop шлёт disconnect-пакеты — хост освобождает слот сразу);
/// VatRes дропает GPU-ассеты, следующий матч печёт заново из asset-cache.
fn game_exit(
    mut commands: Commands,
    ents: Query<Entity, With<GameEnt>>,
    net: Option<ResMut<game::NetRes>>,
    mut menu: Option<ResMut<menu::MenuState>>,
) {
    if let (Some(mut net), Some(menu)) = (net, menu.as_mut()) {
        menu.finish_return(net.finish_return());
    }
    for e in &ents {
        commands.entity(e).despawn();
    }
    commands.remove_resource::<game::NetRes>();
    commands.remove_resource::<replay_menu::Watching>();
    commands.remove_resource::<menu::PendingSession>();
    commands.remove_resource::<stats_flow::StatsFlow>();
    commands.remove_resource::<save_replay::Form>();
    commands.remove_resource::<editor::EditorRes>();
    commands.insert_resource(resbar::UiHover::default());
    commands.insert_resource(input::OrderModes::default());
    commands.insert_resource(pause::PauseRes::default());
    commands.insert_resource(pause::trade::Dialog::default());
    commands.insert_resource(game::Game::new());
    commands.insert_resource(input::SelRes::default());
    commands.insert_resource(scene::SceneRes::default());
    commands.insert_resource(scene::ReliefRes::default());
    commands.insert_resource(render::VatRes::default());
    commands.insert_resource(buildings::BuildingRes::default());
    commands.insert_resource(envnodes::EnvRes::default());
    commands.insert_resource(projectiles::ProjRes::default());
    commands.insert_resource(worldfx::WorldFxRes::default());
    commands.insert_resource(marker::MarkerRes::default());
    commands.insert_resource(peacetime::PeaceRes::default());
    commands.insert_resource(worldhud::WorldHudRes::default());
    commands.insert_resource(fow::FowRes::default());
    commands.insert_resource(unitpanel::PanelRes::default());
    commands.insert_resource(hud::BannerRes::default());
}

#[cfg(test)]
mod capture_tests {
    use super::*;

    fn cli(flags: &[&str]) -> anyhow::Result<Args> {
        parse_args(flags.iter().map(|s| s.to_string()))
    }

    #[test]
    fn test_battle_is_a_standalone_local_game() {
        let args = cli(&["--test-battle", "--seed", "7", "--no-fog"]).unwrap();
        assert!(args.host && args.test_battle);
        assert_eq!(args.seed, Some(7));
        assert!(cli(&["--test-battle", "--connect", "127.0.0.1"]).is_err());
        for flag in ["--host", "--editor"] {
            assert!(cli(&["--test-battle", flag]).is_err());
        }
    }

    #[test]
    fn no_fog_requires_a_dedicated_cli_host() {
        assert!(cli(&["--no-fog"]).is_err());
        assert!(cli(&["--connect", "127.0.0.1:7777", "--no-fog"]).is_err());
        assert!(cli(&["--host", "--editor", "--no-fog"]).is_err());
        let mut app = App::new();
        let mut host = server::HostArgs {
            lan: true,
            ..default()
        };
        configure_capture(&mut app, &mut host, cli(&["--host"]).unwrap().no_fog);
        assert!(host.lan);
        assert!(!app.world().contains_resource::<fow::FowRes>());
    }

    #[test]
    fn no_fog_is_local_and_expires_on_return_to_menu() {
        let args = cli(&["--host", "--scenario", "match", "--no-fog"]).unwrap();
        let mut app = App::new();
        let mut host = server::HostArgs {
            lan: true,
            ..default()
        };
        configure_capture(&mut app, &mut host, args.no_fog);
        assert!(!host.lan);
        assert_eq!(app.world().resource::<fow::FowRes>().switch, Some(false));
        app.add_systems(Update, game_exit);
        app.update();
        assert_eq!(app.world().resource::<fow::FowRes>().switch, None);
    }
}
