//! Кисть протяжки ПКМ (`data/brushes/stretch.cfg`) — чистый слой.
//!
//! Спека — `docs/spec/order-feedback.md`. В оригинале ПКМ по земле это не
//! «клик», а жест: между нажатием и отпусканием движок держит режим кисти
//! (`GameManagerStartBrush`, onmousedown.inc:572) и каждый кадр рисует на земле
//! предполагаемую расстановку. Слоёв ровно четыре (спека §3.2):
//!
//! 1. подложка клетки — материал `MatDefName` (`stretch.brush.square`);
//! 2. метка места юнита — `MatUnitPosName` (`stretch.arrow`, шеврон);
//! 3. стрелка направления — `StretchArrMoveName` (`stretch.brush.move.arrow`)
//!    с жёлтой обводкой `ArrowSetup.LineSetup`;
//! 4. контур — `DrawBorder` + `BorderSetup` (чёрная линия, альфа 0.4).
//!
//! Здесь — разбор конфигурации игры и геометрия предпросмотра; рисование —
//! [`crate::order_feedback`] бинарника (Bevy).
//!
//! **Отступление `order-feedback-upgrades`** (решение владельца 14.08,
//! `coverage/improvements.ron`): у приказа атаки стрелка КРАСНАЯ. В живой игре
//! она всегда серая, потому что `StretchArrAttackName` (`stretch.cfg:9`)
//! ссылается на несуществующий материал `stretch.brush.attack.arrow`, а
//! режим цели выключен единственным вызовом
//! `SetGameManagerStretchTargetMode(False)` (onmousedown.inc:573). Мы берём
//! материал, который в игре есть и явно рисовался под это, —
//! [`ATTACK_ARROW_FALLBACK`].

use std::collections::BTreeMap;

/// Радиус «клик, а не протяжка», тайлы (`cStretchRadius`,
/// onmousedown.inc:5, 510; `doinitialize.inc:227`). Сдвиг мыши меньше него —
/// проверка цели под курсором. При равенстве начинается протяжка.
pub const STRETCH_RADIUS: f32 = 0.1;

/// Фейд появления кисти, секунды (`SetStretchBrushFadeInTime`,
/// doinitialize.inc:229). Значение `FadeTime = 1` из `stretch.cfg:14`
/// перекрывается этими вызовами.
pub const FADE_IN_SEC: f32 = 0.2;

/// Фейд исчезания кисти, секунды (`SetStretchBrushFadeTime`,
/// doinitialize.inc:230).
pub const FADE_OUT_SEC: f32 = 0.3;

/// Толщина линий контура и обводки стрелки, пиксели
/// (`stretch.cfg:24-25, 47-48`; `LinePattern = 65535` — сплошная).
pub const LINE_WIDTH_PX: f32 = 1.0;

/// Материал красной стрелки атаки. В `stretch.cfg:9` названа
/// `stretch.brush.attack.arrow`, которой нет ни в одном `.mat` игры; реально
/// существующая красная текстура лежит в `stretch.target.attack.arrow`
/// (`brushes.mat:277-280`, `stretch.target.attack.arrow.dds` 64×128,
/// RGB ≈ (230, 0, 0)).
pub const ATTACK_ARROW_FALLBACK: &str = "stretch.target.attack.arrow";

/// Конфигурация кисти протяжки — `data/brushes/stretch.cfg` целиком в объёме,
/// который мы рисуем. Значения по умолчанию = числа оригинала (спека §4), они
/// же работают, когда копии игры нет.
#[derive(Clone, Debug, PartialEq)]
pub struct StretchCfg {
    /// `ArrowLength` — длина стрелки направления, тайлы (`stretch.cfg:4`).
    pub arrow_length: f32,
    /// `ArrowOffset` — сдвиг стрелки от точки кисти, тайлы (`:5`).
    pub arrow_offset: f32,
    /// `ArrowSetup.ArrowWidth` — ПОЛУширина наконечника, тайлы (`:29`).
    pub arrow_width: f32,
    /// `ArrowSetup.ArrowHeight` — длина наконечника, тайлы (`:30`).
    pub arrow_height: f32,
    /// `ArrowThickBase/Middle/Top` — полутолщина древка, тайлы (`:31-33`).
    pub arrow_thick: f32,
    /// `ArrowMaterialWidth` — ширина текстурного полотна стрелки (`:34`).
    /// Физический смысл движком не раскрыт (спека §6 п.6); принимаем «тайлы»:
    /// текстура стрелки квадратная 128×128, и при 1×1 тайла она не искажается.
    pub arrow_material_width: f32,
    /// `BorderSetup.LineColor` — контур кисти, RGBA (`:19-22`).
    pub border_color: [f32; 4],
    /// `ArrowSetup.LineSetup.LineColor` — обводка стрелки, RGBA (`:42-45`).
    pub arrow_line_color: [f32; 4],
    /// `MatDefName` — подложка клетки (`:7`).
    pub mat_square: String,
    /// `MatUnitPosName` — метка места юнита (`:6`).
    pub mat_unit_pos: String,
    /// `StretchArrMoveName` — стрелка «идти» (`:8`).
    pub mat_arrow_move: String,
    /// `StretchArrAttackName` — стрелка атаки (`:9`; в игре ссылка висячая,
    /// см. [`ATTACK_ARROW_FALLBACK`]).
    pub mat_arrow_attack: String,
}

impl Default for StretchCfg {
    fn default() -> Self {
        Self {
            arrow_length: 1.0,
            arrow_offset: 0.0,
            arrow_width: 0.1,
            arrow_height: 0.3,
            arrow_thick: 0.05,
            arrow_material_width: 1.0,
            border_color: [0.0, 0.0, 0.0, 0.4],
            arrow_line_color: [1.0, 1.0, 0.0, 1.0],
            mat_square: "stretch.brush.square".into(),
            mat_unit_pos: "stretch.arrow".into(),
            mat_arrow_move: "stretch.brush.move.arrow".into(),
            mat_arrow_attack: ATTACK_ARROW_FALLBACK.into(),
        }
    }
}

