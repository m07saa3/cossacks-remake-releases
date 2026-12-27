//! Миникарта (`client.minimap`): подложка-рельеф, точки объектов, рамка
//! камеры, клик-переход. Спека — `docs/spec/minimap.md`.
//!
//! Квадрат 240×240 в правом нижнем углу (отступ 8). Рамка — атласный спрайт
//! `minimap.background`, кант — 2 px цвета игрока, тело — процедурная текстура
//! 240×240. Слои тела, снизу вверх:
//!
//! 1. **Подложка** ([`MinimapRes::bake_terrain`]) — ЗАПЕКАЕТСЯ один раз на
//!    карту, как у оригинала (§4 п. 1: `GUIMiniMapUpdate` зовётся ровно из
//!    `_misc_SetDesert`): трава, песок берега, вода тёмными полосами И объекты
//!    `env` — лес, камень, залежи (§4 п. 2, `init.script:233-235`). Отсюда две
//!    буквально перенесённые особенности: срубленный лес с миникарты НЕ
//!    исчезает, а засеянная после старта пашня на ней НЕ появляется.
//! 2. **Туман** — неразведанное ровно чёрное, разведанное не тускнеет (§6):
//!    состояний два, а не три.
//! 3. **Точки игроков** — здания 3×3, юниты 2×2, свои выделенные белым (§5).
//! 4. **Кресты геологии** `cross1x1` поверх тумана (§5.4) и **метки границ
//!    режима мира** `ptborder` — по серому пикселю на столб, пока идёт
//!    перемирие (§5.4, `misc.script:1114-1131`; сами столбы —
//!    [`crate::peacetime`]).
//! 5. **Вспышка тревоги** `lens.0` 40×40, полный цикл мигания 0.2 с, жизнь
//!    10 с (§9, §11).
//! 6. **Трапеция обзора камеры** — белая линия 1 px без сглаживания (§7).
//!
//! Слой 1 живёт всю партию, слои 2–4 собираются в [`MinimapRes::base`] раз в
//! 50 мс (`Interval = 50` нативного поведения точки, §10), слои 5–6 кладутся
//! поверх каждый кадр — мигание и камера у оригинала тоже живут не на такте
//! примитивов.
//!
//! ЛКМ переносит камеру в точку (одиночный — плавно, двойной — мгновенно,
//! удержание повторяет перенос каждые 0.05 с), ПКМ по ОТПУСКАНИЮ проводит
//! ПОЛНЫЙ тракт правой кнопки — тот же, что по игровому полю: гашение режимов
//! охраны и точки обстрела, отказ от призрака постройки и от юнита палитры
//! редактора, приказ «идти в точку» и `GameManagerCancelBrush` за ним
//! (§8, [`click`]).
//!
//! Долги записи `client.minimap`:
//!
//! * DPI-масштаб ×2 при высоте окна > 1535 (§3.1): [`SIZE`] — константа 240;
//! * тревога у нас ловится по УБЫЛИ hp, а не по событию атаки/захвата, и не
//!   тянет за собой ни строку лога (20…23), ни звук, ни боевую музыку
//!   (`doprogress.inc:72-89`) — это записи `client.log-messages` и звука.

use crate::camera::{self, CamRig};
use crate::fow::FowRes;
use crate::game::{Game, NetRes};
use crate::hudatlas::HudAtlasRes;
use crate::input::SelRes;
use crate::render::water::{shore_tile, HeightField, TILE_GRASS};
use crate::resbar::HudUi;
use crate::GameEnt;
use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use client::logic::field::FieldMat;
use client::logic::fow::Vis;
use client::logic::orders;
use client::logic::UnitView;

/// Сторона тела миникарты, px (`initminimap.inc:5`).
pub const SIZE: f32 = 240.0;
/// Отступ от правого/нижнего края (`initminimap.inc:6-7`).
const MARGIN: f32 = 8.0;
/// Размер рамки-картинки `minimap.background` (`hud.mat:993-1001`).
const FRAME_W: f32 = 280.0;
const FRAME_H: f32 = 279.0;
/// Смещение тела внутри рамки (`initminimap.inc:20`, `−(−32,−31)`).
const BODY_IN_FRAME: (f32, f32) = (32.0, 31.0);
/// Толщина канта цвета игрока (`cBorderSize`, вынос `cOffset`).
const KANT: f32 = 2.0;

/// Слой миникарты: `SetGUIMiniMapLayer(3)` (`initminimap.inc:35`). Задан ЯВНО,
/// потому что без него порядок отрисовки решал порядок спавна корней UI, а он
/// у Bevy зависит от планировщика: миникарта и палитра редактора создаются
/// разными системами одного `OnEnter(Game)` без `chain`, и кто окажется
/// сверху — лотерея запуска.
///
/// Палитра редактора лежит НИЖЕ (слой по умолчанию): `InitMinimap` зовётся
/// последним из всех экранов (`doinitialize.inc:206` против `:87` у
/// `EditorControl`), то есть рамка миникарты у оригинала выше палитры. На
/// картинке это всё равно не проверить — одновременно их не бывает
/// ([`visibility`], спека §7).
pub const MINIMAP_Z: i32 = 3;

/// 13 цветов игроков (`minimap.md` §5.2), индекс = цвет.
const PALETTE: [(u8, u8, u8); 13] = [
    (0xCE, 0x08, 0x07), // 0 красный
    (0x1F, 0x65, 0xCB), // 1 синий
    (0x3A, 0xFF, 0xA0), // 2 мятный
    (0x92, 0x3D, 0xD8), // 3 фиолетовый
    (0xFF, 0x6A, 0x06), // 4 оранжевый
    (0x24, 0xB4, 0x12), // 5 зелёный
    (0xA4, 0xFF, 0xFF), // 6 голубой
    (0xFF, 0x50, 0x8C), // 7 розовый
    (0xFF, 0xEB, 0x00), // 8 жёлтый
    (0x00, 0x99, 0xA7), // 9 бирюзовый
    (0x8C, 0xBE, 0x50), // 10 оливковый
    (0x8C, 0x64, 0x50), // 11 серо-коричневый
    (0x90, 0x44, 0x07), // 12 коричневый (наёмник)
];

/// Тон подложки — трава миникарты (`minimap.md` §4.3, замер `(47,50,19)`).
const GRASS: [u8; 4] = [47, 50, 19, 255];
/// Неразведанное — ровно чёрное (§6 п. 1).
const UNKNOWN: [u8; 4] = [0, 0, 0, 255];
/// Выделенный свой объект — белый (§5.1).
const SELECTED: (u8, u8, u8) = (255, 255, 255);

/// **Коэффициент подложки: миникарта = текстура тайла × 0.61.**
///
/// Спека (§4 п. 3) даёт только отношение «трава миникарты против травы
/// освещённого мира» ≈ 0.58 и честно пишет, что это не выведенное число.
/// Замер против САМОЙ ТЕКСТУРЫ точнее и не зависит от света: средний цвет
/// `data/terrain/tiles/textures/grass1.dds` (DXT1 1024×1024, все тексели) —
/// `(76, 83, 31)`, трава на эталоне миникарты — `(47, 50, 19)`, то есть
/// 47/76 = 0.618, 50/83 = 0.602, 19/31 = 0.613. Значит подложка — это
/// текстура БЕЗ освещения, с одним общим множителем.
const BACKDROP_TONE: f32 = 0.61;

/// Цвет 0…255 под тоном подложки (округление к ближайшему).
const fn backdrop(r: f32, g: f32, b: f32) -> (u8, u8, u8) {
    (
        (r * BACKDROP_TONE + 0.5) as u8,
        (g * BACKDROP_TONE + 0.5) as u8,
        (b * BACKDROP_TONE + 0.5) as u8,
    )
}

/// Песок пляжа: те же блоки, которыми красит берег земля
/// ([`shore_tile`] → `sandsea1/5/6`, средние `(129,120,86)`, `(123,114,83)`,
/// `(125,116,86)` → `(126,117,85)`), под тоном подложки → `(77, 71, 52)`.
const SAND: (u8, u8, u8) = backdrop(126.0, 117.0, 85.0);

/// Вода: `WATERCOLOR`/`WATERCOLOR2` шейдера глади (`render/water.wgsl:48-49`,
/// порт `water.dev.frag`) в байтах и с тем же [`BACKDROP_TONE`]:
/// мелководье `0.61·255·(0.1, 0.24, 0.24)`, глубина `0.61·255·(0, 0.025, 0.05)`.
/// Глубокое ядро даёт сумму каналов 12 — спека §4 п. 4 намеряла на эталоне
/// «< 30», то есть попадаем.
const WATER_SHALLOW: (u8, u8, u8) = backdrop(0.1 * 255.0, 0.24 * 255.0, 0.24 * 255.0);
const WATER_DEEP: (u8, u8, u8) = backdrop(0.0, 0.025 * 255.0, 0.05 * 255.0);
/// Глубины перехода — те же, что у шейдера: `COAST2WATER_FADEDEPTH = 0.57`
/// (берег → вода) и `0.5 + 0.57 = 1.07` (мелководье → глубина),
/// `render/water.wgsl:40,181`.
const COAST_FADE: f32 = 0.57;
const DEEP_FADE: f32 = 1.07;

/// Ландшафт на подложке (`minimap.md` §4.2): объекты `env` запечены в
/// миникарту тёмными кляксами. Лес — тёмно-зелёный, камень — серый; блоба
/// достаточно по 1 px на узел (в кластере узлы садятся в соседние пиксели и
/// сливаются в пятно, как на эталоне).
const FOREST: (u8, u8, u8) = (24, 34, 12);
const ROCK: (u8, u8, u8) = (66, 64, 58);
/// Крест геологии (`cross1x1`, `minimap.md` §5.4): `#FFCE37`.
const GEOLOGY: (u8, u8, u8) = (0xFF, 0xCE, 0x37);
/// Метка границы режима мира (`ptborder`, `minimap.md` §5.3).
///
/// Квадрат `Width = Height = 4` px (`minimap.cfg:703-713`) при UV
/// `0.09375…0.125`, то есть вырезка `x ∈ [6,8)`, `y ∈ [20,22)` атласа 64×64 —
/// ДВА на два текселя, растянутые фильтром `maNearest` (`:742`) на 4×4 px.
/// Непрозрачен из них один, `(7,21)` цвета `#565656`, и на экране он даёт
/// блок **2×2 px** в правой-нижней четверти квадрата. Растяжение здесь —
/// правило, а не догадка: у `pl2x2` `Width = 3` при 3 текселях (1:1), у
/// `lens.0` `Width = 40` при 32 текселях.
const PTBORDER: (u8, u8, u8) = (0x56, 0x56, 0x56);

/// Шаг решётки посева, тайлы (`field-growth.md` §3.2, [`crate::envnodes`]):
/// клетка поля занимает 1.6981 тайла, и на миникарте её квадрат берётся
/// ВВЕРХ по округлению, иначе 49 клеток рассыпались бы в решето вместо
/// сплошной пашни.
const FIELD_CELL_TILES: f32 = 1.6981;

/// Вспышка тревоги `lens.0`: 40×40 экранных px, UV (0.5,0.5)–(1,1) текстуры
/// `data/hud/textures/primitives.bmp` (`minimap.cfg:29-49`).
const LENS_PX: i32 = 40;
/// Ядро в текселях — 32×32 из 64×64, то есть 40/32 = 1.25 px на тексель.
const LENS_TEXELS: f32 = 32.0;
/// Радиальный профиль альфы `lens.0`, снятый с `primitives.bmp` (32 bpp BGRA,
/// снизу вверх): индекс — радиус в текселях от центра области, значение —
/// средняя альфа кольца. Цвет во ВСЕЙ области ровно `(255, 0, 0)`, меняется
/// только альфа, максимум 135 = 0x87 (совпадает с замером спеки §5.3).
const LENS_ALPHA: [u8; 23] = [
    135, 135, 132, 128, 121, 113, 103, 91, 79, 66, 54, 42, 31, 23, 16, 11, 7, 4, 2, 1, 0, 0, 0,
];
/// **Полный цикл мигания вспышки, с.** `SetGUIMiniMapPrimitiveBlink(prim, 0.2,
/// 500)` (`miscext2.script:268`); спека читает 0.2 как ПОЛНЫЙ цикл
/// (`minimap.md` §11, строка «мигание 0.2 с ⇒ период 4 тика»), то есть
/// 0.1 с видно и 0.1 с скрыто. Провизорно по §11: период это или полупериод,
/// из данных не выводится (§13 п. 7) — вопрос заведён владельцу.
const BLINK_PERIOD: f32 = 0.2;
/// Время жизни вспышки, с (`cVisibleTime = 10`, `doprogress.inc:58`).
const ALARM_LIFE: f32 = 10.0;
/// Пауза между тревогами, с (`gc_gui_underattackalarminterval = 135`,
/// `dmscript.global:1227`).
const ALARM_INTERVAL: f32 = 135.0;

