//! Обзорщик битвы: 2D-наблюдатель поверх детерминированного ядра (юниты —
//! точки, стороны — цвета, яркость гаснет с потерей hp). Рендер симуляцию
//! не трогает: локально мир шагает командами реплея, по сети — батчами хоста.
//!
//! Локальный режим: `cargo run -p battle-viewer [-- --per-side N] [--ticks T]
//!          [--seed S] [--replay файл.replay] [--formations]`
//! (по умолчанию battle 2×2000; --replay показывает любой .replay, включая
//! золотые). Полный масштаб приёмки: `--release -- --per-side 10000`.
//!
//! Сетевой режим (M2): `--connect ADDR:PORT [--name STR] [--side N]` — мир
//! приходит из `net::ClientSession` (снапшот + поток батчей net-host).
//! Без `--side` хост даст первую свободную сторону, иначе наблюдателя.
//! Right-click — attack-move всеми живыми юнитами своей стороны в точку
//! клика (наблюдателю недоступен). ЛКМ-выделение — M3. Обрыв соединения —
//! автоматический реконнект раз в 2 с (реджойн по имени вернёт тот же слот).
//! HUD слева сверху: состояние / tick / lag / delay / сторона; CatchingUp
//! рисуется крупно — догон после реджойна виден глазами. HUD — ASCII:
//! дефолтный шрифт Bevy без кириллицы.
//!
//! Управление: Space — пауза, +/- — скорость, R — заново (локальный режим);
//! WASD/стрелки — камера, колесо — зум (везде).

use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use bevy::text::FontSize;
use client::logic::playercolor;
use net::udp::SERVER_PEER;
use net::{
    ClientEvent, ClientSession, ClientState, HostMsg, Transport, TransportEvent,
    UdpClientTransport, SIDE_OBSERVER,
};
use sim::replay::Replay;
use sim::{scenario, Command, Fx, Map, UnitId, World, V2};
use std::collections::VecDeque;
use std::net::{SocketAddr, ToSocketAddrs};
use std::time::{Duration, Instant};

/// Пикселей на тайл карты при масштабе камеры 1.
const SCALE: f32 = 8.0;
/// Потолок тиков за кадр: если рендер не успевает за скоростью, битва
/// замедляется, но окно остаётся отзывчивым.
const MAX_STEPS_PER_FRAME: u32 = 60;
/// Пауза между попытками реконнекта (транспорт netcode одноразовый).
const RECONNECT_EVERY: Duration = Duration::from_secs(2);
/// Строк журнала событий в HUD.
const HUD_LOG_LINES: usize = 3;

struct Args {
    per_side: u32,
    ticks: u64,
    seed: u64,
    replay: Option<std::path::PathBuf>,
    /// Сценарий «строй против толпы» (scenario::formation_battle).
    formations: bool,
    /// Сетевой режим: адрес net-host (ADDR:PORT).
    connect: Option<String>,
    name: String,
    side: Option<u8>,
}

fn parse_args() -> anyhow::Result<Args> {
    let mut args = Args {
        per_side: 2000,
        ticks: 20 * 60 * 10, // 10 минут боя; после конца реплея мир шагает дальше
        seed: 42,
        replay: None,
        formations: false,
        connect: None,
        name: "player".into(),
        side: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut take = |name: &str| -> anyhow::Result<String> {
            it.next()
                .ok_or_else(|| anyhow::anyhow!("ожидалось значение после {name}"))
        };
        match a.as_str() {
            "--per-side" | "--units" => args.per_side = take(&a)?.parse()?,
            "--ticks" => args.ticks = take(&a)?.parse()?,
            "--seed" => args.seed = take(&a)?.parse()?,
            "--replay" => args.replay = Some(take(&a)?.into()),
            "--formations" => args.formations = true,
            "--connect" => args.connect = Some(take(&a)?),
            "--name" => args.name = take(&a)?,
            "--side" => args.side = Some(take(&a)?.parse()?),
            other => anyhow::bail!("неизвестный аргумент: {other}"),
        }
    }
    if args.connect.is_some() && (args.replay.is_some() || args.formations) {
        anyhow::bail!("--connect несовместим с --replay/--formations: мир даёт хост");
    }
    Ok(args)
}