/// Один материал `brushes.mat` в объёме, который нужен кисти: путь текстуры и
/// альфа диффузки.
///
/// Своя разборка, а не [`importer::brush`]: тот берёт только материалы, у
/// которых заданы все четыре компоненты `FrontProperties.Diffuse`, а у всех
/// четырёх `stretch.*` задана ОДНА альфа — остальное наследуется от `base`
/// (`brushes.mat:1-107`, Diffuse = 1,1,1,1). Через importer они не проходят.
#[derive(Clone, Debug, PartialEq)]
pub struct BrushMat {
    /// `Material.Texture.image` как записан в файле (путь игры).
    pub image: String,
    /// `Material.FrontProperties.Diffuse.Alpha`; по умолчанию 1 от `base`.
    pub alpha: f32,
}

/// Секции файла GSC (`.cfg`/`.mat`): `Имя : struct.begin` разворачивается в
/// точечный префикс ключа, так что `Material : struct.begin` + `Name` и
/// плоское `Material.Name` дают один и тот же ключ `material.name`.
///
/// Целиком закомментированные строки (`//`) пропускаются — в `brushes.mat`
/// так выключена секция `selection.enemy`.
pub fn parse_sections(text: &str) -> Vec<BTreeMap<String, String>> {
    let mut out: Vec<BTreeMap<String, String>> = Vec::new();
    let mut cur: Option<BTreeMap<String, String>> = None;
    let mut path: Vec<String> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        let (head, tail) = match line.split_once(':') {
            Some((h, t)) => (h.trim(), t.trim()),
            None => ("", line),
        };
        // `section.begin {refkey=base}` — наследование секции; для нас это та
        // же `section.begin` (диффузку базового материала мы знаем: 1,1,1,1).
        let tail = tail.split('{').next().unwrap_or(tail).trim();
        if tail.eq_ignore_ascii_case("section.begin") {
            cur = Some(BTreeMap::new());
            path.clear();
            continue;
        }
        if tail.eq_ignore_ascii_case("section.end") {
            if let Some(m) = cur.take() {
                out.push(m);
            }
            path.clear();
            continue;
        }
        if tail.eq_ignore_ascii_case("struct.begin") {
            path.push(head.to_ascii_lowercase());
            continue;
        }
        if tail.eq_ignore_ascii_case("struct.end") {
            path.pop();
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let Some(map) = cur.as_mut() else { continue };
        let mut key = path.join(".");
        if !key.is_empty() {
            key.push('.');
        }
        key.push_str(k.trim());
        map.insert(key.to_ascii_lowercase(), v.trim().to_string());
    }
    // Файл без `section.end` в конце (не встречается, но пусть не теряется).
    if let Some(m) = cur {
        out.push(m);
    }
    out
}

/// Разбор `data/brushes/stretch.cfg` поверх значений по умолчанию: чего в
/// файле нет — остаётся числом спеки.
pub fn parse_stretch_cfg(text: &str) -> StretchCfg {
    let mut cfg = StretchCfg::default();
    let Some(s) = parse_sections(text).into_iter().next() else {
        return cfg;
    };
    let num = |k: &str| s.get(k).and_then(|v| v.parse::<f32>().ok());
    let name = |k: &str| s.get(k).filter(|v| !v.is_empty()).cloned();
    let color = |prefix: &str, def: [f32; 4]| -> [f32; 4] {
        let mut c = def;
        for (i, comp) in ["red", "green", "blue", "alpha"].iter().enumerate() {
            if let Some(v) = s
                .get(&format!("{prefix}.{comp}"))
                .and_then(|v| v.parse().ok())
            {
                c[i] = v;
            }
        }
        c
    };
    if let Some(v) = num("arrowlength") {
        cfg.arrow_length = v;
    }
    if let Some(v) = num("arrowoffset") {
        cfg.arrow_offset = v;
    }
    if let Some(v) = num("arrowsetup.arrowwidth") {
        cfg.arrow_width = v;
    }
    if let Some(v) = num("arrowsetup.arrowheight") {
        cfg.arrow_height = v;
    }
    if let Some(v) = num("arrowsetup.arrowthickbase") {
        cfg.arrow_thick = v;
    }
    if let Some(v) = num("arrowsetup.arrowmaterialwidth") {
        cfg.arrow_material_width = v;
    }
    cfg.border_color = color("bordersetup.linecolor", cfg.border_color);
    cfg.arrow_line_color = color("arrowsetup.linesetup.linecolor", cfg.arrow_line_color);
    if let Some(v) = name("matdefname") {
        cfg.mat_square = v;
    }
    if let Some(v) = name("matunitposname") {
        cfg.mat_unit_pos = v;
    }
    if let Some(v) = name("stretcharrmovename") {
        cfg.mat_arrow_move = v;
    }
    if let Some(v) = name("stretcharrattackname") {
        cfg.mat_arrow_attack = v;
    }
    cfg
}

/// Разбор `data/brushes/brushes.mat`: имя материала → текстура и альфа.
pub fn parse_brush_mats(text: &str) -> BTreeMap<String, BrushMat> {
    let mut out = BTreeMap::new();
    for s in parse_sections(text) {
        let Some(name) = s.get("material.name").filter(|n| !n.is_empty()) else {
            continue;
        };
        let Some(image) = s.get("material.texture.image").filter(|i| !i.is_empty()) else {
            continue;
        };
        let alpha = s
            .get("material.frontproperties.diffuse.alpha")
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(1.0);
        out.insert(
            name.to_ascii_lowercase(),
            BrushMat {
                image: image.clone(),
                alpha,
            },
        );
    }
    out
}

// ---- геометрия предпросмотра ----------------------------------------------

