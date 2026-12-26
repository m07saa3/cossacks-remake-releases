//! Мировой HUD: то, что интерфейс рисует В МИРОВЫХ КООРДИНАТАХ.
//!
//! Спека — `docs/spec/worldhud.md`; здесь чистая часть (геометрия, цвета,
//! правила показа), Bevy-слой — `crates/client/src/worldhud.rs`.
//!
//! В оригинале это класс `TXGroupHUDCollection`, и таких контейнеров ровно
//! два (`inithud.inc:22,46`):
//!
//! * `hud` — полоски здоровья, привязываются ТОЛЬКО к зданиям;
//! * `envhud` — значки месторождений (золото/железо/уголь) над залежами.
//!
//! Чего в мировом HUD оригинала НЕТ (разведано отрицательно, спека §5):
//! полосок hp у ЮНИТОВ, полоски прогресса стройки и найма, счётчика крестьян
//! над шахтой, номеров отрядов (`ctrlgroupmask` нигде не рисуется,
//! `onshortcut.inc:668-800`), подписей и значков состояния.

/// Высота полоски, px (`showhud.inc:87`, `cMeterHeight`).
pub const METER_HEIGHT: f32 = 8.0;
/// Отступ заливки сверху и снизу, px (`showhud.inc:88`, `cFillPadding`;
/// по бокам он занулён множителем `*0`, `:131`).
pub const FILL_PADDING: f32 = 1.0;
/// Доля экранной ширины AABB, которую занимает полоска (`showhud.inc:109`).
pub const WIDTH_FACTOR: f32 = 0.9;
/// Доля диагонали пятна объекта, добавляемая к подъёму (`showhud.inc:111`).
pub const Z_HEIGHT_FACTOR: f32 = 0.1;
/// Минимальная ширина заливки, px (`showhud.inc:116`, `Max(3, …)`).
pub const MIN_FILL: f32 = 3.0;
/// Затемнение мировой полоски против панельной (`showhud.inc:139-146` против
/// `showunitcontrol.inc:700-706`).
pub const WORLD_DIM: f32 = 0.525;
/// Цвет рамки (`showhud.inc:122-126`): (0.05, 0.05, 0.05) = RGB8 (13, 13, 13).
pub const FRAME_TONE: f32 = 0.05;
/// Верхние блики заливки (`showhud.inc:158, 162`).
pub const HIGHLIGHT: [f32; 2] = [1.5, 1.25];
/// Нижние тени заливки (`showhud.inc:166, 170`).
pub const SHADOW: [f32; 2] = [0.6, 0.8];
/// Порог смены ветки цвета (`showhud.inc:137`): `perc >= 0.66`, то есть
/// `hp/maxhp >= 0.71667`.
pub const COLOR_BREAK: f32 = 0.66;

/// `TerrainOffset` контейнера значков месторождений, тайлов
/// (`inithud.inc:57`). У контейнера полосок он 0.0 (`inithud.inc:32`).
pub const ENVHUD_TERRAIN_OFFSET: f32 = 2.0;
/// Сторона значка месторождения, px. В материале 60×60 (`hud.mat:6514`), но
/// шаблонное сопоставление с эталоном `game.hud` даёт 48 (масштаб 0.8) —
/// закон масштабирования `TXGroupHUDCollection` в скриптах не выводится
/// (спека §8.2), поэтому число эмпирическое и вынесено сюда.
pub const ENVHUD_ICON_PX: f32 = 48.0;
/// Фейд появления значка, с (`gui.script:3521`).
pub const ENVHUD_FADE_IN: f32 = 0.75;
/// Фейд исчезновения значка, с (`gui.script:3525`).
pub const ENVHUD_FADE_OUT: f32 = 0.5;
/// Полупрозрачность значка залежи, известной ТОЛЬКО по апгрейду «геология»
/// (`gui.script:3488-3489`): в тумане, но геолог её помнит.
pub const GEOLOGY_BLEND: f32 = 0.5;

