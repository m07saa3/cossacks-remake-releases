//! Кисть протяжки ПКМ — предпросмотр приказа на земле (Bevy-слой).
//!
//! Спека — `docs/spec/order-feedback.md` §3.2, чистая часть (разбор
//! `stretch.cfg`/`brushes.mat` и геометрия) — [`client::logic::order_feedback`].
//!
//! Пока правая кнопка зажата, на земле живут четыре слоя оригинала:
//!
//! | слой | материал игры | что рисуем |
//! |---|---|---|
//! | подложка клетки | `stretch.brush.square` (α 0.45) | квадрат на каждого выделенного юнита |
//! | метка места | `stretch.arrow` (α 0.175) | шеврон внутри клетки |
//! | стрелка направления | `stretch.brush.move.arrow` (α 0.6) | текстурная стрелка из точки нажатия по фронту |
//! | контур | `BorderSetup` | чёрная линия 40 % по внешней границе строя |
//!
//! Плюс жёлтая обводка стрелки (`ArrowSetup.LineSetup`, RGBA 1,1,0,1) — линии
//! идут гизмо-слоем, потому что это именно ЛИНИИ шириной 1 px, а не полигоны.
//!
//! Отступление `order-feedback-upgrades` (владелец, 14.08): при приказе АТАКИ
//! стрелка красная (`stretch.target.attack.arrow`). В живой игре она всегда
//! серая — ссылка на материал атаки битая, а режим цели выключен; разбор — в
//! [`client::logic::order_feedback`].

mod groups;

use crate::game::Game;
use crate::input::SelRes;
use crate::{GameDirRes, GameEnt};
use bevy::asset::RenderAssetUsages;
use bevy::gizmos::config::{DefaultGizmoConfigGroup, GizmoConfigStore};
use bevy::image::{
    CompressedImageFormats, ImageAddressMode, ImageFilterMode, ImageSampler,
    ImageSamplerDescriptor, ImageType,
};
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use client::logic::order_feedback as ofb;

/// Слои кисти над землёй, тайлы. Земля у нас — плоскость y = 0, зазоры нужны
/// только от z-fight между самими слоями (`scene::Y_*` — соседние жильцы).
const Y_CELLS: f32 = 0.055;
const Y_MARKS: f32 = 0.058;
const Y_ARROW: f32 = 0.062;
const Y_LINES: f32 = 0.066;

/// Потолок клеток предпросмотра. У оригинала кисть рисует расстановку всего
/// выделения, но выделить можно тысячи юнитов, а читаемость сетки теряется
/// куда раньше: рисуем первые [`MAX_SLOTS`] мест, контур считается по ним же.
const MAX_SLOTS: usize = 256;

/// Сторона метки места юнита относительно радиуса тела. Числа у оригинала нет
/// (`stretch.cfg` задаёт только материал `MatUnitPosName`), поэтому метка —
/// «в размер юнита»: диаметр тела.
const MARK_DIAMETER: f32 = 2.0;

/// Точка нажатия ПКМ и всё, что решилось в этот момент.
#[derive(Clone, Copy, Debug)]
pub struct Press {
    /// Мировая точка ПОД КУРСОРОМ В МОМЕНТ НАЖАТИЯ (`gfloat_gui_movearrowx/z`,
    /// onmousedown.inc:617-624). В неё уйдёт ход по земле и родится `movearrow`.
    pub at: (f32, f32),
    /// Отрезок клика не пересчитывается при сдвиге камеры во время протяжки.
    pub ray: client::logic::pick::Ray,
    /// Размеры карты для ограничения кисти в предпросмотре и приказах.
    pub map_size: (f32, f32),
    /// На нажатии был доступен ресурс, стройка, ремонт или вход.
    /// Только тогда короткое отпускание проверяет цель заново.
    pub use_stretch_radius: bool,
    /// Приказ атаки (attack-move): стрелка красная — отступление
    /// `order-feedback-upgrades`.
    pub attack: bool,
    /// Ctrl при нажатии — `SLogicFrmRotateSetStaticDir(True)` (`:570`):
    /// фиксирует фронт согласованных отрядов, но не общей раскладки рядами.
    pub dir_lock: bool,
    /// Зафиксированный Ctrl фронт для одиночного отряда на момент нажатия.
    pub locked_front: Option<(f32, f32)>,
}

/// Геометрия последнего построенного кадра кисти (переживает отпускание —
/// по ней идёт фейд ухода).
#[derive(Clone, Debug)]
struct Shape {
    prev: ofb::Preview,
    /// Сторона метки, тайлы.
    mark: f32,
    attack: bool,
}