/// Такт слоя объектов, с: `Interval = 50` мс нативного поведения точки
/// (`misc.script:1044`, §10).
const DOT_INTERVAL: f32 = 0.05;
/// Автоповтор ЛКМ по миникарте, с (`KeyRepeatDelay = 0.05`, `menu.cfg:32`).
const KEY_REPEAT_DELAY: f32 = 0.05;
/// Окно двойного клика, с (`KeyDoubleDelay = 0.5`, `menu.cfg:33`).
const KEY_DOUBLE_DELAY: f32 = 0.5;

/// Цвет ИНТЕРФЕЙСА по индексу ЦВЕТА — `icons.keycolor.<color+1>` (§5.2).
///
/// Аргумент — `gMap.players[pl].color`, а НЕ индекс стороны: после выбора в
/// лобби это разные числа (`player-color.md` §10.1 п. 2). Владельца в цвет
/// переводит [`Game::color_of`], здесь же остаётся только выбор пикселя.
/// Индексы за краем таблицы (13 «чёрный» из старых сценариев и выше) берут
/// последний цвет — своего пикселя у нас для них нет.
pub fn palette_color(color: u8) -> (u8, u8, u8) {
    PALETTE[usize::from(color).min(PALETTE.len() - 1)]
}

/// Цвет клетки поля пшеницы на подложке по её стадии.
///
/// **НЕ ВЫЗЫВАЕТСЯ. Пашни на миникарте оригинала нет** (провизорное решение
/// ночного круга 2026-08-15, мандат «копировать буквально»): подложка
/// запекается один раз на карту (§4 п. 1), а поле создаётся `WriteNewP` уже
/// после запекания, поэтому на миникарту оно не попадает — как не исчезает
/// оттуда и срубленный лес. Таблица оставлена живой на случай, если владелец
/// решит отступить от оригинала: числа сняты с файлов игры и второй раз их
/// добывать не надо.
///
/// Поле рисуется БЕЗ ОСВЕЩЕНИЯ: `Ambient = Diffuse = 0`, вся яркость — в
/// `Emission` (`env.mat:74-91` для `field1`, тот же блок у остальных;
/// `field-growth.md` §6.1). Значит и в мире, и на запечённой подложке цвет
/// один и тот же: `Emission × текстура`, и множитель [`BACKDROP_TONE`] сюда
/// НЕ входит — он и есть «нет освещения».
///
/// Средний цвет видимой части текстуры (`data/materials/env/field*.dds`,
/// DXT5 512×256, усреднены тексели с альфой ≥ 128 — силуэт колосьев,
/// `BlendingMode = bmAlphaTest50`):
///
/// | стадия | текстура | среднее | эмиссия | итог |
/// |---|---|---|---|---|
/// | Grow1 | `field1` | (68, 77, 7) | 0.78125 | (53, 60, 5) |
/// | Grow2 | `field2` | (62, 70, 11) | 0.78125 | (48, 55, 9) |
/// | Grow3 | `field3` | (87, 86, 11) | 0.78125 | (68, 67, 9) |
/// | Grow4 | `field4` | (95, 85, 15) | 0.78125 | (74, 66, 12) |
/// | Ripe | `field` | (88, 68, 16) | (0.9098, 0.8549, 0.7647) | (80, 58, 12) |
/// | Eaten1 | `field5` | (81, 62, 13) | 0.78125 | (63, 48, 10) |
/// | Eaten2 | `field6` | (72, 54, 10) | 0.78125 | (56, 42, 8) |
/// | Stubble | `field7` | (63, 48, 8) | 0.78125 | (49, 38, 6) |
///
/// Зимние варианты (`field*w`) отдельного цвета не получают: зимы у нас нет
/// вовсе ([`client::logic::field::FieldMat::name`] зовётся с `winter = false`).
#[allow(dead_code)] // см. шапку: пашни на миникарте оригинала нет
pub fn field_color(mat: FieldMat) -> (u8, u8, u8) {
    match mat {
        FieldMat::Grow1 => (53, 60, 5),
        FieldMat::Grow2 => (48, 55, 9),
        FieldMat::Grow3 => (68, 67, 9),
        FieldMat::Grow4 => (74, 66, 12),
        FieldMat::Ripe => (80, 58, 12),
        FieldMat::Eaten1 => (63, 48, 10),
        FieldMat::Eaten2 => (56, 42, 8),
        FieldMat::Stubble => (49, 38, 6),
    }
}

/// Цвет точки объекта на миникарте (§5.1): белую получают ТОЛЬКО свои
/// выделенные (`bPicked := (myPlHnd = plHnd) and GetGameObjectPickedByHandle`,
/// `gui.script:3397-3398`) — выделение чужого объекта в режиме наблюдателя
/// цвет не меняет.
pub fn dot_color(color: u8, ours: bool, selected: bool) -> (u8, u8, u8) {
    if ours && selected {
        SELECTED
    } else {
        palette_color(color)
    }
}

/// Линейная смесь двух цветов (`t` вне 0..1 клампится).
fn mix(a: (u8, u8, u8), b: (u8, u8, u8), t: f32) -> (u8, u8, u8) {
    let t = t.clamp(0.0, 1.0);
    let ch = |x: u8, y: u8| {
        (x as f32 + (y as f32 - x as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    (ch(a.0, b.0), ch(a.1, b.1), ch(a.2, b.2))
}

/// Цвет пикселя подложки над водой: `depth` — насколько уровень глади выше
/// дна, тайлы. Правило то же, что у шейдера воды (`render/water.wgsl:220-223`):
/// у берега цвет земли переходит в воду за [`COAST_FADE`], а мелководье
/// уходит в глубину за [`DEEP_FADE`] со `smoothstep`. Отсюда и берутся
/// «тёмные полосы со светлым берегом» эталона (§4 п. 4) — плоского «цвета
/// воды» действительно нет.
pub fn water_tint(ground: (u8, u8, u8), depth: f32) -> (u8, u8, u8) {
    if depth <= 0.0 {
        return ground;
    }
    let fade2 = (depth / DEEP_FADE).clamp(0.0, 1.0);
    let smooth = fade2 * fade2 * (3.0 - 2.0 * fade2);
    let water = mix(WATER_SHALLOW, WATER_DEEP, smooth);
    mix(ground, water, depth / COAST_FADE)
}

/// Альфа вспышки `lens.0` в точке `(dx, dy)` от её центра, экранные пиксели
/// (примитив 40×40 растянут из 32×32 текселей, фильтрация `maNearest`).
pub fn lens_alpha(dx: f32, dy: f32) -> u8 {
    let r_px = (dx * dx + dy * dy).sqrt();
    let r_tex = (r_px * LENS_TEXELS / LENS_PX as f32).round() as usize;
    *LENS_ALPHA.get(r_tex).unwrap_or(&0)
}

/// Видна ли мигающая вспышка в момент `age` секунд от рождения: полный цикл —
/// [`BLINK_PERIOD`] = 0.2 с, то есть 0.1 с видно и 0.1 с скрыто (§11).
/// После [`ALARM_LIFE`] метка прячется навсегда (`doprogress.inc:50-67`).
pub fn blink_visible(age: f32) -> bool {
    age < ALARM_LIFE && (age / (BLINK_PERIOD / 2.0)).floor() as i64 % 2 == 0
}

/// Вспышка тревоги на миникарте (`lens.0`, §9).
#[derive(Clone, Copy, Debug)]
pub struct Alarm {
    /// Точка мира, где нас атаковали.
    pub at: Vec2,
    /// Момент рождения, `Time::elapsed_secs` (у оригинала — `Tag`).
    pub born: f32,
}

/// Хэндл процедурной текстуры тела и признак видимости.
#[derive(Resource)]
pub struct MinimapRes {
    image: Option<Handle<Image>>,
    /// `GetGUIMiniMapVisible`. Гасит и тело, и рамку с кантом — как
    /// `_misc_SetMinimapVisible` (`miscext2.script:2711-2717`), который дёргает
    /// движковый флаг И видимость GUI-элемента `minimap`. Пишут его двое:
    /// палитра редактора (развёрнута ⇒ миникарты нет,
    /// `showeditorcontrol.inc:102-105`) и хоткей Alt+M ([`hotkey`]).
    pub visible: bool,
    /// **Запечённая подложка** 240×240 RGBA: рельеф, песок берега, вода.
    /// Пекётся один раз на карту ([`bake_terrain`](Self::bake_terrain)) —
    /// ровно как у оригинала, где `GUIMiniMapUpdate` вызывается единственный
    /// раз на смену типа местности (§4 п. 1). Пусто — карта ещё не приехала,
    /// тогда подложкой служит ровная трава.
    terrain: Vec<u8>,
    /// Слои 1–5 (подложка, туман, `env`, точки, кресты) — пересобираются раз
    /// в [`DOT_INTERVAL`], а не каждый кадр (§10).
    base: Vec<u8>,
    /// Момент следующей пересборки [`base`](Self::base), `Time::elapsed_secs`.
    next_base: f32,
    /// Живые вспышки тревоги (§9). Оригинал примитивы не удаляет, а прячет;
    /// у нас погасшая метка просто выпадает из списка — на картинке то же.
    alarms: Vec<Alarm>,
    /// `gPlayer[my].lastattacktime`: до этого момента новых тревог нет
    /// (`misc.script:6141`, пауза [`ALARM_INTERVAL`]).
    alarm_gate: f32,
}

impl Default for MinimapRes {
    fn default() -> Self {
        // `gProfile.bShowMiniMap` по умолчанию включён (doinitialize.inc:210).
        MinimapRes {
            image: None,
            visible: true,
            terrain: Vec::new(),
            base: Vec::new(),
            next_base: 0.0,
            alarms: Vec::new(),
            alarm_gate: 0.0,
        }
    }
}

impl MinimapRes {
    /// onshortcut.inc:1153–1156. Смена глаз сбрасывает точки прежней стороны.
    pub(crate) fn switch_player(&mut self) {
        self.base.clear();
        self.alarms.clear();
        self.alarm_gate = 0.;
    }

    /// Запечь подложку по полю высот карты и объектам `env`: трава, песок
    /// берега (правило [`shore_tile`] — то же, которым красится земля), вода
    /// тёмными полосами ([`water_tint`]) и кляксы леса, камня и залежей.
    ///
    /// **Запекается один раз на матч** (зовётся из
    /// [`crate::scene::setup_field`], когда карта приехала со снапшотом) —
    /// буквально как у оригинала: подложка собирается движком, `env` входит в
    /// неё списком игроков (`init.script:233-235`), а `GUIMiniMapUpdate`
    /// вызывается ровно из `_misc_SetDesert` (§4 п. 1-2). Отсюда два
    /// наблюдаемых следствия оригинала, которые мы теперь повторяем: срубленный
    /// лес с миникарты НЕ исчезает, а посаженная после старта пашня на ней НЕ
    /// появляется.
    ///
    /// `nodes` — `(kind, x, y)` живых узлов ресурса на момент старта.
    pub fn bake_terrain(
        &mut self,
        hf: &HeightField,
        map: &sim::Map,
        nodes: impl Iterator<Item = (u8, f32, f32)>,
    ) {
        let (map_w, map_h) = (map.width() as f32, map.height() as f32);
        let n = SIZE as usize;
        let mut buf = vec![255u8; n * n * 4];
        if map_w <= 0.0 || map_h <= 0.0 {
            return;
        }
        for py in 0..n {
            for px in 0..n {
                let wx = (px as f32 + 0.5) / SIZE * map_w;
                let wy = (py as f32 + 0.5) / SIZE * map_h;
                let (tx, ty) = (wx.floor() as i32, wy.floor() as i32);
                let ground = if shore_tile(hf, tx, ty) == TILE_GRASS {
                    (GRASS[0], GRASS[1], GRASS[2])
                } else {
                    SAND
                };
                // Впадина без водного поля сухая. У оазиса уровень свой.
                let mut c = crate::render::water::water_level_at(map, wx, wy)
                    .map_or(ground, |level| {
                        water_tint(ground, level - hf.vertex(tx, ty))
                    });
                // Кайма карты: внешние 2 px тела — ровный `#262626` по всем
                // четырём сторонам (замер эталона, §4 п. 5 и §11). Что это
                // такое — край карты, незастраиваемая полоса или рамка самого
                // виджета, — из данных не выводится (§13 п. 5); кладём её в
                // подложку, поэтому под туманом она чёрная, как всё
                // неразведанное, — ровно как в кадрах `fowref/fog-*`.
                let edge = KANT as usize;
                if px < edge || py < edge || px + edge >= n || py + edge >= n {
                    c = (0x26, 0x26, 0x26);
                }
                let i = (py * n + px) * 4;
                buf[i] = c.0;
                buf[i + 1] = c.1;
                buf[i + 2] = c.2;
            }
        }

        // Объекты `env` — в ту же запечённую подложку (§4 п. 2): лес
        // тёмно-зелёным, камень и залежи серым, по 1 px на узел (в кластере
        // узлы садятся в соседние пиксели и сливаются в пятно, как на эталоне).
        // Клетки поля (`RES_FOOD`) сюда НЕ попадают ни при каких условиях, см.
        // [`field_color`].
        for (kind, x, y) in nodes {
            let col = match kind {
                sim::economy::RES_WOOD => FOREST,
                sim::economy::RES_STONE | sim::economy::RES_GOLD => ROCK,
                sim::economy::RES_IRON | sim::economy::RES_COAL => ROCK,
                _ => continue,
            };
            if let Some((px, py)) = world_px(x, y, map_w, map_h) {
                plot(&mut buf, px, py, 1, 1, col);
            }
        }

        self.terrain = buf;
        // Подложка сменилась — слой объектов пересобрать немедленно.
        self.base.clear();
    }

    /// Поставить вспышку тревоги в точке мира (`_misc_ShowAlarm`,
    /// `miscext2.script:260-272`). Троттлинг 135 с проверяет вызывающий —
    /// [`alarm_watch`].
    pub fn alarm(&mut self, at: Vec2, now: f32) {
        self.alarms.push(Alarm { at, born: now });
    }
}

/// Корень виджета (рамка + кант + тело): его видимость и есть миникарта.
#[derive(Component)]
pub struct MinimapRoot;

/// Тело миникарты (цель клика).
#[derive(Component)]
pub struct MinimapBody;

/// Кант цвета игрока (перекрашивается под наблюдаемую сторону).
#[derive(Component)]
pub struct MinimapKant;

/// Экранный левый верхний угол тела при окне `(w, h)` (логические px).
fn body_origin(w: f32, h: f32) -> (f32, f32) {
    (w - SIZE - MARGIN, h - SIZE - MARGIN)
}

/// Сборка виджета при входе в матч.
pub fn setup(
    mut commands: Commands,
    mut atlas: ResMut<HudAtlasRes>,
    mut images: ResMut<Assets<Image>>,
    mut mm: ResMut<MinimapRes>,
    mut watch: ResMut<AlarmWatch>,
) {
    // Процедурная текстура тела: nearest, чтобы точки и трапеция были резкими.
    let mut img = Image::new(
        Extent3d {
            width: SIZE as u32,
            height: SIZE as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        vec![0u8; (SIZE * SIZE * 4.0) as usize],
        TextureFormat::Rgba8UnormSrgb,
        // MAIN_WORLD, чтобы CPU переписывал текстуру каждый кадр (иначе после
        // первой выгрузки на GPU data исчезает из главного мира).
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor::nearest());
    let body_tex = images.add(img);
    mm.image = Some(body_tex.clone());
    // Вход в матч и в редактор миникарту ВКЛЮЧАЕТ (eventmainmenu.inc:123-126),
    // и это согласуется со свёрнутой стартовой палитрой редактора.
    mm.visible = true;
    // Новый матч — новая карта: подложка, слой объектов и вспышки с прошлой
    // партии не наследуются (`doinitialize.inc:26` чистит примитивы).
    mm.terrain.clear();
    mm.base.clear();
    mm.next_base = 0.0;
    mm.alarms.clear();
    mm.alarm_gate = 0.0;
    // Снимок здоровья прошлой партии не переносится в новую (иначе слот с
    // чужим hp даёт ложную тревогу в первом же кадре).
    watch.units.clear();
    watch.buildings.clear();
    watch.seen = None;

    let frame = atlas.image("minimap.background", &mut images);

    // Корень = рамка, прижата к правому-нижнему углу экрана.
    commands
        .spawn((
            GameEnt,
            MinimapRoot,
            GlobalZIndex(MINIMAP_Z),
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(0.0),
                bottom: Val::Px(0.0),
                width: Val::Px(FRAME_W),
                height: Val::Px(FRAME_H),
                ..default()
            },
        ))
        .with_children(|p| {
            // Рамка-картинка (или тёмная подложка без копии игры).
            let mut f = p.spawn(Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Px(FRAME_W),
                height: Val::Px(FRAME_H),
                ..default()
            });
            match frame {
                Some(h) => {
                    f.insert(ImageNode::new(h));
                }
                None => {
                    f.insert(BackgroundColor(Color::srgb(0.08, 0.07, 0.06)));
                }
            }
            // Кант цвета игрока: 2 px рамка на (−2,−2) от тела, 244×244.
            p.spawn((
                MinimapKant,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(BODY_IN_FRAME.0 - KANT),
                    top: Val::Px(BODY_IN_FRAME.1 - KANT),
                    width: Val::Px(SIZE + 2.0 * KANT),
                    height: Val::Px(SIZE + 2.0 * KANT),
                    border: UiRect::all(Val::Px(KANT)),
                    ..default()
                },
                BorderColor::all(Color::srgb_u8(PALETTE[0].0, PALETTE[0].1, PALETTE[0].2)),
            ));
            // Тело — процедурная текстура, оно же цель клика (HudUi глушит мир).
            p.spawn((
                HudUi,
                MinimapBody,
                ImageNode::new(body_tex),
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(BODY_IN_FRAME.0),
                    top: Val::Px(BODY_IN_FRAME.1),
                    width: Val::Px(SIZE),
                    height: Val::Px(SIZE),
                    ..default()
                },
            ));
        });
}