/// Сторона значка месторождения при DPI-масштабе интерфейса `dpi_scale`.
///
/// `envhud` — единственный из двух контейнеров, который получает
/// `_gui_AbsScaleByDPI` (`inithud.inc:47`), то есть на высоком разрешении
/// масштабируется ВЕСЬ его поддеревом: `SetGUIElementScale(elm, 2, 2)` при
/// `GetViewerHeight > 1535` (`gui.script:157-161, 172-185`). Полоски hp
/// (`hud`) DPI не получают и остаются в тех же 8 px (спека §4.2, §7).
pub fn envhud_icon_px(dpi_scale: f32) -> f32 {
    ENVHUD_ICON_PX * dpi_scale.max(0.0)
}

/// Габарит объекта в тайлах — то, что оригинал берёт из
/// `CustomBoundingAABBMin/Max` (`.prop`, оси игры: z — вверх у модели,
/// но в AABB вверх — это Y, см. `showhud.inc:110`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Default for Aabb {
    /// Куб ±0.5 шаблона зданий (`ref/refbuilding.prop:85-94`).
    fn default() -> Self {
        Aabb {
            min: [-0.5; 3],
            max: [0.5; 3],
        }
    }
}

/// Правило показа полоски (`showhud.inc:72, 84` после схлопывания веток):
/// `bShowOnlyDamaged` — константа `True` (`:69`), поэтому выделение, наведение
/// и Alt ни на что не влияют, а остаётся ровно «живое ДОСТРОЕННОЕ здание с
/// `hp <> maxhp`». Владелец не проверяется: повреждённое здание врага в зоне
/// видимости тоже с полоской (`doprogress.inc:402` обходит всех игроков).
pub fn shows_bar(alive: bool, built: bool, hp: i32, maxhp: i32) -> bool {
    alive && built && maxhp > 0 && hp != maxhp
}

/// `VectorRotateY` — поворот вектора вокруг вертикали на `deg` градусов.
pub fn rotate_y(x: f32, z: f32, deg: f32) -> (f32, f32) {
    let (s, c) = deg.to_radians().sin_cos();
    (x * c + z * s, -x * s + z * c)
}

/// Эвристика разворота перед поворотом AABB (`showhud.inc:97-102`):
/// `if roll > 90 then roll := -roll else if roll <= -45 then roll := -roll`.
/// Смысла в скриптах она не объясняет (спека §8.3) — перенесена дословно.
pub fn hud_roll(roll_deg: f32) -> f32 {
    // Обе ветки скрипта дают одно и то же (`roll := -roll`) — условие
    // оставлено читаемым, как в оригинале.
    if roll_deg > 90.0 || roll_deg <= -45.0 {
        -roll_deg
    } else {
        roll_deg
    }
}

/// Размеры полоски в пикселях для данного масштаба камеры.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarMetrics {
    /// Полная ширина рамки, px (`sizex`, `showhud.inc:109`).
    pub size_x: f32,
    /// Подъём верха полоски над точкой привязки, px
    /// (`floor(perspheight + perspZheight)`, `showhud.inc:110-111, 119`).
    pub lift: f32,
}

/// Геометрия полоски (`showhud.inc:91-119`). `px_per_tile` — сколько
/// пикселей занимает тайл по горизонтали на экранной строке привязки
/// (у оригинала это `1/scale`, где `scale = perspwidth / ширина_окна`).
pub fn bar_metrics(aabb: &Aabb, roll_deg: f32, px_per_tile: f32) -> BarMetrics {
    let roll = hud_roll(roll_deg);
    let (x1, z1) = rotate_y(aabb.min[0], aabb.min[2], roll);
    let (x2, z2) = rotate_y(aabb.max[0], aabb.max[2], roll);
    let size_x = ((x2 - x1).abs() * px_per_tile * WIDTH_FACTOR).round();
    // perspheight — экранная высота объекта; perspZheight — 10 % диагонали
    // его пятна на земле (тоже в пикселях).
    let persp_height = (aabb.max[1] - aabb.min[1]).abs() * px_per_tile;
    let persp_z = (x2 - x1).hypot(z2 - z1).abs() * Z_HEIGHT_FACTOR * px_per_tile;
    BarMetrics {
        size_x: size_x.max(0.0),
        lift: (persp_height + persp_z).floor(),
    }
}