struct BrushAssets {
    square: Handle<StandardMaterial>,
    mark: Handle<StandardMaterial>,
    arrow_move: Handle<StandardMaterial>,
    arrow_attack: Handle<StandardMaterial>,
    /// Базовые альфы материалов игры (`brushes.mat`): на них множится фейд.
    alpha: [f32; 4],
    mesh_cells: Handle<Mesh>,
    mesh_marks: Handle<Mesh>,
    mesh_arrow: Handle<Mesh>,
}

/// Сущность одного слоя кисти (три штуки: клетки, метки, стрелка).
#[derive(Component)]
pub struct BrushLayer;

/// Состояние кисти протяжки. Заполняет [`crate::input::orders_system`]
/// (нажатие/отпускание ПКМ), рисует [`sync`].
#[derive(Resource, Default)]
pub struct OrderBrush {
    pub cfg: ofb::StretchCfg,
    assets: Option<BrushAssets>,
    loaded: bool,
    /// Идёт протяжка.
    press: Option<Press>,
    /// Возраст кисти, секунды (фейд появления 0.2 с).
    age: f32,
    /// Время с отпускания, секунды (фейд ухода 0.3 с); None — не гаснет.
    fade_out: Option<f32>,
    shapes: Vec<Shape>,
    ents: Vec<Entity>,
}

impl OrderBrush {
    /// Нажали ПКМ: кисть пошла (`GameManagerStartBrush`, onmousedown.inc:572).
    pub fn start(&mut self, press: Press) {
        self.press = Some(press);
        self.age = 0.0;
        self.fade_out = None;
        self.shapes.clear();
    }

    /// Режим атаки может смениться прямо в протяжке (клавиша A) — стрелка
    /// перекрашивается на лету.
    pub fn set_attack(&mut self, attack: bool) {
        if let Some(p) = self.press.as_mut() {
            p.attack = attack;
        }
    }

    /// Отпустили ПКМ: кисть распускается фейдом, точка нажатия отдаётся вводу.
    pub fn finish(&mut self) -> Option<Press> {
        let p = self.press.take();
        if p.is_some() {
            self.fade_out = Some(0.0);
        }
        p
    }

    /// Идёт ли протяжка ПКМ — `GameManagerIsBrushMode` оригинала. По нему
    /// ветвится ЛКМ: клик по пустому месту при активной кисти отменяет кисть,
    /// а выделение не трогает (`onmousedown.inc:348-354`), и рамка выделения
    /// при активной кисти не стартует (`onmousemove.inc:150`).
    pub fn is_active(&self) -> bool {
        self.press.is_some()
    }

    /// Кисть снята без приказа (`GameManagerCancelBrush`): курсор ушёл в
    /// панель, открылась пауза, включился режим постройки.
    pub fn cancel(&mut self) {
        if self.press.take().is_some() {
            self.fade_out = Some(0.0);
        }
    }
}

/// Загрузка кисти из копии игрока: `stretch.cfg` + четыре материала
/// `brushes.mat` + их текстуры. Без копии игры кисти нет (как нет курсоров).
pub fn setup(
    game_dir: Res<GameDirRes>,
    mut res: ResMut<OrderBrush>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut gizmos: ResMut<GizmoConfigStore>,
) {
    // Линии кисти — 1 px сплошные (`stretch.cfg:24-25, 47-48`); у Bevy по
    // умолчанию 2 px.
    let (cfg, _) = gizmos.config_mut::<DefaultGizmoConfigGroup>();
    cfg.line.width = ofb::LINE_WIDTH_PX;

    if !res.loaded {
        res.loaded = true;
        let dir = game_dir.0.clone();
        if let Some(dir) = dir.as_deref() {
            let (cfg, assets) = load(dir, &mut meshes, &mut materials, &mut images);
            res.cfg = cfg;
            res.assets = assets;
        } else {
            warn!("кисть протяжки: папка игры не задана — предпросмотра приказа не будет");
        }
    }
    // Сущности слоёв живут ровно одну партию (GameEnt), хендлы — процесс.
    let Some(a) = res.assets.as_ref() else { return };
    let layers = [
        (a.mesh_cells.clone(), a.square.clone()),
        (a.mesh_marks.clone(), a.mark.clone()),
        (a.mesh_arrow.clone(), a.arrow_move.clone()),
    ];
    res.ents = layers
        .into_iter()
        .map(|(mesh, mat)| {
            commands
                .spawn((
                    GameEnt,
                    BrushLayer,
                    NotShadowCaster,
                    Mesh3d(mesh),
                    MeshMaterial3d(mat),
                    Transform::IDENTITY,
                    Visibility::Hidden,
                ))
                .id()
        })
        .collect();
}

