//! Камера: 3D-перспектива сверху под ФИКСИРОВАННЫМ наклоном 32° от горизонта
//! (camera.cfg:-32, разбор — docs/spec/controls.md §3.5), без вращения. Зум —
//! аддитивный по высоте (2 тайла за щелчок колеса, высота 20..87 тайлов, старт 58); наклон
//! от зума НЕ зависит. Пан — стрелки + край экрана (8 px по сторонам, углы
//! 24×24) + drag средней кнопкой. WASD в оригинале НЕ прокручивают (заняты
//! постройками/приказами) — их тут нет.
//!
//! Состояние — точка фокуса на земле + высота камеры. Позиция глаза:
//! `(focus.x, height, focus.z + height·ctg32°)`, взгляд в focus. Горизонтальный
//! отступ `height·ctg32° = 1.6003·height`, дистанция глаз→фокус `1.887·height`
//! (controls.md §4).
//!
//! Щелчок колеса применяется, только если глаз уехал дальше 0.1 тайла
//! ([`zoom_height`], onmousewheel.inc:68-69), и тогда же рвёт привязки камеры
//! ([`wheel_zoom`], `:300-302`).

use crate::game::Game;
use crate::GameEnt;
use bevy::input::mouse::{AccumulatedMouseMotion, MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// Наклон камеры от горизонта: 32° вниз, постоянный (camera.cfg:32-35).
pub const PITCH: f32 = 32.0 * std::f32::consts::PI / 180.0;
/// Исходный диапазон камеры, тайлы (camera.cfg SphereHeightMin/Max = 20/58).
const HEIGHT_MIN: f32 = 20.0;
pub const HEIGHT_MAX: f32 = 58.0;
/// Удвоенный линейный обзор плоской карты относительно стартовой высоты.
pub const ZOOM_MAX_HEIGHT: f32 = 2.0 * HEIGHT_MAX;

/// Вертикальное поле зрения — `2·atan(0.5/5.286)` = 10.80°.
///
/// Из скриптов выводятся только ВХОДЫ проекции (`MinFocalLength =
/// MaxFocalLength = 400`, `FocalLengthPower = 1`,
/// `SetCameraSceneScale((viewheight/2400)*4, …)`; camera.cfg:44-46,
/// onresize.inc:112-118), а формула движка «фокусное + scene scale → поле
/// зрения» не выводится вовсе — белое пятно `docs/spec/editor-parity.md`
/// §10.1. Поэтому масштаб СНЯТ С ЭТАЛОНА: на кадре 1920×1027 при высоте 58
/// стартовый строй (шаг 0.75 тайла) даёт 37.2 px по X, то есть 49.6 px на
/// тайл; дистанция глаз→фокус `58/sin32° = 109.45` тайла, отсюда фокусное
/// `f = 49.6·109.45 = 5429 px = 5.286·H` (спека §3.4). Обе компоненты
/// `SetCameraSceneScale` пропорциональны `viewheight`, значит доля `f/H` —
/// константа, а с ней константа и угол.
///
/// Дефолтные 45° Bevy вчетверо шире: при том же наклоне 32° широкий фрустум
/// сильнее «заваливает» землю к горизонту, и глазом это читается как другой
/// угол камеры (спека §3.4, §12) — главное расхождение по камере.
const FOV_Y: f32 = 0.188_617_8;
/// Дальность отрисовки: `SetCameraDepthOfView(1200)` (docreate.inc:86).
const DEPTH_OF_VIEW: f32 = 1200.0;
/// Ширина боковой полосы край-скролла, логические пиксели (cameracontrol.inc:20).
const EDGE_PX: f32 = 8.0;
/// Угловая зона 24×24: лежит выше сторон и даёт диагональ (cameracontrol.inc:21).
const CORNER_PX: f32 = 24.0;
/// Скорость пана при ЕДИНИЧНОМ факторе эластичной камеры, тайлов/с.
///
/// Оригинал скорость наружу не отдаёт: `OnCamera` считает безразмерный фактор
/// `ползунок·4` и передаёт его `SetCameraElasticMoveFactor` (oncamera.inc:10-11,
/// 29), а как движок сводит его с `MoveVelocity = 0.125` и `IntervalTime = 10`
/// в тайлы/с — белое пятно (controls.md §6.1). Калибровка: при ползунках по
/// умолчанию (0.5 → фактор 2) сохраняем прежние 25 тайлов/с, то есть
/// `PAN_SPEED_PER_FACTOR = 12.5`. Абсолютное число ТРЕБУЕТ ЗАМЕРА на эталоне,
/// а вот ПРОПОРЦИЯ ползунку теперь настоящая: сдвинул ползунок вдвое — камера
/// поехала вдвое быстрее.
const PAN_SPEED_PER_FACTOR: f32 = 12.5;
/// Drag СКМ: 60 px мыши по X = 1 тайл, 45 px по Y = 1 тайл, независимо от
/// зума (dombtncameracontrol.inc:19-20 при middlemousescrollspeed = 0.5).
const DRAG_PX_PER_TILE_X: f32 = 60.0;
const DRAG_PX_PER_TILE_Y: f32 = 45.0;

/// Клампы камеры: `SetCameraElasticRestrict(maplx+14, mapty, -(maplx+10.5),
/// -mapty+85)` в боевом режиме (docreate.inc:345), где `maplx = -(MapWidth div
/// 2)`, `mapty = -(MapHeight div 2)` (misc.script:68-72). Мир оригинала лежит
/// в `[-W/2, W/2] x [-H/2, H/2]`, наш — в `[0, W] x [0, H]`, поэтому те же
/// границы у нас читаются как `[14, W-10.5] x [0, H+85]` тайлов.
///
/// **Клампуется ПОЛОЖЕНИЕ КАМЕРЫ (глаз), а не точка фокуса.** Доказательства:
/// (1) движок сравнивает с прямоугольником сумму двух своих векторов —
/// `pos + off` (cossacks.c:470650, `FUN_007aeb98`: поля `+0x1f0..+0x1fc` —
/// `leftx/rightx/topy/bottomy`, и той же сумме навязана высота
/// `[земля+20, земля+58]`, то есть сумма — глаз); (2) сам скрипт не отдаёт
/// движку точку карты: клик по миникарте гонит через
/// `_control_GetMoveCameraToPositionOffset` → `SetMainCameraMoveToTargetXZ`
/// уже смещённую позицию `dst + off` (onmousedown.inc:128-130,
/// control.script:595-612); (3) drag СКМ клампует по прямоугольнику ОБЕ свои
/// величины по X — `tx` и `cx` (dombtncameracontrol.inc:33-45), а Z-клампы
/// (:44-54) там целиком закомментированы; при `offX = 0` в `ccmRTS` обе
/// величины совпадают, так что вывод «прямоугольник меряет позицию» держится.
///
/// Отсюда и асимметрия юга: глаз отнесён от центра экрана на
/// [`ground_offset`] = 1.6·height к +Z (на юг), значит, чтобы южная кромка
/// карты попала в кадр, глаз обязан стоять южнее неё — 85 ≈ 1.6·53. Северная
/// граница `mapty` смещения НЕ учитывает: у оригинала глаз доезжает до
/// северной кромки карты, а центр экрана уходит за неё на 1.6·height (до 92.8
/// тайла на максимальном зуме) — переносим как есть, это его поведение.
const CLAMP_WEST: f32 = 14.0;
const CLAMP_EAST: f32 = 10.5;
const CLAMP_NORTH: f32 = 0.0;
const CLAMP_SOUTH: f32 = 85.0;

/// Ползунки скоростей профиля (`profile.script:17-20`, диапазон `Clamp(0, 1)`,
/// `:513-516`; те же числа в `config.res:789-792`).
///
/// Значения живут в хранилище настроек ([`crate::settings::SettingsStore`],
/// improvements `settings-global-single-store`) и приезжают сюда через
/// [`crate::settings::apply`] — отсюда serde. Ноль на ползунке выключает
/// прокрутку целиком (единственный способ её выключить в оригинале — опции
/// «не прокручивать краем» там нет, спека `input-cursors.md` §5.6).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScrollProfile {
    /// `gProfile.keyscrollspeed` — прокрутка СТРЕЛКАМИ.
    pub key: f32,
    /// `gProfile.mousescrollspeed` — прокрутка КРАЕМ ЭКРАНА.
    pub mouse: f32,
    /// `gProfile.middlemousescrollspeed` — drag средней кнопкой
    /// (`0.5 + ползунок`, dombtncameracontrol.inc:19-20).
    pub middle: f32,
    /// `gProfile.wheelspeed` — зум колесом
    /// (`ползунок·0.5 + 0.25`, onmousewheel.inc:296).
    pub wheel: f32,
}

impl Default for ScrollProfile {
    fn default() -> Self {
        ScrollProfile {
            key: 0.5,
            mouse: 0.5,
            middle: 0.5,
            wheel: 0.5,
        }
    }
}

impl ScrollProfile {
    /// `keySpeed = gProfile.keyscrollspeed*4`, `mouseSpeed =
    /// gProfile.mousescrollspeed*4` (oncamera.inc:10-11).
    ///
    /// Приоритет — КЛАВИАТУРНЫЙ: если нажата любая стрелка, скорость берётся по
    /// её ползунку, даже когда мышь стоит в углу (`:23-27`). Мышь без стрелок
    /// даёт `mouseSpeed`, а «ни того, ни другого» — ноль.
    pub fn factor(&self, arrows: bool, edge: bool) -> f32 {
        let slider = if arrows {
            self.key
        } else if edge {
            self.mouse
        } else {
            return 0.0;
        };
        slider.clamp(0.0, 1.0) * 4.0
    }

    /// Множитель drag СКМ: `0.5 + gProfile.middlemousescrollspeed`
    /// (dombtncameracontrol.inc:19-20); при умолчании 0.5 это ровно 1.
    pub fn drag_scale(&self) -> f32 {
        0.5 + self.middle.clamp(0.0, 1.0)
    }

    /// Шаг колеса по высоте на один щелчок (delta 120):
    /// `-(120/60)·(wheelspeed·0.5+0.25)·2` (onmousewheel.inc:296) — при
    /// умолчании ровно 2 тайла.
    pub fn wheel_step(&self) -> f32 {
        2.0 * (self.wheel.clamp(0.0, 1.0) * 0.5 + 0.25) * 2.0
    }
}

/// Величина события колеса в ЩЕЛЧКАХ оригинала.
///
/// Оригинал — оконное приложение Windows: `GetGUIEventMouseWheelDelta` отдаёт
/// сырую дельту `WM_MOUSEWHEEL`, где один щелчок = `WHEEL_DELTA` = 120, и шаг
/// зума считается из неё ПРОПОРЦИОНАЛЬНО — `-(delta/60)·(wheelspeed·0.5+0.25)·2`
/// (onmousewheel.inc:296). Ни округления до целых щелчков, ни второй единицы
/// измерения там нет: щелчок и полщелчка отличаются только множителем.
///
/// [`MouseScrollUnit::Pixel`] — платформенный зазор, а не поведение оригинала:
/// на Windows колесо всегда приходит строками, пиксели даёт winit на тачпадах
/// (macOS, Wayland). Своего коэффициента перевода мы не выдумываем — берём
/// константу движка [`MouseScrollUnit::SCROLL_UNIT_CONVERSION_FACTOR`] = 100
/// (bevy_input-0.19.0/src/mouse.rs:151). До этого `y` складывался без оглядки
/// на единицу, и пиксельное событие давало шаг в десятки щелчков.
pub fn wheel_clicks(unit: MouseScrollUnit, y: f32) -> f32 {
    match unit {
        MouseScrollUnit::Line => y,
        MouseScrollUnit::Pixel => y / MouseScrollUnit::SCROLL_UNIT_CONVERSION_FACTOR,
    }
}