/// Ширина заливки (`showhud.inc:113-116`): `Max(3, floor(progress·sizex))`,
/// где `progress = clamp(hp, 0, maxhp)/maxhp`.
pub fn fill_width(hp: i32, maxhp: i32, size_x: f32) -> f32 {
    let progress = if maxhp > 0 {
        hp.clamp(0, maxhp) as f32 / maxhp as f32
    } else {
        0.0
    };
    (progress * size_x).floor().max(MIN_FILL)
}

/// Цвет заливки (`showhud.inc:134-154`) — кусочно-линейная функция С РАЗРЫВОМ
/// на `perc = 0.66`, домноженная на [`WORLD_DIM`]:
///
/// ```text
/// perc = hp/maxhp * 1.2 - 0.2
/// perc >= 0.66: r = (2 - 2·perc)·0.525, g = 0.525
/// иначе:        r = 0.525,              g = perc·1.05
/// b = 0 всегда
/// ```
///
/// Компоненты — прямо в sRGB (движок множит белый пиксель атласа на
/// коэффициент), поэтому 0.525 → RGB8 134. Ниже 1/6 hp `g` в скрипте уходит
/// в минус — здесь зажимается в 0 (спека §8.7).
pub fn bar_color(hp: i32, maxhp: i32) -> [f32; 3] {
    // hp в этой формуле НЕ клампится (`showhud.inc:136`), но отрицательного
    // hp у нас не бывает: мёртвое здание полоски не показывает.
    let frac = if maxhp > 0 {
        hp as f32 / maxhp as f32
    } else {
        0.0
    };
    let perc = frac * 1.2 - 0.2;
    let (r, g) = if perc >= COLOR_BREAK {
        ((2.0 - 2.0 * perc) * WORLD_DIM, WORLD_DIM)
    } else {
        (WORLD_DIM, perc * 2.0 * WORLD_DIM)
    };
    [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), 0.0]
}

/// Прямоугольник полоски в пикселях ОТНОСИТЕЛЬНО левого верхнего угла рамки.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Цвет в sRGB-компонентах 0..1 (умножение белого пикселя атласа).
    pub color: [f32; 3],
}

/// Сколько прямоугольников в полоске (`showhud.inc:119-175`).
pub const BAR_RECTS: usize = 11;

fn tint(c: [f32; 3], k: f32) -> [f32; 3] {
    [
        (c[0] * k).clamp(0.0, 1.0),
        (c[1] * k).clamp(0.0, 1.0),
        (c[2] * k).clamp(0.0, 1.0),
    ]
}

/// Раскладка полоски — 11 прямоугольников В ПОРЯДКЕ РИСОВАНИЯ
/// (`showhud.inc:119-175`, таблица спеки §3.3). Первый — рамка, он же
/// родитель: его начало и есть точка отсчёта.
///
/// Дети родителем НЕ обрезаются: `hud_frm_1` шире рамки на пиксель в каждую
/// сторону, а чёрные пиксели углов стоят на `x = sizex-1`, то есть на углу
/// РАМКИ, а не заливки — при малом hp они висят отдельно.
pub fn bar_rects(size_x: f32, fill_w: f32, color: [f32; 3]) -> [BarRect; BAR_RECTS] {
    let frame = [FRAME_TONE, FRAME_TONE, FRAME_TONE];
    let black = [0.0, 0.0, 0.0];
    let fill_h = METER_HEIGHT - 2.0 * FILL_PADDING;
    let r = |x: f32, y: f32, w: f32, h: f32, color: [f32; 3]| BarRect { x, y, w, h, color };
    [
        // 1 hud_frm — силуэт и незаполненная часть.
        r(0.0, 0.0, size_x, METER_HEIGHT, frame),
        // 2 hud_frm_1 — «уши» на пиксель шире рамки.
        r(-1.0, FILL_PADDING, size_x + 2.0, fill_h, frame),
        // 3 hud_fill.
        r(0.0, FILL_PADDING, fill_w, fill_h, color),
        // 4-5 верхние блики.
        r(0.0, FILL_PADDING, fill_w, 1.0, tint(color, HIGHLIGHT[0])),
        r(
            0.0,
            FILL_PADDING + 1.0,
            fill_w,
            1.0,
            tint(color, HIGHLIGHT[1]),
        ),
        // 6-7 нижние тени (valParentBottomHeight: y = 6 и 5 при высоте 6).
        r(0.0, fill_h, fill_w, 1.0, tint(color, SHADOW[0])),
        r(0.0, fill_h - 1.0, fill_w, 1.0, tint(color, SHADOW[1])),
        // 8-11 чёрные пиксели углов.
        r(0.0, FILL_PADDING, 1.0, 1.0, black),
        r(0.0, fill_h, 1.0, 1.0, black),
        r(size_x - 1.0, FILL_PADDING, 1.0, 1.0, black),
        r(size_x - 1.0, fill_h, 1.0, 1.0, black),
    ]
}