/// Симуляция + курсор по командам реплея (ресурс локального режима).
#[derive(Resource)]
struct Sim {
    replay: Replay,
    world: World,
    /// Цвета сторон ИЗ ЗАПИСИ (`MatchStart::colors`, N-C13g): повтор партии
    /// обязан показать те мундиры, что выбрали в лобби.
    colors: Vec<u8>,
    cursor: usize,
    playing: bool,
    /// Множитель скорости (1 = реальное время, 20 тиков/с).
    speed: f32,
    /// Накопитель дробных тиков между кадрами.
    accum: f32,
}

impl Sim {
    fn new(replay: Replay) -> Self {
        let world = replay.world();
        // Пусто/старая запись — умолчание `color := ind` (map.script:123),
        // ровно как у `MatchStart::color_at`.
        let colors = match &replay.start {
            Some(start) => playercolor::colors_from_start(start),
            None => playercolor::default_colors(),
        };
        Sim {
            replay,
            colors,
            world,
            cursor: 0,
            playing: true,
            speed: 1.0,
            accum: 0.0,
        }
    }

    /// Один тик: команды реплея этого тика (после конца реплея — пусто).
    fn step(&mut self) {
        let t = self.world.tick;
        let mut buf: Vec<Command> = Vec::new();
        while self.cursor < self.replay.commands.len() && self.replay.commands[self.cursor].0 == t {
            buf.push(self.replay.commands[self.cursor].1.clone());
            self.cursor += 1;
        }
        self.world.step(&buf);
    }

    fn reset(&mut self) {
        self.world = self.replay.world();
        self.cursor = 0;
        self.accum = 0.0;
    }
}

/// Сетевая сессия (ресурс сетевого режима). Транспорт одноразовый: после
/// обрыва пересоздаётся целиком (свежий client_id netcode — ловушка №5).
#[derive(Resource)]
struct Net {
    addr: SocketAddr,
    addr_label: String,
    name: String,
    session: ClientSession,
    transport: Option<UdpClientTransport>,
    started: Instant,
    retry_at: Instant,
    /// Последние события для HUD (ASCII).
    log: VecDeque<String>,
    /// Поле и камера ставятся при первом появлении мира (карта — из снапшота).
    field_spawned: bool,
}

fn push_log(log: &mut VecDeque<String>, line: String) {
    if log.len() >= HUD_LOG_LINES {
        log.pop_front();
    }
    log.push_back(line);
}

fn side_str(side: u8) -> String {
    if side == SIDE_OBSERVER {
        "observer".into()
    } else {
        format!("side {side}")
    }
}

fn event_line(ev: &ClientEvent) -> String {
    match ev {
        ClientEvent::Welcome { side, .. } => format!("welcome: {}", side_str(*side)),
        ClientEvent::Refused { reason } => format!("refused: {reason}"),
        ClientEvent::Joined { name, side } => format!("{name} joined ({})", side_str(*side)),
        ClientEvent::Left { name, side } => format!("{name} left ({})", side_str(*side)),
        ClientEvent::Desync { tick } => format!("DESYNC at tick {tick}"),
        ClientEvent::Healing => "healing: snapshot incoming".into(),
        ClientEvent::SnapshotRetry(reason) => format!("snapshot: {reason:?}, retrying once"),
        ClientEvent::SnapshotFailed(reason) => format!("snapshot failed: {reason:?}"),
        ClientEvent::BecameLive { tick } => format!("live at tick {tick}"),
    }
}

/// Entity спрайта на слот юнита (индекс = индекс в World::units).
#[derive(Resource, Default)]
struct UnitEntities(Vec<Option<Entity>>);

#[derive(Component)]
struct UnitDot;

#[derive(Component)]
struct HudText;