/// Шаг клетки предпросмотра В ПИКСЕЛЯХ — ровно тот, которым ядро расставит
/// юнитов (`group.script:134, 141-142`): `GroupSetMinX/MinY = unitRadius*4`, а
/// у ОТРЯДА радиус берётся с коэффициентом 0.8 (`group.script:133`).
/// `unitRadius` — максимум `TObjProp.radius` по группе.
///
/// Считает ядро ([`sim::formation::pitch_px`] / [`sim::formation::group_pitch_px`]),
/// чтобы кисть и приказ не разошлись на округлении: у ядра шаг целый в
/// пикселях (32 px у пехоты в строю, 40 px у толпы).
pub fn pitch_px(max_radius: f32, single_squad: bool) -> i64 {
    let r = sim::fx::Fx::from_num(max_radius);
    let p = if single_squad {
        sim::formation::pitch_px(r)
    } else {
        sim::formation::group_pitch_px(r)
    };
    // Вырожденный радиус (0) свалил бы весь строй в одну точку.
    p.max(2)
}

/// Шаг клетки в тайлах — тот же шаг, переведённый ядром
/// ([`sim::formation::px`]): им рисуются подложки клеток и контур.
pub fn grid_step(max_radius: f32, single_squad: bool) -> f32 {
    sim::formation::px(pitch_px(max_radius, single_squad)).to_num::<f32>()
}

/// Раскладка кисти: размер сетки и ЗАНЯТЫЕ клетки `(row, col)`, ряд 0 —
/// передняя шеренга. У сборной толпы занята каждая клетка подряд, у отряда —
/// только те, что раздала маска, поэтому у каре кисть и рисует каре, а не
/// шеренгу.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Grid {
    pub cols: u32,
    pub rows: u32,
    pub cells: Vec<(u32, u32)>,
}

/// Сетка СБОРНОЙ ТОЛПЫ — `_group_CalcColsRows` (`group.script:43-88`) через
/// ядро ([`sim::formation::group_cols_rows`]).
///
/// Кисть в оригинале питается ИМЕННО ЭТИМ числом: `_group_Initialize` считает
/// `cols`/`rows` и тут же отдаёт их кисти —
/// `SetPlayerStretchBrushGroupCols(grHnd, cols)` (`group.script:146`). Значит
/// предпросмотр показывает ту же сетку, в которую ядро и разложит толпу
/// (`World::loose_move` берёт ту же функцию).
///
/// Раньше здесь стоял «ближайший квадрат» `ceil(sqrt(n))` — заглушка, из-за
/// которой семеро крестьян рисовались 3×3 вместо 4×2 оригинала (баг владельца
/// 5, кадр `bugs/10.png`: в передней шеренге кисти РОВНО четыре шеврона, в
/// задней три). Строй оригинала вчетверо шире, чем глубже, — «квадрат»
/// расходился с ним на любом числе больше четырёх.
pub fn loose_grid(n: usize) -> Grid {
    let (cols, rows) = sim::formation::group_cols_rows(n as u32);
    let cells = (0..n)
        .map(|i| {
            (
                (i / cols.max(1) as usize) as u32,
                (i % cols.max(1) as usize) as u32,
            )
        })
        .collect();
    Grid { cols, rows, cells }
}

/// Сетка ОДИНОЧНОГО ОТРЯДА: `cols`/`rows` — не расчёт толпы, а ширина и
/// глубина САМОЙ МАСКИ (`cols := TSquad.fWidth; rows := TSquad.fHeight`,
/// `group.script:137-140`), клетки — те, что раздал `_squad_RebuildGrid`.
///
/// Оригинал делает это ВХОЛОСТУЮ на каждом кадре кисти
/// (`gui.script:3533-3562`): копирует `arGrid`, пересобирает сетку на точке и
/// направлении кисти, скармливает её `_group_Initialize(grHnd, pSquad)` — тот
/// сажает каждого юнита в его клетку маски — и возвращает `arGrid` как было.
/// Мы повторяем это тем же кодом, которым приказ ставит отряд по-настоящему
/// ([`sim::squad::rebuild_grid`], зовётся из `World::squad_form_up`), поэтому
/// второй формулы строя в клиенте нет.
///
/// `at` возвращает позицию юнита или `None`, если он мёртв/выбыл: такие клетки
/// оригинал обнуляет в момент смерти (`classes.script:1010-1026`), у нас это
/// делает ядро в начале пересборки — здесь то же самое, но по снимку.
pub fn squad_grid(
    sq: &crate::logic::SquadView,
    goal: (f32, f32),
    dir: (f32, f32),
    at: impl Fn(sim::UnitId) -> Option<(f32, f32)>,
) -> Grid {
    use sim::fx::{Fx, V2};
    let def = &sim::formation::CATALOG[sq.formation as usize];
    let (cols, rows) = (def.width(), def.height());
    let mut grid = sq.grid.clone();
    grid.resize(cols as usize * rows as usize, None);
    for cell in grid.iter_mut() {
        if cell.is_some_and(|id| at(id).is_none()) {
            *cell = None;
        }
    }
    let dir = norm(dir, (0.0, 1.0));
    // `angle = VectorAngle(старый фронт, новый) > 90` (`squad.script:335-337`)
    // — то же, что отрицательное скалярное произведение.
    let reflect = sq.dir.0 * dir.0 + sq.dir.1 * dir.1 < 0.0;
    let v = |p: (f32, f32)| V2::new(Fx::from_num(p.0), Fx::from_num(p.1));
    let mut need_rebuild = sq.need_rebuild;
    sim::squad::rebuild_grid(
        &mut grid,
        def,
        &mut need_rebuild,
        reflect,
        sq.officer.filter(|id| at(*id).is_some()),
        sq.drummer.filter(|id| at(*id).is_some()),
        v(goal),
        v(dir),
        |id| at(id).map(v).unwrap_or(V2::ZERO),
    );
    let cells = grid
        .iter()
        .enumerate()
        .filter(|(_, c)| c.is_some())
        .map(|(i, _)| {
            (
                (i / cols.max(1) as usize) as u32,
                (i % cols.max(1) as usize) as u32,
            )
        })
        .collect();
    Grid { cols, rows, cells }
}