fn load(
    dir: &std::path::Path,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> (ofb::StretchCfg, Option<BrushAssets>) {
    let read = |rel: [&str; 3]| -> Option<String> {
        let path = dir.join(rel[0]).join(rel[1]).join(rel[2]);
        match std::fs::read(&path) {
            Ok(b) => Some(importer::editor::cp1251_to_string(&b)),
            Err(e) => {
                warn!("кисть протяжки: {} не читается: {e}", path.display());
                None
            }
        }
    };
    let cfg = read(["data", "brushes", "stretch.cfg"])
        .map(|t| ofb::parse_stretch_cfg(&t))
        .unwrap_or_default();
    let Some(mats) = read(["data", "brushes", "brushes.mat"]).map(|t| ofb::parse_brush_mats(&t))
    else {
        return (cfg, None);
    };
    // Стрелка атаки: имя из конфига в игре не существует (висячая ссылка
    // `stretch.cfg:9`) — берём материал, который под неё рисовался.
    let attack_name = if mats.contains_key(&cfg.mat_arrow_attack.to_ascii_lowercase()) {
        cfg.mat_arrow_attack.clone()
    } else {
        info!(
            "кисть протяжки: материала {} в brushes.mat нет (висячая ссылка stretch.cfg:9) — \
             стрелка атаки берётся из {}",
            cfg.mat_arrow_attack,
            ofb::ATTACK_ARROW_FALLBACK
        );
        ofb::ATTACK_ARROW_FALLBACK.to_string()
    };
    let mut alpha = [1.0f32; 4];
    let mut handles: Vec<Handle<StandardMaterial>> = Vec::new();
    for (i, name) in [
        cfg.mat_square.clone(),
        cfg.mat_unit_pos.clone(),
        cfg.mat_arrow_move.clone(),
        attack_name,
    ]
    .into_iter()
    .enumerate()
    {
        let Some(m) = mats.get(&name.to_ascii_lowercase()) else {
            warn!("кисть протяжки: материала {name} нет в brushes.mat");
            return (cfg, None);
        };
        let path = importer::text::resolve_game_path(dir, &m.image);
        let Some(tex) = load_dds(images, &path) else {
            return (cfg, None);
        };
        alpha[i] = m.alpha;
        handles.push(materials.add(StandardMaterial {
            // `tmModulate`: тексель × диффузка базового материала (1,1,1) с
            // альфой секции; `moNoLighting`/`moIgnoreFog` — unlit,
            // `fcNoCull` — без отсечения, `bmTransparency` — alpha-blend.
            base_color: Color::srgba(1.0, 1.0, 1.0, m.alpha),
            base_color_texture: Some(tex),
            unlit: true,
            alpha_mode: AlphaMode::Blend,
            double_sided: true,
            cull_mode: None,
            ..default()
        }));
    }
    // Пустой слой — это меш БЕЗ вершин, и такой меш ронял в лог три
    // `ERROR bevy_render::slab_allocator: Use-after-free` на каждую партию.
    // Ошибка обманывает именем: аллокатор мешей Bevy пропускает выделение
    // при `get_vertex_buffer_size() == 0` (`mesh/allocator.rs:377`), а
    // копирование данных зовёт БЕЗУСЛОВНО (`:425`) — и не находит ключа.
    // Поэтому пустой слой строится тем же `fill_quads`, что и полный: он
    // кладёт вырожденный треугольник вместо пустоты.
    let empty = |meshes: &mut Assets<Mesh>| {
        let mut m = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        );
        fill_quads(&mut m, std::iter::empty(), 0.0);
        meshes.add(m)
    };
    let assets = BrushAssets {
        square: handles[0].clone(),
        mark: handles[1].clone(),
        arrow_move: handles[2].clone(),
        arrow_attack: handles[3].clone(),
        alpha,
        mesh_cells: empty(meshes),
        mesh_marks: empty(meshes),
        mesh_arrow: empty(meshes),
    };
    info!("кисть протяжки: материалы загружены (альфы {alpha:?})");
    (cfg, Some(assets))
}