#[derive(Component)]
struct CatchupText;

fn main() -> anyhow::Result<()> {
    let args = parse_args()?;
    if let Some(addr_label) = args.connect.clone() {
        let addr = addr_label
            .to_socket_addrs()?
            .next()
            .ok_or_else(|| anyhow::anyhow!("адрес {addr_label} не разрешился"))?;
        return run_net(addr, addr_label, args);
    }
    run_local(args)
}

fn app_base(title: &str) -> App {
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: title.into(),
            ..default()
        }),
        ..default()
    }))
    .insert_resource(ClearColor(Color::srgb(0.10, 0.11, 0.09)))
    .insert_resource(UnitEntities::default());
    app
}

fn run_local(args: Args) -> anyhow::Result<()> {
    let replay = match &args.replay {
        Some(path) => Replay::decode(&std::fs::read(path)?)?,
        None if args.formations => scenario::formation_battle(args.ticks, args.seed),
        None => scenario::battle(args.per_side, args.ticks, args.seed),
    };
    println!(
        "битва: карта {}x{}, команд {}, тиков в реплее {}",
        replay.map.width(),
        replay.map.height(),
        replay.commands.len(),
        replay.ticks
    );

    let mut app = app_base("Cossacks Remake — битва");
    app.insert_resource(Sim::new(replay))
        .add_systems(Startup, setup)
        .add_systems(
            Update,
            (controls, advance, sync_units, camera, title).chain(),
        )
        .run();
    Ok(())
}

fn run_net(addr: SocketAddr, addr_label: String, args: Args) -> anyhow::Result<()> {
    println!(
        "сетевой режим: подключаюсь к {addr_label} как {:?}",
        args.name
    );
    let mut app = app_base("Cossacks Remake — сетевой бой");
    app.insert_resource(Net {
        addr,
        addr_label,
        name: args.name.clone(),
        session: ClientSession::new(args.name, args.side),
        transport: None, // net_pump создаст на первом же кадре
        started: Instant::now(),
        retry_at: Instant::now(),
        log: VecDeque::new(),
        field_spawned: false,
    })
    .add_systems(Startup, net_setup)
    .add_systems(
        Update,
        (
            net_orders,
            net_pump,
            net_field,
            sync_units_net,
            camera,
            net_hud,
            net_title,
        )
            .chain(),
    )
    .run();
    Ok(())
}

// ---- общий рендер (локальный и сетевой пути) ------------------------------

/// Камера, вмещающая карту целиком (с полем 10%).
fn camera_fit(map: &Map) -> Transform {
    let (w, h) = (map.width() as f32, map.height() as f32);
    let center = Vec3::new(w * SCALE / 2.0, h * SCALE / 2.0, 0.0);
    let fit = (w * SCALE / 1200.0).max(h * SCALE / 650.0).max(1.0) * 1.1;
    Transform::from_translation(center).with_scale(Vec3::new(fit, fit, 1.0))
}

/// Поле и заблокированные тайлы (стены march-сценария и т.п.).
fn spawn_field(commands: &mut Commands, map: &Map) {
    let (w, h) = (map.width() as f32, map.height() as f32);
    let center = Vec3::new(w * SCALE / 2.0, h * SCALE / 2.0, 0.0);
    commands.spawn((
        Sprite {
            color: Color::srgb(0.18, 0.22, 0.14),
            custom_size: Some(Vec2::new(w * SCALE, h * SCALE)),
            ..default()
        },
        Transform::from_translation(center.with_z(-1.0)),
    ));
    for ty in 0..map.height() as i32 {
        for tx in 0..map.width() as i32 {
            if map.is_blocked(tx, ty) {
                commands.spawn((
                    Sprite {
                        color: Color::srgb(0.35, 0.33, 0.30),
                        custom_size: Some(Vec2::splat(SCALE)),
                        ..default()
                    },
                    Transform::from_xyz((tx as f32 + 0.5) * SCALE, (ty as f32 + 0.5) * SCALE, -0.5),
                ));
            }
        }
    }
}

