//! Эмбиент-петли: числа и формулы (`sounds.md` §3.6).
//!
//! Оригинал делит эмбиент на два места. `doambientsound.inc` ЗАВОДИТ СЕМЬ
//! ambient-потоков движка: `music` (`:8-12`) и шесть именованных (`:56`,
//! `:80`, `:106`, `:132`, `:164`, `:188`). Здешние — пять; `music` и `battle`
//! живут в [`crate::music`], и `battle` — именно ВНУТРИ партии: вход в него
//! делает `_sound_MusicSwitchToBattle` (`lib/sound.script:548-564`, гашение
//! `music` фейдом 3 с на `:555`, подъём `battle` фейдом 5 с на `:557`),
//! обратно — `_sound_MusicSwitchToNational` (`:568-575`). Сам
//! `doambientsound.inc:153-154` партию не глушит: там `if (gamemode =
//! mainmenu) then SetPlaying(True)` БЕЗ `else`, а «double soundtrack fixer»
//! (`doprogress.inc:97-105`) существует ровно потому, что в партии оба потока
//! могут звучать разом.
//!
//! Каждый поток заводится по одному шаблону — создать, при первом создании
//! включить с фейдом 2 с (`SetSndAmbientThreadSetPlayingFade2(hnd, 2, name, 1)`,
//! `:68`), выставить громкость, приоритет `10000000` и диапазоны, а играть или
//! нет — по `gInterface.gamemode <> gc_gamemode_mainmenu` (`:77`). А
//! слышимость трёх из них даёт покадровый расчёт `gui.script:3234-3335`.
//!
//! Отсюда деление на «постоянные» и «динамические»:
//!
//! * `amb_wind` (громкость [`WIND_VOL`], `doambientsound.inc:59`) и
//!   `amb_atmosphere` ([`ATMOSPHERE_VOL`], `:167`) играют ВСЕГДА вне главного
//!   меню и громкость не меняют;
//! * `amb_towneur` (`:103`), `amb_sea` (`:129`) и `amb_windmill` (`:211`)
//!   сразу после настройки получают громкость 0 и живут только тем, что им
//!   насчитает кадр.
//!
//! Здесь — числа и чистые формулы; потоки и заявки — в
//! [`crate::ambient`].

/// Имена потоков = имена файлов `data/sounds/ambient/<имя>.ogg`.
pub const WIND: &str = "amb_wind";
pub const ATMOSPHERE: &str = "amb_atmosphere";
pub const WINDMILL: &str = "amb_windmill";
pub const TOWN: &str = "amb_towneur";
pub const SEA: &str = "amb_sea";

/// `sndVol` постоянных петель (`doambientsound.inc:59`, `:167`).
pub const WIND_VOL: f32 = 0.2;
pub const ATMOSPHERE_VOL: f32 = 1.0;

/// Фейд включения потока, сек: второй аргумент
/// `SetSndAmbientThreadSetPlayingFade2(sndThreadHnd, 2, sndName, 1)`
/// (`doambientsound.inc:68`, `:92`, `:176`, `:200`).
pub const FADE: f32 = 2.0;

/// Базовые множители динамических петель (`gui.script:3266`, `:3267`, `:3306`).
pub const MILL_BASE: f32 = 0.3;
pub const TOWN_BASE: f32 = 1.0;
pub const SEA_BASE: f32 = 0.5;

/// Ближняя и дальняя границы «слышно/не слышно», тайлы. У мельницы, городского
/// центра и моря они совпадают (`gui.script:3268-3271`, `:3307-3308`).
pub const MIN_DST: f32 = 20.0;
pub const MAX_DST: f32 = 60.0;

/// Поля вокруг пирамиды видимости при выборке точек воды (`cSeaBorder`,
/// `gui.script:3309`) и шаг выборки (`cOptimizer`, `:3310`).
pub const SEA_BORDER: f32 = 40.0;
pub const SEA_STEP: i32 = 4;

/// Сколько точек воды дают полный `seafactor` (`gui.script:3328`).
pub const SEA_POINTS_FULL: f32 = 200.0;