/// Плитка `w×h` цвета `col` с левым-верхним углом `(x, y)`, кламп по телу.
fn plot(buf: &mut [u8], x: i32, y: i32, w: i32, h: i32, col: (u8, u8, u8)) {
    let n = SIZE as i32;
    for dy in 0..h {
        for dx in 0..w {
            let (px, py) = (x + dx, y + dy);
            if px < 0 || py < 0 || px >= n || py >= n {
                continue;
            }
            let i = ((py * n + px) * 4) as usize;
            buf[i] = col.0;
            buf[i + 1] = col.1;
            buf[i + 2] = col.2;
            buf[i + 3] = 255;
        }
    }
}

/// Крестик 3×3 (`cross1x1`, §5.3): центр и четыре ортогональных соседа.
fn cross(buf: &mut [u8], cx: i32, cy: i32, col: (u8, u8, u8)) {
    plot(buf, cx, cy, 1, 1, col);
    plot(buf, cx - 1, cy, 1, 1, col);
    plot(buf, cx + 1, cy, 1, 1, col);
    plot(buf, cx, cy - 1, 1, 1, col);
    plot(buf, cx, cy + 1, 1, 1, col);
}

/// Линия 1 px белым (трапеция обзора), Брезенхэм, кламп по телу.
fn line(buf: &mut [u8], a: (i32, i32), b: (i32, i32)) {
    let (mut x0, mut y0) = a;
    let (x1, y1) = b;
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let n = SIZE as i32;
    loop {
        if (0..n).contains(&x0) && (0..n).contains(&y0) {
            let i = ((y0 * n + x0) * 4) as usize;
            buf[i] = 255;
            buf[i + 1] = 255;
            buf[i + 2] = 255;
            buf[i + 3] = 255;
        }
        if x0 == x1 && y0 == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x0 += sx;
        }
        if e2 <= dx {
            err += dx;
            y0 += sy;
        }
    }
}

/// Мир (`x`, `y`) → пиксель тела на карте `map_w × map_h`; `None`, если карты
/// нет.
///
/// Отсечение — `floor`, тем же правилом, каким подложка семплирует тайлы
/// (`(px + 0.5)/240·W` в обратную сторону): при `round` точка объекта уезжала
/// на полпикселя относительно подложки, и деревья запечённого слоя не сходились
/// с точками живого.
pub fn world_px(x: f32, y: f32, map_w: f32, map_h: f32) -> Option<(i32, i32)> {
    if map_w <= 0.0 || map_h <= 0.0 {
        return None;
    }
    let px = (x / map_w * SIZE).floor() as i32;
    let py = (y / map_h * SIZE).floor() as i32;
    Some((px, py))
}

/// То же по текущей карте матча.
fn world_to_px(game: &Game, x: f32, y: f32) -> Option<(i32, i32)> {
    world_px(x, y, game.map_w, game.map_h)
}

/// Сторона квадрата клетки поля пшеницы на теле, px: 1.6981 тайла в масштабе
/// `240/W`, округление ВВЕРХ (иначе пашня рассыпается, см. [`FIELD_CELL_TILES`]).
/// Как и [`field_color`], НЕ ВЫЗЫВАЕТСЯ — пашни на миникарте оригинала нет.
#[allow(dead_code)] // см. [`field_color`]
fn field_px(map_w: f32) -> i32 {
    (FIELD_CELL_TILES * SIZE / map_w).ceil().max(1.0) as i32
}

/// Есть ли у юнита точка на теле миникарты.
///
/// Правило оригинала одно на все случаи: примитив ЖИВЁТ РОВНО ПОКА ОБЪЕКТ
/// ВИДИМ. Главный якорь правила — `_misc_UnitUpdateMiniMapPrimitive`
/// (`misc.script:1137-1171`): видим — примитив get-or-create (`:1160-1164`,
/// нет поведения `prim` — создать), невидим — `_misc_UnitRemoveMiniMapPrimitive`
/// (`:1166-1170`). Гейт создания тот же: весь
/// `_misc_UnitCreateMiniMapPrimitive` стоит под `if
/// GetGameObjectVisibleByHandle` (`misc.script:1019-1021`) и невидимому отдаёт
/// 0 (`:1051-1052`); снимается он вместе со скрытием — `visual_hide` гасит объект и
/// тут же зовёт `_misc_UnitRemoveMiniMapPrimitive` (`u/ontagstates.inc:861-867`),
/// а обратно точка появляется только на переходе `visual_hide → visual_none`
/// (`:548-549`).
///
/// Второй раз то же правило выписано в `_unit_ForceStateTag`
/// (`unit.script:10798`): `visual_hide` — снять примитив
/// (`:11109-11118`), `visual_none` у невидимого — создать (`:11132-11134`).
/// Это не загрузка и не реджойн: зовут его ровно из двух мест — прихода в
/// точку пути `units/unit.inc/onendpointreached.inc:35-39` и прихода в
/// направление `ondirectionreached.inc:15-21`, оба под
/// `if _net_IsClient or _net_IsReplay`, то есть клиент-реплейный дубль
/// `OnTagStates` (комментарий самого файла, `unit.script:10800`).
///
/// «Внутрь» — это И шахта, И паром: ветки приказов `gotomine` и
/// `gototransport` сходятся в одном `_unit_DoHideInside`
/// (`miscext.script:361-385` → `unit.script:3087-3099`), который ставит один
/// и тот же `gc_statetag_visual_hide`. Поэтому здесь спрашивается общий
/// [`UnitView::hidden`] (`Unit::is_inside`), а не «сидит в здании».
///
/// Коридор рождения сюда же: `essential_birth` приходит вместе с `visual_hide`
/// (`b/doprogressorders.inc:362-363`, STO — само здание), и взгляд отдаёт
/// такого юнита неживым.
fn dot_shown(u: &UnitView) -> bool {
    u.alive && !u.hidden
}

/// Слои 1–5: подложка, туман, `env`, точки игроков, кресты геологии.
/// Отдельная функция, потому что зовётся не каждый кадр, а раз в 50 мс (§10).
fn compose_base(game: &Game, fow: &FowRes, sel: &SelRes, terrain: &[u8]) -> Vec<u8> {
    let n = SIZE as usize;
    let mut buf = vec![0u8; n * n * 4];

    // Подложка: неразведанное чёрное, прочее — запечённый рельеф (а без него,
    // пока карта не приехала, ровная трава).
    let baked = terrain.len() == buf.len();
    for py in 0..n {
        for px in 0..n {
            let wx = (px as f32 + 0.5) / SIZE * game.map_w;
            let wy = (py as f32 + 0.5) / SIZE * game.map_h;
            let i = (py * n + px) * 4;
            if matches!(fow.at(wx, wy), Vis::Unknown) {
                buf[i..i + 4].copy_from_slice(&UNKNOWN);
            } else if baked {
                buf[i..i + 4].copy_from_slice(&terrain[i..i + 4]);
                buf[i + 3] = 255;
            } else {
                buf[i..i + 4].copy_from_slice(&GRASS);
            }
        }
    }

    // Объектов `env` здесь НЕТ: лес, камень и залежи лежат в запечённой
    // подложке ([`MinimapRes::bake_terrain`]) — и по составу (§4 п. 2), и по
    // такту (§4 п. 1). Живой слой — только точки игроков и кресты геологии.

    // Постройки (3×3, центрированы): свои всегда, чужие — только под обзором
    // СЕЙЧАС. Памяти разведки нет: туман бинарный (решение владельца
    // 2026-08-14, отменяет решение 2026-08-12; `fog-of-war.md` §7 п.6 и §5.3 —
    // примитив объекта под туманом не рисуется).
    // Общий обзор с союзником даёт видимость, но не своё выделение
    // (gui.script:3397–3398).
    let side = game.play_side();
    for b in game.buildings.iter().filter(|b| b.alive) {
        let show = fow.ours(b.owner) || fow.shows_world(b.x, b.y);
        if !show {
            continue;
        }
        if let Some((px, py)) = world_to_px(game, b.x, b.y) {
            // «Выделен» = СВОЙ и подобран курсором (`gui.script:3397-3398`):
            // белую точку получает и выделенное своё здание.
            let col = dot_color(
                game.color_of(b.owner),
                side == Some(b.owner),
                sel.has_building(b.id),
            );
            plot(&mut buf, px - 1, py - 1, 3, 3, col);
        }
    }
    // Юниты (2×2): свои всегда, чужие только под обзором СЕЙЧАС.
    let selected: std::collections::HashSet<_> = sel.highlighted_units().collect();
    for u in game.units.iter().filter(|u| dot_shown(u)) {
        let show = fow.ours(u.owner) || fow.shows_world(u.x, u.y);
        if !show {
            continue;
        }
        if let Some((px, py)) = world_to_px(game, u.x, u.y) {
            let col = dot_color(
                game.color_of(u.owner),
                side == Some(u.owner),
                selected.contains(&u.id),
            );
            plot(&mut buf, px, py, 2, 2, col);
        }
    }

    // Кресты геологии (§5.4): при апгрейде «геология» месторождения помечены
    // жёлтым крестом на ВСЕЙ карте, независимо от тумана (в этом и смысл
    // апгрейда — знать залежи заранее). Без геологии крестов нет.
    if game.geology {
        for nd in game.nodes.iter().filter(|n| n.alive && n.deposit) {
            if let Some((px, py)) = world_to_px(game, nd.x, nd.y) {
                cross(&mut buf, px, py, GEOLOGY);
            }
        }
    }

    // Метки режима мира (§5.4): при `gbool_peacemode` — по примитиву
    // `ptborder` на КАЖДЫЙ столб границы (`misc.script:1114-1131`), то есть по
    // серому блоку 2×2 px (см. [`PTBORDER`]) с тем же якорем, что у точки
    // юнита. Тумана они не знают — это статические примитивы игрока `misc`,
    // созданные без владельца и без поведения, как кресты «геологии»
    // (`fog-of-war.md` §7, строки 436-443: туманом режется примитив ОБЪЕКТА,
    // а статический — нет), — и исчезают вместе с перемирием, вместе с
    // `GUIMiniMapPrimitivesClear` (`nothing.inc:691-692`).
    if game.peace_mode {
        for (x, z, _) in &game.border_posts {
            if let Some((px, py)) = world_to_px(game, *x, *z) {
                plot(&mut buf, px, py, 2, 2, PTBORDER);
            }
        }
    }
    buf
}