/// Порог применения зума: `ZoomCamera` пишет камеру, только если ГЛАЗ уехал
/// дальше 0.1 тайла — `dst := VectorDistance(cx, cy, cz, newx, height+dy,
/// newy); if (dst>0.1)` (onmousewheel.inc:68-69). При меньшем сдвиге функция
/// возвращает `False`, `CameraInfoSaveWithProperties`/`…LoadToCurrentView`
/// (`:75-76`) не выполняются, и вызывающий код целиком пропускает блок
/// `:300-302`. Расстояние там меряется между СТАРОЙ и НОВОЙ точкой взгляда
/// камеры (обе — «глаз + 0.1 вдоль направления», `:75`), а наклон от высоты не
/// зависит (`:43-47`), поэтому это ровно длина сдвига глаза.
const ZOOM_EYE_EPS: f32 = 0.1;

/// Сдвиг глаза при изменении высоты на `dh`: фокус на земле зум не двигает
/// (в оригинале `dstZ+offZ = tz+ctg32·(height-oldHeight)`, onmousewheel.inc:56,
/// 60, 66-67), значит глаз едет на `(0, dh, ctg32·dh)` — длина `|dh|/sin32°`.
fn eye_shift(dh: f32) -> f32 {
    dh.abs() * (1.0 + ground_offset(1.0).powi(2)).sqrt()
}

/// Новая высота камеры после щелчка колеса — или `None`, если движение глаза не
/// перешагнуло [`ZOOM_EYE_EPS`] (аналог `Result = False` у `ZoomCamera`).
///
/// Кламп высоты стоит ДО порога (`onmousewheel.inc:41` перед `:68`), поэтому на
/// упоре 20/87 щелчок гасится целиком: камера не дёргается и привязок не рвёт.
#[cfg(test)]
fn zoom_height(height: f32, delta: f32) -> Option<f32> {
    zoom_height_to(height, delta, ZOOM_MAX_HEIGHT)
}

fn zoom_height_to(height: f32, delta: f32, limit: f32) -> Option<f32> {
    let next = (height + delta).clamp(HEIGHT_MIN, limit);
    (eye_shift(next - height) > ZOOM_EYE_EPS).then_some(next)
}

/// Щелчок колеса по камере: высота и разрыв привязок. `true` — зум применился.
///
/// При успехе оригинал ставит `SetCameraElasticTargetObject(0)`,
/// `SetMainCameraRotateToTargetDir(false)` и `SetMainCameraMoveToTargetXZ(newx,
/// newy)` (onmousewheel.inc:300-302), где `newx, newy` — та самая позиция, куда
/// зум камеру только что и поставил (`:66-67`, `:75-76`). То есть колесо
/// снимает слежение за объектом и НАЗНАЧАЕТ перелёт в текущую точку — а начатый
/// кликом по миникарте перелёт (`onmousedown.inc:126-130`, тот же триплет) тем
/// самым обрывается. Слежения за объектом у нас нет, перелёт есть — он и
/// отменяется. При отказе `ZoomCamera` (`:298`) не рвётся ничего.
#[cfg(test)]
pub fn wheel_zoom(rig: &mut CamRig, delta: f32) -> bool {
    wheel_zoom_to(rig, delta, ZOOM_MAX_HEIGHT)
}

fn wheel_zoom_to(rig: &mut CamRig, delta: f32, limit: f32) -> bool {
    let Some(next) = zoom_height_to(rig.height, delta, limit) else {
        return false;
    };
    rig.height = next;
    rig.cancel_glide();
    true
}

/// Скорость плавного перелёта (`SetMainCameraMoveToTargetXZ`, одиночный клик
/// по миникарте, `minimap.md` §8.2): доля остатка, съедаемая за секунду, как
/// экспоненциальное приближение. Абсолютной скорости движок наружу не отдаёт
/// вовсе (в скриптах только вызов), поэтому число ПОДОБРАНО: при 8 /с перелёт
/// через всю карту 320 тайлов укладывается в ~0.9 с и на глаз читается как
/// «плавно», а не «телепорт». Требует замера на эталоне — как и
/// [`PAN_SPEED_PER_FACTOR`].
const GLIDE_RATE: f32 = 8.0;
/// Ближе этого расстояния перелёт считается законченным, тайлы.
const GLIDE_EPS: f32 = 0.05;

/// Шаг плавного перелёта: экспоненциальное приближение фокуса к цели.
/// `None` — приехали (или уже были там).
pub fn glide_step(focus: Vec2, target: Vec2, dt: f32) -> Option<Vec2> {
    let rest = target - focus;
    if rest.length() <= GLIDE_EPS {
        return None;
    }
    Some(focus + rest * (1.0 - (-GLIDE_RATE * dt).exp()))
}

/// Перелёт за ЗАДАННОЕ время — `_control_MoveCameraToPosition(x, z, time, …)`
/// (control.script:618-626: `SetCameraInfoSmoothingTime(time)`). Возвращает
/// новый фокус и остаток времени; ноль в остатке — приехали.
///
/// Кривую сглаживания движок наружу не отдаёт (в скриптах только время),
/// поэтому едем равномерно: остаток пути делится на остаток времени. Долг —
/// сверить форму разгона на эталоне, как [`GLIDE_RATE`].
pub fn timed_step(focus: Vec2, target: Vec2, dt: f32, left: f32) -> (Vec2, f32) {
    if dt >= left || left <= 0.0 {
        return (target, 0.0);
    }
    (focus + (target - focus) * (dt / left), left - dt)
}

/// Время перелёта по `Home`, секунды: `_control_MoveCameraToPosition(startx,
/// starty, 1500, False)` (onshortcut.inc:997-1001, controls.md — «Переходы
/// камеры»).
const HOME_GLIDE_SECS: f32 = 1.5;

/// Шаг высоты по `PgUp`/`PgDn`: `SetCameraElasticDistance(dist ± 5)`
/// (onshortcut.inc:1088-1105). Шаг 0.25 стоит только в скриншот-камере
/// (`gbool_gui_screenshotcamera`), которой у нас нет.
const HEIGHT_KEY_STEP: f32 = 5.0;

/// Пауза до автоповтора и период повтора, секунды.
///
/// `spiRepeat` (registershortcuts.inc:55-56) означает «пока клавиша зажата,
/// обработчик зовётся снова», а САМИ величины задаёт система, не скрипт:
/// это `SPI_GETKEYBOARDDELAY`/`SPI_GETKEYBOARDSPEED` Windows, по умолчанию
/// 500 мс и 30 повторов в секунду. Берём умолчания ОС — из игры они не
/// выводятся вовсе (долг: сверить замером, если когда-нибудь понадобится
/// точная скорость набора высоты).
const REPEAT_DELAY: f32 = 0.5;
const REPEAT_PERIOD: f32 = 1.0 / 30.0;

/// Автоповтор одной клавиши `spiRepeat`: помнит, сколько она зажата.
#[derive(Default, Clone, Copy, Debug)]
pub struct Repeat {
    held: Option<f32>,
}

impl Repeat {
    // После модального окна не выдавать поглощённый фронт задним числом.
    fn page_tick(&mut self, matched: bool, pressed: bool, modal: bool, dt: f32) -> u32 {
        self.tick(matched && !modal && (pressed || self.held.is_some()), dt)
    }

    /// Сколько раз обработчик обязан сработать в этом кадре: 1 в кадр
    /// нажатия, 0 в паузе, дальше — по периоду (на просевшем кадре может выйти
    /// больше одного).
    pub fn tick(&mut self, held: bool, dt: f32) -> u32 {
        if !held {
            self.held = None;
            return 0;
        }
        let Some(t0) = self.held else {
            self.held = Some(0.0);
            return 1;
        };
        let t1 = t0 + dt;
        self.held = Some(t1);
        Repeat::count(t1) - Repeat::count(t0)
    }

    /// Сколько ПОВТОРОВ (без самого нажатия) успело выйти за время `t`.
    fn count(t: f32) -> u32 {
        if t < REPEAT_DELAY {
            0
        } else {
            ((t - REPEAT_DELAY) / REPEAT_PERIOD).floor() as u32 + 1
        }
    }
}

/// Фокус на земле в координатах сима (x, y) → Bevy (x, 0, y) и высота камеры.
#[derive(Resource)]
pub struct CamRig {
    pub focus: Vec2,
    /// Высота камеры над землёй, тайлы (зум). Отступ и дистанция — производные.
    pub height: f32,
    /// Цель плавного перелёта (одиночный клик по миникарте). Любое ручное
    /// движение камеры — стрелки, край экрана, drag СКМ — перелёт отменяет:
    /// у оригинала это `SetCameraElasticTargetObject(0)` и последующий ввод.
    pub glide: Option<Vec2>,
    /// Остаток времени перелёта, секунды: `Home` едет РОВНО 1500 мс
    /// (onshortcut.inc:999), а клик по миникарте — «сколько выйдет»
    /// (экспонента [`glide_step`]), поэтому у него здесь `None`.
    pub glide_left: Option<f32>,
    /// Автоповтор `PgUp`/`PgDn` (`spiRepeat`, registershortcuts.inc:55-56).
    pgup: Repeat,
    pgdn: Repeat,
    init: bool,
}

impl Default for CamRig {
    fn default() -> Self {
        CamRig {
            focus: Vec2::ZERO,
            height: HEIGHT_MAX,
            glide: None,
            glide_left: None,
            pgup: Repeat::default(),
            pgdn: Repeat::default(),
            init: false,
        }
    }
}

impl CamRig {
    /// Плавный перелёт «сколько выйдет» — клик по миникарте
    /// (`SetMainCameraMoveToTargetXZ`, времени движку не задают).
    pub fn glide_to(&mut self, target: Vec2) {
        self.glide = Some(target);
        self.glide_left = None;
    }

    /// Перелёт за заданное время: `Home` — 1500 мс (onshortcut.inc:999).
    pub fn glide_to_timed(&mut self, target: Vec2, secs: f32) {
        self.glide = Some(target);
        self.glide_left = Some(secs);
    }

    /// Отмена перелёта: любое ручное движение камеры и зум колесом.
    pub fn cancel_glide(&mut self) {
        self.glide = None;
        self.glide_left = None;
    }
}

/// Горизонтальный отступ камеры от точки фокуса при данной высоте:
/// `height·ctg32° = 1.6003·height` (controls.md §4).
pub fn ground_offset(height: f32) -> f32 {
    height * (PITCH.cos() / PITCH.sin())
}

/// Кламп фокуса камеры по границам оригинала (см. [`CLAMP_WEST`]).
///
/// По X ограничение ложится на фокус напрямую (в режиме `ccmRTS` камера не
/// повёрнута, `offX = 0`), по Z — на ГЛАЗ `focus.y + ground_offset(height)`,
/// поэтому допустимая полоса фокуса едет вместе с зумом.
pub fn clamp_focus(focus: Vec2, height: f32, map: Vec2) -> Vec2 {
    if map.x <= 0.0 || map.y <= 0.0 {
        return focus;
    }
    let off = ground_offset(height);
    let x_lo = CLAMP_WEST;
    let x_hi = (map.x - CLAMP_EAST).max(x_lo);
    let y_lo = CLAMP_NORTH - off;
    // На дополнительном отдалении сохраняем достижимый южный фокус.
    let south_offset = if height > HEIGHT_MAX {
        ground_offset(HEIGHT_MAX)
    } else {
        off
    };
    let y_hi = (map.y + CLAMP_SOUTH - south_offset).max(y_lo);
    Vec2::new(focus.x.clamp(x_lo, x_hi), focus.y.clamp(y_lo, y_hi))
}

/// Тангенс половины ГОРИЗОНТАЛЬНОГО поля зрения: Bevy держит вертикальное,
/// ширину даёт формат окна (`tan(fovx/2) = tan(fovy/2)·aspect`).
fn tan_half_fov_x(aspect: f32) -> f32 {
    (FOV_Y * 0.5).tan() * aspect
}

/// Наклон верхнего и нижнего краёв кадра к горизонту, радианы. Верхний край —
/// ДАЛЬНЯЯ земля, нижний — ближняя; камера смотрит вниз под [`PITCH`], а поле
/// зрения узкое ([`FOV_Y`] = 10.8°), так что за горизонт кадр не заглядывает.
fn frame_edges() -> (f32, f32) {
    let half = FOV_Y * 0.5;
    ((PITCH - half).max(0.02), PITCH + half)
}