/// Предел изменения громкости моря за такт (`cDeltaSpeed`, `gui.script:3331`).
/// Вниз можно вдвое быстрее: `Clamp(delta, -cDeltaSpeed*2, cDeltaSpeed)`
/// (`:3332`).
pub const DELTA_SPEED: f32 = 0.075;

/// Порог «поток играет» у моря (`gui.script:3335`); у мельницы и центра порог
/// просто «больше нуля» (`:3302`, `:3304`).
pub const SEA_PLAY: f32 = 0.01;

/// Громкость по дальности: `vol = 1 - (dst-20)/(60-20)`, зажатая в 0..1
/// (`gui.script:3287-3288`, те же две строки для центра `:3294-3295` и для
/// моря `:3323-3324`).
pub fn range_volume(dst: f32) -> f32 {
    (1.0 - (dst - MIN_DST) / (MAX_DST - MIN_DST)).clamp(0.0, 1.0)
}

/// Позиция слушателя ЭМБИЕНТА (`gui.script:3251-3263`).
///
/// Оригинал берёт точку `r` под центром экрана (`ScreenToWorldRayCast`,
/// `:3253`), позицию камеры `p` (`GetCameraTargetPosition`, `:3254`) и
/// отодвигает слушателя от земли назад к камере покомпонентно:
/// `l = r - dst*dir*(0.1, 0.3, 0.1)`, где `dir = normalize(r-p)`, а
/// `dst = |p-r|` (`:3255-3263`).
///
/// Коэффициенты именно эмбиента: у общего `GetScreenListenerPos` они другие —
/// `(0.3, 0.15, 0.0)` (`sounds.md` §3.4). Слушатель от этого поднимается над
/// землёй примерно на 0.3 высоты камеры, то есть на 12…15 тайлов, но к
/// ДИСТАНЦИИ подъём добавляется по Пифагору, а не слагаемым: при 20 тайлах по
/// горизонтали это +3.3, при 40 +1.8, при 60 +1.2, а ближе 20 тайлов эффекта
/// нет вовсе — там [`range_volume`] и так зажата единицей. На шкале в 40
/// тайлов выходит не больше 8 %.
///
/// # Посылка: `p` — это ГЛАЗ камеры
///
/// `GetCameraTargetPosition` (`gui.script:3254`) нативная, и скриптами не
/// решается, отдаёт она позицию глаза или точку, куда камера смотрит. Здесь
/// прочитано как ГЛАЗ — иначе `r` и `p` совпадают, `dst` вырождается в ноль и
/// все три коэффициента `(0.1, 0.3, 0.1)` в оригинале мертвы. Довод ПРОТИВ:
/// у движка есть отдельная `GetCameraAbsolutePosition` (`control.script:172`),
/// а «target» в этом API — то, КУДА камеру ведут.
///
/// Цена ошибки невелика (несколько процентов громкости), но рядом лежит наша
/// собственная непоследовательность: мировой звук ставит слушателя ПЛОСКО в
/// `rig.focus` без всяких смещений ([`crate::sound`], `sound.rs:303`), хотя
/// оригинал считает его той же процедурой с коэффициентами `(0.3, 0.15, 0.0)`
/// (`gui.script:2810-2812`). Один приём прочитан в клиенте двумя способами —
/// замер на живой игре назначен дирижёром (вердикт `doubt` кирпича N-C27).
pub fn listener(cam: (f32, f32, f32), ground: (f32, f32, f32)) -> (f32, f32, f32) {
    let d = (ground.0 - cam.0, ground.1 - cam.1, ground.2 - cam.2);
    let dst = (d.0 * d.0 + d.1 * d.1 + d.2 * d.2).sqrt();
    if dst <= f32::EPSILON {
        return ground;
    }
    let dir = (d.0 / dst, d.1 / dst, d.2 / dst);
    (
        ground.0 - dst * dir.0 * 0.1,
        ground.1 - dst * dir.1 * 0.3,
        ground.2 - dst * dir.2 * 0.1,
    )
}