/// Текстура кисти: линейная фильтрация без мипов и зажим по краю — ровно как
/// у колец выделения ([`crate::brushes`]), причина та же (`miLinear` GLScene —
/// это фильтрация БЕЗ мип-пирамиды).
fn load_dds(images: &mut Assets<Image>, path: &std::path::Path) -> Option<Handle<Image>> {
    let bytes = std::fs::read(path)
        .map_err(|e| warn!("кисть протяжки: {} не читается: {e}", path.display()))
        .ok()?;
    let image = Image::from_buffer(
        &bytes,
        ImageType::Extension("dds"),
        CompressedImageFormats::all(),
        true,
        ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::ClampToEdge,
            address_mode_v: ImageAddressMode::ClampToEdge,
            mag_filter: ImageFilterMode::Linear,
            min_filter: ImageFilterMode::Linear,
            mipmap_filter: ImageFilterMode::Nearest,
            lod_max_clamp: 0.0,
            ..default()
        }),
        RenderAssetUsages::default(),
    )
    .map_err(|e| warn!("кисть протяжки: {} не декодируется: {e}", path.display()))
    .ok()?;
    Some(images.add(image))
}

/// Рисование кисти: пересборка трёх мешей, фейды и линии.
#[allow(clippy::too_many_arguments)] // слою нужны камера, окно и три Assets
pub fn sync(
    time: Res<Time>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut res: ResMut<OrderBrush>,
    game: Res<Game>,
    sel: Res<SelRes>,
    windows: Query<&Window>,
    cam: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut vis: Query<&mut Visibility, With<BrushLayer>>,
    mut mats: Query<&mut MeshMaterial3d<StandardMaterial>>,
    mut gizmos: Gizmos,
) {
    let dt = time.delta_secs();
    // Страховка от «зависшей» кисти: кнопку отпустили там, где ввод приказов
    // выключен (панель, пауза, потеря фокуса) — кисть гаснет сама.
    if res.press.is_some() && !buttons.pressed(MouseButton::Right) {
        res.cancel();
    }
    // Фаза: живая протяжка (фейд появления) или уход (фейд исчезания).
    let fade = if res.press.is_some() {
        res.age += dt;
        (res.age / ofb::FADE_IN_SEC).clamp(0.0, 1.0)
    } else if let Some(t) = res.fade_out.as_mut() {
        *t += dt;
        let f = 1.0 - *t / ofb::FADE_OUT_SEC;
        if f <= 0.0 {
            res.fade_out = None;
            res.shapes.clear();
        }
        f.max(0.0)
    } else {
        0.0
    };

    // Пока кнопка зажата — пересобираем расстановку под текущий курсор.
    if let Some(press) = res.press {
        let cursor = windows
            .single()
            .ok()
            .and_then(|w| w.cursor_position())
            .zip(cam.single().ok())
            .and_then(|(c, (camera, tf))| game.terrain.cursor(camera, tf, c));
        res.shapes = press.shapes(
            &sel.current,
            &game.units,
            &game.squads,
            cursor.unwrap_or(press.at),
        );
    }

    let Some(assets) = res.assets.as_ref() else {
        return;
    };
    let Some(first) = res.shapes.first().filter(|_| fade > 0.0) else {
        for mut v in vis.iter_mut() {
            if *v != Visibility::Hidden {
                *v = Visibility::Hidden;
            }
        }
        return;
    };

    // На слой по-прежнему один меш, но каждый отряд поворачивает свои квадраты.
    let cfg = &res.cfg;
    if let Some(mut m) = meshes.get_mut(&assets.mesh_cells) {
        fill_quads(&mut m, cells(&res.shapes, false), Y_CELLS);
    }
    if let Some(mut m) = meshes.get_mut(&assets.mesh_marks) {
        fill_quads(&mut m, cells(&res.shapes, true), Y_MARKS);
    }
    if let Some(mut m) = meshes.get_mut(&assets.mesh_arrow) {
        fill_quads(&mut m, arrows(&res.shapes, cfg), Y_ARROW);
    }

    // Фейд — множитель альфы материалов (у оригинала это фейд кисти целиком).
    for (h, a) in [
        (&assets.square, assets.alpha[0]),
        (&assets.mark, assets.alpha[1]),
        (&assets.arrow_move, assets.alpha[2]),
        (&assets.arrow_attack, assets.alpha[3]),
    ] {
        if let Some(mut m) = materials.get_mut(h) {
            m.base_color = Color::srgba(1.0, 1.0, 1.0, a * fade);
        }
    }
    // Стрелка атаки — красная (отступление order-feedback-upgrades).
    let want = if first.attack {
        assets.arrow_attack.clone()
    } else {
        assets.arrow_move.clone()
    };
    if let Some(e) = res.ents.get(2) {
        if let Ok(mut mm) = mats.get_mut(*e) {
            if mm.0 != want {
                mm.0 = want;
            }
        }
    }
    for mut v in vis.iter_mut() {
        if *v != Visibility::Visible {
            *v = Visibility::Visible;
        }
    }

    // Линии: контур строя (чёрный 40 %) и обводка стрелки (жёлтая).
    let line = |c: [f32; 4]| Color::srgba(c[0], c[1], c[2], c[3] * fade);
    for shape in &res.shapes {
        let base = shape.prev.center;
        let border = shape.prev.border();
        for i in 0..4 {
            let a = border[i];
            let b = border[(i + 1) % 4];
            gizmos.line(
                Vec3::new(a.0, Y_LINES, a.1),
                Vec3::new(b.0, Y_LINES, b.1),
                line(cfg.border_color),
            );
        }
        let outline = ofb::arrow_outline(cfg, base, shape.prev.dir);
        for i in 0..outline.len() {
            let a = outline[i];
            let b = outline[(i + 1) % outline.len()];
            gizmos.line(
                Vec3::new(a.0, Y_LINES, a.1),
                Vec3::new(b.0, Y_LINES, b.1),
                line(cfg.arrow_line_color),
            );
        }
    }
}