/// Максимальная ГЛУБИНА (по оси взгляда) видимой земли, тайлы. За ней земли в
/// кадре нет ни при каком формате окна: горизонтальный разлёт кадра глубину не
/// увеличивает.
///
/// `depth = (height − low) / sin(pitch − fovy/2) · cos(fovy/2)`, где `low` —
/// САМАЯ НИЗКАЯ точка рельефа (величина отрицательная). Земля у нас не
/// плоская: глаз стои́т на `height` от НУЛЯ (`rig`), а дно оврага лежит на
/// −2.964 (`cRavineHeight`), дно воды — до −4.95, и чем ниже земля, тем
/// дальше уходит её видимый край. При `height = 58` (`camera.cfg
/// SphereHeight`) это 128.97 тайла на плоскости, 135.57 над оврагом и 139.98
/// над дном воды.
pub fn visible_ground_depth(height: f32, low: f32) -> f32 {
    let (top, _) = frame_edges();
    (height - low) / top.sin() * (FOV_Y * 0.5).cos()
}

/// Минимальная ГЛУБИНА (по оси взгляда) того, что вообще может попасть в
/// кадр, тайлы: ближе этой отметки экран пуст. Зеркало
/// [`visible_ground_depth`] — там ВЕРХНИЙ край кадра и самая низкая точка
/// рельефа, здесь НИЖНИЙ край и самая высокая:
/// `depth = (height − top) / sin(pitch + fovy/2) · cos(fovy/2)`.
///
/// `top` — высота той плоскости, край которой ищем: `relief.1` для земли,
/// выше — если под ближний край надо подвести и то, что на земле стои́т.
/// При `height = 58` и плоской карте это 95.06 тайла против 128.97 у дальнего
/// края: ВИДИМАЯ земля лежит в полосе всего 34 тайла глубиной, и именно её,
/// а не весь фрустум от носа камеры, накрывает теневой объём (`glOrtho`
/// оригинала подогнан под усечённую пирамиду — `shadow-9tap.md` §5).
pub fn visible_ground_near(height: f32, top: f32) -> f32 {
    let (_, bottom) = frame_edges();
    ((height - top) / bottom.sin() * (FOV_Y * 0.5).cos()).max(0.0)
}

#[cfg(test)]
/// Наклонная дистанция от глаза до самого дальнего УГЛА видимой земли, тайлы.
///
/// Нужна для сверки с числом оригинала: `LODList.Items[0].DistanceMax = 150`
/// (`actors/ref/refobj.actor:95`) — единственная дистанция, привязанная в
/// игре к мешу. При `height = 58` и 16:9 угол лежит в 131.3 тайла, то есть
/// ВСЁ, что видно на экране, у оригинала всегда внутри первого (и
/// единственного) уровня детализации.
pub fn visible_corner_distance(height: f32, aspect: f32, low: f32) -> f32 {
    let (top, _) = frame_edges();
    let slant = (height - low) / top.sin();
    slant * (1.0 + tan_half_fov_x(aspect).powi(2)).sqrt()
}

/// Четыре угла видимой земли в сим-координатах ОТНОСИТЕЛЬНО точки фокуса.
///
/// Считается ЛУЧОМ, а не тригонометрией трапеции: направление угла кадра —
/// `forward + up·(±tan(fovy/2)) + right·(±tan(fovx/2))`, пересечение с
/// плоскостью `y = 0`. Это независимая от [`visible_ground_disc`] формулировка,
/// на ней круг и проверяется в тестах.
#[cfg(test)]
pub fn ground_corners(height: f32, aspect: f32, plane: f32) -> [Vec2; 4] {
    let eye = Vec3::new(0.0, height, ground_offset(height));
    let forward = Vec3::new(0.0, -PITCH.sin(), -PITCH.cos());
    let up = Vec3::new(0.0, PITCH.cos(), -PITCH.sin());
    let right = Vec3::X;
    let (ty, tx) = ((FOV_Y * 0.5).tan(), tan_half_fov_x(aspect));
    let mut out = [Vec2::ZERO; 4];
    for (k, (a, b)) in [(ty, tx), (ty, -tx), (-ty, tx), (-ty, -tx)]
        .into_iter()
        .enumerate()
    {
        let dir = (forward + up * a + right * b).normalize();
        let t = (plane - eye.y) / dir.y;
        let p = eye + dir * t;
        out[k] = Vec2::new(p.x, p.z);
    }
    out
}

/// Круг на земле, накрывающий ВЕСЬ видимый кусок земли: `(смещение центра от
/// точки фокуса по оси y сима, радиус)`, тайлы.
///
/// Видимая земля — трапеция: ближний край в `height·ctg(pitch + fovy/2)` от
/// точки под глазом, дальний — в `height·ctg(pitch − fovy/2)`, полуширина
/// дальнего края — `наклонная дистанция · tan(fovx/2)`. Круг описан по её
/// дальним углам (они дальше ближних, потому что кадр расширяется вглубь).
///
/// Кому нужно: отсечению теневых caster'ов. Объект вне этого круга (плюс
/// длина его тени) в кадр тень положить не может, и рисовать его в shadow map
/// незачем — картинка от этого не меняется ни на пиксель.
pub fn visible_ground_disc(height: f32, aspect: f32, relief: (f32, f32)) -> (f32, f32) {
    let (top, bottom) = frame_edges();
    let (low, high) = relief;
    // Дальний край даёт САМАЯ НИЗКАЯ земля (глаз над ней выше — трапеция
    // уезжает), ближний — САМАЯ ВЫСОКАЯ (она подступает к камере). Круг обязан
    // накрыть объединение трапеций по всему рельефу, иначе отсечение теней
    // срежет то, что видно над оврагом.
    let far = (height - low) * (top.cos() / top.sin());
    let near = (height - high) * (bottom.cos() / bottom.sin());
    let half_w = (height - low) / top.sin() * tan_half_fov_x(aspect);
    let half_d = (far - near) * 0.5;
    // Центр круга — середина по глубине, считая от точки фокуса. Отступ глаза
    // берётся по РЕАЛЬНОЙ высоте камеры (`ground_offset(height)`): фокус лежит
    // на нуле, и от рельефа положение глаза не зависит.
    let center = ground_offset(height) - (near + far) * 0.5;
    (center, half_d.hypot(half_w))
}

pub fn setup(mut commands: Commands, post: Option<Res<crate::settings::PostOptions>>) {
    let post = post.as_deref().copied().unwrap_or_default();
    let mut scene_camera = Camera3d::default();
    if post.dof {
        use bevy::render::render_resource::TextureUsages;
        scene_camera.depth_texture_usages =
            (TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING).into();
    }
    // Позицию выставит rig, когда придёт карта; до тех пор смотрим в origin.
    // AmbientLight — подсветка террейна (VAT-модели освещают себя сами).
    commands.spawn((
        GameEnt,
        scene_camera,
        // Сцену читает tone_pass, в окно уходит только готовый кадр с HUD.
        Camera {
            // За кромкой карты виден цвет неба до тоновой коррекции
            // (env/colors/colors.lib:20,22), независимо от фона меню.
            clear_color: ClearColorConfig::Custom(Color::BLACK),
            output_mode: bevy::camera::CameraOutputMode::Skip,
            ..default()
        },
        match crate::perfprobe::msaa_samples() {
            0 | 1 => bevy::render::view::Msaa::Off,
            2 => bevy::render::view::Msaa::Sample2,
            8 => bevy::render::view::Msaa::Sample8,
            _ => bevy::render::view::Msaa::Sample4,
        },
        // Тонемаппинга НЕТ. Оригинал — fixed-function GL: шейдер террейна
        // пишет `tex·(ambient+diffuse)` прямо в 8-битный кадр
        // (`hf.pvl.smx9.frag:13-17`), а весь «HDR» сводится к линейному
        // `c·1.5·0.95 + 0.025` (`tone.frag`, `tonecont.frag`, разбор —
        // `editor-parity.md` §4.4). Филмик Bevy (TonyMcMapface стоял по
        // умолчанию) поверх этого ломал ровно то, на чём держится вся
        // калибровка тона: без него связка «линейное значение шейдера →
        // байт кадра» — чистая степень sRGB, и множитель в линейном
        // пространстве работает множителем и в гамма-пространстве, как у
        // оригинала. Заодно это выравнивает сцену: VAT-шейдер юнитов
        // (`render/vat.wgsl`) пишет цвет сам и тонемаппер не звал НИКОГДА,
        // так что земля и солдаты жили в разных тональных трактах.
        //
        // Синеву травы (B/G 0.57 вместо 0.41) поднимал НЕ он: замер обоих
        // режимов дал 0.569 против 0.572 (§11.4). Виноват был белый френель
        // `StandardMaterial` — см. `reflectance` земли в scene.rs.
        bevy::core_pipeline::tonemapping::Tonemapping::None,
        // Экранный тон применяется к сцене до HUD. Эффекты глубины
        // и сглаживание выбираются при старте, см. render::tone.
        crate::render::tone::TonePost,
        // Узкий фрустум оригинала вместо дефолтных 45° Bevy (см. FOV_Y).
        Projection::Perspective(PerspectiveProjection {
            fov: FOV_Y,
            far: DEPTH_OF_VIEW,
            ..default()
        }),
        Transform::from_xyz(0.0, 40.0, 30.0).looking_at(Vec3::ZERO, Vec3::Y),
        AmbientLight {
            color: Color::WHITE,
            // Подобран так, чтобы тень на земле была 0.549 от освещённой
            // (множитель теней оригинала) — см. scene::AMBIENT_BRIGHTNESS.
            brightness: crate::scene::AMBIENT_BRIGHTNESS,
            ..default()
        },
    ));
    // Отдельная цель для смешения UI в гамме (N-C141). В ней tone_pass
    // завершает обработку 3D перед UI, поэтому копии кадра здесь нет.
    commands.spawn((
        GameEnt,
        Camera2d,
        Camera {
            order: 1,
            ..default()
        },
        bevy::camera::visibility::RenderLayers::none(),
        bevy::render::view::Msaa::Off,
        bevy::ui::IsDefaultUiCamera,
        CompositingSpace::Srgb,
    ));
}

mod terrain;
pub(crate) use terrain::Terrain;

/// Только плоские расчёты обзора (миникарта, звук, HUD). Для ввода — Terrain.
pub fn cursor_ground(
    camera: &Camera,
    cam_tf: &GlobalTransform,
    cursor: Vec2,
) -> Option<(f32, f32)> {
    let ray = camera.viewport_to_world(cam_tf, cursor).ok()?;
    let denom = ray.direction.y;
    if denom.abs() < 1e-6 {
        return None;
    }
    let t = -ray.origin.y / denom;
    if !t.is_finite() || t < 0.0 {
        return None;
    }
    let p = ray.get_point(t);
    Some((p.x, p.z))
}

/// Кольцо фрустума на земле: центр и радиус — клиентский аналог
/// `gSoundManager.CalcFrustum` (`classes.script:6026-6041`), нужный звуку шагов
/// (`sounds.md` §3.3). Четыре угла экрана проецируются на землю, к дальним и
/// ближним прибавляется бордюр 8 тайлов, центр — среднее четырёх точек, радиус —
/// `((rt.x−lt.x)+(rb.y−lt.y))/4`. `None` — угол не спроецировался (камера
/// смотрит выше горизонта) или нет окна.
pub fn ground_frustum(
    camera: &Camera,
    cam_tf: &GlobalTransform,
    window: &Window,
) -> Option<(Vec2, f32)> {
    const BORDER: f32 = 8.0;
    let (w, h) = (window.width(), window.height());
    let corner = |sx: f32, sy: f32| {
        cursor_ground(camera, cam_tf, Vec2::new(sx, sy)).map(|(x, z)| Vec2::new(x, z))
    };
    // lt=(0,0) rt=(w,0) rb=(w,h) lb=(0,h): экранный верх — дальняя земля.
    let mut lt = corner(0.0, 0.0)?;
    let rt = corner(w, 0.0)?;
    let mut rb = corner(w, h)?;
    let lb = corner(0.0, h)?;
    lt -= Vec2::splat(BORDER);
    rb += Vec2::splat(BORDER);
    let center = (lt + rt + rb + lb) / 4.0;
    let radius = ((rt.x - lt.x) + (rb.y - lt.y)) / 4.0;
    (radius.is_finite() && radius > 0.0).then_some((center, radius))
}