fn setup(mut commands: Commands, sim: Res<Sim>) {
    commands.spawn((Camera2d, camera_fit(&sim.replay.map)));
    spawn_field(&mut commands, &sim.replay.map);
}

/// Цвет точки: масть игрока (`gKeyColor`, classes.script:7990-8011) вместо
/// прежних «синие мы, красные они». Сторону называет сама масть, поэтому
/// стрелки и командиров отличаем только яркостью: стрелки светлее (эвристика
/// `range_max > 2`), командир — та же масть, подмешанная к белому.
fn dot_color(color: u8, ranged: bool, command: bool) -> Color {
    let [r, g, b] = playercolor::key_color(color);
    let k = if ranged { 0.85 } else { 0.6 };
    if command {
        Color::srgb(r * 0.45 + 0.55, g * 0.45 + 0.55, b * 0.45 + 0.55)
    } else {
        Color::srgb(r * k, g * k, b * k)
    }
}

/// Спавн/обновление/скрытие точек по слотам мира — общий путь обоих режимов.
/// Цвет — масть стороны из записи ([`dot_color`]), стрелки светлее
/// (эвристика: range_max > 2), яркость — доля оставшегося hp.
fn draw_units(
    commands: &mut Commands,
    world: &World,
    colors: &[u8],
    ents: &mut UnitEntities,
    dots: &mut Query<(&mut Transform, &mut Sprite), With<UnitDot>>,
) {
    let units = &world.units;
    ents.0.resize(units.len(), None);
    for (i, u) in units.iter().enumerate() {
        if !u.alive {
            if let Some(e) = ents.0[i].take() {
                commands.entity(e).despawn();
            }
            continue;
        }
        let class = &world.classes[u.class as usize];
        let ranged = class
            .weapon
            .as_ref()
            .is_some_and(|wp| wp.range_max > Fx::from_num(2));
        // Масть владельца: цвет слота из записи, а не номер стороны.
        let color = colors
            .get(u.owner as usize)
            .copied()
            .unwrap_or_else(|| playercolor::default_color(u.owner));
        // Командиры выделяются почти белым (с оттенком масти).
        let command = matches!(class.sid.as_str(), "officer" | "drummer");
        let base = dot_color(color, ranged, command);
        let hp_frac =
            (u.hp.max(0) as f32 / class.maxhp.max(1) as f32).clamp(0.0, 1.0) * 0.65 + 0.35;
        let color = base.to_srgba() * hp_frac;
        let pos = Vec3::new(
            u.pos.x.to_num::<f32>() * SCALE,
            u.pos.y.to_num::<f32>() * SCALE,
            0.0,
        );
        match ents.0[i] {
            Some(e) => {
                if let Ok((mut tf, mut sp)) = dots.get_mut(e) {
                    tf.translation = pos;
                    sp.color = color.into();
                }
            }
            None => {
                let size = class.radius.to_num::<f32>() * 2.0 * SCALE;
                let e = commands
                    .spawn((
                        UnitDot,
                        Sprite {
                            color: color.into(),
                            custom_size: Some(Vec2::splat(size)),
                            ..default()
                        },
                        Transform::from_translation(pos),
                    ))
                    .id();
                ents.0[i] = Some(e);
            }
        }
    }
}

fn camera(
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    mut wheel: MessageReader<MouseWheel>,
    mut cam: Query<&mut Transform, With<Camera2d>>,
) {
    let Ok(mut tf) = cam.single_mut() else {
        return;
    };
    let mut zoom = tf.scale.x;
    for ev in wheel.read() {
        zoom = (zoom * (1.0 - ev.y * 0.1)).clamp(0.05, 20.0);
    }
    tf.scale = Vec3::new(zoom, zoom, 1.0);

    let mut dir = Vec2::ZERO;
    if keys.pressed(KeyCode::KeyW) || keys.pressed(KeyCode::ArrowUp) {
        dir.y += 1.0;
    }
    if keys.pressed(KeyCode::KeyS) || keys.pressed(KeyCode::ArrowDown) {
        dir.y -= 1.0;
    }
    if keys.pressed(KeyCode::KeyA) || keys.pressed(KeyCode::ArrowLeft) {
        dir.x -= 1.0;
    }
    if keys.pressed(KeyCode::KeyD) || keys.pressed(KeyCode::ArrowRight) {
        dir.x += 1.0;
    }
    if dir != Vec2::ZERO {
        let shift = dir.normalize() * 600.0 * zoom * time.delta_secs();
        tf.translation += Vec3::new(shift.x, shift.y, 0.0);
    }
}