struct Quad {
    center: Vec2,
    half_width: f32,
    half_length: f32,
    dir: Vec2,
    /// Координаты V переднего и заднего краёв в порядке строк DDS.
    v: [f32; 2],
}

fn cells(shapes: &[Shape], mark: bool) -> impl Iterator<Item = Quad> + '_ {
    shapes.iter().flat_map(move |s| {
        let half = if mark { s.mark } else { s.prev.step } * 0.5;
        let dir = Vec2::from(s.prev.dir);
        s.prev.slots.iter().map(move |&p| Quad {
            center: Vec2::from(p),
            half_width: half,
            half_length: half,
            dir,
            v: [0., 1.],
        })
    })
}

fn arrows<'a>(shapes: &'a [Shape], cfg: &'a ofb::StretchCfg) -> impl Iterator<Item = Quad> + 'a {
    let mid = cfg.arrow_offset + cfg.arrow_length * 0.5;
    shapes.iter().map(move |s| {
        let dir = Vec2::from(s.prev.dir);
        let center = Vec2::from(s.prev.center) + dir * mid;
        Quad {
            center,
            half_width: cfg.arrow_material_width * 0.5,
            half_length: cfg.arrow_length * 0.5,
            dir,
            // В обеих стрелках острие на конце V=1 (N-C150 §3, §5).
            v: [1., 0.],
        }
    })
}

/// Плоские квадраты на земле: центр, полуширина, полудлина и направление.
fn fill_quads(mesh: &mut Mesh, quads: impl Iterator<Item = Quad>, y: f32) {
    let count = quads.size_hint().0;
    let mut pos: Vec<[f32; 3]> = Vec::with_capacity(count * 4);
    let mut uv: Vec<[f32; 2]> = Vec::with_capacity(count * 4);
    let mut idx: Vec<u32> = Vec::with_capacity(count * 6);
    for q in quads {
        let right = Vec2::new(q.dir.y, -q.dir.x);
        let base = pos.len() as u32;
        let [front, back] = q.v;
        for (sx, sy, u, v) in [
            (-1.0, 1.0, 0.0, front),
            (1.0, 1.0, 1.0, front),
            (1.0, -1.0, 1.0, back),
            (-1.0, -1.0, 0.0, back),
        ] {
            let p = q.center + right * (q.half_width * sx) + q.dir * (q.half_length * sy);
            pos.push([p.x, y, p.y]);
            uv.push([u, v]);
        }
        idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    if pos.is_empty() {
        // Вырожденный треугольник вместо пустоты: меш без вершин аллокатор
        // мешей Bevy не выделяет, но копировать в него всё равно лезет и
        // печатает «Use-after-free» (см. `empty` в `setup`). Площадь нулевая,
        // растеризатор его не увидит, а слой к тому же скрыт.
        pos = vec![[0.0, y, 0.0]; 3];
        uv = vec![[0.0, 0.0]; 3];
        idx = vec![0, 1, 2];
    }
    let normals = vec![[0.0f32, 1.0, 0.0]; pos.len()];
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv);
    mesh.insert_indices(Indices::U32(idx));
}