/// Перерисовка тела: слой объектов (раз в 50 мс) + вспышки и трапеция (каждый
/// кадр) + цвет канта.
#[allow(clippy::type_complexity)]
#[allow(clippy::too_many_arguments)] // телу нужны мир, туман, выделение и камера
pub fn update(
    time: Res<Time>,
    game: Res<Game>,
    fow: Res<FowRes>,
    sel: Res<SelRes>,
    mut mm: ResMut<MinimapRes>,
    mut images: ResMut<Assets<Image>>,
    cam: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    mut kant: Query<&mut BorderColor, With<MinimapKant>>,
) {
    let Some(handle) = mm.image.clone() else {
        return;
    };
    if game.map_w <= 0.0 {
        return;
    }
    let now = time.elapsed_secs();
    // Слой объектов: такт `Interval = 50` мс нативного поведения точки (§10).
    if mm.base.is_empty() || now >= mm.next_base {
        mm.base = compose_base(&game, &fow, &sel, &mm.terrain);
        mm.next_base = now + DOT_INTERVAL;
    }
    // Вспышки старше 10 с гаснут (`doprogress.inc:50-67`).
    mm.alarms.retain(|a| now - a.born < ALARM_LIFE);

    let Some(mut img) = images.get_mut(&handle) else {
        return;
    };
    let Some(buf) = img.data.as_mut() else {
        return;
    };
    if buf.len() != mm.base.len() {
        return;
    }
    buf.copy_from_slice(&mm.base);

    // Вспышки тревоги поверх подложки и точек (§9): мигают с периодом 0.2 с.
    for a in &mm.alarms {
        if !blink_visible(now - a.born) {
            continue;
        }
        if let Some((px, py)) = world_to_px(&game, a.at.x, a.at.y) {
            lens(buf, px, py);
        }
    }

    // Трапеция обзора: четыре угла экрана трассируются на землю. Рисуется
    // поверх всего, включая чёрное неразведанное (§7).
    if let Ok((camera, cam_tf)) = cam.single() {
        if let Some(corners) = frustum_corners(&game, camera, cam_tf) {
            for k in 0..4 {
                line(buf, corners[k], corners[(k + 1) % 4]);
            }
        }
    }

    // Кант — цвет наблюдаемой стороны (`initminimap.inc:12-16`): именно ЦВЕТ
    // игрока, а не индекс его слота.
    let col = palette_color(game.color_of(game.play_side().unwrap_or(0)));
    if let Ok(mut bc) = kant.single_mut() {
        *bc = BorderColor::all(Color::srgb_u8(col.0, col.1, col.2));
    }
}

/// Вспышка `lens.0` 40×40 с центром в пикселе `(cx, cy)`: красное радиальное
/// свечение из `primitives.bmp`, смешивание `bmTransparency`
/// (`minimap.cfg:724-746`).
fn lens(buf: &mut [u8], cx: i32, cy: i32) {
    let n = SIZE as i32;
    let half = LENS_PX as f32 / 2.0;
    for dy in 0..LENS_PX {
        for dx in 0..LENS_PX {
            let (px, py) = (cx - LENS_PX / 2 + dx, cy - LENS_PX / 2 + dy);
            if px < 0 || py < 0 || px >= n || py >= n {
                continue;
            }
            // Центр квадрата — между текселями, отсюда +0.5 и −half.
            let a = lens_alpha(dx as f32 + 0.5 - half, dy as f32 + 0.5 - half) as f32 / 255.0;
            if a <= 0.0 {
                continue;
            }
            let i = ((py * n + px) * 4) as usize;
            buf[i] = (255.0 * a + buf[i] as f32 * (1.0 - a)).round() as u8;
            buf[i + 1] = (buf[i + 1] as f32 * (1.0 - a)).round() as u8;
            buf[i + 2] = (buf[i + 2] as f32 * (1.0 - a)).round() as u8;
        }
    }
}

/// Четыре угла видимой области на земле в пикселях тела (по часовой от
/// левого-верхнего угла экрана). `None`, если какой-то угол не лёг на землю.
fn frustum_corners(
    game: &Game,
    camera: &Camera,
    cam_tf: &GlobalTransform,
) -> Option<[(i32, i32); 4]> {
    let vp = camera.logical_viewport_size()?;
    let screen = [
        Vec2::new(0.0, 0.0),
        Vec2::new(vp.x, 0.0),
        Vec2::new(vp.x, vp.y),
        Vec2::new(0.0, vp.y),
    ];
    let mut out = [(0i32, 0i32); 4];
    for (i, s) in screen.iter().enumerate() {
        let (gx, gy) = camera::cursor_ground(camera, cam_tf, *s)?;
        out[i] = world_to_px(game, gx, gy)?;
    }
    Some(out)
}

/// Четыре угла видимой области НА ЗЕМЛЕ, мировые координаты (по часовой от
/// левого-верхнего угла экрана) — наш `gSoundManager.IsObjInFrustum` для
/// тревоги (§9 п. 2).
pub(crate) fn frustum_ground(camera: &Camera, cam_tf: &GlobalTransform) -> Option<[Vec2; 4]> {
    let vp = camera.logical_viewport_size()?;
    let screen = [
        Vec2::new(0.0, 0.0),
        Vec2::new(vp.x, 0.0),
        Vec2::new(vp.x, vp.y),
        Vec2::new(0.0, vp.y),
    ];
    let mut out = [Vec2::ZERO; 4];
    for (i, s) in screen.iter().enumerate() {
        let (gx, gy) = camera::cursor_ground(camera, cam_tf, *s)?;
        out[i] = Vec2::new(gx, gy);
    }
    Some(out)
}

/// Точка внутри выпуклого четырёхугольника (вершины по обходу). Знак
/// векторных произведений одинаков для всех четырёх рёбер — трапеция обзора
/// выпуклая всегда, потому что это сечение пирамиды плоскостью.
pub fn point_in_quad(quad: &[Vec2; 4], p: Vec2) -> bool {
    let mut pos = false;
    let mut neg = false;
    for k in 0..4 {
        let (a, b) = (quad[k], quad[(k + 1) % 4]);
        let cr = (b - a).perp_dot(p - a);
        if cr > 0.0 {
            pos = true;
        }
        if cr < 0.0 {
            neg = true;
        }
    }
    !(pos && neg)
}

/// Снимок здоровья своих объектов между кадрами — событийной шины в ядре нет
/// (`crates/sim` не знает о рендере), поэтому «нас бьют» ловится сравнением с
/// прошлым кадром, как это уже делает [`crate::logmsg::detect`].
///
/// Снимок лежит В СЛОТАХ, а не в `HashMap`: индекс снимка = индекс слота мира
/// (`logic::view_units` обходит слоты по порядку, включая мёртвые), поколение
/// рядом — переселенец в чужом слоте тревоги не поднимает. При 2×5000 юнитов
/// это два `Vec` без хэширования, то есть цена детектора — линейный проход,
/// который и так делает [`compose_base`].
///
/// Ресурс, а не `Local`, ровно ради одного: [`setup`] обязан очистить снимок
/// при входе в НОВЫЙ матч — иначе слот из прошлой партии сравнивается с чужим
/// hp и первая же секунда даёт ложную тревогу.
#[derive(Resource, Default)]
pub struct AlarmWatch {
    /// Ревизия вида и сторона последнего обхода здоровья, независимо от паузы звука.
    seen: Option<(u64, u8)>,
    /// `(поколение, hp)` по слотам юнитов.
    units: Vec<(u32, f32)>,
    /// `(поколение, hp)` по слотам зданий.
    buildings: Vec<(u32, i32)>,
}

/// Тревога (§9): у нашего объекта упало здоровье, объект ВНЕ кадра камеры и
/// пауза 135 с истекла — на миникарту садится мигающая вспышка `lens.0`.
///
/// От оригинала отличаемся источником события: `_misc_DoAlarm` зовётся из
/// самой атаки (`miscext2.script:366`) и из захвата (`miscext.script:1140`), а
/// мы видим только результат — просевшее `hp` в снимке мира. Практическая
/// разница: атака, не снявшая ни очка (промах, нулевой урон), тревоги у нас не
/// поднимает, и захват без урона — тоже (событие `captured = 4` отдельного
/// маркера в оригинале не имеет, метка та же).
pub fn alarm_watch(
    time: Res<Time>,
    game: Res<Game>,
    mut mm: ResMut<MinimapRes>,
    cam: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    mut watch: ResMut<AlarmWatch>,
    mut uisnd: ResMut<crate::sound::UiSoundQueue>,
) {
    let Some(side) = game.play_side() else {
        return;
    };
    let key = (game.view_revision, side);
    if watch.seen == Some(key) {
        return;
    }
    watch.seen = Some(key);
    let now = time.elapsed_secs();
    let mut hit: Option<Vec2> = None;
    watch.units.resize(game.units.len(), (u32::MAX, 0.0));
    for (slot, u) in game.units.iter().enumerate() {
        let prev = watch.units[slot];
        let mine = u.alive && u.owner == side;
        if mine && prev.0 == u.id.generation && u.hp_frac < prev.1 - f32::EPSILON && hit.is_none() {
            hit = Some(Vec2::new(u.x, u.y));
        }
        watch.units[slot] = if mine {
            (u.id.generation, u.hp_frac)
        } else {
            (u32::MAX, 0.0)
        };
    }
    watch.buildings.resize(game.buildings.len(), (u32::MAX, 0));
    for (slot, b) in game.buildings.iter().enumerate() {
        let prev = watch.buildings[slot];
        let mine = b.alive && b.owner == side;
        // Стройка и ремонт тоже меняют hp, но ВВЕРХ — тревогу поднимает
        // только убыль.
        if mine && prev.0 == b.id.generation && b.hp < prev.1 && hit.is_none() {
            hit = Some(Vec2::new(b.x, b.y));
        }
        watch.buildings[slot] = if mine {
            (b.id.generation, b.hp)
        } else {
            (u32::MAX, 0)
        };
    }

    let Some(at) = hit else {
        return;
    };
    // Гейт троттлинга — первым, как `misc.script:6141`.
    if now < mm.alarm_gate {
        return;
    }
    // Кадр камеры нужен только при потере hp после истечения паузы.
    // Без камеры считаем всё видимым, как при `IsObjInFrustum = True`.
    let quad = cam
        .single()
        .ok()
        .and_then(|(camera, tf)| frustum_ground(camera, tf));
    // Объект В кадре — тревоги нет вовсе (`misc.script:6152`, `:6169`).
    if quad.is_none_or(|q| point_in_quad(&q, at)) {
        return;
    }
    mm.alarm(at, now);
    mm.alarm_gate = now + ALARM_INTERVAL;
    // Тревога озвучена: 2D-звук `alarm` (`doprogress.inc:86`) и попытка уйти в
    // боевую музыку (`:88` → `_sound_MusicSwitchToBattle`). Оба идут ПОСЛЕ
    // гейта 135 с и проверки «объект вне кадра» — тем же порядком, что в
    // оригинале, поэтому лишнего сигнала на экранный бой не будет.
    uisnd.alarm();
}