// ---- локальный режим ------------------------------------------------------

fn controls(keys: Res<ButtonInput<KeyCode>>, mut sim: ResMut<Sim>) {
    if keys.just_pressed(KeyCode::Space) {
        sim.playing = !sim.playing;
    }
    if keys.just_pressed(KeyCode::Equal) || keys.just_pressed(KeyCode::NumpadAdd) {
        sim.speed = (sim.speed * 2.0).min(64.0);
    }
    if keys.just_pressed(KeyCode::Minus) || keys.just_pressed(KeyCode::NumpadSubtract) {
        sim.speed = (sim.speed / 2.0).max(0.25);
    }
    if keys.just_pressed(KeyCode::KeyR) {
        sim.reset();
    }
}

fn advance(time: Res<Time>, mut sim: ResMut<Sim>) {
    if !sim.playing {
        return;
    }
    sim.accum += time.delta_secs() * sim::TICK_RATE as f32 * sim.speed;
    let mut steps = sim.accum.floor() as u32;
    sim.accum -= steps as f32;
    if steps > MAX_STEPS_PER_FRAME {
        steps = MAX_STEPS_PER_FRAME;
        sim.accum = 0.0;
    }
    for _ in 0..steps {
        sim.step();
    }
}

fn sync_units(
    mut commands: Commands,
    sim: Res<Sim>,
    mut ents: ResMut<UnitEntities>,
    mut dots: Query<(&mut Transform, &mut Sprite), With<UnitDot>>,
) {
    draw_units(&mut commands, &sim.world, &sim.colors, &mut ents, &mut dots);
}

fn title(sim: Res<Sim>, mut windows: Query<&mut Window>) {
    let Ok(mut w) = windows.single_mut() else {
        return;
    };
    let t = format!(
        "Cossacks Remake — битва | tick={} | {} против {} | скорость {}x{} (Space пауза, +/- скорость, R заново, WASD/колесо камера)",
        sim.world.tick,
        sim.world.alive_by_owner(0),
        sim.world.alive_by_owner(1),
        sim.speed,
        if sim.playing { "" } else { " | ПАУЗА" },
    );
    if w.title != t {
        w.title = t;
    }
}

// ---- сетевой режим --------------------------------------------------------

fn net_setup(mut commands: Commands) {
    // Камера по умолчанию; net_field подгонит её при первом появлении мира.
    commands.spawn((Camera2d, Transform::default()));
    commands.spawn((
        HudText,
        Text::new("connecting..."),
        TextFont {
            font_size: FontSize::Px(16.0),
            ..default()
        },
        TextColor(Color::srgb(0.92, 0.96, 0.90)),
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(8.0),
            top: Val::Px(8.0),
            ..default()
        },
    ));
    // Крупная индикация не-Live состояний (догон после реджойна должен
    // бросаться в глаза).
    commands.spawn((
        CatchupText,
        Text::new(""),
        TextFont {
            font_size: FontSize::Px(44.0),
            ..default()
        },
        TextColor(Color::srgb(1.00, 0.84, 0.30)),
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(28.0),
            top: Val::Percent(42.0),
            ..default()
        },
        Visibility::Hidden,
    ));
}