/// Левый верхний угол рамки по точке привязки (`showhud.inc:119`):
/// `F = (ax - (sizex div 2), ay - lift)`.
pub fn bar_origin(anchor: (f32, f32), m: &BarMetrics) -> (f32, f32) {
    (anchor.0 - (m.size_x / 2.0).floor(), anchor.1 - m.lift)
}

/// Материал значка месторождения (`showhud.inc:19-20, 31`): значок есть
/// только у золота, железа и угля (`itype >= gc_resource_type_gold`), имя —
/// `hud.res.<itype>`.
///
/// `kind` — индекс ресурса ЯДРА (`RES_FOOD = 0` … `RES_COAL = 5`), а `itype`
/// оригинала нумеруется с единицы (`dmscript.global:791-797`), отсюда `+1`.
pub fn deposit_material(kind: u8) -> Option<String> {
    let itype = u32::from(kind) + 1;
    (4..=6).contains(&itype).then(|| format!("hud.res.{itype}"))
}

/// Флажок точки сбора над зданием (`showrallypoints.inc:18-31`, спека §6.2):
/// объект ВЫДЕЛЕН, у него выставлен `TObj.brally` (игрок ставил точку) и
/// класс её вообще допускает — `bcansetrally` (`unit.script:583-591`).
///
/// Все три условия — И: `ShowRallyPoints` каждый раз сносит все флажки и
/// заново обходит `gSelectedObjects`, поэтому со снятием выделения флажок
/// исчезает в тот же кадр.
pub fn shows_rally_flag(selected: bool, alive: bool, can_rally: bool, rally_set: bool) -> bool {
    selected && alive && can_rally && rally_set
}

/// Состояние значка залежи на кадр (`_gui_UpdateHighlights`, ветка
/// `gc_baseid_res`, `gui.script:3478-3491`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IconVis {
    /// `bVisible = bGeology or bNotInFOW` — значок должен быть на экране;
    /// иначе он гаснет фейдом [`ENVHUD_FADE_OUT`].
    pub show: bool,
    /// `userBlend` — 1 или [`GEOLOGY_BLEND`]. Ставится СРАЗУ
    /// (`SetGUIElementUserBlend`, `gui.script:3517`), а не фейдом: залежь,
    /// уходящая в туман при «геологии», не тает, а мгновенно тускнеет.
    pub blend: f32,
}

/// Правило показа значка залежи: `bNotInFOW` — точка залежи под обзором
/// СЕЙЧАС (`GetFOWLOSData > 0` или туман выключен), `geology` —
/// `gPlayer[myPl].bgeology`.
///
/// * под обзором — значок виден целиком (blend 1), знает игрок геологию или нет;
/// * в тумане с геологией — виден, но полупрозрачным (blend 0.5);
/// * в тумане без геологии — значка нет.
pub fn icon_vis(geology: bool, in_los: bool) -> IconVis {
    let show = geology || in_los;
    IconVis {
        show,
        blend: if show && !in_los { GEOLOGY_BLEND } else { 1.0 },
    }
}

/// Шаг фейда значка за кадр длиной `dt` секунд: вверх за [`ENVHUD_FADE_IN`],
/// вниз за [`ENVHUD_FADE_OUT`] (`gui.script:3521, 3525`). Возвращает долю
/// 0..1, на которую потом множится [`IconVis::blend`].
pub fn fade_step(fade: f32, show: bool, dt: f32) -> f32 {
    let secs = if show {
        ENVHUD_FADE_IN
    } else {
        ENVHUD_FADE_OUT
    };
    let step = dt.max(0.0) / secs.max(1e-3);
    if show {
        (fade + step).min(1.0)
    } else {
        (fade - step).max(0.0)
    }
}