/// Расстановка предпросмотра: клетки, размеры сетки и её ориентация.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    /// Центры клеток в мировых координатах, по строкам от переднего ряда.
    pub slots: Vec<(f32, f32)>,
    pub cols: usize,
    pub rows: usize,
    pub step: f32,
    /// Единичный вектор фронта.
    pub dir: (f32, f32),
    pub center: (f32, f32),
}

/// Сетка предпросмотра шагом `pitch` (пиксели), посаженная ПЕРЕДНЕЙ КРОМКОЙ в
/// точку кисти и развёрнутая фронтом `dir`.
///
/// Мировая точка клетки считается ядром — [`sim::formation::slot`], та же
/// функция, которой `World::loose_move` и `World::squad_form_up` выдают
/// приказы. Точка приказа — передняя кромка строя, а не его центр: `bCenter =
/// false` (`writemove.inc:88-94`, `onmousedown.inc:858`), то есть клетка
/// шеренги `row` отстоит от точки на `(row + 0.5)` шага ПРОТИВ `dir`.
///
/// `_group_GetShiftByDir` (`group.script:168-187`) сюда НЕ входит: оригинал
/// вычитает этот сдвиг только на время проверки «влезает ли строй»
/// (`GetGroupUncollidedPositionByHandle`, `onmousedown.inc:823`) и тут же
/// прибавляет обратно (`:848-855`) — в `WriteMove` уезжает ровно точка
/// курсора.
pub fn preview(grid: &Grid, pitch: i64, center: (f32, f32), dir: (f32, f32)) -> Preview {
    use sim::fx::{Fx, V2};
    let dir = norm(dir, (0.0, 1.0));
    let anchor = V2::new(Fx::from_num(center.0), Fx::from_num(center.1));
    let d = V2::new(Fx::from_num(dir.0), Fx::from_num(dir.1));
    let slots = grid
        .cells
        .iter()
        .map(|cell| {
            let p = sim::formation::slot(anchor, d, pitch, grid.cols, grid.rows, *cell, false);
            (p.x.to_num::<f32>(), p.y.to_num::<f32>())
        })
        .collect();
    Preview {
        slots,
        cols: grid.cols as usize,
        rows: grid.rows as usize,
        step: sim::formation::px(pitch).to_num::<f32>(),
        dir,
        center,
    }
}

impl Preview {
    /// Углы контура (`DrawBorder = True`, `stretch.cfg:2`) — вариант (а)
    /// спеки §6 п.1: ОДИН общий прямоугольник по внешней границе строя.
    pub fn border(&self) -> [(f32, f32); 4] {
        let right = (self.dir.1, -self.dir.0);
        let hw = self.cols as f32 * self.step * 0.5;
        // Строй стои́т ЗА точкой: передняя кромка в ней, задняя — на всю
        // глубину сетки против `dir` (см. [`preview`]).
        let len = self.rows as f32 * self.step;
        let p = |sx: f32, back: f32| {
            (
                self.center.0 + right.0 * hw * sx - self.dir.0 * back,
                self.center.1 + right.1 * hw * sx - self.dir.1 * back,
            )
        };
        [p(-1.0, 0.0), p(1.0, 0.0), p(1.0, len), p(-1.0, len)]
    }
}

/// Контур процедурной стрелки направления (`ArrowSetup`, `stretch.cfg:28-51`)
/// — по нему идёт жёлтая обводка `LineSetup`. Точки замкнутой ломаной, начало
/// в хвосте древка.
///
/// Локальные оси: `dir` — вперёд, длина стрелки `ArrowLength`, наконечник
/// `ArrowHeight` у острия, полуширина наконечника `ArrowWidth`, полутолщина
/// древка `ArrowThick*`.
pub fn arrow_outline(cfg: &StretchCfg, base: (f32, f32), dir: (f32, f32)) -> Vec<(f32, f32)> {
    let dir = norm(dir, (0.0, 1.0));
    let right = (dir.1, -dir.0);
    let len = cfg.arrow_length;
    let head = cfg.arrow_height.min(len);
    let (t, w) = (cfg.arrow_thick, cfg.arrow_width);
    let start = cfg.arrow_offset;
    let local = [
        (-t, start),
        (-t, start + len - head),
        (-w, start + len - head),
        (0.0, start + len),
        (w, start + len - head),
        (t, start + len - head),
        (t, start),
    ];
    local
        .iter()
        .map(|(lx, ly)| {
            (
                base.0 + right.0 * lx + dir.0 * ly,
                base.1 + right.1 * lx + dir.1 * ly,
            )
        })
        .collect()
}

/// Фронт наземной кисти до фиксации Ctrl (single-brush.md §2). Радиус
/// реакции включает границу в отличие от проверки объекта в [`dragged`].
/// Короткий клик ближе половины тайла к опоре отменяет движение.
pub fn front_dir(press: (f32, f32), cursor: (f32, f32), center: (f32, f32)) -> Option<(f32, f32)> {
    const REACTION: f32 = 0.1; // doinitialize.inc:226
    const BLOCK: f32 = 0.5; // doinitialize.inc:233
    const SAMPLE: f32 = 0.5; // doinitialize.inc:234
    const STEP_DEG: f32 = 3.; // doinitialize.inc:235
    let d = (cursor.0 - press.0, cursor.1 - press.1);
    let distance_sq = d.0 * d.0 + d.1 * d.1;
    if distance_sq > REACTION * REACTION {
        // 0x7a1f6f–0x7a2051. Серии N-C148 при двух исходных фронтах
        // и после длинных жестов дают одни и те же ступени от осей мира.
        if distance_sq < SAMPLE * SAMPLE {
            let step = (d.1.atan2(d.0).to_degrees() / STEP_DEG).round_ties_even();
            let degrees = step * STEP_DEG;
            return Some(match degrees as i32 {
                0 => (1., 0.),
                90 => (0., 1.),
                -90 => (0., -1.),
                180 | -180 => (-1., 0.),
                _ => {
                    let (sin, cos) = degrees.to_radians().sin_cos();
                    (cos, sin)
                }
            });
        }
        return Some(norm(d, (0.0, 1.0)));
    }
    let to_target = (press.0 - center.0, press.1 - center.1);
    (to_target.0 * to_target.0 + to_target.1 * to_target.1 >= BLOCK * BLOCK)
        .then(|| norm(to_target, (0.0, 1.0)))
}