/// Прокачка сети в кадре: реконнект по таймеру → poll транспорта → сессия →
/// отправка outbox → flush (send_packets renet).
fn net_pump(mut net_res: ResMut<Net>) {
    let net = &mut *net_res;
    if net.session.closed() || net.session.state().is_terminal() {
        net.transport = None;
        return;
    }
    let now_ms = net.started.elapsed().as_millis() as u64;

    // Netcode-транспорт одноразовый: мёртвый (или ещё не созданный)
    // пересоздаём не чаще RECONNECT_EVERY; сессия переживает реконнект —
    // Hello с тем же именем вернёт слот (реджойн).
    let dead = net.transport.as_ref().is_none_or(|t| t.is_disconnected());
    if dead && Instant::now() >= net.retry_at {
        net.retry_at = Instant::now() + RECONNECT_EVERY;
        net.transport = None; // Drop старого дошлёт disconnect-пакеты
        match UdpClientTransport::connect(net.addr) {
            Ok(t) => {
                net.transport = Some(t);
                push_log(&mut net.log, format!("connecting to {}...", net.addr_label));
            }
            Err(e) => push_log(&mut net.log, format!("connect failed: {e}")),
        }
    }
    let Some(tr) = net.transport.as_mut() else {
        return;
    };

    for ev in tr.poll() {
        match ev {
            TransportEvent::Connected(_) => net.session.on_connected(),
            TransportEvent::Disconnected(_) => {
                net.session.on_disconnected();
                push_log(&mut net.log, "connection lost".into());
            }
            TransportEvent::Message(_, bytes) => match HostMsg::decode(&bytes) {
                Ok(msg) => net.session.on_msg(msg),
                Err(e) => push_log(&mut net.log, format!("bad host msg: {e}")),
            },
        }
    }
    for ev in net.session.poll(now_ms) {
        push_log(&mut net.log, event_line(&ev));
    }
    for msg in net.session.drain_outbox() {
        match msg.encode() {
            Ok(bytes) => tr.send(SERVER_PEER, bytes),
            Err(e) => push_log(&mut net.log, format!("encode: {e}")),
        }
    }
    tr.flush();
}

/// Поле и камера — при первом появлении мира (карта приезжает со снапшотом
/// и в течение матча не меняется, лечение её не трогает).
fn net_field(
    mut commands: Commands,
    mut net_res: ResMut<Net>,
    mut cam: Query<&mut Transform, With<Camera2d>>,
) {
    let net = &mut *net_res;
    if net.field_spawned {
        return;
    }
    let Some(world) = net.session.world() else {
        return;
    };
    spawn_field(&mut commands, &world.map);
    if let Ok(mut tf) = cam.single_mut() {
        *tf = camera_fit(&world.map);
    }
    net.field_spawned = true;
}

fn sync_units_net(
    mut commands: Commands,
    net: Res<Net>,
    mut ents: ResMut<UnitEntities>,
    mut dots: Query<(&mut Transform, &mut Sprite), With<UnitDot>>,
) {
    // В Loading мира на миг нет (снапшот заменяет его целиком) — держим
    // последний кадр как стоп-кадр, не стирая точки.
    if let Some(world) = net.session.world() {
        // Сетевой режим просмотрщика записи не открывает: цвета комнаты
        // приезжают в `Welcome`, но их читает клиент, а не этот стенд —
        // здесь умолчание `color := ind` (долг, не расхождение с оригиналом).
        let colors = playercolor::default_colors();
        draw_units(&mut commands, world, &colors, &mut ents, &mut dots);
    }
}