/// Своя стартовая расстановка: центр её габаритного прямоугольника. None —
/// играем наблюдателем или юниты ещё не приехали со снапшотом.
fn own_start(game: &Game) -> Option<Vec2> {
    let side = game.play_side()?;
    let mut min = Vec2::splat(f32::MAX);
    let mut max = Vec2::splat(f32::MIN);
    let mut any = false;
    let mut add = |x: f32, y: f32| {
        min = min.min(Vec2::new(x, y));
        max = max.max(Vec2::new(x, y));
        any = true;
    };
    for u in game.units.iter().filter(|u| u.alive && u.owner == side) {
        add(u.x, u.y);
    }
    for b in game.buildings.iter().filter(|b| b.alive && b.owner == side) {
        add(b.x, b.y);
    }
    any.then(|| (min + max) / 2.0)
}

/// Четыре стороны прокрутки — общий вид и для стрелок, и для края экрана
/// (`bLeft/bRight/bUp/bDown`, oncamera.inc:18-21).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Dirs {
    pub left: bool,
    pub right: bool,
    pub up: bool,
    pub down: bool,
}

/// В какие стороны тянет край экрана при этом положении курсора: стороны — 8 px,
/// углы — 24×24 и лежат ВЫШЕ сторон, поэтому в углу едем по диагонали
/// (cameracontrol.inc:20-21, 27-35).
pub fn edge_dirs(c: Vec2, w: f32, h: f32) -> Dirs {
    if !(0.0..w).contains(&c.x) || !(0.0..h).contains(&c.y) {
        return Dirs::default();
    }
    classify_edges(c, w, h, false)
}

fn classify_edges(c: Vec2, w: f32, h: f32, include_boundary: bool) -> Dirs {
    let near = |v, limit| v < limit || (include_boundary && v == limit);
    let mut d = Dirs {
        left: near(c.x, EDGE_PX),
        right: c.x >= w - EDGE_PX,
        up: near(c.y, EDGE_PX),
        down: c.y >= h - EDGE_PX,
    };
    let (cx0, cy0) = (near(c.x, CORNER_PX), near(c.y, CORNER_PX));
    let (cx1, cy1) = (c.x >= w - CORNER_PX, c.y >= h - CORNER_PX);
    if cx0 && cy0 {
        d.left = true;
        d.up = true;
    }
    if cx1 && cy0 {
        d.right = true;
        d.up = true;
    }
    if cx0 && cy1 {
        d.left = true;
        d.down = true;
    }
    if cx1 && cy1 {
        d.right = true;
        d.down = true;
    }
    d
}

/// Одна физическая точка и один размер для движения и стрелки курсора.
pub fn window_edge(window: &Window, pointer: Option<&crate::pointer::PointerAvailability>) -> Dirs {
    if !window.focused {
        return Dirs::default();
    }
    let position = match pointer {
        Some(pointer) => pointer.edge_position(window),
        None => window.physical_cursor_position(),
    };
    position.map_or_else(Dirs::default, |c| {
        edge_dirs(
            c,
            window.physical_width() as f32,
            window.physical_height() as f32,
        )
    })
}

pub fn edge_active(
    edge: Dirs,
    hover: &crate::resbar::UiHover,
    pause: &crate::pause::PauseRes,
    buttons: &ButtonInput<MouseButton>,
) -> bool {
    !pause.open
        && !hover.modal
        && !hover.modal_mouse
        && !buttons.pressed(MouseButton::Middle)
        && (!hover.over || edge.up)
}

/// Двигает ли колесо камеру: НЕТ над любым GUI-элементом
/// (`onmousewheel.inc:173-176`), а полоса края экрана — тоже GUI-элемент
/// (восемь слоёв `cameracontrol`, cameracontrol.inc:7-9). То есть в 8 px от
/// края и в углу 24×24 колесо не зумит вовсе.
pub fn wheel_zooms(over_ui: bool, edge: Dirs) -> bool {
    !over_ui && edge == Dirs::default()
}

/// Суммарное направление прокрутки за кадр (ненормированное) — и заодно
/// правило «что при открытом меню живо, а что нет».
///
/// **Стрелки гаснут, пока открыто меню матча** (`arrows_alive = false`) —
/// это ОТСТУПЛЕНИЕ `menu-blocks-camera-arrows` (решение владельца 2026-08-21,
/// П28: «оба отступления»; до него было как в оригинале — кирпич N-C2b).
/// В оригинале стрелки зарегистрированы не на `OnShortcut`, а на состояние
/// `OnCamera` тегами 20-23 (`registershortcuts.inc:9-12`), то есть идут МИМО
/// перехвата шорткатов модальным экраном (`onshortcut.inc:157-191` разбирает
/// только события `OnShortcut`), а сам `OnCamera` гейтится единственным
/// условием `gamemode = mainmenu` (`oncamera.inc:4-5`) и читает клавиши
/// напрямую через `IsKeyDownByName` (`:18-21`) — там при открытом меню камера
/// стрелками едет. Владелец выбрал полную модальность: меню не должно двигать
/// мир. Цена — расхождение с оригиналом в модальности ввода, видное при
/// сверке поведения меню.
///
/// **Край экрана глушится** флагом `edge_alive`: у оригинала полосы прокрутки —
/// обычные элементы GUI в слое `camera`, и скорость берётся, только если под
/// мышью именно `cameracontrol` (`oncamera.inc:15-16, 26-27`). Над панелью HUD
/// это выводится прямо. А вот «маска меню перекрывает полосы собой» —
/// **ДОПУЩЕНИЕ**: z-порядок двух корневых элементов `top` (в нём маска) и
/// `camera` (в нём полосы) из скриптов не выводится вовсе, оба создаются
/// `AddNewElementTopByClassName` (`doinitialize.inc:32, 40`) — спека
/// `editor-panel-and-menu-modality.md` §12 п. 1, где предложен и принят
/// вариант (а) «краевую прокрутку при открытом меню блокировать». Проверяется
/// только замером на живой игре. У нас оба случая даёт `resbar::UiHover::over`.
pub fn scroll_dir(arrows: Dirs, arrows_alive: bool, edge: Dirs, edge_alive: bool) -> Vec2 {
    let mut dir = Vec2::ZERO;
    if arrows_alive {
        // Экранный «верх» = −Z Bevy = меньший sim y.
        dir.x += f32::from(arrows.right) - f32::from(arrows.left);
        dir.y += f32::from(arrows.down) - f32::from(arrows.up);
    }
    if edge_alive {
        dir.x += f32::from(edge.right) - f32::from(edge.left);
        dir.y += f32::from(edge.down) - f32::from(edge.up);
    }
    dir
}