/// Граница плоского жеста (order-feedback.md §9.2). Ветка цели
/// срабатывает строго внутри радиуса (cossacks.exe:0x007a1bc7–0x007a1bee).
pub fn dragged(press: (f32, f32), release: (f32, f32)) -> bool {
    dragged_xyz((press.0, 0., press.1), (release.0, 0., release.1))
}

/// SLogicFrmRotateGetStretchResult сравнивает полную длину жеста
/// (0x007a1bc7–0x007a1bee). Направление строя остаётся плоским.
pub fn dragged_xyz(press: (f32, f32, f32), release: (f32, f32, f32)) -> bool {
    let dz = release.2 - press.2;
    let (dx, dy) = (release.0 - press.0, release.1 - press.1);
    dx * dx + dy * dy + dz * dz >= STRETCH_RADIUS * STRETCH_RADIUS
}

fn norm(v: (f32, f32), fallback: (f32, f32)) -> (f32, f32) {
    let l = (v.0 * v.0 + v.1 * v.1).sqrt();
    if l > 1e-6 {
        (v.0 / l, v.1 / l)
    } else {
        let lf = (fallback.0 * fallback.0 + fallback.1 * fallback.1).sqrt();
        if lf > 1e-6 {
            (fallback.0 / lf, fallback.1 / lf)
        } else {
            (0.0, 1.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Кусок настоящего `stretch.cfg` (числа — `docs/spec/order-feedback.md` §4).
    const CFG: &str = "\
section.begin
   DrawBorder = True
   ArrowLength = 1
   ArrowOffset = 0
   MatUnitPosName = stretch.arrow
   MatDefName = stretch.brush.square
   StretchArrMoveName = stretch.brush.move.arrow
   StretchArrAttackName = stretch.brush.attack.arrow
   FadeTime = 1
   BorderSetup : struct.begin
      LineColor : struct.begin
         Red = 0
         Green = 0
         Blue = 0
         Alpha = 0.4
      struct.end
      LineWidth = 1
   struct.end
   ArrowSetup : struct.begin
      ArrowWidth = 0.100000001490116
      ArrowHeight = 0.300000011920929
      ArrowThickBase = 0.0500000007450581
      ArrowMaterialWidth = 1
      LineSetup : struct.begin
         LineColor : struct.begin
            Red = 1
            Green = 1
            Blue = 0
            Alpha = 1
         struct.end
      struct.end
   struct.end
   TargetArrowSetup : struct.begin
      ArrowWidth = 9
      ArrowHeight = 9
      LineSetup : struct.begin
         LineColor : struct.begin
            Red = 0.5
         struct.end
      struct.end
   struct.end
section.end
";

    /// Числа кисти читаются из конфигурации игры, а недостижимый
    /// `TargetArrowSetup` в них не подмешивается.
    #[test]
    fn stretch_cfg_numbers() {
        let c = parse_stretch_cfg(CFG);
        assert_eq!(c.arrow_length, 1.0);
        assert_eq!(c.arrow_offset, 0.0);
        assert!((c.arrow_width - 0.1).abs() < 1e-6, "{}", c.arrow_width);
        assert!((c.arrow_height - 0.3).abs() < 1e-6);
        assert!((c.arrow_thick - 0.05).abs() < 1e-6);
        assert_eq!(c.arrow_material_width, 1.0);
        assert_eq!(c.border_color, [0.0, 0.0, 0.0, 0.4], "контур чёрный, 40 %");
        assert_eq!(c.arrow_line_color, [1.0, 1.0, 0.0, 1.0], "обводка жёлтая");
        assert_eq!(c.mat_square, "stretch.brush.square");
        assert_eq!(c.mat_unit_pos, "stretch.arrow");
        assert_eq!(c.mat_arrow_move, "stretch.brush.move.arrow");
        // Имя из файла читается как есть; висячую ссылку ловит загрузчик.
        assert_eq!(c.mat_arrow_attack, "stretch.brush.attack.arrow");
    }

    /// Материалы `stretch.*` заданы ОДНОЙ альфой (остальное от `base`), и
    /// именно поэтому их не берёт `importer::brush`.
    #[test]
    fn brush_mats_alpha_only() {
        let mat = "\
stretch : section.begin {refkey=base}
   Material.Name = stretch.brush.move.arrow
   Material.Texture.image = .\\data\\brushes\\textures\\stretch\\stretch.brush.move.arrow.dds
   Material.BackProperties.Diffuse.Alpha = 0.6
   Material.FrontProperties.Diffuse.Alpha = 0.6
section.end

section.begin {refkey=stretch}
   Material.Name = stretch.brush.square
   Material.Texture.image = .\\data\\brushes\\textures\\stretch\\stretch.brush.square.dds
   Material.FrontProperties.Diffuse.Alpha = 0.45
section.end

section.begin {refkey=stretch}
   Material.Name = stretch.target.attack.arrow
   Material.Texture.image = .\\data\\brushes\\textures\\stretch\\stretch.target.attack.arrow.dds
section.end
";
        let m = parse_brush_mats(mat);
        assert_eq!(m.len(), 3);
        assert!((m["stretch.brush.move.arrow"].alpha - 0.6).abs() < 1e-6);
        assert!((m["stretch.brush.square"].alpha - 0.45).abs() < 1e-6);
        // Альфы нет — наследуется 1 от `base` (brushes.mat:1-107).
        assert_eq!(m[ATTACK_ARROW_FALLBACK].alpha, 1.0);
        assert!(m[ATTACK_ARROW_FALLBACK].image.ends_with(".dds"));
    }

    /// Настоящие файлы копии игры, если она есть: числа спеки §4 обязаны
    /// сойтись бит в бит (планка `data`, допуск ноль).
    #[test]
    fn real_game_files_match_spec() {
        let dir = std::path::Path::new(r"D:\SteamLibrary\steamapps\common\Cossacks 3");
        let cfg_path = dir.join("data").join("brushes").join("stretch.cfg");
        if !cfg_path.exists() {
            return; // копии игры нет — тест-наблюдатель молчит
        }
        let text = String::from_utf8_lossy(&std::fs::read(&cfg_path).unwrap()).into_owned();
        let c = parse_stretch_cfg(&text);
        assert_eq!(c.arrow_length, 1.0);
        assert!((c.arrow_width - 0.1).abs() < 1e-6);
        assert!((c.arrow_height - 0.3).abs() < 1e-6);
        assert!((c.arrow_thick - 0.05).abs() < 1e-6);
        assert_eq!(c.border_color, [0.0, 0.0, 0.0, 0.4]);
        assert_eq!(c.arrow_line_color, [1.0, 1.0, 0.0, 1.0]);
        assert_eq!(c.mat_square, "stretch.brush.square");
        assert_eq!(c.mat_unit_pos, "stretch.arrow");
        assert_eq!(c.mat_arrow_move, "stretch.brush.move.arrow");

        let mat_path = dir.join("data").join("brushes").join("brushes.mat");
        let text = String::from_utf8_lossy(&std::fs::read(&mat_path).unwrap()).into_owned();
        let m = parse_brush_mats(&text);
        assert!((m[&c.mat_square].alpha - 0.45).abs() < 1e-6);
        assert!((m[&c.mat_unit_pos].alpha - 0.175).abs() < 1e-6);
        assert!((m[&c.mat_arrow_move].alpha - 0.6).abs() < 1e-6);
        // Стрелка атаки из конфига в игре НЕ СУЩЕСТВУЕТ — отсюда отступление.
        assert!(
            !m.contains_key(&c.mat_arrow_attack),
            "stretch.cfg:9 — висячая ссылка, иначе отступление не нужно"
        );
        assert!(m.contains_key(ATTACK_ARROW_FALLBACK));
    }

    /// Шаг сетки: `unitRadius*4`, у одиночного отряда радиус ×0.8. Шаг ядра
    /// ЦЕЛЫЙ В ПИКСЕЛЯХ (`_misc_PixelsToTiles`, 1 тайл = 160/3 px), поэтому
    /// сверяемся с ним, а не с плавающим произведением.
    #[test]
    fn grid_step_from_group_script() {
        // Пехота: радиус 10 px = 0.1875 тайла → 40 px толпой и 32 px в строю.
        let r = sim::formation::px(sim::formation::RADIUS_DEFAULT_PX).to_num::<f32>();
        assert_eq!(pitch_px(r, false), 40);
        assert_eq!(pitch_px(r, true), 32);
        assert!((grid_step(r, false) - 0.75).abs() < 1e-6);
        assert!((grid_step(r, true) - 0.6).abs() < 1e-6);
        // Конница: 15 px = 0.28125 тайла → 60 и 48 px.
        let h = sim::formation::px(sim::formation::RADIUS_HORSE_PX).to_num::<f32>();
        assert_eq!((pitch_px(h, false), pitch_px(h, true)), (60, 48));
    }

    /// Сетка кисти повторяет `_group_CalcColsRows` и стои́т ЗА точкой.
    #[test]
    fn preview_grid_matches_the_group_grid() {
        let pitch = 40; // 0.75 тайла
        let step = sim::formation::px(pitch).to_num::<f32>();
        let p = preview(&loose_grid(9), pitch, (10.0, 20.0), (0.0, 1.0));
        assert_eq!(p.slots.len(), 9);
        // `_group_CalcColsRows(9)` = 5x2, а не «ближайший квадрат» 3x3.
        assert_eq!((p.cols, p.rows), (5, 2));
        // Передняя шеренга — в полушаге ЗА точкой против фронта.
        assert!(
            (p.slots[0].1 - (20.0 - step * 0.5)).abs() < 1e-4,
            "{:?}",
            p.slots[0]
        );
        // Задняя шеренга дальше передней (фронт +y — строй уходит в −y).
        assert!(p.slots[0].1 > p.slots[8].1);

        // Поворот на 90°: тот же строй, оси поменялись.
        let q = preview(&loose_grid(9), pitch, (10.0, 20.0), (1.0, 0.0));
        assert!(q.slots[0].0 > q.slots[8].0);
        assert!((q.slots[0].1 - q.slots[2].1).abs() > 0.5);

        // Кадр владельца `bugs/10.png`: семеро крестьян — четыре в передней
        // шеренге и три в задней.
        let r = preview(&loose_grid(7), pitch, (0.0, 0.0), (0.0, 1.0));
        assert_eq!((r.cols, r.rows, r.slots.len()), (4, 2, 7));

        // Контур накрывает все клетки.
        let b = p.border();
        let (minx, maxx) = (
            b.iter().fold(f32::MAX, |a, p| a.min(p.0)),
            b.iter().fold(f32::MIN, |a, p| a.max(p.0)),
        );
        assert!(p
            .slots
            .iter()
            .all(|s| s.0 >= minx - 1e-3 && s.0 <= maxx + 1e-3));
        let (miny, maxy) = (
            b.iter().fold(f32::MAX, |a, p| a.min(p.1)),
            b.iter().fold(f32::MIN, |a, p| a.max(p.1)),
        );
        assert!(p
            .slots
            .iter()
            .all(|s| s.1 >= miny - 1e-3 && s.1 <= maxy + 1e-3));
    }

    /// Кисть и ядро раскладывают одну и ту же толпу ОДИНАКОВО: сетка, шаг и
    /// сами клетки. Сторож против второй копии правила в клиенте.
    #[test]
    fn preview_slots_match_the_core() {
        use sim::fx::{Fx, V2};
        let dir = V2::new(Fx::ZERO, Fx::ONE);
        let radius = sim::formation::px(sim::formation::RADIUS_DEFAULT_PX);
        let pitch = sim::formation::group_pitch_px(radius);
        assert_eq!(pitch, pitch_px(radius.to_num::<f32>(), false));
        let goal = V2::new(Fx::from_num(10), Fx::from_num(20));
        for n in 1..=24usize {
            let (cols, rows) = sim::formation::group_cols_rows(n as u32);
            let p = preview(&loose_grid(n), pitch, (10.0, 20.0), (0.0, 1.0));
            assert_eq!((p.cols, p.rows), (cols as usize, rows as usize), "n={n}");
            for i in 0..n {
                let cell = ((i / cols as usize) as u32, (i % cols as usize) as u32);
                let want = sim::formation::slot(goal, dir, pitch, cols, rows, cell, false);
                let got = p.slots[i];
                assert!(
                    (want.x.to_num::<f32>() - got.0).abs() < 1e-3
                        && (want.y.to_num::<f32>() - got.1).abs() < 1e-3,
                    "n={n} i={i}: ядро {want:?}, кисть {got:?}"
                );
            }
        }
    }

    /// Отрядный взгляд под тест: свежий отряд маской `sid` и `n` рядовыми,
    /// стоящими кучей у точки приказа (сетку раздаст пересборка).
    fn squad_view(sid: &str, n: u32) -> (crate::logic::SquadView, Vec<(f32, f32)>) {
        let formation = data::formation::index_of(sid).expect("маска есть в каталоге");
        let def = &sim::formation::CATALOG[formation as usize];
        let pos: Vec<(f32, f32)> = (0..n)
            .map(|i| (10.0 + (i % 5) as f32 * 0.2, 20.0 + (i / 5) as f32 * 0.2))
            .collect();
        (
            crate::logic::SquadView {
                representative: None,
                alive: true,
                owner: 0,
                formation,
                dir: (0.0, 1.0),
                // Отряд рождается с уже розданной сеткой (`fill_grid` =
                // `_player_SetSquadFormation`, player.script:819-859).
                grid: sim::squad::fill_grid(
                    def,
                    &(0..n)
                        .map(|i| sim::UnitId {
                            index: i,
                            generation: 0,
                        })
                        .collect::<Vec<_>>(),
                    None,
                    None,
                ),
                officer: None,
                drummer: None,
                need_rebuild: true,
            },
            pos,
        )
    }

    fn cells_of(sq: &crate::logic::SquadView, pos: &[(f32, f32)]) -> Grid {
        squad_grid(sq, (10.0, 20.0), (0.0, 1.0), |id| {
            pos.get(id.index as usize).copied()
        })
    }

    /// Занятые клетки по рядам: `rows[i]` — сколько мест в ряду `i`.
    fn rows_of(grid: &Grid) -> Vec<usize> {
        (0..grid.rows)
            .map(|r| grid.cells.iter().filter(|c| c.0 == r).count())
            .collect()
    }

    /// Баг владельца 10 (`bugs/5.png`): при выбранном КАРЕ протяжка обязана
    /// рисовать КАРЕ, а не шеренгу. Проверяем все три кнопки строя на обеих
    /// пехотных вместимостях — раскладка кисти обязана быть маской из
    /// `formations.cfg`, клетка в клетку.
    #[test]
    fn preview_follows_the_squad_mask() {
        let pitch = 32;
        let cells = |sid: &str, n: u32| {
            let (sq, pos) = squad_view(sid, n);
            cells_of(&sq, &pos)
        };

        // 15 человек. Шеренга — РОВНО ОДИН ряд в 15 мест (`LINE15`:
        // единственная строка `*` при пустых передних рядах маски).
        let line = cells("LINE15", 15);
        assert_eq!((line.cols, line.cells.len()), (15, 15));
        assert_eq!(
            rows_of(&line).iter().filter(|k| **k > 0).count(),
            1,
            "шеренга — один ряд: {:?}",
            rows_of(&line)
        );
        // Колонна `SQUARE15` — 5 в ширину, четыре ряда.
        let column = cells("SQUARE15", 15);
        assert_eq!((column.cols, column.cells.len()), (5, 15));
        assert_eq!(rows_of(&column), vec![4, 4, 4, 3]);
        // Каре `KARE15` — квадрат 5×4 с ПОЛОЙ серединой: во внутренних рядах
        // заняты только края.
        let kare = cells("KARE15", 15);
        assert_eq!((kare.cols, kare.rows, kare.cells.len()), (5, 4, 15));
        assert_eq!(rows_of(&kare), vec![5, 3, 2, 5], "полая середина каре");

        // 36 человек: шеренга 18×2, колонна 6×6, каре — рамка 10×10.
        let line = cells("LINE36", 36);
        assert_eq!((line.cols, line.cells.len()), (18, 36));
        assert_eq!(rows_of(&line).iter().filter(|k| **k > 0).count(), 2);
        let column = cells("SQUARE36", 36);
        assert_eq!((column.cols, column.cells.len()), (6, 36));
        assert_eq!(rows_of(&column).iter().filter(|k| **k > 0).count(), 6);
        let kare = cells("KARE36", 36);
        assert_eq!((kare.cols, kare.rows, kare.cells.len()), (10, 10, 36));
        assert_eq!(
            rows_of(&kare),
            vec![10, 2, 2, 2, 2, 2, 2, 2, 2, 10],
            "рамка каре"
        );
        // Каре у́же и глубже шеренги того же состава — то самое, чего кисть
        // не показывала: раньше она рисовала обе одинаковой сеткой толпы.
        assert!(kare.cols < line.cols && kare.rows > line.rows);

        // Слоты каре стоят решёткой ЗА точкой приказа и вправду квадратны.
        let p = preview(&kare, pitch, (10.0, 20.0), (0.0, 1.0));
        assert_eq!(p.slots.len(), 36);
        let ys: Vec<f32> = p.slots.iter().map(|s| s.1).collect();
        let xs: Vec<f32> = p.slots.iter().map(|s| s.0).collect();
        let span = |v: &[f32]| {
            v.iter().cloned().fold(f32::MIN, f32::max) - v.iter().cloned().fold(f32::MAX, f32::min)
        };
        assert!(
            ys.iter().cloned().fold(f32::MIN, f32::max) < 20.0,
            "строй стои́т ЗА точкой приказа"
        );
        assert!(
            (span(&xs) - span(&ys)).abs() < 1e-3,
            "каре квадратно: {} × {}",
            span(&xs),
            span(&ys)
        );
        // И это не сетка толпы: `_group_CalcColsRows(36)` дала бы 12 колонок.
        assert_eq!(loose_grid(36).cols, 12);
    }

    /// Клетки кисти у отряда — те же, что раздаёт ядро приказом
    /// (`sim::squad::rebuild_grid` в `World::squad_form_up`): сторож против
    /// второй формулы строя в клиенте.
    #[test]
    fn squad_preview_slots_match_the_core() {
        use sim::fx::{Fx, V2};
        let (sq, pos) = squad_view("KARE36", 36);
        let grid = cells_of(&sq, &pos);
        let pitch = sim::formation::pitch_px(sim::formation::px(sim::formation::RADIUS_DEFAULT_PX));
        let p = preview(&grid, pitch, (10.0, 20.0), (0.0, 1.0));
        let goal = V2::new(Fx::from_num(10), Fx::from_num(20));
        let dir = V2::new(Fx::ZERO, Fx::ONE);
        for (i, cell) in grid.cells.iter().enumerate() {
            let want = sim::formation::slot(goal, dir, pitch, grid.cols, grid.rows, *cell, false);
            let got = p.slots[i];
            assert!(
                (want.x.to_num::<f32>() - got.0).abs() < 1e-3
                    && (want.y.to_num::<f32>() - got.1).abs() < 1e-3,
                "клетка {cell:?}: ядро {want:?}, кисть {got:?}"
            );
        }
    }

    /// Мёртвые клетку кисти не занимают: у отряда, потерявшего часть состава,
    /// клеток ровно по числу живых.
    #[test]
    fn dead_squad_members_leave_the_preview() {
        let (sq, mut pos) = squad_view("KARE36", 36);
        assert_eq!(cells_of(&sq, &pos).cells.len(), 36);
        pos.truncate(20);
        assert_eq!(cells_of(&sq, &pos).cells.len(), 20);
    }

    /// Контур стрелки: семь точек, остриё ровно на `ArrowLength` от базы,
    /// наконечник шире древка.
    #[test]
    fn arrow_outline_shape() {
        let cfg = StretchCfg::default();
        let pts = arrow_outline(&cfg, (0.0, 0.0), (0.0, 1.0));
        assert_eq!(pts.len(), 7);
        let tip = pts[3];
        assert!(
            (tip.0).abs() < 1e-6 && (tip.1 - 1.0).abs() < 1e-6,
            "{tip:?}"
        );
        assert!((pts[4].0 - 0.1).abs() < 1e-6, "полуширина наконечника 0.1");
        assert!((pts[6].0 - 0.05).abs() < 1e-6, "полутолщина древка 0.05");
        assert!((pts[2].1 - 0.7).abs() < 1e-6, "наконечник длиной 0.3");
        // Тот же контур, развёрнутый на 90°, — те же длины.
        let rot = arrow_outline(&cfg, (5.0, 5.0), (1.0, 0.0));
        let tip = rot[3];
        assert!(
            (tip.0 - 6.0).abs() < 1e-6 && (tip.1 - 5.0).abs() < 1e-6,
            "{tip:?}"
        );
    }

    #[test]
    fn short_diagonal_samples_world_axes_but_half_tile_is_continuous() {
        // N-C148: замеры при dy=4. У центра экрана сжатие по вертикали
        // равно sin(32°), длины в этом опыте лежат между 0,1 и 0,5.
        let dy = 4. / 32_f32.to_radians().sin();
        for (dx, angle) in [
            (14, 27.),
            (15, 27.),
            (16, 24.),
            (18, 24.),
            (19, 21.),
            (21, 21.),
        ] {
            for sign in [-1., 1.] {
                let point = (dx as f32 / 60., sign * dy / 60.);
                let front = |center| front_dir((0., 0.), point, center).unwrap();
                let (x, y) = front((5., 2.));
                assert_eq!((x, y), front((-3., 4.)));
                assert!((y.atan2(x).to_degrees() - sign * angle).abs() < 1e-4);
            }
        }
        for point in [(0.3, 0.4), (-3., -4.)] {
            let (x, y) = front_dir((0., 0.), point, (0., 0.)).unwrap();
            assert!((x * point.1 - y * point.0).abs() < 1e-5);
        }
    }

    /// Порог 0.1 тайла: короткий жест — приказ по цели и фронт «по умолчанию»,
    /// длинный — «идти на землю» и фронт по протяжке.
    #[test]
    fn stretch_radius_splits_click_and_drag() {
        assert!(dragged_xyz((0., 0., 0.), (0.08, 0.08, 0.)));
        assert!(dragged_xyz((0., 0., 0.), (0.1, 0., 0.)));
        assert!(!dragged_xyz((0., 0., 0.), (0.09, 0., 0.)));
        assert!(!dragged((10.0, 10.0), (10.05, 10.0)));
        for (dx, drag) in [(0.099, false), (0.1, true), (0.101, true)] {
            assert_eq!(dragged((0.0, 0.0), (dx, 0.0)), drag);
        }
        assert!(dragged((10.0, 10.0), (10.2, 10.0)));
        let front = |dx, distance| front_dir((0., 0.), (dx, 0.), (0., distance));
        assert_eq!(front(0.099, 0.5), Some((0., -1.)));
        assert_eq!(front(0.1, 0.5), Some((0., -1.)));
        assert_eq!(front(0.1, 0.499), None);
        for dx in [0.101, 0.499, 0.5, 5.] {
            assert_eq!(front(dx, 0.), Some((1., 0.)));
        }
    }
}