/// Видимость виджета: `_misc_SetMinimapVisible` гасит миникарту ЦЕЛИКОМ —
/// тело, кант и рамку (`miscext2.script:2711-2717`).
///
/// Открытое меню матча накрывает состояние сверху: `ShowMenu` гасит миникарту
/// сам (`showmenu.inc:134-135`), а на закрытии возвращает
/// (`eventmenu.inc:46-47`). У нас это маска, а не запись в флаг, поэтому после
/// закрытия меню миникарта возвращается ровно в то состояние, в каком была, —
/// и в редакторе с развёрнутой палитрой остаётся скрытой. Оригинал в этом
/// месте на мгновение показывает её поверх палитры (свой баг, §11 п. 1;
/// спека прямо говорит, что воспроизводить его не обязательно).
pub fn visibility(
    mm: Res<MinimapRes>,
    pause: Res<crate::pause::PauseRes>,
    mut q: Query<&mut Visibility, With<MinimapRoot>>,
) {
    let _s = crate::perfprobe::span("  minimap: ввод");
    let want = if mm.visible && !pause.open {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    for mut v in &mut q {
        if *v != want {
            *v = want;
        }
    }
}

/// `Alt+M` — переключить миникарту (`interface|minimap`, `hotkeys.cfg:145-148`,
/// `onshortcut.inc:504-508`). В редакторе решение живёт до ближайшей
/// перестройки палитры, которая вернёт миникарту в состояние «НЕ развёрнута
/// палитра» (`editor::palette_sync`, спека §5 п. 3).
/// Фронт здесь не клавишный, а СЛИЧЕНИЯ: запись раскладки тактует общая
/// машинка [`crate::input::shortcuts`] (кирпич N-C82). Разница видна:
/// зажатая `M` плюс пришедший `Alt` — это восходящий фронт сличения
/// `Alt+M`, то есть переключение, хотя клавишу `M` никто заново не нажимал.
pub fn hotkey(
    fired: Res<crate::input::FiredShortcuts>,
    hover: Res<crate::resbar::UiHover>,
    mut mm: ResMut<MinimapRes>,
) {
    let _s = crate::perfprobe::span("  minimap: ввод");
    // При итоге здесь ещё действуют маски hover и statistics; в обычном
    // кадре уже учтено переключение меню (modal_world_gate).
    if hover.modal {
        return;
    }
    for act in fired.iter() {
        if act == client::logic::hotkeys::Action::Minimap {
            mm.visible = !mm.visible;
        }
    }
}

/// Курсор над телом миникарты → точка мира; `None` — мимо тела, нет карты или
/// нет курсора. Это наш `GetGUIMinimapUnderMouse`: попадание считается по телу
/// 240×240, кант и рамка не в счёт (§13 п. 9).
pub fn cursor_world(cursor: Vec2, win_w: f32, win_h: f32, map_w: f32, map_h: f32) -> Option<Vec2> {
    if map_w <= 0.0 || map_h <= 0.0 {
        return None;
    }
    let (bx, by) = body_origin(win_w, win_h);
    let (lx, ly) = (cursor.x - bx, cursor.y - by);
    if lx < 0.0 || ly < 0.0 || lx >= SIZE || ly >= SIZE {
        return None;
    }
    Some(Vec2::new(lx / SIZE * map_w, ly / SIZE * map_h))
}

/// Ресурсы полного тракта ПКМ — одним параметром.
///
/// Их шесть, и в подписи системы они бы упёрлись в предел арности
/// `SystemParam`. Пачка заодно показывает главное: правая кнопка по миникарте
/// трогает РОВНО то же состояние клиента, что правая кнопка по полю
/// ([`crate::input::orders_system`]), потому что у оригинала это буквально
/// один обработчик — `eventminimap.inc` синтезирует мировые события.
#[derive(bevy::ecs::system::SystemParam)]
pub struct RmbCtx<'w> {
    modes: ResMut<'w, crate::input::OrderModes>,
    panel: ResMut<'w, crate::unitpanel::PanelRes>,
    brush: ResMut<'w, crate::order_feedback::OrderBrush>,
    markers: ResMut<'w, crate::marker::MarkerRes>,
    uisnd: ResMut<'w, crate::sound::UiSoundQueue>,
    editor: Option<ResMut<'w, crate::editor::EditorRes>>,
}

/// Состояние удержания ЛКМ над миникартой: автоповтор и окно двойного клика.
#[derive(Default)]
pub struct ClickState {
    /// Момент следующего автоповтора (`Press = 'r'`, `KeyRepeatDelay`).
    repeat_at: f32,
    /// Момент прошлого нажатия — окно `KeyDoubleDelay`. `None` — нажатий ещё
    /// не было: ПЕРВЫЙ клик матча двойным не считается (при `0.0` он им был бы,
    /// пока `elapsed_secs` не перевалит за 0.5 с от старта приложения).
    last_press: Option<f32>,
    /// Нажатие началось НАД телом: иначе удержание миникарту не трогает.
    holding: bool,
    right_pressed: bool,
    modal_capture: bool,
}

/// ЛКМ — перенос камеры, ПКМ — полный тракт правой кнопки ([`rmb_release`],
/// `minimap.md` §8).
///
/// Раскладка событий оригинала (`eventminimap.inc`, §8.1):
///
/// * `d` + LButton — перенос камеры; двойной клик в окне `KeyDoubleDelay = 0.5`
///   ставит камеру МГНОВЕННО (`_control_MoveCameraToPosition`), одиночный —
///   плавно (`SetMainCameraMoveToTargetXZ`), `onmousedown.inc:116-131`;
/// * `r` + LButton — автоповтор каждые `KeyRepeatDelay = 0.05` с: таскание
///   мыши по миникарте гонит камеру 20 раз в секунду, и ветка та же самая
///   (блок с `Tag` в оригинале закомментирован целиком);
/// * `u` + RButton — ПОЛНЫЙ тракт правой кнопки: ПКМ на НАЖАТИЕ у оригинала
///   закомментирован (`:19-23`), а на отпускании он синтезирует пару мировых
///   событий `RButton` + `RButtonUp` и добивает `GameManagerCancelBrush`
///   (`:45-55`) — разбор в [`rmb_release`].
///
/// Скрытая миникарта кликов не принимает: у оригинала её в этот момент нет на
/// экране вовсе — ни при открытом меню (`showmenu.inc:134-135`), ни при
/// развёрнутой палитре редактора (`showeditorcontrol.inc:102-105`). Прежняя
/// геометрическая проверка «не попал ли клик в узел палитры» вместе с этим не
/// нужна: панели больше не показываются одновременно.
#[allow(clippy::too_many_arguments)] // клику нужны окно, ввод, мир и камера
pub fn click(
    time: Res<Time>,
    windows: Query<(&Window, Has<bevy::window::PrimaryWindow>)>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut game: ResMut<Game>,
    sel: Res<SelRes>,
    root: Query<&InheritedVisibility, With<MinimapRoot>>,
    mm: Res<MinimapRes>,
    pause: Res<crate::pause::PauseRes>,
    hover: Res<crate::resbar::UiHover>,
    mut rig: ResMut<CamRig>,
    net: Res<NetRes>,
    mut ctx: RmbCtx,
    mut st: Local<ClickState>,
    mut pointer_focus_epoch: Local<u64>,
) {
    let _s = crate::perfprobe::span("  minimap: ввод");
    if *pointer_focus_epoch != sel.pointer_focus_epoch {
        *pointer_focus_epoch = sel.pointer_focus_epoch;
        *st = ClickState::default();
    }
    // Visibility propagation runs in PostUpdate. Read the current logical flag
    // and pause state, and keep the earlier input gate on the closing frame.
    // A newly shown minimap is clickable only after propagation and UI hover.
    if pause.open || hover.modal || st.modal_capture {
        // Пока хотя бы одна кнопка удерживается после модального экрана,
        // обе кнопки принадлежат UI, включая кадр последнего отпускания.
        *st = ClickState {
            modal_capture: buttons.pressed(MouseButton::Left)
                || buttons.pressed(MouseButton::Right),
            ..default()
        };
        return;
    }
    if !mm.visible || !root.iter().any(|v| v.get()) {
        *st = ClickState::default();
        return;
    }
    if buttons.just_pressed(MouseButton::Right) {
        st.right_pressed = true;
    }
    let right_release =
        buttons.just_released(MouseButton::Right) && std::mem::take(&mut st.right_pressed);
    if !buttons.pressed(MouseButton::Left) {
        st.holding = false;
    }
    let Some((win, _)) = windows
        .iter()
        .find(|(_, primary)| *primary)
        .or_else(|| windows.single().ok())
    else {
        return;
    };
    let at = win
        .cursor_position()
        .and_then(|c| cursor_world(c, win.width(), win.height(), game.map_w, game.map_h));

    let now = time.elapsed_secs();
    if let Some(at) = at {
        if buttons.just_pressed(MouseButton::Left) {
            // Двойной клик — камера прыгает сразу, одиночный — плавно.
            let double = st.last_press.is_some_and(|t| now - t <= KEY_DOUBLE_DELAY);
            st.last_press = Some(now);
            st.repeat_at = now + KEY_REPEAT_DELAY;
            st.holding = true;
            move_camera(&mut rig, at, double);
        } else if st.holding && buttons.pressed(MouseButton::Left) && now >= st.repeat_at {
            st.repeat_at = now + KEY_REPEAT_DELAY;
            move_camera(&mut rig, at, false);
        }
        if right_release && !net.is_replay() {
            rmb_release(&mut ctx, &mut game, &sel, &net, &keys, at);
        }
    }
}

/// Полный тракт ПКМ по миникарте (`eventminimap.inc:45-55`).
///
/// Оригинал на отпускании правой кнопки над миникартой синтезирует ПАРУ
/// мировых событий — `OnMouseDown('RButton')`, сразу за ним
/// `OnMouseDown('RButtonUp')` — и добивает `GameManagerCancelBrush` (`:53`).
/// Что из этого выйдет, считает чистая [`orders::minimap_rmb`]; здесь —
/// только применение к ресурсам клиента.
///
/// ДОЛГ: точка сбора зданию с миникарты. Ветка у оригинала есть
/// (`onmousedown.inc:887-893`) и достижима — она в `else` от «кисть
/// стартовала», — но координату берёт `GetCurrentMouseWorldCoord` (`:892`),
/// то есть точку земли ПОД виджетом миникарты. Что эта функция про миникарту
/// не знает, доказывает соседняя ветка `:618-621`: там скрипту приходится
/// подставлять `X`/`Y` события руками. Переносить такое без замера на живой
/// игре нельзя, а замерить сейчас нечем (ночной режим).
fn rmb_release(
    ctx: &mut RmbCtx,
    game: &mut Game,
    sel: &SelRes,
    net: &NetRes,
    keys: &ButtonInput<KeyCode>,
    at: Vec2,
) {
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    let plan = orders::minimap_rmb(
        ctx.modes.rmb_cancels(),
        game.play_side().is_some(),
        ctx.editor.as_ref().is_some_and(|e| e.selected.is_some()),
        ctx.panel.placing.is_some() || ctx.panel.wall.is_some(),
        !sel.current.is_empty(),
    );
    if plan.cancel_modes {
        ctx.modes.cancel();
        ctx.uisnd.cancel();
    }
    if plan.cancel_editor {
        if let Some(ed) = ctx.editor.as_mut() {
            ed.selected = None;
            // Приказы этого кадра глушатся тем же флагом, что у ПКМ по полю
            // (`editor::place_system`): событие одно и то же.
            ed.rmb_consumed = true;
        }
        ctx.uisnd.cancel();
    }
    if plan.cancel_building {
        ctx.panel.cancel_building();
        ctx.uisnd.cancel();
    }
    if plan.order {
        // Барабан/волынка/офицер звучат В МОМЕНТ открытия кисти строя
        // (`onmousedown.inc:626-631`), а кисть открывает ветка `RButton` —
        // значит и по миникарте тоже.
        let units = sel.current.iter().filter_map(|id| {
            let u = game.units.get(id.index as usize)?;
            let sid = game.class_sids.get(u.class as usize)?;
            Some((sid.as_str(), u.squad.is_some()))
        });
        let names = client::logic::soundcat::formation_sounds(units);
        for name in names {
            ctx.uisnd.play(name);
        }
        let attack = ctx.modes.attack;
        // ОТСТУПЛЕНИЕ, замеренное и оставленное: оригинал шлёт в приказ ЦЕЛЫЕ
        // координаты — `GetIntValueByName('X')` события миникарты
        // (`eventminimap.inc:6-7`) доезжает до `grX`/`grY` как есть
        // (`onmousedown.inc:790-791`), — а мы шлём дробные из [`cursor_world`].
        // Разница меньше тайла и ниже разрешения самого виджета (240 px на
        // всю карту), поэтому округления не заводим; но голден по логу
        // числами с оригиналом не совпадёт — это ожидаемо, а не поломка.
        if let Some(cmd) = orders::minimap_move_command(&sel.current, (at.x, at.y), attack) {
            let cmd = if let Some(world) = net.world() {
                client::logic::naval::water_order(&world.map, &game.units, cmd)
            } else {
                cmd
            };
            // Shift — приказ в ХВОСТ очереди: `GetGUIShiftStateShift` уезжает
            // в `_player_SetGroupPosition` аргументом `bAddOrder` (`:858`).
            let cmd = if shift { orders::queued(cmd) } else { cmd };
            net.send_commands(vec![cmd]);
            game.push_log(format!(
                "{}minimap {} x{} -> ({:.0},{:.0})",
                if shift { "queue " } else { "" },
                if attack { "attack-move" } else { "move" },
                sel.current.len(),
                at.x,
                at.y
            ));
        }
        if !shift {
            // Стрелка «идти сюда» — по точке МИНИКАРТЫ: оригинал кладёт в
            // `gfloat_gui_movearrowx/z` именно `X`/`Y` события миникарты
            // (`:618-621`) и ставит стрелку туда же (`:869`; `:868` — строка
            // закомментирована).
            ctx.markers.move_arrow((at.x, at.y));
            if !ctrl {
                ctx.modes.attack = false; // `:863-866`
            }
        }
    }
    // `GameManagerCancelBrush` (`eventminimap.inc:53`) — последним и ВСЕГДА,
    // даже когда тракт не сделал ничего.
    ctx.brush.cancel();
}