/// Итоговая непрозрачность значка: фейд × бленд.
pub fn icon_alpha(fade: f32, blend: f32) -> f32 {
    (fade * blend).clamp(0.0, 1.0)
}

/// Аналог `GetGameObjectIsVolumeClippedByHandle` (`doprogress.inc:418`):
/// элемент считается «на экране», если его точка привязки не дальше `margin`
/// пикселей от кадра. Полоска и значок рисуются ВЫШЕ привязки, поэтому запас
/// нужен с каждой стороны.
pub fn on_screen(anchor: (f32, f32), view: (f32, f32), margin: f32) -> bool {
    anchor.0 >= -margin
        && anchor.1 >= -margin
        && anchor.0 <= view.0 + margin
        && anchor.1 <= view.1 + margin
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb8(c: [f32; 3]) -> [u8; 3] {
        [
            (c[0] * 255.0).round() as u8,
            (c[1] * 255.0).round() as u8,
            (c[2] * 255.0).round() as u8,
        ]
    }

    /// Полоска — только у ДОСТРОЕННОГО ПОВРЕЖДЁННОГО здания; недострой и
    /// целое здание её не показывают (спека §3.1, §9.1-9.3).
    #[test]
    fn bar_shows_only_for_damaged_finished_building() {
        assert!(shows_bar(true, true, 900, 1000));
        assert!(!shows_bar(true, true, 1000, 1000), "целое — без полоски");
        assert!(!shows_bar(true, false, 10, 1000), "недострой — без полоски");
        assert!(!shows_bar(false, true, 10, 1000), "мёртвое — без полоски");
    }

    /// Точки перегиба цвета из таблицы спеки §3.4, включая РАЗРЫВ на 71.67 %.
    #[test]
    fn bar_color_breaks_at_0_66() {
        assert_eq!(rgb8(bar_color(1000, 1000)), [0, 134, 0]);
        // perc = 0.66 ровно: верхняя ветка.
        assert_eq!(rgb8(bar_color(7167, 10000)), [91, 134, 0]);
        // Чуть ниже порога — скачок в яркость.
        assert_eq!(rgb8(bar_color(7166, 10000)), [134, 177, 0]);
        assert_eq!(rgb8(bar_color(5833, 10000)), [134, 134, 0]);
        // 1/6 hp и ниже — чисто красная, зелёный зажат в 0.
        assert_eq!(rgb8(bar_color(1667, 10000)), [134, 0, 0]);
        assert_eq!(rgb8(bar_color(1, 10000)), [134, 0, 0]);
        assert_eq!(bar_color(1, 10000)[1], 0.0, "g не уходит в минус");
        for hp in [0, 1, 500, 999, 1000] {
            assert_eq!(bar_color(hp, 1000)[2], 0.0, "синего в полоске нет никогда");
        }
    }

    /// Геометрия `denhou` из спеки §4.3: roll 135 → −135, ширина
    /// `0.9·2.652·k`, подъём `floor(1.420·k)`.
    #[test]
    fn bar_metrics_match_denhou_reference() {
        let aabb = Aabb {
            min: [-0.90, -0.15, -0.55],
            max: [1.35, 1.00, 0.95],
        };
        let m = bar_metrics(&aabb, 135.0, 45.0);
        // |x2−x1| после поворота = 2.652 тайла → 0.9·2.652·45 = 107.4 → 107.
        assert_eq!(m.size_x, 107.0);
        // (1.15 + 0.1·2.704)·45 = 63.9 → floor 63.
        assert_eq!(m.lift, 63.0);

        // Эвристика разворота: 135 → −135, −60 → 60, 45 остаётся 45.
        assert_eq!(hud_roll(135.0), -135.0);
        assert_eq!(hud_roll(-60.0), 60.0);
        assert_eq!(hud_roll(45.0), 45.0);
        assert_eq!(hud_roll(90.0), 90.0);
    }

    /// Без разворота ширина — просто 90 % экранной ширины AABB.
    #[test]
    fn bar_metrics_without_roll() {
        let aabb = Aabb {
            min: [-1.0, 0.0, -1.0],
            max: [1.0, 2.0, 1.0],
        };
        let m = bar_metrics(&aabb, 0.0, 50.0);
        assert_eq!(m.size_x, (0.9f32 * 2.0 * 50.0).round());
        // высота 2 тайла = 100 px, диагональ пятна 2·√2 → 0.1·2.828·50 = 14.1.
        assert_eq!(m.lift, 114.0);
    }

    /// Заливка: доля от ширины, но не меньше трёх пикселей.
    #[test]
    fn fill_width_floors_and_clamps() {
        assert_eq!(fill_width(50, 100, 101.0), 50.0);
        assert_eq!(fill_width(1, 100, 100.0), MIN_FILL, "минимум 3 px");
        assert_eq!(fill_width(0, 100, 100.0), MIN_FILL);
        assert_eq!(fill_width(100, 100, 100.0), 100.0);
        assert_eq!(fill_width(-5, 100, 100.0), MIN_FILL, "hp клампится");
    }

    /// Раскладка 11 прямоугольников (таблица спеки §3.3).
    #[test]
    fn bar_layout_is_eleven_rects() {
        let c = bar_color(500, 1000);
        let rects = bar_rects(100.0, 40.0, c);
        assert_eq!(rects.len(), BAR_RECTS);
        // Рамка (S × 8) и её «уши» (S+2 × 6, на пиксель левее).
        assert_eq!((rects[0].w, rects[0].h), (100.0, 8.0));
        assert_eq!((rects[1].x, rects[1].w, rects[1].h), (-1.0, 102.0, 6.0));
        assert_eq!(rects[0].color, [FRAME_TONE; 3]);
        // Заливка — 6 строк от y=1; блики и тени по краям.
        assert_eq!((rects[2].y, rects[2].w, rects[2].h), (1.0, 40.0, 6.0));
        assert_eq!(rects[3].color, tint(c, 1.5));
        assert_eq!(rects[4].y, 2.0);
        assert_eq!((rects[5].y, rects[5].color), (6.0, tint(c, 0.6)));
        assert_eq!((rects[6].y, rects[6].color), (5.0, tint(c, 0.8)));
        // Чёрные пиксели углов: два на x=0 и два на x = sizex−1 (угол РАМКИ).
        for (i, want) in [
            (7, (0.0, 1.0)),
            (8, (0.0, 6.0)),
            (9, (99.0, 1.0)),
            (10, (99.0, 6.0)),
        ] {
            assert_eq!((rects[i].x, rects[i].y), want, "чёрный пиксель {i}");
            assert_eq!(rects[i].color, [0.0; 3]);
            assert_eq!((rects[i].w, rects[i].h), (1.0, 1.0));
        }
    }

    /// Точка отсчёта: полоска центрирована по привязке и поднята на `lift`.
    #[test]
    fn bar_origin_centers_on_anchor() {
        let m = BarMetrics {
            size_x: 101.0,
            lift: 63.0,
        };
        assert_eq!(bar_origin((500.0, 400.0), &m), (450.0, 337.0));
    }

    /// Значки — только у золота, железа и угля (спека §4.1, §9.7).
    #[test]
    fn deposit_icons_only_for_gold_iron_coal() {
        use sim::economy::{RES_COAL, RES_FOOD, RES_GOLD, RES_IRON, RES_STONE, RES_WOOD};
        assert_eq!(deposit_material(RES_GOLD).as_deref(), Some("hud.res.4"));
        assert_eq!(deposit_material(RES_IRON).as_deref(), Some("hud.res.5"));
        assert_eq!(deposit_material(RES_COAL).as_deref(), Some("hud.res.6"));
        for kind in [RES_FOOD, RES_WOOD, RES_STONE] {
            assert!(deposit_material(kind).is_none(), "у {kind} значка нет");
        }
        assert!(
            deposit_material(200).is_none(),
            "мусорный индекс — без значка"
        );
    }

    /// Видимость значка по условиям (спека §4.2, `gui.script:3478-3491`):
    /// туман решает показ, «геология» — только доживание в полупрозрачности.
    #[test]
    fn deposit_icon_visibility_by_fog_and_geology() {
        // Под обзором значок полный — с геологией и без неё.
        assert_eq!(
            icon_vis(false, true),
            IconVis {
                show: true,
                blend: 1.0
            }
        );
        assert_eq!(
            icon_vis(true, true),
            IconVis {
                show: true,
                blend: 1.0
            }
        );
        // В тумане: с геологией — полупрозрачный, без неё — значка нет.
        assert_eq!(
            icon_vis(true, false),
            IconVis {
                show: true,
                blend: GEOLOGY_BLEND
            }
        );
        assert!(!icon_vis(false, false).show, "туман без геологии — пусто");
        // Итоговая непрозрачность — произведение фейда и бленда.
        assert_eq!(icon_alpha(1.0, GEOLOGY_BLEND), 0.5);
        assert_eq!(icon_alpha(0.0, 1.0), 0.0);
    }

    /// Фейды: появление 0.75 с, исчезновение 0.5 с, оба линейные и с зажимом.
    #[test]
    fn deposit_icon_fade_takes_its_seconds() {
        // 0 → 1 ровно за ENVHUD_FADE_IN.
        let mut fade = 0.0;
        let dt = ENVHUD_FADE_IN / 3.0;
        for _ in 0..2 {
            fade = fade_step(fade, true, dt);
        }
        assert!((fade - 2.0 / 3.0).abs() < 1e-5, "две трети пути: {fade}");
        fade = fade_step(fade, true, dt);
        assert_eq!(fade, 1.0);
        assert_eq!(fade_step(fade, true, dt), 1.0, "выше единицы не растёт");
        // 1 → 0 ровно за ENVHUD_FADE_OUT (быстрее появления в полтора раза).
        let half = fade_step(1.0, false, ENVHUD_FADE_OUT / 2.0);
        assert!((half - 0.5).abs() < 1e-5, "половина пути вниз: {half}");
        assert_eq!(fade_step(1.0, false, ENVHUD_FADE_OUT), 0.0);
        assert_eq!(fade_step(0.0, false, 1.0), 0.0, "ниже нуля не падает");
    }

    /// DPI-масштаб получает ТОЛЬКО контейнер значков (`inithud.inc:47`):
    /// на 4К значок вдвое больше, а полоска hp — те же 8 px высоты.
    #[test]
    fn deposit_icon_doubles_on_high_dpi() {
        assert_eq!(envhud_icon_px(1.0), ENVHUD_ICON_PX);
        assert_eq!(envhud_icon_px(2.0), 96.0);
        assert_eq!(METER_HEIGHT, 8.0, "полоска DPI не масштабируется");
    }

    /// Флажок точки сбора: выделение + `bcansetrally` + `brally` (спека §6.2,
    /// §9.9). Не ставили точку — флажка нет даже у выделенной казармы.
    #[test]
    fn rally_flag_needs_selection_and_a_point_set_by_hand() {
        assert!(shows_rally_flag(true, true, true, true));
        assert!(
            !shows_rally_flag(false, true, true, true),
            "снял выделение — флажок снят"
        );
        assert!(
            !shows_rally_flag(true, true, false, true),
            "стена и дом точки сбора не имеют"
        );
        assert!(
            !shows_rally_flag(true, true, true, false),
            "точку не ставили — флажка нет"
        );
        assert!(!shows_rally_flag(true, false, true, true), "здание погибло");
    }

    /// Отсечение по кадру: привязка дальше запаса — элемента нет.
    #[test]
    fn off_screen_anchor_is_clipped() {
        let view = (1920.0, 1080.0);
        assert!(on_screen((0.0, 0.0), view, 64.0));
        assert!(on_screen((1920.0, 1080.0), view, 64.0));
        assert!(on_screen((-64.0, -64.0), view, 64.0), "ровно на границе");
        assert!(!on_screen((-65.0, 500.0), view, 64.0));
        assert!(!on_screen((500.0, 1145.0), view, 64.0));
    }
}