/// Right-click: attack-move ВСЕМИ живыми юнитами своей стороны в точку клика.
/// Экран → мир: viewport_to_world_2d (учитывает трансформ и зум камеры),
/// затем пиксели/SCALE и кламп в границы карты. Выделение юнитов — M3.
fn net_orders(
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    cam: Query<(&Camera, &GlobalTransform), With<Camera2d>>,
    mut net_res: ResMut<Net>,
) {
    if !buttons.just_pressed(MouseButton::Right) {
        return;
    }
    let net = &mut *net_res;
    let side = match net.session.side() {
        Some(s) if s != SIDE_OBSERVER => s,
        // Наблюдателю и до Welcome приказы недоступны.
        _ => return,
    };
    let Ok(window) = windows.single() else {
        return;
    };
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    let Ok((camera, cam_tf)) = cam.single() else {
        return;
    };
    let Ok(hit) = camera.viewport_to_world_2d(cam_tf, cursor) else {
        return;
    };
    let (units, goal, gx, gy) = {
        let Some(world) = net.session.world() else {
            return;
        };
        let gx = (hit.x / SCALE).clamp(0.0, world.map.width() as f32);
        let gy = (hit.y / SCALE).clamp(0.0, world.map.height() as f32);
        let goal = V2 {
            x: Fx::from_num(gx),
            y: Fx::from_num(gy),
        };
        let units: Vec<UnitId> = world
            .units
            .iter()
            .enumerate()
            .filter(|(_, u)| u.alive && u.owner == side)
            .map(|(i, u)| UnitId {
                index: i as u32,
                generation: u.generation,
            })
            .collect();
        (units, goal, gx, gy)
    };
    if units.is_empty() {
        return;
    }
    let n = units.len();
    net.session.send_commands(vec![Command::Move {
        units,
        goal,
        attack: true,
        dir: sim::V2::ZERO,
    }]);
    push_log(
        &mut net.log,
        format!("attack-move {n} units -> ({gx:.0},{gy:.0})"),
    );
}

#[allow(clippy::type_complexity)] // сигнатуры Query — идиома Bevy
fn net_hud(
    net: Res<Net>,
    mut hud: Query<&mut Text, (With<HudText>, Without<CatchupText>)>,
    mut big: Query<(&mut Text, &mut Visibility), (With<CatchupText>, Without<HudText>)>,
) {
    let state = net.session.state();
    let tick = net
        .session
        .world()
        .map(|w| w.tick.to_string())
        .unwrap_or_else(|| "-".into());
    let delay = net.transport.as_ref().map_or(0.0, |t| t.rtt_ms());
    let who = net
        .session
        .side()
        .map(side_str)
        .unwrap_or_else(|| "no slot".into());
    let mut s = format!(
        "{state:?} | tick {tick} | lag {} | delay {delay:.0} ms | {who} | {}\n",
        net.session.lag_ticks(),
        net.name,
    );
    for line in &net.log {
        s.push_str("> ");
        s.push_str(line);
        s.push('\n');
    }
    if let Ok(mut t) = hud.single_mut() {
        if t.0 != s {
            t.0 = s;
        }
    }

    let (big_text, show) = match state {
        ClientState::Connecting => ("CONNECTING...".to_string(), true),
        ClientState::Refused(reason) => (format!("REFUSED: {reason}"), true),
        ClientState::Loading => ("LOADING SNAPSHOT...".to_string(), true),
        ClientState::SnapshotFailed(reason) => (format!("SNAPSHOT FAILED: {reason:?}"), true),
        ClientState::CatchingUp => (
            format!("CATCHING UP... {} ticks behind", net.session.lag_ticks()),
            true,
        ),
        ClientState::Live if net.session.closed() => ("HOST LEFT".to_string(), true),
        ClientState::Live => (String::new(), false),
    };
    if let Ok((mut t, mut vis)) = big.single_mut() {
        if t.0 != big_text {
            t.0 = big_text;
        }
        *vis = if show {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }
}

fn net_title(net: Res<Net>, mut windows: Query<&mut Window>) {
    let Ok(mut w) = windows.single_mut() else {
        return;
    };
    let alive = match net.session.world() {
        Some(world) => format!(
            "{} против {}",
            world.alive_by_owner(0),
            world.alive_by_owner(1)
        ),
        None => "нет мира".into(),
    };
    let t = format!(
        "Cossacks Remake — сетевой бой @{} | {:?} | {} (ПКМ атака, WASD/колесо камера)",
        net.addr_label,
        net.session.state(),
        alive,
    );
    if w.title != t {
        w.title = t;
    }
}