/// Перенос камеры в точку мира: мгновенно (двойной клик) или плавно.
///
/// Смещения `_control_GetMoveCameraToPositionOffset` (§8.2) нам не нужно: наша
/// камера СМОТРИТ в `focus`, поэтому кликнутая точка и так оказывается в
/// центре экрана; у оригинала камера отнесена от точки взгляда, и он это
/// смещение вычисляет.
fn move_camera(rig: &mut CamRig, at: Vec2, instant: bool) {
    if instant {
        rig.focus = at;
        rig.cancel_glide();
    } else {
        rig.glide_to(at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pointer_test_app() -> (App, Entity, Entity) {
        use crate::{input, pause, resbar};

        let mut world = sim::World::new(1, sim::Map::open(64, 64), sim::scenario::m1_classes());
        let unit = world.spawn(0, 0, sim::Map::tile_center(5, 5));
        let mut game = Game::new();
        game.side = Some(0);
        game.map_w = 64.;
        game.map_h = 64.;
        let mut app = App::new();
        app.insert_resource(game)
            .insert_resource(NetRes::for_test_world(world))
            .init_resource::<Time>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<MinimapRes>()
            .init_resource::<CamRig>()
            .init_resource::<SelRes>()
            .init_resource::<input::OrderModes>()
            .init_resource::<input::FiredShortcuts>()
            .init_resource::<crate::settings::SettingsStore>()
            .init_resource::<crate::settings::SettingsScreen>()
            .init_resource::<crate::unitpanel::PanelRes>()
            .init_resource::<crate::order_feedback::OrderBrush>()
            .init_resource::<crate::marker::MarkerRes>()
            .init_resource::<crate::sound::UiSoundQueue>()
            .init_resource::<pause::PauseRes>()
            .init_resource::<pause::trade::Dialog>()
            .init_resource::<crate::stats_flow::StatsFlow>()
            .init_resource::<crate::hud::BannerRes>()
            .init_resource::<resbar::UiHover>()
            .add_message::<bevy::window::WindowFocused>()
            .add_systems(
                PreUpdate,
                (input::cancel_pointer_on_blur, input::shortcuts).chain(),
            )
            .add_systems(
                Update,
                (
                    crate::game_input_gate(),
                    pause::toggle,
                    input::modal_world_gate,
                    click,
                    visibility,
                )
                    .chain(),
            );

        let w = app.world_mut();
        w.resource_mut::<SelRes>().current.push(unit);
        let root = w
            .spawn((
                MinimapRoot,
                Visibility::Inherited,
                InheritedVisibility::VISIBLE,
            ))
            .id();
        let window = w
            .spawn((
                bevy::window::PrimaryWindow,
                Window {
                    resolution: (1280, 720).into(),
                    focused: true,
                    ..default()
                },
            ))
            .id();
        let (x, y) = body_origin(1280., 720.);
        w.get_mut::<Window>(window)
            .unwrap()
            .set_cursor_position(Some(Vec2::new(x + 50., y + 50.)));
        (app, root, window)
    }

    #[test]
    fn minimap_modal_cancels_pointer_gestures() {
        use crate::{input, pause, resbar};
        use std::time::Duration;
        let (mut app, root, window) = pointer_test_app();
        let (x, y) = body_origin(1280., 720.);

        let frame = |app: &mut App| {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_millis(70));
            app.update();
            // Emulate visibility propagation for this parentless root in PostUpdate.
            let visible = *app.world().get::<Visibility>(root).unwrap() != Visibility::Hidden;
            *app.world_mut()
                .get_mut::<InheritedVisibility>(root)
                .unwrap() = if visible {
                InheritedVisibility::VISIBLE
            } else {
                InheritedVisibility::HIDDEN
            };
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .clear();
            app.world_mut()
                .resource_mut::<ButtonInput<MouseButton>>()
                .clear();
        };
        let mouse = |app: &mut App, button, down| {
            let mut buttons = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
            if down {
                buttons.press(button);
            } else {
                buttons.release(button);
            }
        };
        let f10 = |app: &mut App, down| {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            if down {
                keys.press(KeyCode::F10);
            } else {
                keys.release(KeyCode::F10);
            }
        };
        let glide = |app: &App| app.world().resource::<CamRig>().glide;

        mouse(&mut app, MouseButton::Left, true);
        mouse(&mut app, MouseButton::Right, true);
        f10(&mut app, true);
        frame(&mut app);
        let before = glide(&app).expect("visible minimap accepts left press");
        app.world_mut()
            .get_mut::<Window>(window)
            .unwrap()
            .set_cursor_position(Some(Vec2::new(x + 150., y + 150.)));
        f10(&mut app, false);
        frame(&mut app);
        assert!(app.world().resource::<pause::PauseRes>().open);
        assert_eq!(
            *app.world().get::<Visibility>(root).unwrap(),
            Visibility::Hidden
        );
        assert_eq!(glide(&app), Some(before));

        f10(&mut app, true);
        frame(&mut app);
        f10(&mut app, false);
        frame(&mut app);
        assert!(!app.world().resource::<pause::PauseRes>().open);
        assert_eq!(
            *app.world().get::<Visibility>(root).unwrap(),
            Visibility::Inherited
        );
        mouse(&mut app, MouseButton::Right, false);
        frame(&mut app);
        assert!(app.world().resource::<Game>().log.is_empty());
        assert_eq!(glide(&app), Some(before));
        mouse(&mut app, MouseButton::Left, false);
        frame(&mut app);
        mouse(&mut app, MouseButton::Left, true);
        mouse(&mut app, MouseButton::Right, true);
        frame(&mut app);
        assert_ne!(glide(&app), Some(before));
        mouse(&mut app, MouseButton::Right, false);
        frame(&mut app);
        assert!(app
            .world()
            .resource::<Game>()
            .log
            .iter()
            .any(|s| s.contains("minimap move")));

        // The three external modal screens must run the same cancellation
        // path even though their visibility does not hide the minimap root.
        let set_modal = |app: &mut App, modal, open| {
            let w = app.world_mut();
            match modal {
                0 => w.resource_mut::<crate::stats_flow::StatsFlow>().open = open,
                1 => w
                    .resource_mut::<pause::trade::Dialog>()
                    .set_open_for_test(open),
                2 => {
                    let mut game = w.resource_mut::<Game>();
                    game.stage = sim::MatchStage::Running;
                    game.victory = if open {
                        sim::Victory::Lose
                    } else {
                        sim::Victory::None
                    };
                    w.run_system_cached(crate::hud::outcome_pause).unwrap();
                }
                _ => unreachable!(),
            }
        };
        mouse(&mut app, MouseButton::Left, false);
        frame(&mut app);
        for modal in 0..3 {
            for (first, second) in [
                (MouseButton::Left, MouseButton::Right),
                (MouseButton::Right, MouseButton::Left),
            ] {
                mouse(&mut app, first, true);
                frame(&mut app);
                let prior = glide(&app);
                app.world_mut().resource_mut::<Game>().log.clear();
                app.world_mut()
                    .get_mut::<Window>(window)
                    .unwrap()
                    .set_cursor_position(Some(Vec2::new(
                        x + 50. + modal as f32 * 20.,
                        y + if first == MouseButton::Left {
                            60.
                        } else {
                            100.
                        },
                    )));
                set_modal(&mut app, modal, true);
                frame(&mut app);
                assert!(app.world().resource::<resbar::UiHover>().modal);
                set_modal(&mut app, modal, false);
                mouse(&mut app, second, true);
                frame(&mut app);
                assert_eq!(glide(&app), prior);
                mouse(&mut app, first, false);
                frame(&mut app);
                mouse(&mut app, second, false);
                frame(&mut app);
                assert_eq!(glide(&app), prior);
                assert!(app.world().resource::<Game>().log.is_empty());

                // Within the double-click window, the next genuine press
                // starts a fresh glide and the next genuine release orders.
                mouse(&mut app, MouseButton::Left, true);
                mouse(&mut app, MouseButton::Right, true);
                frame(&mut app);
                assert!(glide(&app).is_some());
                assert_ne!(glide(&app), prior);
                mouse(&mut app, MouseButton::Right, false);
                mouse(&mut app, MouseButton::Left, false);
                frame(&mut app);
                assert!(app
                    .world()
                    .resource::<Game>()
                    .log
                    .iter()
                    .any(|s| s.contains("minimap move")));
            }
        }

        // Alt+M shows the HUD only at the end of the frame. Until then
        // UiHover has seen the hidden widget, so the minimap must not click.
        mouse(&mut app, MouseButton::Left, false);
        frame(&mut app);
        let toggle_minimap = |app: &mut App| {
            let w = app.world_mut();
            w.resource_mut::<input::FiredShortcuts>()
                .emulate(client::logic::hotkeys::Action::Minimap);
            w.run_system_cached(hotkey).unwrap();
        };
        toggle_minimap(&mut app);
        frame(&mut app);
        assert_eq!(
            *app.world().get::<Visibility>(root).unwrap(),
            Visibility::Hidden
        );
        let prior = glide(&app);
        toggle_minimap(&mut app);
        mouse(&mut app, MouseButton::Left, true);
        frame(&mut app);
        assert_eq!(glide(&app), prior);
        assert_eq!(
            *app.world().get::<Visibility>(root).unwrap(),
            Visibility::Inherited
        );
        // Assert the application schedule keeps the same dependencies.
        let main = include_str!("main.rs").replace("\r\n", "\n");
        assert!(main.contains(".before(minimap::click)"));
        assert!(main.contains(".run_if(pause::trade::closed),\n                    // Миникарта"));
        assert!(main.contains("minimap::click.run_if(scene::unit_input_ready),"));
        assert!(main.contains(
            "stats_flow::input\n                    .after(hud::outcome_pause)\n                    .run_if(not(resource_exists::<hostctl::PendingStop>)),\n                minimap::visibility.after(resbar::menu_button),"
        ));
    }
    #[test]
    fn minimap_focus_loss_cancels_gestures_and_preserves_foreign_window_events() {
        use bevy::window::WindowFocused;
        use std::time::Duration;

        let (mut app, _, window) = pointer_test_app();
        let frame = |app: &mut App| {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_millis(50));
            app.update();
            app.world_mut()
                .resource_mut::<ButtonInput<MouseButton>>()
                .clear();
        };
        let mouse = |app: &mut App, button, down| {
            let mut buttons = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
            if down {
                buttons.press(button);
            } else {
                buttons.release(button);
            }
        };
        let focus = |app: &mut App, entity, focused| {
            let world = app.world_mut();
            world.get_mut::<Window>(entity).unwrap().focused = focused;
            world.write_message(WindowFocused {
                window: entity,
                focused,
            });
        };
        let (x, y) = body_origin(1280., 720.);
        mouse(&mut app, MouseButton::Left, true);
        mouse(&mut app, MouseButton::Right, true);
        frame(&mut app);
        let before = app
            .world()
            .resource::<CamRig>()
            .glide
            .expect("single click glides");
        app.world_mut()
            .get_mut::<Window>(window)
            .unwrap()
            .set_cursor_position(Some(Vec2::new(x + 150., y + 150.)));
        focus(&mut app, window, false);
        // Both events in one frame must invalidate the previous gesture.
        focus(&mut app, window, true);
        frame(&mut app);
        assert_eq!(app.world().resource::<CamRig>().glide, Some(before));
        // Model a release edge without a new press observed by the minimap.
        {
            let mut buttons = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
            buttons.press(MouseButton::Right);
            buttons.clear_just_pressed(MouseButton::Right);
            buttons.release(MouseButton::Right);
            assert!(buttons.just_released(MouseButton::Right));
        }
        frame(&mut app);
        assert!(app.world().resource::<Game>().log.is_empty());
        mouse(&mut app, MouseButton::Left, true);
        mouse(&mut app, MouseButton::Right, true);
        frame(&mut app);
        let after = app
            .world()
            .resource::<CamRig>()
            .glide
            .expect("first press after blur glides");
        assert_ne!(after, before);

        let other = app.world_mut().spawn(Window::default()).id();
        focus(&mut app, other, false);
        mouse(&mut app, MouseButton::Right, false);
        mouse(&mut app, MouseButton::Left, false);
        frame(&mut app);
        assert!(app
            .world()
            .resource::<Game>()
            .log
            .iter()
            .any(|s| s.contains("minimap move")));
        mouse(&mut app, MouseButton::Left, true);
        frame(&mut app);
        assert!(
            app.world().resource::<CamRig>().glide.is_none(),
            "foreign window must not reset double click"
        );
    }

    #[test]
    fn alarm_skips_only_repeated_views_and_tracks_sides_and_same_tick_snapshots() {
        let mut game = Game::new();
        game.side = Some(0);
        game.tick = Some(64);
        game.units = vec![dot_unit(0, 1., 1.), dot_unit(1, 2., 2.)];
        game.units[1].owner = 1;
        let mut app = App::new();
        app.insert_resource(game)
            .init_resource::<Time>()
            .init_resource::<AlarmWatch>()
            .init_resource::<MinimapRes>()
            .init_resource::<crate::sound::UiSoundQueue>()
            .add_systems(Update, alarm_watch);
        app.update();
        let seen = app.world().resource_ref::<AlarmWatch>().last_changed();
        app.update();
        assert_eq!(
            seen,
            app.world().resource_ref::<AlarmWatch>().last_changed()
        );
        app.world_mut().resource_mut::<Game>().side = Some(1);
        app.update();
        assert_eq!(app.world().resource::<AlarmWatch>().units[1], (0, 1.));
        // Снимок с тем же тиком под гейтом обновляет базу, включая поколения.
        app.world_mut().resource_mut::<MinimapRes>().alarm_gate = 135.;
        {
            let mut game = app.world_mut().resource_mut::<Game>();
            game.units[1].id.generation += 1;
            game.units[1].hp_frac = 0.5;
            game.view_revision += 1;
        }
        app.update();
        assert_eq!(app.world().resource::<AlarmWatch>().units[1], (1, 0.5));
        assert!(app.world().resource::<MinimapRes>().alarms.is_empty());
    }

    #[test]
    fn body_origin_1920() {
        // Тело при 1920×1027 — левый верх (1672, 779) (minimap.md §3.2).
        assert_eq!(body_origin(1920.0, 1027.0), (1672.0, 779.0));
    }

    /// Палитра интерфейса индексируется ЦВЕТОМ. Умолчание «цвет = индекс»
    /// (наёмник 11 → 12) живёт в `Game::color_of`, а не здесь.
    #[test]
    fn mercenary_gets_color_12() {
        let g = Game::new();
        assert_eq!(palette_color(g.color_of(11)), PALETTE[12]);
        assert_eq!(palette_color(g.color_of(0)), PALETTE[0]);
        assert_eq!(palette_color(g.color_of(5)), PALETTE[5]);
        // Индекс за краем таблицы не паникует (цвет 13 из старых сценариев).
        assert_eq!(palette_color(13), PALETTE[12]);
    }

    /// Точка на миникарте идёт за ЦВЕТОМ игрока, а не за номером его стороны:
    /// сторона 0 с цветом 7 даёт розовую точку (`player-color.md` §10.1 п. 2).
    #[test]
    fn dot_follows_the_chosen_color_not_the_side() {
        let mut g = Game::new();
        g.set_colors(vec![7, 4]);
        assert_eq!(dot_color(g.color_of(0), false, false), PALETTE[7]);
        assert_eq!(dot_color(g.color_of(1), false, false), PALETTE[4]);
        // Сторона без своей строки в лобби держит умолчание.
        assert_eq!(dot_color(g.color_of(3), false, false), PALETTE[3]);
        // Свой выделенный — белый, цвет тут ни при чём.
        assert_eq!(dot_color(g.color_of(0), true, true), SELECTED);
    }

    #[test]
    fn world_maps_to_body_pixels() {
        let mut g = Game::new();
        g.map_w = 320.0;
        g.map_h = 320.0;
        // Центр карты → центр тела.
        assert_eq!(world_to_px(&g, 160.0, 160.0), Some((120, 120)));
        // Угол.
        assert_eq!(world_to_px(&g, 0.0, 0.0), Some((0, 0)));
    }

    #[test]
    fn plot_clamps_to_body() {
        let mut buf = vec![0u8; (SIZE * SIZE * 4.0) as usize];
        // Угол — часть плитки за пределами тела не пишется и не паникует.
        plot(&mut buf, 239, 239, 3, 3, (10, 20, 30));
        let i = ((239 * SIZE as i32 + 239) * 4) as usize;
        assert_eq!(&buf[i..i + 3], &[10, 20, 30]);
    }

    /// Взгляд на живого юнита стороны 0 — всё, что нужно слою точек.
    fn dot_unit(index: u32, x: f32, y: f32) -> UnitView {
        UnitView {
            naval: Default::default(),
            id: sim::UnitId {
                index,
                generation: 0,
            },
            alive: true,
            owner: 0,
            class: 0,
            squad: None,
            stand_ground: false,
            search_enemy: false,
            x,
            y,
            facing: (0.0, -1.0),
            radius: 0.2,
            pick_box: client::logic::pick::HitBox::UNIT,
            hp_frac: 1.0,
            ranged: false,
            cooldown: 0,
            strike_seq: 0,
            attack_state: None,
            clip_ticks: 0,
            clip_after_strike: false,
            prev_weapon_tag: None,
            weapon_ready: false,
            hidden: false,
            birth: false,
            stance: sim::Stance::Normal,
            guarding: false,
            direct_attack: false,
            walking: false,
            carry: sim::Carry::NONE,
            weapon_slot: 0,
            work: client::logic::WorkKind::None,
            work_beat: 0,
            work_face: None,
            idle: false,
        }
    }

    /// N-C81: зашёл внутрь — точки нет. Гоняется весь слой объектов
    /// [`compose_base`], а не один предикат: считаем цветные пиксели тела при
    /// выключенном тумане (`FowRes::default` отвечает «видно» на любой вопрос).
    /// Два юнита рядом дают два квадрата 2×2 = 8 пикселей цвета игрока; стоит
    /// одному спрятаться ([`UnitView::hidden`] — шахта, паром или коридор
    /// рождения), остаётся ровно 4. Точка ЗДАНИЯ при этом на месте — но не
    /// потому, что оригинал её бережёт: обработчик `visual_hide` у здания
    /// миникарту не трогает НАПРЯМУЮ (`b/ontagstates.inc:170-180`), однако
    /// кладёт объект в `gGuiUpdateHighlights` (`:178`), а тот на ближайшем
    /// `_gui_UpdateHighlights` (`gui.script:3362`, обход списка `:3383-3389`)
    /// зовёт `_misc_UnitUpdateMiniMapPrimitive` (`gui.script:3472`), который у
    /// невидимого примитив снимает (`misc.script:1166-1170`). То есть точка
    /// уходит и у здания, только тактом позже. У нас скрытых зданий нет вовсе:
    /// поля `hidden` у [`crate::logic::BuildingView`] не существует, — поэтому
    /// здание здесь фон, а не доказательство.
    #[test]
    fn unit_inside_has_no_dot() {
        let mut game = Game::new();
        game.map_w = 320.0;
        game.map_h = 320.0;
        let fow = FowRes::default();
        let sel = SelRes::default();
        game.units = vec![dot_unit(0, 100.0, 100.0), dot_unit(1, 140.0, 140.0)];

        let red = PALETTE[0];
        let count = |game: &Game| {
            let buf = compose_base(game, &fow, &sel, &[]);
            buf.chunks(4).filter(|p| (p[0], p[1], p[2]) == red).count()
        };
        assert_eq!(count(&game), 8, "два видимых юнита — две точки 2x2");

        game.units[1].hidden = true;
        assert_eq!(count(&game), 4, "спрятанный внутри точку теряет");

        // Мёртвый тоже без точки, и момент известен: `essential_death`
        // зовёт `OnDeath` в тик смерти (`u/ontagstates.inc:551-554`),
        // `OnDeath` — `_unit_DestroyObj` (`units/unit.inc/ondeath.inc:30-32`),
        // а тот ПЕРВЫМ делом снимает примитив (`miscext2.script:4208`) и
        // только потом чистит поведения (`:4210`) и метит `bdead` (`:4224`) —
        // тело со сцены не сносит. Значит точка гаснет ровно в тик смерти,
        // как наш `alive`. Смерть внутри шахты примитив не воскрешает:
        // `:548` явно исключает `essential_death` из ветки создания.
        game.units[0].alive = false;
        assert_eq!(count(&game), 0);
    }

    /// §14 п. 3: белую точку получает ТОЛЬКО свой выделенный объект.
    #[test]
    fn only_own_selected_dot_is_white() {
        assert_eq!(dot_color(0, true, true), SELECTED);
        assert_eq!(dot_color(0, true, false), PALETTE[0]);
        // Чужой выделенный (режим наблюдателя) остаётся своего цвета.
        assert_eq!(dot_color(1, false, true), PALETTE[1]);
    }

    #[test]
    fn dot_uses_player_identity_instead_of_shared_vision() {
        let mut game = Game::new();
        game.map_w = 320.0;
        game.map_h = 320.0;
        game.teams = vec![0, 0];
        game.units = vec![dot_unit(0, 100.0, 100.0)];
        let mut sel = SelRes::default();
        sel.current.push(game.units[0].id);
        let fow = FowRes::default();
        let count = |game: &Game| {
            compose_base(game, &fow, &sel, &[])
                .chunks_exact(4)
                .filter(|p| (p[0], p[1], p[2]) == SELECTED)
                .count()
        };
        game.side = Some(0);
        assert_eq!(count(&game), 4);
        game.side = Some(1);
        assert_eq!(count(&game), 0);
        game.side = None;
        assert_eq!(count(&game), 0);
    }

    #[test]
    fn moving_enemy_leaves_no_trace_in_dark_minimap_tiles() {
        use client::logic::fow::{Fow, Source};
        let mut game = Game::new();
        game.map_w = 64.;
        game.map_h = 64.;
        game.side = Some(0);
        let sel = SelRes::default();
        let mut fog = FowRes::default();
        fog.fow = Fow::new(64., 64.);
        fog.fow.recompute([Source {
            x: 16.,
            y: 16.,
            dov: 8,
        }]);
        let draw = |game: &Game| compose_base(game, &fog, &sel, &[]);
        let empty = draw(&game);
        let mut enemy = dot_unit(0, 32., 16.);
        enemy.owner = 1;
        game.units.push(enemy);
        assert_eq!(draw(&game), empty);
        game.units[0].x = 20.;
        assert_ne!(draw(&game), empty);
        game.units[0].x = 35.;
        assert_eq!(draw(&game), empty);
    }

    #[test]
    fn minimap_update_hides_enemy_movement_and_damage_after_scout_leaves() {
        use bevy::camera::{ComputedCameraValues, RenderTargetInfo};
        use std::time::Duration;

        let mut game = Game::new();
        game.side = Some(0);
        game.map_w = 96.;
        game.map_h = 96.;
        game.class_sids = vec!["test_scout".into()];
        let mut enemy = dot_unit(1, 30., 32.);
        enemy.owner = 1;
        game.units = vec![dot_unit(0, 16., 32.), enemy];
        let enemy_color = dot_color(game.color_of(1), false, false);

        let mut app = App::new();
        app.insert_resource(game)
            .init_resource::<FowRes>()
            .init_resource::<Time>()
            .init_resource::<SelRes>()
            .init_resource::<HudAtlasRes>()
            .init_resource::<MinimapRes>()
            .init_resource::<AlarmWatch>()
            .init_resource::<crate::sound::UiSoundQueue>()
            .init_resource::<crate::scene::SceneRes>()
            .init_resource::<crate::scene::ReliefRes>()
            .init_resource::<crate::render::FogVeilRes>()
            .init_resource::<crate::input::FiredShortcuts>()
            .init_resource::<crate::resbar::UiHover>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_systems(Startup, setup)
            .add_systems(Update, (crate::fow::update, alarm_watch, update).chain());
        let camera = Camera {
            computed: ComputedCameraValues {
                target_info: Some(RenderTargetInfo {
                    physical_size: UVec2::new(1280, 720),
                    scale_factor: 1.,
                }),
                clip_from_view: Mat4::perspective_infinite_reverse_rh(0.5, 1280. / 720., 0.1),
                ..default()
            },
            ..default()
        };
        let tf = GlobalTransform::from(
            Transform::from_xyz(70., 16., 86.).looking_at(Vec3::new(70., 0., 70.), Vec3::Y),
        );
        assert!(frustum_ground(&camera, &tf).is_some());
        app.world_mut().spawn((Camera3d::default(), camera, tf));
        let frame = |app: &mut App, ms: u64, scout_x: f32, enemy_x: f32, hp: f32| {
            {
                let mut game = app.world_mut().resource_mut::<Game>();
                game.units[0].x = scout_x;
                game.units[1].x = enemy_x;
                game.units[1].hp_frac = hp;
                game.view_revision += 1;
            }
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_millis(ms));
            app.update();
            let w = app.world();
            let mm = w.resource::<MinimapRes>();
            assert!(mm.alarms.is_empty());
            let image = w
                .resource::<Assets<Image>>()
                .get(mm.image.as_ref().unwrap())
                .unwrap();
            image.data.clone().unwrap()
        };
        let reds = |image: &[u8]| {
            image
                .chunks_exact(4)
                .filter(|p| (p[0], p[1], p[2]) == enemy_color)
                .count()
        };
        let visible = frame(&mut app, 100, 16., 30., 1.);
        assert_eq!(reds(&visible), 4);
        // Развести два такта: миникарта обновляется в 175 мс,
        // обзор — в 200 мс, следующее обновление миникарты в 225 мс.
        assert_eq!(frame(&mut app, 75, 16., 30., 1.), visible);
        let between = frame(&mut app, 25, 70., 35., 0.5);
        assert!(!app.world().resource::<FowRes>().shows_world(35., 32.));
        // Между обновлениями миникарта хранит последний видимый слой:
        // новый, уже скрытый x и hp на текстуру не попадают.
        assert_eq!(between, visible);
        let hidden = frame(&mut app, 30, 70., 35., 0.5);
        assert_eq!(reds(&hidden), 0);
        let acted = frame(&mut app, 100, 70., 31., 0.25);
        assert_eq!(acted, hidden);
        let returned = frame(&mut app, 100, 16., 31., 0.25);
        assert_eq!(reds(&returned), 4);

        // Положительный контроль тревоги: тот же внеэкранный урон своей стороне.
        {
            let mut game = app.world_mut().resource_mut::<Game>();
            game.units[0].hp_frac = 0.5;
            game.view_revision += 1;
        }
        app.update();
        assert_eq!(app.world().resource::<MinimapRes>().alarms.len(), 1);
    }

    /// Тон подложки: миникарта = текстура тайла × 0.61. Проверяем, что
    /// константы травы и песка из этого правила и получаются (допуск 1 —
    /// округление байта).
    #[test]
    fn backdrop_is_tile_texture_times_tone() {
        // Средние цвета текстур игры (DXT1 1024×1024, все тексели):
        // grass1.dds и три блока пляжа sandsea1/5/6.
        let grass_tex = (76.0, 83.0, 31.0);
        let sand_tex = (126.0, 117.0, 85.0);
        let near = |a: u8, b: f32| (a as f32 - b * BACKDROP_TONE).abs() <= 1.0;
        assert!(near(GRASS[0], grass_tex.0), "трава R");
        assert!(near(GRASS[1], grass_tex.1), "трава G");
        assert!(near(GRASS[2], grass_tex.2), "трава B");
        assert!(near(SAND.0, sand_tex.0), "песок R");
        assert!(near(SAND.1, sand_tex.1), "песок G");
        assert!(near(SAND.2, sand_tex.2), "песок B");
    }

    #[test]
    fn oasis_tints_only_its_own_minimap_pixels_at_its_own_level() {
        let mut map = sim::Map::open(16, 16);
        for z in 0..=16 {
            for x in 0..=16 {
                map.set_height(x, z, sim::Fx::from_num(-2));
            }
        }
        let stamp = data::patterns::Stamp {
            width: 4,
            height: 3,
            waters: vec![data::patterns::StampWater {
                x_bits: 0,
                y_bits: sim::Fx::from_num(0.375).to_bits(),
                z_bits: 0,
            }],
            ..default()
        };
        map.stand_pattern(&stamp, 8, 8);
        let hf = HeightField::from_map(&map);
        let mut mm = MinimapRes::default();
        mm.bake_terrain(&hf, &map, std::iter::empty());
        let pixel = |x: usize| {
            let i = (120 * SIZE as usize + x) * 4;
            let p = &mm.terrain[i..i + 3];
            (p[0], p[1], p[2])
        };
        let ground = pixel(100);
        assert_ne!(ground, WATER_DEEP, "сухая впадина");
        assert_eq!(pixel(120), water_tint(ground, 0.375));
        assert_ne!(pixel(120), ground);
        assert_eq!(pixel(150), ground);
    }

    /// §4 п. 4: вода — тёмные полосы со светлым берегом, плоского цвета нет.
    #[test]
    fn water_darkens_with_depth() {
        let ground = (GRASS[0], GRASS[1], GRASS[2]);
        // Суша — цвет земли без изменений.
        assert_eq!(water_tint(ground, 0.0), ground);
        assert_eq!(water_tint(ground, -0.3), ground);
        // Глубина — ровное ядро WATERCOLOR2; сумма каналов 12 < 30 (замер §4).
        let deep = water_tint(ground, 2.0);
        assert_eq!(deep, WATER_DEEP);
        assert!(deep.0 as u32 + deep.1 as u32 + deep.2 as u32 <= 30);
        // Урез: светлее глубины и темнее суши, монотонно по глубине.
        let mut prev = 255u32;
        for step in 0..12 {
            let d = step as f32 * 0.1;
            let c = water_tint(ground, d);
            let luma = c.0 as u32 + c.1 as u32 + c.2 as u32;
            assert!(luma <= prev + 8, "полоса воды светлеет с глубиной: {c:?}");
            prev = luma;
        }
    }

    /// Клетка поля пшеницы (долг N-C4): цвет по стадии, пятно сплошное.
    #[test]
    fn wheat_field_colors_and_size() {
        // Созревшее поле теплее и светлее жнивья.
        let ripe = field_color(FieldMat::Ripe);
        let stubble = field_color(FieldMat::Stubble);
        assert_eq!(ripe, (80, 58, 12));
        assert_eq!(stubble, (49, 38, 6));
        assert!(ripe.0 > stubble.0 && ripe.1 > stubble.1);
        // Всходы — зелёные (G больше R), созревшее — жёлто-бурое (R больше G).
        assert!(field_color(FieldMat::Grow1).1 > field_color(FieldMat::Grow1).0);
        assert!(ripe.0 > ripe.1);
        // Клетка 1.6981 тайла: на карте 320 квадрат 2 px (пашня сплошная),
        // на 640 — 1 px.
        assert_eq!(field_px(320.0), 2);
        assert_eq!(field_px(640.0), 1);
        assert_eq!(field_px(256.0), 2);
    }

    /// §5.3 и §9: `lens.0` — красное радиальное свечение, максимум альфы 0x87.
    #[test]
    fn lens_alpha_falls_off_from_center() {
        assert_eq!(lens_alpha(0.0, 0.0), 135);
        // 8 текселей от центра = 10 px: замеренная альфа кольца.
        assert_eq!(lens_alpha(10.0, 0.0), 79);
        // За краем ядра свечения альфы нет.
        assert_eq!(lens_alpha(25.0, 25.0), 0);
        let mut prev = 255u8;
        for px in 0..25 {
            let a = lens_alpha(px as f32, 0.0);
            assert!(a <= prev, "профиль не монотонен на {px} px");
            prev = a;
        }
    }

    /// §9 п. 6-7 и §11: полный цикл мигания 0.2 с (0.1 видно / 0.1 скрыто),
    /// жизнь 10 с.
    #[test]
    fn alarm_blinks_and_dies() {
        assert!(blink_visible(0.0));
        assert!(blink_visible(0.05));
        assert!(!blink_visible(0.15), "вторая половина цикла — скрыто");
        assert!(blink_visible(0.25), "начало второго цикла — видно");
        assert!(!blink_visible(0.35));
        // 9.8 с = 98-й полуцикл (чётный) — вспышка ещё горит.
        assert!(blink_visible(9.8));
        assert!(!blink_visible(10.1));
        assert!(!blink_visible(600.0));
    }

    /// Кадр камеры для тревоги: объект внутри трапеции тревогу не поднимает.
    #[test]
    fn point_in_quad_matches_frustum() {
        let quad = [
            Vec2::new(10.0, 10.0),
            Vec2::new(90.0, 10.0),
            Vec2::new(70.0, 60.0),
            Vec2::new(30.0, 60.0),
        ];
        assert!(point_in_quad(&quad, Vec2::new(50.0, 30.0)));
        assert!(
            point_in_quad(&quad, Vec2::new(50.0, 10.0)),
            "ребро — внутри"
        );
        assert!(!point_in_quad(&quad, Vec2::new(5.0, 30.0)));
        assert!(!point_in_quad(&quad, Vec2::new(50.0, 70.0)));
    }

    /// §8 и §13 п. 9: попадание клика — по телу 240×240, кант и рамка не в счёт.
    #[test]
    fn click_hits_body_only() {
        let (w, h) = (1920.0, 1027.0);
        let (mw, mh) = (320.0, 320.0);
        // Левый верхний пиксель тела — начало карты.
        assert_eq!(
            cursor_world(Vec2::new(1672.0, 779.0), w, h, mw, mh),
            Some(Vec2::ZERO)
        );
        // Центр тела — центр карты.
        assert_eq!(
            cursor_world(Vec2::new(1792.0, 899.0), w, h, mw, mh),
            Some(Vec2::new(160.0, 160.0))
        );
        // Последний пиксель тела ещё считается, следующий — уже нет.
        assert!(cursor_world(Vec2::new(1911.0, 1018.0), w, h, mw, mh).is_some());
        assert!(cursor_world(Vec2::new(1912.0, 1018.0), w, h, mw, mh).is_none());
        // Кант (1670, 777) — мимо.
        assert!(cursor_world(Vec2::new(1670.0, 777.0), w, h, mw, mh).is_none());
        // Карты нет — клика нет.
        assert!(cursor_world(Vec2::new(1792.0, 899.0), w, h, 0.0, 0.0).is_none());
    }

    /// Клик и точка мира — обратные преобразования (в пределах пикселя тела).
    /// Берём СЕРЕДИНУ пикселя: у кромки `floor` честно отдаёт соседний пиксель,
    /// как и семплинг подложки.
    #[test]
    fn click_and_dot_are_inverse() {
        let mut g = Game::new();
        g.map_w = 320.0;
        g.map_h = 320.0;
        let world = cursor_world(Vec2::new(1700.5, 800.5), 1920.0, 1027.0, 320.0, 320.0).unwrap();
        assert_eq!(world_to_px(&g, world.x, world.y), Some((28, 21)));
        assert_eq!((1700.0 - 1672.0, 800.0 - 779.0), (28.0, 21.0));
    }

    /// §10: слой объектов пересобирается раз в 50 мс, а не каждый кадр.
    #[test]
    fn dot_layer_ticks_at_50ms() {
        assert_eq!(DOT_INTERVAL, 0.05);
        assert_eq!(KEY_REPEAT_DELAY, 0.05);
        assert_eq!(KEY_DOUBLE_DELAY, 0.5);
        assert_eq!(ALARM_INTERVAL, 135.0);
        assert_eq!(ALARM_LIFE, 10.0);
        assert_eq!(BLINK_PERIOD, 0.2);
    }

    /// ПКМ по миникарте — ПОЛНЫЙ тракт правой кнопки (`eventminimap.inc:45-55`),
    /// а не один приказ move. Сторож смотрит подпорки, которые легко потерять
    /// при следующей правке: все четыре ветки разбора [`orders::minimap_rmb`]
    /// на месте, приказ выдаётся ровно в одном месте файла,
    /// `GameManagerCancelBrush` стоит ПОСЛЕДНИМ и безусловным (`:53`), а
    /// стрелка «идти сюда» живёт внутри ветки без Shift (`:863-869`).
    #[test]
    fn right_button_runs_the_whole_tract() {
        // CRLF: в рабочем дереве файл лежит с CR LF, а образцы разбора
        // ниже писаны через LF — без нормализации сторож молча ослепнет.
        let src = include_str!("minimap.rs").replace("\r\n", "\n");
        let body = src
            .split("fn rmb_release(")
            .nth(1)
            .expect("тракт ПКМ на месте")
            .split("\n}\n")
            .next()
            .expect("функция закрыта");
        for needle in [
            "plan.cancel_modes",
            "plan.cancel_editor",
            "plan.cancel_building",
            "plan.order",
        ] {
            assert!(body.contains(needle), "ветка `{needle}` потеряна");
        }
        let code = src.split("#[cfg(test)]").next().expect("код до тестов");
        assert_eq!(
            code.matches("minimap_move_command(").count(),
            1,
            "приказ с миникарты выдаётся ровно в тракте ПКМ и больше нигде"
        );
        let brush = body
            .find("ctx.brush.cancel()")
            .expect("GameManagerCancelBrush");
        for (name, at) in [
            (
                "гашение режимов",
                body.find("ctx.modes.cancel()").expect("режимы"),
            ),
            (
                "отказ от призрака",
                body.find("ctx.panel.cancel_building()").expect("призрак"),
            ),
            ("приказ", body.find("net.send_commands").expect("приказ")),
        ] {
            assert!(
                at < brush,
                "`{name}` обязан отработать ДО GameManagerCancelBrush"
            );
        }
        assert!(
            !body[brush..].contains("if "),
            "кисть гасится безусловно — условий после неё быть не может"
        );
        let no_shift = body.find("if !shift {").expect("ветка без Shift");
        let arrow = body
            .find("ctx.markers.move_arrow(")
            .expect("стрелка «идти сюда»");
        assert!(no_shift < arrow, "стрелка ставится только без Shift");
    }
}