/// Дистанция от слушателя до точки на земле (`VectorDistance`,
/// `gui.script:3281`). Высота объекта у нас всегда уровень земли: в снимке
/// клиента её нет, а рельеф под зданием оригинал берёт из позиции объекта.
pub fn distance(listener: (f32, f32, f32), x: f32, y: f32, z: f32) -> f32 {
    let (dx, dy, dz) = (x - listener.0, y - listener.1, z - listener.2);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// `seafactor = Clamp(точек воды / 200, 0, 1)` (`gui.script:3328`). Считаются
/// только точки ВНУТРИ пирамиды видимости (`:3320-3321`), тогда как громкость
/// берётся и с точек в полях `±40` (`:3322-3325`).
pub fn sea_factor(points: u32) -> f32 {
    (points as f32 / SEA_POINTS_FULL).clamp(0.0, 1.0)
}

/// `gc_obj_usage_mill` и `gc_obj_usage_center` (`dmscript.global:308`, `:310`).
///
/// Отбор идёт по `usage`, а не по имени, ровно как у оригинала
/// (`gui.script:3285`, `:3292`). Имена для справки: мельница —
/// `<общий префикс>mil` (`unit.script:2142`), городской центр — `<нация>cen`
/// (`unit.script:2371`).
pub const USAGE_MILL: i64 = 1;
pub const USAGE_CENTER: i64 = 3;

/// Максимумы громкости мельниц и городских центров (`gui.script:3274-3299`).
///
/// Вход — ДОСТРОЕННЫЕ здания ЛЮБОГО игрока парами «позиция на земле, usage»:
/// оригинал обходит списки складов всех слотов (`:3274-3275`), поэтому чужая
/// мельница слышна так же, как своя, а недострой не слышен вовсе (`:3279`).
/// Берётся максимум, а не сумма (`MaxFloat`, `:3289`, `:3296`) — десять
/// мельниц звучат как одна ближайшая.
pub fn storehouse_volumes(
    listener: (f32, f32, f32),
    items: impl IntoIterator<Item = ((f32, f32), i64)>,
) -> (f32, f32) {
    let (mut mill, mut town) = (0.0f32, 0.0f32);
    for ((x, z), usage) in items {
        let slot = match usage {
            USAGE_MILL => &mut mill,
            USAGE_CENTER => &mut town,
            _ => continue,
        };
        *slot = slot.max(range_volume(distance(listener, x, 0.0, z)));
    }
    (mill, town)
}

/// Выборка воды под кадром (`gui.script:3313-3327`).
///
/// `rect` — прямоугольник пирамиды видимости на земле
/// (`gSoundManager.frustum*`), обход идёт с полями [`SEA_BORDER`] и шагом
/// [`SEA_STEP`] по обеим осям. Возвращает пару «сколько точек воды попало
/// ВНУТРЬ кадра» (только они идут в [`sea_factor`], `:3320-3321`) и «максимум
/// громкости по дальности» — в него идут и точки из полей (`:3322-3325`).
///
/// Границы обхода считаются как в оригинале: `round(край ± 40) div 4`
/// (`:3313-3314`), то есть с округлением ДО деления.
pub fn sea_scan(
    listener: (f32, f32, f32),
    rect: (f32, f32, f32, f32),
    is_water: impl Fn(f32, f32) -> bool,
) -> (u32, f32) {
    let (min_x, min_z, max_x, max_z) = rect;
    let lo = |v: f32| (v - SEA_BORDER).round() as i32 / SEA_STEP;
    let hi = |v: f32| (v + SEA_BORDER).round() as i32 / SEA_STEP;
    let (mut points, mut vol) = (0u32, 0.0f32);
    for j in lo(min_z)..=hi(max_z) {
        for i in lo(min_x)..=hi(max_x) {
            let (x, z) = ((i * SEA_STEP) as f32, (j * SEA_STEP) as f32);
            if !is_water(x, z) {
                continue;
            }
            if x > min_x && x < max_x && z > min_z && z < max_z {
                points += 1;
            }
            vol = vol.max(range_volume(distance(listener, x, 0.0, z)));
        }
    }
    (points, vol)
}

/// Шаг громкости моря за такт (`gui.script:3329-3333`).
///
/// Дословно: `delta = clamp(цель - текущая, -0.15, +0.075)`, затем
/// `newvol = текущая + delta*cBaseVolumeSea`. Множитель `cBaseVolumeSea`
/// применяется ВТОРОЙ раз — цель уже умножена на него (`:3330`), — поэтому
/// море не только медленно едет, но и не доезжает до цели: это ограничитель
/// скорости оригинала, а не опечатка порта.
pub fn sea_volume_step(cur: f32, target: f32) -> f32 {
    let delta = (target - cur).clamp(-DELTA_SPEED * 2.0, DELTA_SPEED);
    cur + delta * SEA_BASE
}

/// Шаг фейда потока за `dt` секунд: полная шкала 0..1 проходится за [`FADE`].
pub fn fade_step(cur: f32, target: f32, dt: f32) -> f32 {
    let step = dt / FADE;
    cur + (target - cur).clamp(-step, step)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Шкала слышимости: ближе 20 тайлов — полная громкость, дальше 60 —
    /// тишина, между ними линейно (`gui.script:3287-3288`).
    #[test]
    fn range_volume_is_linear_between_twenty_and_sixty() {
        assert_eq!(range_volume(0.0), 1.0);
        assert_eq!(range_volume(MIN_DST), 1.0);
        assert!((range_volume(40.0) - 0.5).abs() < 1e-6);
        assert_eq!(range_volume(MAX_DST), 0.0);
        assert_eq!(range_volume(1000.0), 0.0);
        // Числа шкалы — из скрипта, а не из вкуса.
        assert_eq!((MIN_DST, MAX_DST), (20.0, 60.0), "gui.script:3268-3271");
        assert_eq!(MILL_BASE, 0.3, "gui.script:3266");
        assert_eq!(TOWN_BASE, 1.0, "gui.script:3267");
        assert_eq!(SEA_BASE, 0.5, "gui.script:3306");
        assert_eq!(WIND_VOL, 0.2, "doambientsound.inc:59");
        assert_eq!(ATMOSPHERE_VOL, 1.0, "doambientsound.inc:167");
        assert_eq!(FADE, 2.0, "doambientsound.inc:68");
    }

    /// Слушатель эмбиента поднят над землёй: он отодвинут от точки под
    /// центром экрана назад к камере на 0.1 по горизонтали и 0.3 по вертикали
    /// (`gui.script:3261-3263`).
    #[test]
    fn ambient_listener_sits_above_the_ground_point() {
        // Камера в 40 тайлах над землёй и в 40 южнее точки взгляда.
        let cam = (0.0, 40.0, -40.0);
        let ground = (0.0, 0.0, 0.0);
        let l = listener(cam, ground);
        assert!(l.1 > 0.0, "слушатель обязан быть ВЫШЕ земли");
        // dst = sqrt(40²+40²) ≈ 56.57, diry = -40/56.57 ≈ -0.707,
        // подъём = -dst*diry*0.3 = 40*0.3 = 12.
        assert!((l.1 - 12.0).abs() < 1e-3, "подъём = 0.3 от высоты камеры");
        // Сдвиг назад по Z — 0.1 от смещения камеры.
        assert!((l.2 + 4.0).abs() < 1e-3);
        assert_eq!(l.0, 0.0, "по X камера не смещена — не смещён и слушатель");
        // Вырожденный случай (камера в точке взгляда) не делит на ноль.
        assert_eq!(listener(ground, ground), ground);
    }

    /// `seafactor` набирается к 200 точкам воды в кадре (`gui.script:3328`).
    #[test]
    fn sea_factor_saturates_at_two_hundred_points() {
        assert_eq!(sea_factor(0), 0.0);
        assert!((sea_factor(100) - 0.5).abs() < 1e-6);
        assert_eq!(sea_factor(200), 1.0);
        assert_eq!(sea_factor(10_000), 1.0);
        assert_eq!(SEA_POINTS_FULL, 200.0, "gui.script:3328");
        assert_eq!(SEA_BORDER, 40.0, "gui.script:3309");
        assert_eq!(SEA_STEP, 4, "gui.script:3310");
    }

    /// Ограничитель скорости моря: вверх не быстрее 0.075 за такт, вниз вдвое
    /// быстрее, и всё это ещё раз домножено на 0.5 (`gui.script:3329-3333`).
    #[test]
    fn sea_volume_creeps_up_and_falls_twice_as_fast() {
        assert_eq!(DELTA_SPEED, 0.075, "gui.script:3331");
        // Вверх: delta зажат сверху 0.075, шаг = 0.075*0.5.
        let up = sea_volume_step(0.0, 1.0);
        assert!((up - 0.0375).abs() < 1e-6);
        // Вниз: delta зажат снизу -0.15, шаг = -0.15*0.5.
        let down = sea_volume_step(1.0, 0.0);
        assert!((down - (1.0 - 0.075)).abs() < 1e-6);
        assert!(
            (1.0 - down) > (up - 0.0),
            "падение обязано быть быстрее подъёма"
        );
        // Малая разница проходит целиком (умноженная на базу).
        let small = sea_volume_step(0.5, 0.52);
        assert!((small - (0.5 + 0.02 * 0.5)).abs() < 1e-6);
    }

    /// Фейд 2 с проходит полную шкалу и не проскакивает цель.
    #[test]
    fn fade_takes_two_seconds_over_the_whole_scale() {
        let mut v = 0.0;
        for _ in 0..20 {
            v = fade_step(v, 1.0, 0.1);
        }
        assert!((v - 1.0).abs() < 1e-6, "за 2 с фейд доходит до единицы");
        assert_eq!(fade_step(1.0, 1.0, 0.1), 1.0, "цель не проскакивается");
        let half = fade_step(0.0, 0.05, 1.0);
        assert!((half - 0.05).abs() < 1e-6, "близкая цель берётся сразу");
    }

    /// Мельницы и центры разбираются по `usage`, берётся МАКСИМУМ, недострой
    /// не звучит, и чужие здания слышны наравне со своими
    /// (`gui.script:3274-3299`).
    #[test]
    fn storehouses_take_the_loudest_built_one_whoever_owns_it() {
        // Слушатель на земле в начале координат.
        let l = (0.0, 0.0, 0.0);
        let (mill, town) = storehouse_volumes(
            l,
            [
                ((70.0, 0.0), USAGE_MILL),   // дальше 60 — тишина
                ((40.0, 0.0), USAGE_MILL),   // ровно половина шкалы
                ((10.0, 0.0), USAGE_CENTER), // ближе 20 — полная
                ((0.0, 0.0), 7),             // шахта: не наш usage
            ],
        );
        assert!((mill - 0.5).abs() < 1e-6, "берётся ближайшая мельница");
        assert_eq!(town, 1.0);
        // Ни одной подходящей постройки — обе петли молчат.
        assert_eq!(storehouse_volumes(l, [((1.0, 1.0), 4)]), (0.0, 0.0));
    }

    /// Выборка воды: точки за краем кадра дают ГРОМКОСТЬ, но не идут в
    /// `seafactor` (`gui.script:3320-3325`), а шаг обхода — 4 тайла.
    #[test]
    fn sea_scan_counts_only_the_frame_but_hears_the_border() {
        let l = (0.0, 0.0, 0.0);
        // Кадр — квадрат 8×8 вокруг начала координат; вода везде.
        let (points, vol) = sea_scan(l, (-4.0, -4.0, 4.0, 4.0), |_, _| true);
        assert_eq!(vol, 1.0, "вода под слушателем звучит в полную силу");
        // Внутри кадра лежат точки шага 4 строго между -4 и 4: это (0,0).
        assert_eq!(points, 1, "в кадре ровно одна точка выборки");
        // Воды нет вовсе — ни точек, ни громкости.
        assert_eq!(sea_scan(l, (-4.0, -4.0, 4.0, 4.0), |_, _| false), (0, 0.0));
        // Вода только за краем кадра: в `seafactor` не идёт, а громкость даёт.
        // Слушатель в 40 тайлах от неё — ровно половина шкалы.
        let near = (64.0, 0.0, 24.0);
        let (points, vol) = sea_scan(near, (100.0, 100.0, 108.0, 108.0), |x, z| {
            (x - 64.0).abs() < 0.5 && (z - 64.0).abs() < 0.5
        });
        assert_eq!(points, 0, "точка вне кадра не наполняет seafactor");
        assert!((vol - 0.5).abs() < 1e-6, "но громкость по дальности даёт");
    }
}