#[allow(clippy::too_many_arguments)] // системе камеры нужен весь ввод разом
pub fn rig(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    fired: Res<crate::input::FiredShortcuts>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut wheel: MessageReader<MouseWheel>,
    motion: Res<AccumulatedMouseMotion>,
    pointer: Option<Res<crate::pointer::PointerAvailability>>,
    windows: Query<(Entity, &Window), With<bevy::window::PrimaryWindow>>,
    hover: Res<crate::resbar::UiHover>,
    pause: Res<crate::pause::PauseRes>,
    game: Res<Game>,
    profile: Res<ScrollProfile>,
    settings: Option<Res<crate::settings::SettingsStore>>,
    mut rig_res: ResMut<CamRig>,
    mut cam: Query<&mut Transform, With<Camera3d>>,
) {
    let rig = &mut *rig_res;
    // Первая карта: фокус на свою расстановку (стартовая точка оригинала), а
    // если её нет — в центр карты; высота — исходный максимум (doprogress.inc:41).
    if !rig.init && game.map_w > 0.0 {
        rig.focus = own_start(&game).unwrap_or(Vec2::new(game.map_w / 2.0, game.map_h / 2.0));
        rig.height = HEIGHT_MAX;
        rig.init = true;
    }

    // Прокрутка: клавиатура (ТОЛЬКО стрелки) и край экрана — один механизм,
    // складываются в общий вектор (oncamera.inc). WASD не участвуют. Правила
    // «кто из них жив» — в [`scroll_dir`], решение о крае — в [`edge_dirs`].
    let arrows = Dirs {
        left: keys.pressed(KeyCode::ArrowLeft),
        right: keys.pressed(KeyCode::ArrowRight),
        up: keys.pressed(KeyCode::ArrowUp),
        down: keys.pressed(KeyCode::ArrowDown),
    };
    // Отступление `menu-blocks-camera-arrows`: открытое меню матча гасит и
    // стрелки — модальность у нас полная (в оригинале они едут мимо перехвата
    // шорткатов, см. [`scroll_dir`]). Экран настроек поверх меню поля `open`
    // не сбрасывает, поэтому под ним стрелки тоже мертвы.
    let arrows_alive = !pause.open;
    // Hover вычислен до pause::toggle. В кадре открытия меню его маска
    // ещё может отсутствовать, поэтому учитываем актуальное состояние меню.
    let menu_modal = pause.open || hover.modal;
    let free_zoom = settings.is_some_and(|s| s.video.free_zoom);
    // Расширенная камера, docs/spec/N-C19.md (docreate.inc:308-313).
    let limit = if free_zoom { 140.0 } else { ZOOM_MAX_HEIGHT };
    rig.height = rig.height.min(limit);
    // Верхняя полоса прокрутки работает поверх ресурсов, включая углы.
    let active = windows
        .single()
        .ok()
        .filter(|(_, w)| w.focused && pointer.as_ref().is_none_or(|p| p.allowed()));
    let edge = active.map_or_else(Dirs::default, |(_, window)| {
        window_edge(window, pointer.as_deref())
    });
    let edge_alive = edge_active(edge, &hover, &pause, &buttons);

    // Зум колесом: аддитивный по высоте, до выбранного предела. Над GUI колесо камеру
    // не двигает (onmousewheel.inc:173-176) — и полоса края экрана тоже GUI:
    // восемь слоёв `cameracontrol` создаются `_gui_CreateImage` с
    // `SetGUIAllowEvents` (cameracontrol.inc:7-9), поэтому `GetGUIElementUnderMouse`
    // над ними ненулевой и зума в 8 px от края НЕ БЫВАЕТ
    // (controls.md §3.5, input-cursors.md §5.5). Раньше здесь стоял только
    // `hover.over` (панели HUD), и колесо у края спокойно зумило.
    // Единица события — строки или пиксели ([`wheel_clicks`]); складываем уже
    // приведённое к щелчкам, потому что в одном кадре единицы могут смешаться.
    let mut wheel_dy = 0.0;
    for ev in wheel.read() {
        // Прочитать и фоновые события, чтобы не применять их после возврата.
        if active.is_some_and(|(id, _)| ev.window == id) {
            wheel_dy += wheel_clicks(ev.unit, ev.y);
        }
    }
    if wheel_dy != 0.0 && !menu_modal {
        // Для колеса сохраняем прежние логические координаты и включённую
        // границу слева и сверху, независимо от разрешения прокрутки.
        let wheel_edge = active
            .and_then(|(_, window)| {
                window
                    .cursor_position()
                    .map(|c| classify_edges(c, window.width(), window.height(), true))
            })
            .unwrap_or_default();
        if wheel_zooms(hover.over, wheel_edge) {
            // Порог 0.1 и разрыв привязок — в [`wheel_zoom`].
            wheel_zoom_to(rig, -wheel_dy * profile.wheel_step(), limit);
        }
    }
    let dir = scroll_dir(arrows, arrows_alive, edge, edge_alive);
    // Диагональ НЕ нормируется: оригинал складывает два единичных вектора
    // направления и отдаёт сумму длиной √2 ≈ 1.414 (oncamera.inc:60-67) — в
    // углу экрана камера едет в 1.41 раза быстрее, чем по стороне. Скорость —
    // фактор ползунка (клавиатурный приоритетнее мышиного, :23-27).
    let any_arrow = arrows_alive && arrows != Dirs::default();
    let factor = profile.factor(any_arrow, edge_alive && edge != Dirs::default());
    if dir != Vec2::ZERO && factor > 0.0 {
        rig.focus += dir * factor * PAN_SPEED_PER_FACTOR * time.delta_secs();
        rig.cancel_glide();
    }

    // Системные клавиши камеры (registershortcuts.inc:55-61 — НЕ hotkeys.cfg,
    // поэтому их нет в [`crate::logic::hotkeys`]).
    //
    // `Home` — плавно 1500 мс на стартовую точку, высота НЕ меняется;
    // `Ctrl+Home` — мгновенно (`time := 0`) и на исходную максимальную высоту
    // (`bSetMaxHeight`, onshortcut.inc:991-1005 → control.script:643-644).
    // Стартовая точка оригинала — `gMap.players[plind].startx/starty`; в наш
    // мир расстановка карты не приезжает, поэтому берётся та же эвристика,
    // что ставит камеру первого кадра ([`own_start`]) — долг.
    use client::logic::hotkeys::Action;
    for action in fired.iter().filter(|_| !menu_modal) {
        let Action::Home { instant } = action else {
            continue;
        };
        let start = own_start(&game)
            .or_else(|| (game.map_w > 0.0).then(|| Vec2::new(game.map_w / 2.0, game.map_h / 2.0)));
        if let Some(start) = start {
            if instant {
                rig.focus = start;
                rig.height = HEIGHT_MAX;
                rig.cancel_glide();
            } else {
                rig.glide_to_timed(start, HOME_GLIDE_SECS);
            }
        }
    }
    // `PgUp`/`PgDn` — высота ±5 с автоповтором. Кламп тот же, что у колеса:
    // `SetCameraElasticDistance` движок сам держит в границах camera.cfg.
    //
    // С зажатым Ctrl высота НЕ меняется: `Ctrl+PGUP`/`Ctrl+PGDN` — отдельные
    // шорткаты (registershortcuts.inc:57-58) и своя ветка обработчика
    // (onshortcut.inc:1076-1087), которая крутит ФОКУСНОЕ РАССТОЯНИЕ
    // (`SetCameraFocalLengthInfo`), а не дистанцию камеры (controls.md §4).
    // У Ctrl+PgUp/Dn своя регистрация. Изменение оптики ещё не реализовано.
    let dt = time.delta_secs();
    let up = rig.pgup.page_tick(
        fired.page_up,
        fired.iter().any(|a| a == Action::PageUp),
        menu_modal,
        dt,
    );
    let down = rig.pgdn.page_tick(
        fired.page_down,
        fired.iter().any(|a| a == Action::PageDown),
        menu_modal,
        dt,
    );
    if up + down > 0 {
        let delta = (up as f32 - down as f32) * HEIGHT_KEY_STEP;
        rig.height = (rig.height + delta).clamp(HEIGHT_MIN, limit);
    }

    // Drag средней кнопкой: «схватить землю» — мир следует за курсором,
    // фиксированный масштаб (независимо от зума). Меню матча гасит drag,
    // как и стрелки. AccumulatedMouseMotion обнуляется каждый кадр InputPlugin.
    if active.is_some()
        && !pause.open
        && buttons.pressed(MouseButton::Middle)
        && motion.delta != Vec2::ZERO
    {
        let scale = profile.drag_scale();
        rig.focus.x -= motion.delta.x / DRAG_PX_PER_TILE_X * scale;
        rig.focus.y -= motion.delta.y / DRAG_PX_PER_TILE_Y * scale;
        rig.cancel_glide();
    }

    // Плавный перелёт: по клику на миникарте (`minimap::click`, время не
    // задано — экспонента) или по `Home` (ровно 1500 мс — [`timed_step`]).
    if let Some(target) = rig.glide {
        match rig.glide_left {
            Some(left) => {
                let (next, rest) = timed_step(rig.focus, target, time.delta_secs(), left);
                rig.focus = next;
                rig.glide_left = (rest > 0.0).then_some(rest);
                if rest <= 0.0 {
                    rig.glide = None;
                }
            }
            None => match glide_step(rig.focus, target, time.delta_secs()) {
                Some(next) => rig.focus = next,
                None => {
                    rig.focus = target;
                    rig.glide = None;
                }
            },
        }
    }

    let map = Vec2::new(game.map_w, game.map_h);
    rig.focus = if free_zoom && map.min_element() > 0.0 {
        // Границы глаза свободной камеры (controls.md §6, doinitialize.inc:145-151).
        let off = ground_offset(rig.height);
        rig.focus.clamp(
            Vec2::new(0.0, -280.0 - off),
            Vec2::new(map.x, map.y + 250.0 - off),
        )
    } else {
        clamp_focus(rig.focus, rig.height, map)
    };

    if let Ok(mut tf) = cam.single_mut() {
        let target = Vec3::new(rig.focus.x, 0.0, rig.focus.y);
        let off = ground_offset(rig.height);
        let eye = Vec3::new(rig.focus.x, rig.height, rig.focus.y + off);
        *tf = Transform::from_translation(eye).looking_at(target, Vec3::Y);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_world_camera_clears_the_map_edge_to_black() {
        let mut app = App::new();
        app.add_systems(Startup, setup);
        app.update();
        let world = app.world_mut();
        let mut scene = world.query_filtered::<&Camera, With<Camera3d>>();
        assert!(matches!(
            scene.single(world).unwrap().clear_color,
            ClearColorConfig::Custom(Color::BLACK)
        ));
        let mut hud = world.query_filtered::<&Camera, With<Camera2d>>();
        assert!(matches!(
            hud.single(world).unwrap().clear_color,
            ClearColorConfig::Default
        ));
    }

    /// Форматы окна, на которых проверяется геометрия кадра: 4:3, 16:10,
    /// 16:9, 21:9 и «сверхширокий» 32:9 — шире в проде не бывает.
    const ASPECTS: [f32; 5] = [4.0 / 3.0, 1.6, 16.0 / 9.0, 21.0 / 9.0, 32.0 / 9.0];

    /// Рельефы, на которых проверяется геометрия: плоскость, дно оврага
    /// (`cRavineHeight = −2.964`), дно воды (`−1.1 × 4.5 = −4.95`) и предел
    /// формулы высот (`−7.914`, овраг вместе с водой). Ошибка круга 1 была
    /// ровно в том, что всё считалось на плоскости.
    const RELIEFS: [(f32, f32); 4] = [(0.0, 0.0), (-2.964, 2.964), (-4.95, 2.964), (-7.914, 2.964)];

    /// Круг [`visible_ground_disc`] обязан накрывать все четыре угла кадра НА
    /// ЛЮБОЙ высоте рельефа — иначе отсечение теневых caster'ов срежет
    /// ВИДИМУЮ тень. Проверка перекрёстная: круг считается по трапеции, углы —
    /// лучом, и луч кладётся на плоскости `low`, `0` и `high`.
    #[test]
    fn visible_disc_covers_every_screen_corner() {
        for h in [HEIGHT_MIN, 30.0, 44.0, HEIGHT_MAX, ZOOM_MAX_HEIGHT] {
            for a in ASPECTS {
                for (low, high) in RELIEFS {
                    let (dy, r) = visible_ground_disc(h, a, (low, high));
                    let c = Vec2::new(0.0, dy);
                    let mut worst = 0.0f32;
                    for plane in [low, 0.0, high] {
                        for p in ground_corners(h, a, plane) {
                            let d = p.distance(c);
                            assert!(
                                d <= r + 1e-3,
                                "h={h} a={a} рельеф {low}..{high} плоскость {plane}: угол в {d}, радиус {r}"
                            );
                            worst = worst.max(d);
                        }
                    }
                    // Круг не должен быть и вдвое больше нужного — иначе от
                    // отсечения не останется выигрыша.
                    assert!(r <= worst * 1.05, "h={h} a={a}: круг {r} против {worst}");
                }
            }
        }
    }

    /// Глубина видимой земли — ровно то, что должно стоять дальней границей
    /// каскадов: глубина самого дальнего угла кадра от формата окна не зависит
    /// (разлёт вбок сокращается), а вот от РЕЛЬЕФА зависит, и сильно.
    #[test]
    fn visible_ground_depth_is_the_depth_of_the_far_corner() {
        let forward = Vec3::new(0.0, -PITCH.sin(), -PITCH.cos());
        for h in [HEIGHT_MIN, HEIGHT_MAX, ZOOM_MAX_HEIGHT] {
            for a in ASPECTS {
                for (low, _) in RELIEFS {
                    let eye = Vec3::new(0.0, h, ground_offset(h));
                    let worst = ground_corners(h, a, low)
                        .iter()
                        .map(|p| (Vec3::new(p.x, low, p.y) - eye).dot(forward))
                        .fold(0.0f32, f32::max);
                    let want = visible_ground_depth(h, low);
                    assert!(
                        (worst - want).abs() < 1e-2,
                        "h={h} a={a} low={low}: {worst} против {want}"
                    );
                }
            }
        }
        // Числа, на которых стои́т граница каскадов (perf-plan §10.10).
        assert!((visible_ground_depth(HEIGHT_MAX, 0.0) - 128.97).abs() < 0.02);
        assert!((visible_ground_depth(HEIGHT_MAX, -2.964) - 135.57).abs() < 0.02);
        assert!((visible_ground_depth(HEIGHT_MAX, -4.95) - 139.98).abs() < 0.02);
    }

    /// Ближняя граница видимого — глубина БЛИЖНЕГО края кадра, посчитанная
    /// тем же лучом, что и дальняя: пересечение нижнего края кадра с
    /// плоскостью `top`. Она держит теневой объём с ближней стороны
    /// (`scene::shadow_volume`), и промах здесь стоит ровно столько же,
    /// сколько промах дальней, — потерянной полосой теней у нижней кромки.
    #[test]
    fn visible_ground_near_is_the_depth_of_the_near_edge() {
        let forward = Vec3::new(0.0, -PITCH.sin(), -PITCH.cos());
        for h in [HEIGHT_MIN, 38.0, HEIGHT_MAX, ZOOM_MAX_HEIGHT] {
            for a in ASPECTS {
                for top in [0.0f32, 2.964] {
                    let eye = Vec3::new(0.0, h, ground_offset(h));
                    let best = ground_corners(h, a, top)
                        .iter()
                        .map(|p| (Vec3::new(p.x, top, p.y) - eye).dot(forward))
                        .fold(f32::MAX, f32::min);
                    let want = visible_ground_near(h, top);
                    assert!(
                        (best - want).abs() < 1e-2,
                        "h={h} a={a} top={top}: {best} против {want}"
                    );
                }
            }
        }
        // Видимая земля — узкая полоса, а не весь фрустум: на потолке зума
        // 95.06..128.97, то есть 34 тайла глубиной (замер N-C75).
        assert!((visible_ground_near(HEIGHT_MAX, 0.0) - 95.06).abs() < 0.02);
        assert!((visible_ground_near(38.0, 0.0) - 62.28).abs() < 0.02);
        // Чем выше рельеф под нижней кромкой, тем ближе его край.
        assert!(visible_ground_near(HEIGHT_MAX, 2.964) < visible_ground_near(HEIGHT_MAX, 0.0));
        // За камеру не уезжает даже при рельефе выше глаза.
        assert_eq!(visible_ground_near(20.0, 30.0), 0.0);
    }

    /// Число оригинала: `LODList.Items[0].DistanceMax = 150`
    /// (`actors/ref/refobj.actor:95`) — единственная дистанция, привязанная в
    /// игре к мешу. При предельном зуме (`camera.cfg SphereHeight = 58`) самый
    /// дальний угол кадра лежит в 131.3 тайла от глаза при 16:9 и в 136.7 при
    /// 32:9, то есть уровень детализации накрывает ВЕСЬ экран. Отсюда вывод
    /// кирпича N-P16: дистанционного LOD у игры нет, переносить нечего.
    #[test]
    fn original_lod_range_covers_the_whole_screen() {
        const ORIGINAL_LOD_DISTANCE_MAX: f32 = 150.0;
        for a in ASPECTS {
            let d = visible_corner_distance(HEIGHT_MAX, a, 0.0);
            assert!(
                d < ORIGINAL_LOD_DISTANCE_MAX,
                "aspect={a}: угол в {d} тайла — уже за уровнем детализации игры"
            );
        }
        // 16:9 — формат эталона; 32:9 — предел, запас до 150 там 9 %, а не 13.
        let d = visible_corner_distance(HEIGHT_MAX, 16.0 / 9.0, 0.0);
        assert!((d - 131.3).abs() < 0.2, "{d}");
        let wide = visible_corner_distance(HEIGHT_MAX, 32.0 / 9.0, 0.0);
        assert!((wide - 136.7).abs() < 0.2, "{wide}");
        // На рельефе угол уезжает дальше и при 32:9 над оврагом выходит за 150.
        // На вывод это не влияет: у юнита ВСЕГО ОДИН уровень детализации,
        // переключаться не на что ни внутри диапазона, ни за ним.
        assert!(visible_corner_distance(HEIGHT_MAX, 32.0 / 9.0, -7.914) > 150.0);
    }

    /// §7.1: горизонтальный отступ равен 1.6003·height при любой высоте, и
    /// наклон (отношение отступ/высота) от зума не зависит.
    #[test]
    fn ground_offset_is_ctg32_at_any_height() {
        for h in [HEIGHT_MIN, 30.0, 45.0, HEIGHT_MAX] {
            let ratio = ground_offset(h) / h;
            assert!(
                (ratio - 1.6003).abs() < 0.001,
                "height {h}: отступ/высота {ratio}, ожидалось 1.6003"
            );
        }
    }

    /// Плавный перелёт по одиночному клику на миникарте (`minimap.md` §8.2):
    /// фокус монотонно идёт к цели, никогда её не перелетает и заканчивается
    /// (шаг возвращает `None`, и камера садится ровно в точку).
    #[test]
    fn glide_reaches_target_without_overshoot() {
        let target = Vec2::new(200.0, 100.0);
        let mut focus = Vec2::new(20.0, 40.0);
        let mut prev = (target - focus).length();
        let mut steps = 0;
        while let Some(next) = glide_step(focus, target, 1.0 / 60.0) {
            let rest = (target - next).length();
            assert!(rest < prev, "перелёт не приближается: {rest} против {prev}");
            assert!(
                (next - focus).length() <= prev,
                "шаг длиннее остатка — камера перелетела цель"
            );
            prev = rest;
            focus = next;
            steps += 1;
            assert!(steps < 600, "перелёт не заканчивается");
        }
        // 8 /с при кадре 1/60 — примерно 0.9 с на 187 тайлов.
        assert!((10..=90).contains(&steps), "шагов до цели {steps}");
        assert!(glide_step(target, target, 1.0 / 60.0).is_none());
    }

    /// Щелчок колеса «в упор» по высоте не двигает камеру ВООБЩЕ: кламп
    /// (`onmousewheel.inc:41`) съедает всю дельту, `dst` выходит нулевым и
    /// `ZoomCamera` возвращает `False` (`:69`) — блок `:300-302` не
    /// выполняется. Проверяем наблюдаемо: высота бит-в-бит та же после десяти
    /// щелчков подряд (дрожания на упоре нет) и начатый перелёт цел.
    #[test]
    fn wheel_at_the_height_stop_moves_nothing_and_keeps_the_flight() {
        let target = Vec2::new(120.0, 60.0);
        for (height, delta) in [(ZOOM_MAX_HEIGHT, 2.0), (HEIGHT_MIN, -2.0)] {
            let mut rig = CamRig {
                height,
                glide: Some(target),
                ..Default::default()
            };
            for _ in 0..10 {
                assert!(!wheel_zoom(&mut rig, delta), "зум применился на упоре");
                assert_eq!(rig.height, height, "высота на упоре поехала");
                assert_eq!(rig.glide, Some(target), "упор оборвал перелёт");
            }
        }
    }

    /// Один щелчок колеса меняет высоту ОДИНАКОВО, приходит событие в строках
    /// или в пикселях. Оригинал знает единственную единицу — сырую дельту
    /// `WM_MOUSEWHEEL` (щелчок = 120, `onmousewheel.inc:296`), поэтому шаг
    /// «пиксельного» щелчка обязан совпасть с шагом строчного: 2 тайла при
    /// умолчании `wheelspeed = 0.5` (`profile.script:20`). Раньше `y`
    /// складывался без оглядки на единицу, и одно пиксельное событие (100
    /// пикселей на щелчок) швыряло камеру на упор.
    ///
    /// Проверяется наблюдаемое — изменение высоты, и тем же путём, что в
    /// системе [`rig`]: событие → [`wheel_clicks`] → шаг → [`wheel_zoom`].
    #[test]
    fn one_wheel_click_steps_the_height_equally_in_lines_and_pixels() {
        const PX_PER_LINE: f32 = MouseScrollUnit::SCROLL_UNIT_CONVERSION_FACTOR;
        let step = ScrollProfile::default().wheel_step();
        let start = (HEIGHT_MIN + HEIGHT_MAX) / 2.0;
        let click = |unit, y| {
            let mut rig = CamRig {
                height: start,
                ..Default::default()
            };
            let applied = wheel_zoom(&mut rig, -wheel_clicks(unit, y) * step);
            (applied, rig.height)
        };
        // Колесо «от себя» (y > 0) приближает — высота падает на 2 тайла.
        for (unit, y) in [
            (MouseScrollUnit::Line, 1.0),
            (MouseScrollUnit::Pixel, PX_PER_LINE),
        ] {
            let (applied, height) = click(unit, y);
            assert!(applied, "{unit:?}: щелчок не применился");
            assert!(
                (height - (start - 2.0)).abs() < 1e-5,
                "{unit:?}: высота {height}, ждали {}",
                start - 2.0
            );
            // И назад — тот же шаг вверх.
            let (up_applied, up) = click(unit, -y);
            assert!(up_applied, "{unit:?}: щелчок назад не применился");
            assert!((up - (start + 2.0)).abs() < 1e-5, "{unit:?}: высота {up}");
        }
        // Квантования до целых щелчков в оригинале нет (`:296` — множитель, не
        // округление): полщелчка в пикселях дают половину шага.
        let (half_applied, half) = click(MouseScrollUnit::Pixel, PX_PER_LINE / 2.0);
        assert!(half_applied);
        assert!((half - (start - 1.0)).abs() < 1e-5, "полшага дал {half}");
    }

    /// Порог `dst>0.1` (`onmousewheel.inc:68-69`) меряет сдвиг ГЛАЗА, а не
    /// высоты: глаз едет на `|dh|/sin32° = 1.887·|dh|`, поэтому граница по
    /// высоте — 0.053 тайла. Шаг 0.08 высоту меняет меньше чем на 0.1, но зум
    /// применяет; шаг 0.05 — нет. Заодно это ловит подмену порога на «> 0.1 по
    /// высоте»: на 0.08 такая версия отказала бы.
    #[test]
    fn zoom_threshold_measures_the_eye_travel_not_the_height() {
        let mid = (HEIGHT_MIN + HEIGHT_MAX) / 2.0;
        assert_eq!(zoom_height(mid, 0.05), None, "микрошаг 0.05 прошёл порог");
        assert_eq!(zoom_height(mid, -0.05), None, "микрошаг -0.05 прошёл порог");
        let up = zoom_height(mid, 0.08).expect("шаг 0.08 обязан пройти порог");
        assert!((up - (mid + 0.08)).abs() < 1e-5, "высота {up}");
        // Граница ровно на пороге: 0.1/1.88708 = 0.052991.
        assert_eq!(zoom_height(mid, 0.0529), None);
        assert!(zoom_height(mid, 0.0531).is_some());
    }

    /// Хвост шага, обрезанный клампом, тоже проходит через порог: в 0.02 от
    /// упора колесо камеру НЕ доводит (`:41` кламп → `:69` отказ), а в 0.2 —
    /// доводит ровно до упора.
    #[test]
    fn clamped_tail_of_a_step_goes_through_the_same_threshold() {
        assert_eq!(zoom_height(ZOOM_MAX_HEIGHT - 0.02, 2.0), None);
        let next = zoom_height(ZOOM_MAX_HEIGHT - 0.2, 2.0).expect("0.2 до упора — сдвиг 0.377");
        assert_eq!(next, ZOOM_MAX_HEIGHT);
    }

    /// Успешный зум рвёт привязки камеры (`SetCameraElasticTargetObject(0)`,
    /// `SetMainCameraRotateToTargetDir(false)`, `SetMainCameraMoveToTargetXZ`
    /// в текущую точку — `onmousewheel.inc:300-302`). У нас единственная
    /// привязка — перелёт по клику миникарты; после щелчка колеса он обязан
    /// исчезнуть, и следующий кадр камеру уже никуда не тянет.
    #[test]
    fn wheel_zoom_breaks_the_camera_flight() {
        let mut rig = CamRig {
            focus: Vec2::new(30.0, 40.0),
            height: HEIGHT_MAX,
            glide: Some(Vec2::new(200.0, 100.0)),
            ..Default::default()
        };
        assert!(wheel_zoom(&mut rig, -ScrollProfile::default().wheel_step()));
        assert!(rig.height < HEIGHT_MAX, "зум не изменил высоту");
        assert_eq!(rig.glide, None, "колесо не оборвало перелёт");
        // Кадр после зума: тянуть больше некуда, фокус стоит.
        let before = rig.focus;
        if let Some(t) = rig.glide {
            rig.focus = glide_step(rig.focus, t, 1.0 / 60.0).unwrap_or(t);
        }
        assert_eq!(rig.focus, before);
    }

    /// Отступление `menu-blocks-camera-arrows` (решение владельца 2026-08-21):
    /// при ОТКРЫТОМ меню матча стрелки камеру не двигают. Открытое меню у нас
    /// накрыто мышь-активной маской, то есть `edge_alive = false`, а
    /// `arrows_alive = !pause.open` гасит и клавиатуру — вектор обязан быть
    /// нулевым по всем четырём стрелкам.
    #[test]
    fn arrows_die_with_menu_open() {
        for a in [
            Dirs {
                left: true,
                ..Dirs::default()
            },
            Dirs {
                right: true,
                ..Dirs::default()
            },
            Dirs {
                up: true,
                ..Dirs::default()
            },
            Dirs {
                down: true,
                ..Dirs::default()
            },
            Dirs {
                left: true,
                up: true,
                ..Dirs::default()
            },
        ] {
            assert_eq!(
                scroll_dir(a, false, Dirs::default(), false),
                Vec2::ZERO,
                "{a:?} при открытом меню"
            );
        }
    }

    /// А при ЗАКРЫТОМ меню стрелки работают поодиночке: экранный «верх» — это
    /// меньший sim y (−Z Bevy), низ — больший.
    #[test]
    fn arrows_scroll_each_side_when_menu_is_closed() {
        for (a, want) in [
            (
                Dirs {
                    left: true,
                    ..Dirs::default()
                },
                Vec2::new(-1.0, 0.0),
            ),
            (
                Dirs {
                    right: true,
                    ..Dirs::default()
                },
                Vec2::new(1.0, 0.0),
            ),
            (
                Dirs {
                    up: true,
                    ..Dirs::default()
                },
                Vec2::new(0.0, -1.0),
            ),
            (
                Dirs {
                    down: true,
                    ..Dirs::default()
                },
                Vec2::new(0.0, 1.0),
            ),
        ] {
            assert_eq!(scroll_dir(a, true, Dirs::default(), false), want, "{a:?}");
        }
    }

    /// Гашение стрелок берётся из состояния меню, а не из наведения мыши:
    /// система обязана считать `arrows_alive` по `pause.open`. Регресс, который
    /// это ловит: вернули стрелки к оригиналу молча.
    #[test]
    fn arrows_alive_is_read_from_the_menu_state() {
        let src = include_str!("camera.rs");
        let body = src
            .split("pub fn rig(")
            .nth(1)
            .expect("система камеры")
            .split("\n}\n")
            .next()
            .expect("система закрыта");
        assert!(
            body.contains("let arrows_alive = !pause.open;"),
            "стрелки обязаны гаснуть при открытом меню (menu-blocks-camera-arrows)"
        );
    }

    /// А край экрана при открытом меню и над HUD мёртв: полосы прокрутки —
    /// элементы GUI, и маска меню их перекрывает (`oncamera.inc:15-16`,
    /// `showmenu.inc:52-58`).
    #[test]
    fn edge_scroll_dies_under_ui() {
        let edge = Dirs {
            right: true,
            ..Dirs::default()
        };
        assert_eq!(scroll_dir(Dirs::default(), true, edge, false), Vec2::ZERO);
        assert_eq!(
            scroll_dir(Dirs::default(), true, edge, true),
            Vec2::new(1.0, 0.0),
            "без маски край экрана работает"
        );
    }

    /// Скорость прокрутки берётся из ползунка профиля, а приоритет —
    /// клавиатурный: нажата стрелка — считаем по `keyscrollspeed`, даже если
    /// мышь стоит в углу (oncamera.inc:10-11, 23-27).
    #[test]
    fn scroll_speed_comes_from_the_profile_sliders() {
        let p = ScrollProfile::default();
        // Умолчание 0.5 → фактор 2 (`ползунок·4`), и он же был зашит раньше.
        assert!((p.factor(true, false) - 2.0).abs() < 1e-6);
        assert!((p.factor(false, true) - 2.0).abs() < 1e-6);
        assert_eq!(p.factor(false, false), 0.0, "ни стрелок, ни края — стоим");
        // При умолчаниях наша прежняя константа 25 тайлов/с сохранена.
        assert!((p.factor(true, false) * PAN_SPEED_PER_FACTOR - 25.0).abs() < 1e-4);

        // Разные ползунки: стрелка перебивает край.
        let p = ScrollProfile {
            key: 1.0,
            mouse: 0.25,
            ..ScrollProfile::default()
        };
        assert!(
            (p.factor(true, true) - 4.0).abs() < 1e-6,
            "приоритет стрелок"
        );
        assert!((p.factor(false, true) - 1.0).abs() < 1e-6);
        // Ноль на ползунке — единственный способ выключить прокрутку
        // (опции «не прокручивать краем» в профиле нет, §5.6).
        let off = ScrollProfile {
            mouse: 0.0,
            ..ScrollProfile::default()
        };
        assert_eq!(off.factor(false, true), 0.0);
        // Значения вне 0..1 клампятся (`Clamp(0,1)`, profile.script:513-516).
        let wild = ScrollProfile {
            key: 5.0,
            ..ScrollProfile::default()
        };
        assert!((wild.factor(true, false) - 4.0).abs() < 1e-6);

        // Колесо и drag СКМ — те же ползунки: при умолчаниях 2 тайла на щелчок
        // и множитель 1 (onmousewheel.inc:296, dombtncameracontrol.inc:19-20).
        let d = ScrollProfile::default();
        assert!((d.wheel_step() - 2.0).abs() < 1e-6);
        assert!((d.drag_scale() - 1.0).abs() < 1e-6);
        let fast = ScrollProfile {
            wheel: 1.0,
            middle: 1.0,
            ..ScrollProfile::default()
        };
        assert!((fast.wheel_step() - 3.0).abs() < 1e-6);
        assert!((fast.drag_scale() - 1.5).abs() < 1e-6);
    }

    /// Колесо в полосе края экрана НЕ зумит: полосы `cameracontrol` — обычные
    /// GUI-элементы (cameracontrol.inc:7-9), а над GUI зум выключен
    /// (onmousewheel.inc:173-176; спека `input-cursors.md` §5.5, §12 п. 3).
    /// Зоны те же, что у прокрутки: стороны 8 px, углы 24×24.
    #[test]
    fn wheel_does_not_zoom_in_the_edge_band() {
        let (w, h) = (1920.0, 1027.0);
        let at = |x: f32, y: f32| wheel_zooms(false, edge_dirs(Vec2::new(x, y), w, h));
        assert!(at(960.0, 500.0), "в середине экрана колесо зумит");
        assert!(!at(4.0, 500.0), "левая полоса 8 px");
        assert!(!at(w - 4.0, 500.0), "правая полоса");
        assert!(!at(960.0, 4.0), "верхняя полоса");
        assert!(!at(960.0, h - 4.0), "нижняя полоса");
        assert!(!at(20.0, 20.0), "угол 24×24");
        assert!(!at(w - 20.0, h - 20.0), "угол 24×24");
        assert!(at(9.0, 500.0), "9 px от края — уже не полоса, зум работает");
        // И панель HUD гасит зум по-прежнему (onmousewheel.inc:173-176).
        assert!(!wheel_zooms(true, Dirs::default()));
    }

    /// Диагональ НЕ нормируется: сумма двух единичных векторов длиной √2 —
    /// в углу экрана камера едет в 1.41 раза быстрее, чем по стороне
    /// (oncamera.inc:60-67; спека `input-cursors.md` §5.2 п. 2).
    ///
    /// **ДОПУЩЕНИЕ**: что `GetCameraAbsolute{Left,Right,Forward,Backward}Direction`
    /// возвращают именно ЕДИНИЧНЫЕ векторы, из скриптов не выводится — видно
    /// лишь, что `OnCamera` складывает их без нормировки. Если движок отдаёт
    /// уже нормированную сумму, коэффициент угла равен 1, а не √2; проверяется
    /// только замером на оригинале.
    #[test]
    fn corner_scroll_is_sqrt2_faster_than_a_side() {
        let side = scroll_dir(
            Dirs {
                left: true,
                ..Dirs::default()
            },
            true,
            Dirs::default(),
            false,
        );
        let corner = scroll_dir(
            Dirs::default(),
            false,
            Dirs {
                left: true,
                up: true,
                ..Dirs::default()
            },
            true,
        );
        assert!((side.length() - 1.0).abs() < 1e-6);
        assert!((corner.length() - std::f32::consts::SQRT_2).abs() < 1e-6);
        // И система не смеет вернуть нормировку: раньше здесь стоял
        // `dir.normalize()`, и угол ехал ровно как сторона.
        let src = include_str!("camera.rs");
        let body = src
            .split("pub fn rig(")
            .nth(1)
            .expect("система камеры")
            .split("\n}\n")
            .next()
            .expect("система закрыта");
        assert!(
            !body.contains("dir.normalize()"),
            "вектор прокрутки нормировать нельзя — диагональ обязана быть длиннее"
        );
    }

    /// N-R2-e: `Home` едет ровно 1500 мс (onshortcut.inc:997-1001), а
    /// `Ctrl+Home` — мгновенно и на исходную максимальную высоту (`time := 0`,
    /// `bSetMaxHeight = bCtrl`, `:996-1001` → control.script:643-644).
    #[test]
    fn home_flies_for_1500ms_and_ctrl_home_jumps() {
        // Равномерный ход: за половину времени — половина пути.
        let (half, left) = timed_step(Vec2::ZERO, Vec2::new(100.0, 0.0), 0.75, 1.5);
        assert!((half.x - 50.0).abs() < 1e-4, "полпути за 750 мс: {half:?}");
        assert!((left - 0.75).abs() < 1e-6);
        // Дальше — ровно в цель и с нулём в остатке.
        let (end, rest) = timed_step(half, Vec2::new(100.0, 0.0), 0.75, left);
        assert_eq!(end, Vec2::new(100.0, 0.0));
        assert_eq!(rest, 0.0, "1500 мс истекли — приехали");
        // Кадр длиннее остатка не перелетает.
        let (over, rest) = timed_step(Vec2::ZERO, Vec2::new(10.0, 0.0), 1.0, 0.2);
        assert_eq!((over, rest), (Vec2::new(10.0, 0.0), 0.0));
        assert!((HOME_GLIDE_SECS - 1.5).abs() < 1e-6, "1500 мс из :999");

        // Перелёт по миникарте времени не имеет (экспонента), Home — имеет,
        // и любое ручное движение снимает оба поля разом.
        let mut rig = CamRig::default();
        rig.glide_to_timed(Vec2::new(10.0, 10.0), HOME_GLIDE_SECS);
        assert_eq!(rig.glide_left, Some(HOME_GLIDE_SECS));
        rig.cancel_glide();
        assert_eq!((rig.glide, rig.glide_left), (None, None));
        rig.glide_to(Vec2::new(4.0, 4.0));
        assert_eq!(rig.glide_left, None, "клик по миникарте — без времени");

        // Проводка в системе: Home ставит перелёт, Ctrl+Home — прыжок с
        // максимальной высотой. Тело системы читается исходником, потому что
        // `rig` без окна и мира не запустить.
        let src = include_str!("camera.rs").replace("\r\n", "\n");
        let body = src
            .split("pub fn rig(")
            .nth(1)
            .expect("система камеры")
            .split("\n}\n")
            .next()
            .expect("система закрыта");
        assert!(
            body.contains("Action::Home") && body.contains("HOME_GLIDE_SECS"),
            "Home обязан вести камеру на старт за 1500 мс"
        );
        assert!(
            body.contains("rig.height = HEIGHT_MAX"),
            "Ctrl+Home обязан поднимать камеру на максимум"
        );
        assert!(
            body.contains("Action::PageUp") && body.contains("Action::PageDown"),
            "PgUp/PgDn обязаны менять высоту"
        );
        assert!(
            body.contains("fired.page_up") && body.contains("!menu_modal"),
            "Ctrl+PgUp — фокусное расстояние (onshortcut.inc:1076-1087), не высота"
        );
    }

    #[test]
    fn modal_window_consumes_page_press_and_cancels_repeat() {
        let mut repeat = Repeat::default();
        assert_eq!(repeat.page_tick(true, true, true, 1.0), 0);
        assert_eq!(repeat.page_tick(true, false, false, 1.0), 0);
        assert_eq!(repeat.page_tick(true, true, false, 1.0), 1);
        assert!(repeat.page_tick(true, false, false, 1.0) > 0);
        assert_eq!(repeat.page_tick(false, false, false, 1.0), 0);
    }

    /// N-R2-e: `PgUp`/`PgDn` — ±5 к высоте с автоповтором `spiRepeat`
    /// (onshortcut.inc:1088-1105, registershortcuts.inc:55-56).
    #[test]
    fn page_keys_step_height_by_five_with_repeat() {
        assert!((HEIGHT_KEY_STEP - 5.0).abs() < 1e-6, "шаг 5 (:1093, :1102)");
        let mut r = Repeat::default();
        // Нажатие — ровно один шаг, дальше пауза перед автоповтором.
        assert_eq!(r.tick(true, 1.0 / 60.0), 1, "первый шаг — в кадр нажатия");
        assert_eq!(r.tick(true, 0.4), 0, "пауза 500 мс автоповтора");
        assert_eq!(r.tick(true, 0.1), 1, "пауза истекла — пошёл повтор");
        // Дальше по 30 в секунду: за 0.1 с ровно три.
        assert_eq!(r.tick(true, 0.1), 3);
        // Отпустили — счёт сброшен, следующее нажатие снова даёт один шаг.
        assert_eq!(r.tick(false, 0.1), 0);
        assert_eq!(r.tick(true, 0.1), 1);

        // Шаги кладутся на высоту и клампятся тем же коридором, что и колесо.
        let step = |h: f32, up: u32, down: u32| {
            (h + (up as f32 - down as f32) * HEIGHT_KEY_STEP).clamp(HEIGHT_MIN, ZOOM_MAX_HEIGHT)
        };
        assert!((step(30.0, 1, 0) - 35.0).abs() < 1e-6);
        assert!((step(30.0, 0, 1) - 25.0).abs() < 1e-6);
        assert_eq!(step(HEIGHT_MAX, 1, 0), 63.0);
        assert_eq!(
            step(ZOOM_MAX_HEIGHT, 1, 0),
            ZOOM_MAX_HEIGHT,
            "выше потолка не уедем"
        );
        assert_eq!(step(HEIGHT_MIN, 0, 1), HEIGHT_MIN);
    }

    /// Стороны 8 px, углы 24×24 дают диагональ (cameracontrol.inc:20-21).
    #[test]
    fn edge_zones_are_8px_sides_and_24px_corners() {
        let (w, h) = (1920.0, 1027.0);
        assert_eq!(edge_dirs(Vec2::new(960.0, 500.0), w, h), Dirs::default());
        assert_eq!(
            edge_dirs(Vec2::new(4.0, 500.0), w, h),
            Dirs {
                left: true,
                ..Dirs::default()
            }
        );
        assert_eq!(
            edge_dirs(Vec2::new(9.0, 500.0), w, h),
            Dirs::default(),
            "9 px от края — уже вне полосы"
        );
        assert_eq!(
            edge_dirs(Vec2::new(20.0, 20.0), w, h),
            Dirs {
                left: true,
                up: true,
                ..Dirs::default()
            },
            "угол 24×24 — диагональ"
        );
        assert_eq!(
            edge_dirs(Vec2::new(w - 10.0, h - 10.0), w, h),
            Dirs {
                right: true,
                down: true,
                ..Dirs::default()
            }
        );
    }

    #[test]
    fn extended_zoom_doubles_the_ground_view_and_can_return() {
        let mut rig = CamRig::default();
        assert_eq!(rig.height, HEIGHT_MAX);
        let step = ScrollProfile::default().wheel_step();
        for _ in 0..29 {
            assert!(wheel_zoom(&mut rig, step));
        }
        assert_eq!(rig.height, ZOOM_MAX_HEIGHT);
        assert!(!wheel_zoom(&mut rig, step));
        let aspect = 1920.0 / 1027.0;
        let [left, right, near_left, _] = ground_corners(HEIGHT_MAX, aspect, 0.0);
        let [wide_left, wide_right, wide_near_left, _] = ground_corners(rig.height, aspect, 0.0);
        assert!((wide_left.distance(wide_right) / left.distance(right) - 2.0).abs() < 1e-5);
        assert!(((wide_left.y - wide_near_left.y) / (left.y - near_left.y) - 2.0).abs() < 1e-5);
        assert!(visible_corner_distance(rig.height, 32.0 / 9.0, -7.914) < DEPTH_OF_VIEW);
        assert!(wheel_zoom(&mut rig, HEIGHT_MAX - ZOOM_MAX_HEIGHT));
        assert_eq!(rig.height, HEIGHT_MAX);
    }

    #[test]
    fn extended_zoom_retains_access_to_north_and_south_edges() {
        let map = Vec2::splat(256.0);
        let focus = clamp_focus(Vec2::splat(1000.0), ZOOM_MAX_HEIGHT, map);
        let old = clamp_focus(Vec2::splat(1000.0), HEIGHT_MAX, map);
        assert!((focus.y - old.y).abs() < 1e-4);
        let (top, bottom) = ground_band(focus.y + ground_offset(ZOOM_MAX_HEIGHT), ZOOM_MAX_HEIGHT);
        assert!(top < map.y && map.y < bottom);
        let north = clamp_focus(Vec2::new(map.x * 0.5, 0.0), ZOOM_MAX_HEIGHT, map);
        let (top, bottom) = ground_band(north.y + ground_offset(ZOOM_MAX_HEIGHT), ZOOM_MAX_HEIGHT);
        assert!(top < 0.0 && 0.0 < bottom);
    }

    #[test]
    fn standard_zoom_clamp_matches_previous_formula() {
        for map in [Vec2::ONE, Vec2::splat(64.), Vec2::new(320., 256.)] {
            for n in 0..=380 {
                let height = HEIGHT_MIN + n as f32 * 0.1;
                let off = ground_offset(height);
                let x_hi = (map.x - CLAMP_EAST).max(CLAMP_WEST);
                let y_lo = CLAMP_NORTH - off;
                let y_hi = (map.y + CLAMP_SOUTH - off).max(y_lo);
                for focus in [Vec2::splat(-1000.), map * 0.5, Vec2::splat(1000.)] {
                    let old = Vec2::new(focus.x.clamp(CLAMP_WEST, x_hi), focus.y.clamp(y_lo, y_hi));
                    let new = clamp_focus(focus, height, map);
                    assert_eq!(old.x.to_bits(), new.x.to_bits());
                    assert_eq!(old.y.to_bits(), new.y.to_bits());
                }
            }
        }
    }

    /// §11.2: на кадре 1920×1027 при высоте 58 тайл занимает 49.6 ± 1.5 px, а
    /// вертикальное поле зрения ≈ 10.8°. Проверяем ровно эту цепочку: из
    /// зашитого `FOV_Y` получается фокусное в пикселях, из него — масштаб.
    #[test]
    fn screen_scale_matches_reference_frame() {
        /// Фокусное в долях высоты вьюпорта (замер §3.4).
        const FOCAL_PER_VIEWPORT_H: f32 = 5.286;
        let (vw, vh) = (1920.0_f32, 1027.0_f32);
        let f_px = vh / 2.0 / (FOV_Y / 2.0).tan();
        assert!(
            (f_px / vh - FOCAL_PER_VIEWPORT_H).abs() < 0.01,
            "f/H = {}, ожидалось {FOCAL_PER_VIEWPORT_H}",
            f_px / vh
        );
        // Дистанция глаз→фокус при высоте 58 и наклоне 32°.
        let dist = HEIGHT_MAX / PITCH.sin();
        let px_per_tile = f_px / dist;
        assert!(
            (px_per_tile - 49.6).abs() < 1.5,
            "px на тайл {px_per_tile}, эталон 49.6"
        );
        // Шаг стартового строя (0.75 тайла) по экрану: 37.2 px по X и
        // 37.2·sin32° = 19.7 px по Y (замер спеки §3.4).
        let step_x = px_per_tile * 0.75;
        assert!((step_x - 37.2).abs() < 1.0, "шаг по X {step_x} px");
        let step_y = step_x * PITCH.sin();
        assert!((step_y - 19.7).abs() < 1.0, "шаг по Y {step_y} px");
        // Вертикальное поле зрения 10.8°, горизонтальное 20.0°.
        assert!((FOV_Y.to_degrees() - 10.8).abs() < 0.1);
        let fov_x = 2.0 * (vw / 2.0 / f_px).atan();
        assert!((fov_x.to_degrees() - 20.0).abs() < 0.2);
    }

    /// Круг на земле проецируется эллипсом с отношением осей sin(32°) = 0.5299:
    /// вертикаль экрана сжата наклоном. Проверяем через направление взгляда.
    #[test]
    fn pitch_is_32_degrees() {
        // sin(pitch)/… : вертикальная компонента взгляда к горизонтальной.
        let ratio = PITCH.sin() / PITCH.cos();
        assert!((ratio - 0.6249).abs() < 0.001, "tg32° = {ratio}");
        // Сжатие вертикали круга — sin наклона.
        assert!((PITCH.sin() - 0.5299).abs() < 0.001);
    }

    /// Полоса земли в кадре вдоль оси Z: `[z_дальняя, z_ближняя]` при глазе в
    /// `eye_z` и высоте `height`. Верх кадра — дальняя земля (меньший Z), низ —
    /// ближняя; камера смотрит в −Z.
    fn ground_band(eye_z: f32, height: f32) -> (f32, f32) {
        let (top, bottom) = frame_edges();
        (eye_z - height / top.tan(), eye_z - height / bottom.tan())
    }

    /// Упоры камеры — те же четыре числа, что у оригинала
    /// (docreate.inc:345): глаз не выходит из `[14, W-10.5] x [0, H+85]`.
    /// Карта 256×256 тайлов.
    #[test]
    fn camera_stops_where_the_original_stops() {
        const MAP: Vec2 = Vec2::new(256.0, 256.0);
        for height in [HEIGHT_MAX, HEIGHT_MIN] {
            let off = ground_offset(height);
            let far = Vec2::new(-1000.0, -1000.0);
            let nw = clamp_focus(far, height, MAP);
            let se = clamp_focus(-far, height, MAP);
            // Запад и восток — прямо на фокусе: в ccmRTS камера не повёрнута.
            assert!((nw.x - 14.0).abs() < 1e-3, "запад {} при h={height}", nw.x);
            assert!(
                (se.x - 245.5).abs() < 1e-3,
                "восток {} при h={height}",
                se.x
            );
            // Север и юг — на ГЛАЗЕ, он отнесён от фокуса на ground_offset.
            assert!((nw.y + off).abs() < 1e-3, "глаз на севере {}", nw.y + off);
            assert!(
                (se.y + off - (MAP.y + 85.0)).abs() < 1e-3,
                "глаз на юге {}",
                se.y + off
            );
        }
        // Числа для отчёта: h=58 → off=92.82, фокус [-92.82, 248.18];
        // h=20 → off=32.01, фокус [-32.01, 308.99].
        let nw58 = clamp_focus(Vec2::splat(-1000.0), HEIGHT_MAX, MAP);
        let se58 = clamp_focus(Vec2::splat(1000.0), HEIGHT_MAX, MAP);
        assert!((nw58.y + 92.82).abs() < 0.01, "север h58 {}", nw58.y);
        assert!((se58.y - 248.18).abs() < 0.01, "юг h58 {}", se58.y);
        let se20 = clamp_focus(Vec2::splat(1000.0), HEIGHT_MIN, MAP);
        assert!((se20.y - 308.99).abs() < 0.01, "юг h20 {}", se20.y);
    }

    /// На южном упоре при максимальном отдалении южная кромка карты ВИДНА и
    /// не прижата к нижнему краю кадра. Ради этого оригинал и добавляет 85
    /// тайлов запаса: глаз отнесён от центра экрана на 1.6·height к югу, и без
    /// запаса кромка осталась бы за кадром.
    ///
    /// Запас `85 ≈ 1.6·53` рассчитан на большие высоты, поэтому на ближнем
    /// зуме (h=20, отступ всего 32) тот же упор уводит кадр на 45 тайлов южнее
    /// карты — в пустоту. Это поведение оригинала, здесь оно зафиксировано
    /// числом, а не исправлено.
    #[test]
    fn south_edge_fits_in_frame_at_the_south_stop() {
        const MAP: Vec2 = Vec2::new(256.0, 256.0);

        let focus = clamp_focus(Vec2::splat(1000.0), HEIGHT_MAX, MAP);
        let (top, bottom) = ground_band(focus.y + ground_offset(HEIGHT_MAX), HEIGHT_MAX);
        assert!(
            top < MAP.y && MAP.y < bottom,
            "кадр {top}..{bottom} мимо кромки"
        );
        assert!(
            (bottom - MAP.y - 9.1).abs() < 0.3,
            "запас снизу {}",
            bottom - MAP.y
        );

        let near = clamp_focus(Vec2::splat(1000.0), HEIGHT_MIN, MAP);
        let (top, _) = ground_band(near.y + ground_offset(HEIGHT_MIN), HEIGHT_MIN);
        assert!(
            (top - MAP.y - 45.1).abs() < 0.3,
            "перелёт на юг {}",
            top - MAP.y
        );
    }

    /// Кламп не разваливается на карте уже собственных отступов: полоса
    /// схлопывается в точку, а не переворачивается.
    #[test]
    fn tiny_map_does_not_invert_the_clamp() {
        let map = Vec2::new(16.0, 8.0);
        let a = clamp_focus(Vec2::splat(-100.0), HEIGHT_MAX, map);
        let b = clamp_focus(Vec2::splat(100.0), HEIGHT_MAX, map);
        assert!(a.x <= b.x && a.y <= b.y, "полоса перевёрнута: {a} .. {b}");
        assert_eq!(a.x, 14.0);
        assert_eq!(b.x, 14.0);
        // Карта не загружена — фокус не трогаем.
        let free = clamp_focus(Vec2::splat(-100.0), HEIGHT_MAX, Vec2::ZERO);
        assert_eq!(free, Vec2::splat(-100.0));
    }
}
