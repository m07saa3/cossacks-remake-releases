//! Туман войны — целиком на клиенте.
//!
//! Решение владельца 2026-08-07 (`coverage/improvements.ron`, запись
//! `fog-of-war-client-side`): ядро видимость не ведёт, в state-hash она не
//! входит. Основание — в Cossacks 3 туман на симуляцию не влияет вовсе:
//! проверка видимости при выборе цели там выключена намертво
//! (`unit.script:5519`: `var bvisible : Boolean = True; // CheckVisibility
//! function in C1`), а единственное место, где туман режет ДЕЙСТВИЕ, — выбор
//! объекта под курсором (`control.script:270-272`). Спека —
//! `docs/spec/perception.md` §8, разбор — `docs/design/client-fow.md`.
//!
//! Здесь чистая часть: радиус обзора класса, решётка видимости, правило
//! «включён ли туман» и предикаты для выбора цели. Bevy-слой (пелена,
//! скрытие объектов, текстура) — `crates/client/src/fow.rs`.

use std::collections::BTreeMap;
use std::collections::HashMap;

/// `cBaseVal` (`unit.script:11570`) — обзор объекта без бонуса, тайлов.
pub const VISION_BASE_TILES: i64 = 20;
/// `cModVal` (`unit.script:11571`) — прибавка за единицу `objprop.vision`.
pub const VISION_STEP_TILES: i64 = 4;
/// Максимум `vision` в игре — 8 (барабанщик XVIII, фрегат, линкор,
/// знаменосец; `unit.script:1135, 1974, 2007, 2069`), то есть 52 тайла.
pub const VISION_MAX_STEPS: i64 = 8;

/// Сторона клетки решётки видимости, тайлов.
///
/// Числа оригинала здесь нет: разрешение карты видимости живёт внутри
/// `cossacks.exe` и из данных игры не выводится (спека §11 п.1). Клетка в
/// тайл — это ИГРОВОЙ ответ `GetFOWLOSData(x, z) > 0`: по нему прячутся
/// объекты и режется выбор цели. Цена: круг обзора 24 тайла — 1810 клеток,
/// но штампуются они строками через `fill` (48 memset на источник), а сами
/// источники схлопываются по клетке (см. [`Fow::recompute`]).
///
/// Картинка пелены от этой решётки ОТДЕЛЕНА: у неё своя маска вчетверо
/// мельче ([`FogMask`], [`FOG_SUBDIV`]) — иначе край тумана был бы лестницей
/// в тайл, а у оригинала он гладкая дуга (баг владельца №13, 2026-08-28).
pub const CELL_TILES: f32 = 1.0;

/// Как часто пересчитывается решётка, секунд. Периодичность нативного
/// пересчёта в оригинале неизвестна (спека §11 п.3); 0.1 с = наши два тика,
/// то есть быстрее, чем юнит успевает пройти клетку решётки (2 тайла при
/// 1.2 тайла/с — 1.7 с).
pub const RECOMPUTE_SECS: f32 = 0.1;

const UNKNOWN: u8 = 0;
const VISIBLE: u8 = 1;

/// **Два** состояния клетки — туман бинарный, как в игре.
///
/// Решение владельца 2026-08-14 (ТЗ `docs/port/tz-2026-08-14.md` §1): «туман
/// бинарный, как в игре». Основание — спека `docs/spec/fog-of-war.md` §5:
/// скрипты знают ровно одну проверку `GetFOWLOSData(x, z) > 0`
/// (`control.script:270`, `gui.script:3479`, `doprogress.inc:422`), в API
/// пелены ровно один цвет (`SetFOWColor`), а на 20 кадрах четырёх сессий
/// оригинала (`asset-cache/fowref/`) нет ни одного «серого разведанного»
/// плато: земля либо `0,0,0`, либо полной яркости, и граница пятна с точностью
/// до пикселя равна объединению кругов вокруг ТЕКУЩИХ позиций источников
/// (§5.2, §5.3).
///
/// Прежняя третья степень (`Explored` + `EXPLORED_ALPHA` + `MEMORY_TINT`)
/// снята целиком в пакете П5.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vis {
    /// Не разведано — сплошная чернота (`0,0,0`, §5.1).
    Unknown,
    /// Видно сейчас.
    Visible,
}

impl From<u8> for Vis {
    fn from(cell: u8) -> Vis {
        match cell {
            UNKNOWN => Vis::Unknown,
            _ => Vis::Visible,
        }
    }
}

/// Источник обзора: точка и радиус в ТАЙЛАХ (`_unit_GetVision`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Source {
    pub x: f32,
    pub y: f32,
    pub dov: i32,
}

/// `floor(20 + 4·objprop.vision)` (`unit.script:11598`). `vision` по
/// умолчанию 0 (`gObjProp` обнуляется перед `_unit_InitBase`,
/// `player.script:160, 194`), то есть обзор 20 тайлов.
pub fn dov_tiles(vision: i64) -> i32 {
    (VISION_BASE_TILES + VISION_STEP_TILES * vision.clamp(0, VISION_MAX_STEPS)) as i32
}

/// Обзор по sid класса: `extra["vision"]` спека юнита или здания
/// (`SetObjBaseSearchBuildVisionScore`, `unit.script:571-582`).
///
/// Ядро `vision` не несёт (оно ему не нужно — туман на симуляцию не влияет),
/// поэтому таблица строится на клиенте из тех же `extracted/*.ron`, которыми
/// хост поднимает классы. Файлов нет — обзор у всех 20 тайлов, ровно как
/// значение по умолчанию оригинала.
#[derive(Debug, Default, Clone)]
pub struct VisionTable {
    units: HashMap<String, i64>,
    buildings: HashMap<String, i64>,
}

impl VisionTable {
    pub fn new() -> Self {
        VisionTable::default()
    }

    /// Числа из справочника юнитов (`extracted/units.ron`).
    pub fn add_units(&mut self, db: &sim::classgen::SpecDb) {
        for (sid, spec) in &db.units {
            if let Some(v) = spec.extra.get("vision") {
                self.units.insert(sid.clone(), *v);
            }
        }
    }

    /// Числа из справочника зданий (`extracted/buildings.ron`). Ключ там —
    /// пара (`cid`, `sid`), и у одного sid записей столько, сколько наций его
    /// строят; `vision` у них совпадает — берём первую по возрастанию `cid`.
    pub fn add_buildings(&mut self, db: &sim::classgen::BuildingDb) {
        for ((_, sid), spec) in &db.buildings {
            if let Some(v) = spec.extra.get("vision") {
                self.buildings.entry(sid.clone()).or_insert(*v);
            }
        }
    }

    pub fn unit_dov(&self, sid: &str) -> i32 {
        dov_tiles(self.units.get(sid).copied().unwrap_or(0))
    }

    pub fn building_dov(&self, sid: &str) -> i32 {
        dov_tiles(self.buildings.get(sid).copied().unwrap_or(0))
    }

    /// Сколько классов вообще нашлось (для строки лога).
    pub fn len(&self) -> usize {
        self.units.len() + self.buildings.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Решётка видимости наблюдателя.
///
/// Хранится ОДНА — глазами нашей команды, как `AddFOWPlayers` оригинала
/// задаёт один набор глаз на всю машину (`player.script:460-474`). Истории в
/// ней нет: каждый пересчёт строит маску заново по текущим источникам
/// (бинарная модель, [`Vis`]).
#[derive(Debug, Default)]
pub struct Fow {
    enabled: bool,
    w: i32,
    h: i32,
    /// 0 — не разведано (чёрное), 1 — видно.
    state: Vec<u8>,
    /// Полуширины строк круга по радиусу в клетках (кэш шаблонов).
    templates: BTreeMap<i32, Vec<i32>>,
    /// Источники этого пересчёта, схлопнутые по клетке и радиусу.
    keys: Vec<(i32, i32, i32)>,
}

/// Размер решётки в клетках для карты `map_w × map_h` тайлов — считается без
/// самой решётки (Bevy-слой спрашивает это каждый кадр, чтобы поймать смену
/// карты, и аллокация на такой вопрос была бы расточительством).
pub fn grid_size(map_w: f32, map_h: f32) -> (i32, i32) {
    (
        (map_w / CELL_TILES).ceil().max(1.0) as i32,
        (map_h / CELL_TILES).ceil().max(1.0) as i32,
    )
}

impl Fow {
    /// Пустая решётка на карту `map_w × map_h` тайлов (всё не разведано).
    pub fn new(map_w: f32, map_h: f32) -> Self {
        let (w, h) = grid_size(map_w, map_h);
        Fow {
            enabled: true,
            w,
            h,
            state: vec![UNKNOWN; (w * h) as usize],
            templates: BTreeMap::new(),
            keys: Vec::new(),
        }
    }

    /// Размер решётки в клетках.
    pub fn size(&self) -> (i32, i32) {
        (self.w, self.h)
    }

    /// Размер решётки в тайлах (плоскость пелены строится по нему, а не по
    /// размеру карты: иначе текстура съедет на полклетки).
    pub fn extent_tiles(&self) -> (f32, f32) {
        (self.w as f32 * CELL_TILES, self.h as f32 * CELL_TILES)
    }

    /// Сырое состояние клеток (row-major) — для текстуры пелены.
    pub fn cells(&self) -> &[u8] {
        &self.state
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Выключенный туман (`SetFOWEnable(False)`) отвечает «видно» на любой
    /// вопрос и решётку не трогает: включат обратно — маска соберётся заново
    /// на ближайшем пересчёте.
    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
    }

    /// Индексы клетки точки; `None` — точка вне решётки.
    fn index_of(&self, x: f32, y: f32) -> Option<usize> {
        let cx = (x / CELL_TILES).floor() as i32;
        let cy = (y / CELL_TILES).floor() as i32;
        (cx >= 0 && cy >= 0 && cx < self.w && cy < self.h).then(|| (cy * self.w + cx) as usize)
    }

    /// Состояние точки мира. Туман выключен либо точка вне карты — `Visible`:
    /// «нечего скрывать» безопаснее, чем случайно запретить клик у края.
    pub fn at(&self, x: f32, y: f32) -> Vis {
        if !self.enabled {
            return Vis::Visible;
        }
        match self.index_of(x, y) {
            Some(i) => Vis::from(self.state[i]),
            None => Vis::Visible,
        }
    }

    /// `GetFOWLOSData(x, z) > 0` — та самая проверка трёх мест интерфейса
    /// оригинала (`control.script:270`, `gui.script:3479`,
    /// `doprogress.inc:422`).
    pub fn is_visible(&self, x: f32, y: f32) -> bool {
        self.at(x, y) == Vis::Visible
    }

    /// Точка ГЛУБОКО в темноте: она сама и кольцо проб на `margin` тайлов
    /// вокруг неё не разведаны.
    ///
    /// Это порог, ниже которого сущность окружения можно вовсе не рисовать:
    /// туман у нас лежит на самом объекте (`render/fog_veil.wgsl`), и у края
    /// он гасит его плавно — но объект, вокруг которого сплошная чернота во
    /// всю его досягаемость, гарантированно чёрен целиком, а значит его
    /// снятие незаметно и экономит кадр.
    ///
    /// `margin` задаёт зовущий: у каждого объекта своя досягаемость — крона
    /// отходит от ствола, а ТЕНЬ уходит ещё на полторы высоты
    /// (`client::envnodes::hide_margin`). Общий потолок — [`HIDE_MARGIN_TILES`].
    ///
    /// Восемь проб по кольцу отступа плюс центр, а не квадрат клеток:
    /// освещённая область — объединение кругов радиусом от 20 тайлов
    /// (`docs/spec/fog-of-war.md` §5.2), а круг такого радиуса не пролезает
    /// между соседними пробами кольца — хорда 0.765·`margin` оставляет ему
    /// линзу глубиной `хорда² / 8R`, то есть треть тайла.
    pub fn deep_dark(&self, x: f32, y: f32, margin: f32) -> bool {
        if !self.enabled {
            return false;
        }
        let m = margin.max(0.0);
        let d = m * std::f32::consts::FRAC_1_SQRT_2;
        [
            (0.0, 0.0),
            (-m, 0.0),
            (m, 0.0),
            (0.0, -m),
            (0.0, m),
            (-d, -d),
            (d, -d),
            (-d, d),
            (d, d),
        ]
        .into_iter()
        .all(|(dx, dy)| self.at(x + dx, y + dy) == Vis::Unknown)
    }

    /// Полный пересчёт: маска гаснет ЦЕЛИКОМ, затем каждый источник зажигает
    /// свой круг — памяти о прошлом кадре нет (бинарная модель, [`Vis`]).
    /// Источники схлопываются по (клетка, радиус) — толпа в одной клетке
    /// штампует круг один раз.
    ///
    /// Порядок обхода на результат не влияет (штамп — идемпотентное «или»),
    /// но схлопывание идёт по отсортированному списку: одинаковый кадр при
    /// одинаковом состоянии мира.
    pub fn recompute(&mut self, sources: impl IntoIterator<Item = Source>) {
        self.state.fill(UNKNOWN);
        self.keys.clear();
        for s in sources {
            if s.dov <= 0 {
                continue;
            }
            let cx = (s.x / CELL_TILES).floor() as i32;
            let cy = (s.y / CELL_TILES).floor() as i32;
            let r = (s.dov as f32 / CELL_TILES).round() as i32;
            if r > 0 {
                self.keys.push((cx, cy, r));
            }
        }
        self.keys.sort_unstable_by_key(|&(x, y, r)| (y, r, x));
        self.keys.dedup();

        for i in 0..self.keys.len() {
            let r = self.keys[i].2;
            self.templates.entry(r).or_insert_with(|| circle_rows(r));
        }
        let (state, templates, keys, w, h) =
            (&mut self.state, &self.templates, &self.keys, self.w, self.h);
        stamp_rows(state, templates, keys, w, h, VISIBLE);
    }
}

/// Круги с одним радиусом и одной координатой Y объединяем построчно.
/// Пока интервалы соседей смыкаются, достаточно одного fill.
/// У полюсов круга разрывы оставляем и штампуем обычным способом.
fn stamp_rows(
    data: &mut [u8],
    templates: &BTreeMap<i32, Vec<i32>>,
    mut keys: &[(i32, i32, i32)],
    w: i32,
    h: i32,
    value: u8,
) {
    while let Some(&(first_x, cy, r)) = keys.first() {
        let mut last_x = first_x;
        let mut widest_gap = 1;
        let mut count = 1;
        for &(x, y, radius) in &keys[1..] {
            if y != cy || radius != r || x > last_x.saturating_add(r) {
                break;
            }
            widest_gap = widest_gap.max(x - last_x);
            last_x = x;
            count += 1;
        }
        let rows = &templates[&r];
        for y in cy.saturating_sub(r).max(0)..=cy.saturating_add(r).min(h - 1) {
            let half = rows[(y - cy).unsigned_abs() as usize];
            let base = (y * w) as usize;
            let line = &mut data[base..base + w as usize];
            let mut fill = |left: i32, right: i32| {
                let lo = left.saturating_sub(half).max(0);
                let hi = right.saturating_add(half).min(w - 1);
                if lo <= hi {
                    line[lo as usize..=hi as usize].fill(value);
                }
            };
            if 2 * half + 1 >= widest_gap {
                fill(first_x, last_x);
            } else {
                for &(x, _, _) in &keys[..count] {
                    fill(x, x);
                }
            }
        }
        keys = &keys[count..];
    }
}

/// Полуширины строк круга радиуса `r` клеток: `rows[dy] = floor(sqrt(r²−dy²))`.
fn circle_rows(r: i32) -> Vec<i32> {
    (0..=r)
        .map(|dy| (((r * r - dy * dy) as f32).sqrt().floor()) as i32)
        .collect()
}

/// Слоты, чьими глазами смотрит наблюдатель (`_player_UpdateFOW`,
/// `player.script:463-474`): свой плюс все с тем же `team`.
///
/// `team = 0` означает «расстановка ещё не проходила»
/// (`player.script:117`, `PlayerState::team`) — в этом случае союзников нет,
/// иначе на сценарной карте без дипломатии все игроки смотрели бы одним
/// глазом и туман исчез бы вовсе.
pub fn eyes_of(teams: &[u8], side: u8) -> Vec<u8> {
    let mut out = vec![side];
    let Some(&team) = teams.get(side as usize) else {
        return out;
    };
    if team == 0 {
        return out;
    }
    for (i, t) in teams.iter().enumerate() {
        if i as u8 != side && *t == team {
            out.push(i as u8);
        }
    }
    out
}

/// Включён ли туман для наблюдателя (`_player_UpdateFOW`,
/// `player.script:455-459`):
///
/// ```text
/// bFOW := True
/// если bballoon, или опция карты «с шаром», или victorystate <> none,
/// или (not gbool_editor_fogofwar) — bFOW := False
/// ```
///
/// `editor_fow` — наш эквивалент `gbool_editor_fogofwar` (`Ctrl+F`
/// оригинала, `onshortcut.inc:1186-1197`): в редакторе и у наблюдателя без
/// слота тумана нет.
pub fn fog_enabled(
    side: Option<u8>,
    teams: &[u8],
    balloon: &[bool],
    match_over: bool,
    map_balloon: bool,
    editor_fow: bool,
) -> bool {
    let Some(side) = side else {
        return false; // наблюдатель смотрит без тумана
    };
    if !editor_fow || map_balloon || match_over {
        return false;
    }
    // «Шар», взятый союзником, снимает туман и наблюдателю
    // (`player.script:1917-1922`).
    !eyes_of(teams, side)
        .into_iter()
        .any(|p| balloon.get(p as usize).copied().unwrap_or(false))
}

// ---------------------------------------------------------------------------
// Пелена: маска альфы под текстуру
// ---------------------------------------------------------------------------

/// Текселей маски пелены на тайл — во столько раз текстура мельче решётки
/// видимости.
///
/// Решётка отвечает на игровой вопрос `GetFOWLOSData(x, z) > 0` и остаётся
/// в тайл ([`CELL_TILES`]), а вот КРАЙ у оригинала мельче тайла: на кадре
/// владельца (`Pictures/bugs/6.png`, скат по нормали к границе — 36 px при
/// ~48 px на тайл) переход занимает 0.75 тайла и идёт гладкой дугой, без
/// квадратных ступенек. Ступенька в тайл никакой фильтрацией не лечится,
/// поэтому круги обзора штампуются в маску в четверть тайла.
pub const FOG_SUBDIV: i32 = 4;

/// Потолок стороны текстуры пелены в текселях. Карта 320×320 тайлов при
/// [`FOG_SUBDIV`] = 4 дала бы 1280², и размытие такой маски встало бы в
/// заметный горб каждые [`RECOMPUTE_SECS`]; выше потолка дробление
/// уменьшается вдвое.
pub const FOG_TEX_MAX: i32 = 1024;

/// Полуширина PCF-окна в текселях маски.
///
/// Ядро скопировано у движка: `SetFOWSmooth(pcfsmooth, pcffactor, aasmooth,
/// aafactor)` (таблица импортов `cossacks.exe`) сглаживает туман тем же
/// приёмом, что и тени, а тени в игре — девять отсчётов 3×3 со смещением
/// `of` и среднее (`data/shaders/obj/hf.pvl.smx9.frag:22-36`; там же
/// закомментировано `of = 1/(shadowSize*0.25)`, то есть смещение задаётся в
/// текселях карты). Само значение `pcffactor` живёт внутри `cossacks.exe` и
/// в данных игры не встречается (спека §11 п.1) — взято по ЗАМЕРУ ската
/// оригинала: 2 текселя = полтайла на сторону, скат ≈ 1 тайл вместе с
/// билинейной фильтрацией.
///
/// Отличие от шейдера одно: движок берёт девять отсчётов с пропусками, мы
/// усредняем всё окно `(2R+1)²` бегущей суммой — то же среднее, но без дыр
/// между отсчётами и без зависимости цены от радиуса.
pub const FOG_PCF_RADIUS: i32 = 2;

/// Постоянная времени перетекания альфы, секунд (`SetFOWLerpFactor`).
///
/// Оригинал двигает край тумана не скачком: у движка есть и сам вызов, и
/// типы `TFOWLerpInfo`/`TFOWLerpData` (строки RTTI `cossacks.exe`), но
/// числа в данных игры нет. Взято от нашего же шага пересчёта: цель
/// обновляется раз в [`RECOMPUTE_SECS`], постоянная 0.12 с растягивает
/// каждый такой шаг примерно на треть секунды — край едет, а не прыгает.
pub const FOG_LERP_SECS: f32 = 0.12;

/// ПОТОЛОК отступа от края тумана, на котором объект окружения уже заведомо
/// чёрен и его можно не рисовать ([`Fow::deep_dark`]).
///
/// Скат маски — около полутайла (PCF [`FOG_PCF_RADIUS`] плюс билинейность,
/// замер оригинала — `docs/spec/fog-of-war.md` §5.1), крона крупного дерева
/// отходит от ствола ещё на полтора, а ТЕНЬ дерева уходит на полторы его
/// высоты: у самой рослой модели окружения (`pinedry`, замер AABB — высота
/// 4.14 тайла, вылет 0.78) это 0.78 + 4.14·1.4966 = 6.98 тайла, со скатом
/// маски 7.48, а с разбросом размера (до 1.15) — 8.59. Девять — сумма с
/// запасом; сколько нужно ИМЕННО ЭТОМУ объекту, считает
/// `client::envnodes::hide_margin` по его же мешу (тест
/// `every_env_model_fits_under_the_hide_ceiling` держит потолок сверху).
///
/// По этому потолку идёт РОЖДЕНИЕ сущности: она заводится заранее, задолго до
/// того, как её станет видно, и бюджет спавна успевает её выставить. Раньше
/// рождение и показ шли по одному порогу в три тайла, и объект, не успевший
/// родиться в свой кадр, появлялся рывком уже на свету.
pub const HIDE_MARGIN_TILES: f32 = 9.0;

/// Потолок числа кругов, штампуемых в маску за пересчёт.
///
/// Круг обзора в текселях вчетверо шире клеточного, и штамп его стоит вчетверо
/// дороже. Пока источников немного, это ничто; на толпе в тысячи юнитов
/// схлопывание грубеет до тайла — картинка теряет четверть тайла точности там,
/// где край всё равно нарисован сотней перекрывающихся кругов.
pub const FOG_SOURCE_BUDGET: usize = 1500;

/// Дробление маски для решётки `gw × gh` клеток: [`FOG_SUBDIV`], пока
/// сторона текстуры влезает в [`FOG_TEX_MAX`].
pub fn fog_subdiv(gw: i32, gh: i32) -> i32 {
    let mut s = FOG_SUBDIV;
    while s > 1 && (gw.max(gh) * s) > FOG_TEX_MAX {
        s /= 2;
    }
    s.max(1)
}

/// Что успело измениться в маске за шаг.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FogStep {
    /// Ничего: альфа уже дошла до цели.
    Idle,
    /// Изменившиеся тексели отданы коллбэком [`FogMask::advance`].
    Moved,
}

/// Альфа полной черноты (альфа-канал пелены, `SetFOWColor`).
const FOG_OPAQUE: u8 = 255;

/// Маска альфы пелены: цель (куда край едет) и показанное (что на экране).
///
/// Пространственная часть — PCF-размытие штампа кругов ([`FOG_PCF_RADIUS`]),
/// временная — экспоненциальное перетекание показанного к цели
/// ([`FOG_LERP_SECS`]). Обе взяты с движка: `SetFOWSmooth` и
/// `SetFOWLerpFactor`.
#[derive(Debug, Default)]
pub struct FogMask {
    w: i32,
    h: i32,
    subdiv: i32,
    /// Куда альфа едет: 0 — видно, 255 — чернота.
    target: Vec<u8>,
    /// Что показано сейчас.
    shown: Vec<u8>,
    /// Буфер под горизонтальный проход размытия.
    scratch: Vec<u8>,
    /// Столбцовые суммы вертикального прохода.
    acc: Vec<u32>,
    /// Тексели, где `shown != target`.
    active: Vec<u32>,
    /// Первая сборка после создания — показать сразу, без перетекания.
    snap: bool,
    /// Источники этого штампа, схлопнутые по текселю и радиусу.
    keys: Vec<(i32, i32, i32)>,
    templates: BTreeMap<i32, Vec<i32>>,
}

impl FogMask {
    /// Маска под решётку `gw × gh` клеток. Начальное состояние — сплошная
    /// чернота и у цели, и у показанного: текстура пелены создаётся такой
    /// же, и первый кадр не мигает.
    pub fn new(gw: i32, gh: i32) -> Self {
        let subdiv = fog_subdiv(gw.max(1), gh.max(1));
        let (w, h) = (gw.max(1) * subdiv, gh.max(1) * subdiv);
        let n = (w * h) as usize;
        FogMask {
            w,
            h,
            subdiv,
            target: vec![FOG_OPAQUE; n],
            shown: vec![FOG_OPAQUE; n],
            scratch: vec![FOG_OPAQUE; n],
            acc: vec![0; w as usize],
            active: Vec::new(),
            snap: true,
            keys: Vec::new(),
            templates: BTreeMap::new(),
        }
    }

    /// Размер маски в текселях.
    pub fn size(&self) -> (i32, i32) {
        (self.w, self.h)
    }

    /// Текселей на тайл.
    pub fn subdiv(&self) -> i32 {
        self.subdiv
    }

    /// Показанная альфа (row-major) — ровно то, что лежит в текстуре.
    pub fn shown(&self) -> &[u8] {
        &self.shown
    }

    /// Альфа доехала до цели — трогать текстуру в этом кадре незачем.
    pub fn settled(&self) -> bool {
        self.active.is_empty()
    }

    /// Цель — альфа после штампа и PCF, до перетекания.
    pub fn target(&self) -> &[u8] {
        &self.target
    }

    /// Новая цель по источникам обзора. Круги штампуются в текселях (край
    /// едет на четверть тайла, а не на тайл), затем маска сглаживается
    /// PCF-окном движка.
    pub fn rebuild(&mut self, sources: &[Source]) {
        let s = self.subdiv as f32 / CELL_TILES;
        self.target.fill(FOG_OPAQUE);
        // Схлопывание источников: обычно по текселю (край едет по четверти
        // тайла), но если кругов вышло больше бюджета — шаг удваивается,
        // пока их не станет по силам. Дно — тайл, ровно как у решётки: толпа
        // в 5000 юнитов не должна стоить дороже, чем стоила до дробления.
        let mut q = 1i32;
        loop {
            self.keys.clear();
            for src in sources {
                if src.dov <= 0 {
                    continue;
                }
                let cx = (src.x * s).floor() as i32;
                let cy = (src.y * s).floor() as i32;
                let r = (src.dov as f32 * s).round() as i32;
                if r > 0 {
                    self.keys
                        .push((cx.div_euclid(q) * q, cy.div_euclid(q) * q, r));
                }
            }
            self.keys.sort_unstable_by_key(|&(x, y, r)| (y, r, x));
            self.keys.dedup();
            if self.keys.len() <= FOG_SOURCE_BUDGET || q >= self.subdiv {
                break;
            }
            q *= 2;
        }
        for &(_, _, r) in &self.keys {
            self.templates.entry(r).or_insert_with(|| circle_rows(r));
        }
        let (target, templates, keys, w, h) = (
            &mut self.target,
            &self.templates,
            &self.keys,
            self.w,
            self.h,
        );
        stamp_rows(target, templates, keys, w, h, 0);
        self.blur();
        self.mark_active();
    }

    /// PCF: среднее по окну `(2R+1)²` с зажимом по краю, двумя проходами
    /// через бегущую сумму.
    fn blur(&mut self) {
        let r = FOG_PCF_RADIUS.min(self.w - 1).min(self.h - 1);
        if r <= 0 {
            return;
        }
        // На обычных картах делитель постоянный. Оставляем компилятору
        // возможность заменить деление на каждом текселе умножением.
        if r == FOG_PCF_RADIUS {
            self.blur_radius(FOG_PCF_RADIUS as usize);
        } else {
            self.blur_radius(r as usize);
        }
    }

    #[inline(always)]
    fn blur_radius(&mut self, r: usize) {
        let (w, h) = (self.w as usize, self.h as usize);
        let win = (2 * r + 1) as u32;

        // Горизонтальный проход: target -> scratch.
        for y in 0..h {
            let row = y * w;
            let mut sum: u32 = self.target[row] as u32 * r as u32; // зажим слева
            for k in 0..=r {
                sum += self.target[row + k.min(w - 1)] as u32;
            }
            for x in 0..w {
                self.scratch[row + x] = (sum / win) as u8;
                let out = row + x.saturating_sub(r);
                let inn = row + (x + r + 1).min(w - 1);
                sum = sum - self.target[out] as u32 + self.target[inn] as u32;
            }
        }

        // Вертикальный проход: scratch -> target, суммы по столбцам.
        for x in 0..w {
            let mut sum: u32 = self.scratch[x] as u32 * r as u32; // зажим сверху
            for k in 0..=r {
                sum += self.scratch[k.min(h - 1) * w + x] as u32;
            }
            self.acc[x] = sum;
        }
        for y in 0..h {
            let row = y * w;
            for x in 0..w {
                self.target[row + x] = (self.acc[x] / win) as u8;
            }
            let out = y.saturating_sub(r) * w;
            let inn = (y + r + 1).min(h - 1) * w;
            for x in 0..w {
                self.acc[x] =
                    self.acc[x] - self.scratch[out + x] as u32 + self.scratch[inn + x] as u32;
            }
        }
    }

    /// Список текселей, которым ещё ехать.
    fn mark_active(&mut self) {
        self.active.clear();
        // Внутри однородных областей сравниваем сразу 64 байта.
        for (block, (target, shown)) in self
            .target
            .chunks(64)
            .zip(self.shown.chunks(64))
            .enumerate()
        {
            if target == shown {
                continue;
            }
            for (i, (&t, &s)) in target.iter().zip(shown).enumerate() {
                if t != s {
                    self.active.push((block * 64 + i) as u32);
                }
            }
        }
    }

    /// Доля пути к цели за `dt` секунд — то же экспоненциальное
    /// перетекание, что стоит за `SetFOWLerpFactor`.
    pub fn lerp_k(dt: f32) -> f32 {
        if dt <= 0.0 {
            return 0.0;
        }
        1.0 - (-dt / FOG_LERP_SECS).exp()
    }

    /// Шаг перетекания. `write(index, alpha)` зовётся для каждого текселя,
    /// чья альфа изменилась, — Bevy-слой правит по нему только эти байты
    /// текстуры, а не всю её целиком.
    pub fn advance(&mut self, dt: f32, mut write: impl FnMut(usize, u8)) -> FogStep {
        if self.active.is_empty() {
            return FogStep::Idle;
        }
        let k = if self.snap {
            self.snap = false;
            1.0
        } else {
            Self::lerp_k(dt)
        };
        if k <= 0.0 {
            return FogStep::Idle;
        }
        let (target, shown) = (&self.target, &mut self.shown);
        self.active.retain(|&i| {
            let i = i as usize;
            let d = target[i] as i32 - shown[i] as i32;
            if d == 0 {
                return false;
            }
            // Шаг не меньше единицы младшего разряда: иначе хвост в
            // один-два уровня альфы не сходится никогда.
            let mut step = (d as f32 * k).round() as i32;
            if step == 0 {
                step = d.signum();
            } else if step.abs() > d.abs() {
                step = d;
            }
            let v = (shown[i] as i32 + step).clamp(0, 255) as u8;
            shown[i] = v;
            write(i, v);
            v != target[i]
        });
        FogStep::Moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// §8.2 спеки: обзор = 20 + 4·vision, 20…52 тайла.
    #[test]
    fn dov_matches_original_table() {
        assert_eq!(dov_tiles(0), 20, "здание/юнит без бонуса");
        assert_eq!(dov_tiles(1), 24, "крестьянин, пикинёр, пушка");
        assert_eq!(dov_tiles(2), 28, "мушкетёр, лучник, офицер");
        assert_eq!(dov_tiles(3), 32, "башня, лёгкая кавалерия");
        assert_eq!(dov_tiles(4), 36, "шассёр, татарин");
        assert_eq!(dov_tiles(8), 52, "барабанщик XVIII, фрегат, линкор");
        assert_eq!(dov_tiles(-1), 20, "мусор в спеке не уводит ниже базы");
        assert_eq!(dov_tiles(99), 52, "и не поднимает выше максимума игры");
    }

    #[test]
    fn vision_table_reads_specs_and_defaults_to_twenty() {
        let mut db = sim::classgen::SpecDb::default();
        let mut musket = sim::classgen::UnitSpec {
            sid: "musketeer".into(),
            ..Default::default()
        };
        musket.extra.insert("vision".into(), 2);
        db.units.insert("musketeer".into(), musket);
        let mut t = VisionTable::new();
        t.add_units(&db);
        assert_eq!(t.unit_dov("musketeer"), 28);
        assert_eq!(t.unit_dov("нет такого"), 20, "по умолчанию vision = 0");
        assert_eq!(t.building_dov("eurmil"), 20);
    }

    fn stamp(fow: &mut Fow, x: f32, y: f32, dov: i32) {
        fow.recompute([Source { x, y, dov }]);
    }

    /// Круг обзора: центр видно, край радиуса видно, за радиусом — нет.
    #[test]
    fn circle_lights_up_to_radius() {
        let mut fow = Fow::new(200.0, 200.0);
        stamp(&mut fow, 100.0, 100.0, 20);
        assert_eq!(fow.at(100.0, 100.0), Vis::Visible);
        assert_eq!(fow.at(100.0, 81.0), Vis::Visible, "19 тайлов — внутри");
        assert_eq!(fow.at(100.0, 124.0), Vis::Unknown, "24 тайла — снаружи");
        assert_eq!(fow.at(100.0, 130.0), Vis::Unknown);
        // Диагональ: 20 тайлов по обеим осям — это 28.3, снаружи круга.
        assert_eq!(fow.at(120.0, 120.0), Vis::Unknown);
    }

    /// Туман БИНАРНЫЙ: источник ушёл — клетка снова чёрная, памяти нет
    /// (`fog-of-war.md` §5.3, решение владельца 2026-08-14).
    #[test]
    fn explored_goes_black_when_source_leaves() {
        let mut fow = Fow::new(200.0, 200.0);
        stamp(&mut fow, 50.0, 50.0, 20);
        assert_eq!(fow.at(50.0, 50.0), Vis::Visible);
        stamp(&mut fow, 150.0, 150.0, 20);
        assert_eq!(fow.at(50.0, 50.0), Vis::Unknown, "третьего состояния нет");
        assert_eq!(fow.at(150.0, 150.0), Vis::Visible);
        assert!(!fow.is_visible(50.0, 50.0));
        // Пустой список источников гасит карту целиком.
        fow.recompute([]);
        assert_eq!(fow.at(150.0, 150.0), Vis::Unknown);
    }

    /// В решётке живут ровно ДВА значения — текстура пелены (`fow.rs`)
    /// раскрашивает её в два тона, и третьего взяться неоткуда.
    #[test]
    fn grid_holds_only_two_values() {
        let mut fow = Fow::new(64.0, 64.0);
        stamp(&mut fow, 32.0, 32.0, 20);
        let states: std::collections::BTreeSet<u8> = fow.cells().iter().copied().collect();
        assert_eq!(states, [UNKNOWN, VISIBLE].into_iter().collect());
        stamp(&mut fow, 10.0, 10.0, 24);
        assert!(fow.cells().iter().all(|c| *c == UNKNOWN || *c == VISIBLE));
    }

    /// Выключенный туман отвечает «видно» на всё и решётку не стирает.
    #[test]
    fn disabled_fog_shows_everything() {
        let mut fow = Fow::new(64.0, 64.0);
        stamp(&mut fow, 10.0, 10.0, 20);
        fow.set_enabled(false);
        assert_eq!(fow.at(60.0, 60.0), Vis::Visible);
        fow.set_enabled(true);
        assert_eq!(fow.at(60.0, 60.0), Vis::Unknown, "маска на месте");
    }

    /// Порог снятия объекта со сцены ([`Fow::deep_dark`]): у КРОМКИ обзора
    /// объект остаётся (его гасит пелена материала, `fog-of-war.md` §6.2),
    /// глубоко в темноте — снимается, а с выключенным туманом не снимается
    /// никогда.
    #[test]
    fn deep_dark_keeps_the_edge_and_drops_the_depth() {
        // Отступ мелкого объекта: собственный вылет без тени.
        const M: f32 = 3.0;
        let mut fow = Fow::new(200.0, 200.0);
        stamp(&mut fow, 100.0, 100.0, 20);
        // Внутри круга — не темно и подавно.
        assert!(!fow.deep_dark(100.0, 100.0, M));
        assert!(!fow.deep_dark(100.0, 115.0, M));
        // Ровно за кромкой (21 тайл при обзоре 20): клетка уже Unknown, но
        // объект тут ГАСИТСЯ пеленой, а не пропадает.
        assert_eq!(fow.at(100.0, 121.0), Vis::Unknown);
        assert!(
            !fow.deep_dark(100.0, 121.0, M),
            "у края обзора объект остаётся на сцене"
        );
        // Ещё в паре тайлов от кромки проба к центру всё ещё видит свет.
        assert!(!fow.deep_dark(100.0, 122.5, M));
        // Глубже отступа HIDE_MARGIN_TILES темнота сплошная — снимаем.
        assert!(fow.deep_dark(100.0, 124.0, M));
        assert!(fow.deep_dark(20.0, 20.0, M));
        // Выключенный туман не снимает ничего.
        fow.set_enabled(false);
        assert!(!fow.deep_dark(20.0, 20.0, M));
    }

    /// Отступ считается по ВСЕМУ кольцу проб: свет сбоку держит объект на
    /// сцене так же, как свет спереди.
    #[test]
    fn deep_dark_probes_all_four_sides() {
        const M: f32 = 3.0;
        let mut fow = Fow::new(200.0, 200.0);
        stamp(&mut fow, 100.0, 100.0, 20);
        let p = (100.0, 122.0);
        assert_eq!(fow.at(p.0, p.1), Vis::Unknown, "точка в темноте");
        assert!(!fow.deep_dark(p.0, p.1, M), "проба вниз попадает в круг");
        // Тот же зазор, но по оси X — проба влево попадает в круг.
        let q = (122.0, 100.0);
        assert_eq!(fow.at(q.0, q.1), Vis::Unknown);
        assert!(!fow.deep_dark(q.0, q.1, M));
    }

    /// Обзор режется краем карты, но не «заворачивается» на другую сторону.
    #[test]
    fn circle_clips_at_map_edge() {
        let mut fow = Fow::new(64.0, 64.0);
        stamp(&mut fow, 1.0, 1.0, 20);
        assert_eq!(fow.at(0.5, 0.5), Vis::Visible);
        assert_eq!(fow.at(63.5, 63.5), Vis::Unknown, "угол напротив не зажёгся");
        assert_eq!(fow.at(63.5, 1.0), Vis::Unknown, "и строка не завернулась");
    }

    #[test]
    fn merged_rows_keep_gaps_at_circle_poles_and_clip_both_edges() {
        let mut grid = Fow::new(16., 10.);
        let sources = [-2., 1., 5., 8., 12., 16.].map(|x| Source { x, y: 4., dov: 4 });
        grid.recompute(sources);
        let mut mask = FogMask::new(16, 10);
        mask.rebuild(&sources);
        // Полюс каждой окружности — одна клетка. На соседней строке
        // интервалы уже пересекаются, включая центры за краями карты.
        for y in 0..10 {
            for x in 0..16 {
                let expected = sources.iter().any(|s| {
                    let dx = x - s.x as i32;
                    let dy = y - 4;
                    dx * dx + dy * dy <= 16
                });
                assert_eq!(grid.is_visible(x as f32, y as f32), expected, "{x},{y}");
            }
        }
        let (w, h) = mask.size();
        let s = mask.subdiv();
        let clear = |x: i32, y: i32| {
            sources.iter().any(|src| {
                let dx = x.clamp(0, w - 1) - src.x as i32 * s;
                let dy = y.clamp(0, h - 1) - 4 * s;
                dx * dx + dy * dy <= (4 * s).pow(2)
            })
        };
        let r = FOG_PCF_RADIUS;
        let win = 2 * r + 1;
        for y in 0..h {
            for x in 0..w {
                let sum: i32 = (-r..=r)
                    .map(|dy| {
                        (-r..=r).filter(|&dx| !clear(x + dx, y + dy)).count() as i32 * 255 / win
                    })
                    .sum();
                assert_eq!(mask.target()[(y * w + x) as usize], (sum / win) as u8);
            }
        }
    }

    /// Толпа в одной клетке штампуется один раз (схлопывание источников).
    #[test]
    fn identical_sources_collapse() {
        let mut fow = Fow::new(64.0, 64.0);
        let s = Source {
            x: 20.4,
            y: 20.6,
            dov: 20,
        };
        let same = Source { x: 20.9, ..s }; // та же клетка решётки
        fow.recompute([s, same, s]);
        assert_eq!(fow.at(20.0, 20.0), Vis::Visible);
    }

    /// Глаза наблюдателя — своя команда (`player.script:463-474`).
    #[test]
    fn eyes_follow_team_not_diplomacy() {
        let teams = [1u8, 2, 1, 3];
        assert_eq!(eyes_of(&teams, 0), vec![0, 2]);
        assert_eq!(eyes_of(&teams, 1), vec![1]);
        // Нулевая команда = расстановки не было: союзников нет.
        assert_eq!(eyes_of(&[0, 0, 0], 1), vec![1]);
    }

    /// Правило включения тумана целиком (`player.script:455-459`).
    #[test]
    fn fog_switches_off_by_balloon_victory_and_editor() {
        let teams = [1u8, 1, 2];
        let none = [false; 3];
        assert!(fog_enabled(Some(0), &teams, &none, false, false, true));
        assert!(
            !fog_enabled(None, &teams, &none, false, false, true),
            "наблюдатель без слота"
        );
        assert!(
            !fog_enabled(Some(0), &teams, &none, true, false, true),
            "победа или поражение снимают туман"
        );
        assert!(
            !fog_enabled(Some(0), &teams, &none, false, true, true),
            "опция карты «с шаром»"
        );
        assert!(
            !fog_enabled(Some(0), &teams, &none, false, false, false),
            "редактор: gbool_editor_fogofwar"
        );
        let ally_balloon = [false, true, false];
        assert!(
            !fog_enabled(Some(0), &teams, &ally_balloon, false, false, true),
            "шар союзника снимает туман и нам"
        );
        let enemy_balloon = [false, false, true];
        assert!(
            fog_enabled(Some(0), &teams, &enemy_balloon, false, false, true),
            "шар врага нам туман не снимает"
        );
    }

    // -- пелена: пространство и время ---------------------------------------

    /// Прогнать маску до цели (перетекание не мгновенно).
    fn settle(mask: &mut FogMask) {
        for _ in 0..400 {
            if mask.settled() {
                return;
            }
            mask.advance(1.0 / 60.0, |_, _| {});
        }
        panic!("маска не доехала до цели за 400 кадров");
    }

    fn line_at(mask: &FogMask, y: i32) -> Vec<u8> {
        let (w, _) = mask.size();
        mask.shown()[(y * w) as usize..((y + 1) * w) as usize].to_vec()
    }

    /// Маска мельче решётки: край едет по четверти тайла, а не по тайлу.
    #[test]
    fn mask_is_finer_than_the_vision_grid() {
        let mask = FogMask::new(40, 40);
        assert_eq!(mask.subdiv(), FOG_SUBDIV, "40×40 тайлов — потолок далеко");
        assert_eq!(mask.size(), (160, 160));
        // Карта, у которой полное дробление не влезает в потолок текстуры.
        let big = FogMask::new(320, 320);
        assert_eq!(big.subdiv(), 2, "1280 > FOG_TEX_MAX, дробление вдвое");
        assert_eq!(big.size(), (640, 640));
        assert!(big.size().0 <= FOG_TEX_MAX && big.size().1 <= FOG_TEX_MAX);
    }

    /// PCF даёт СКАТ, а не ступеньку: между чернотой и «видно» стоят
    /// промежуточные уровни альфы, и их не меньше, чем текселей в окне.
    #[test]
    fn pcf_turns_the_step_into_a_ramp() {
        let mut mask = FogMask::new(40, 40);
        mask.rebuild(&[Source {
            x: 20.0,
            y: 20.0,
            dov: 10,
        }]);
        settle(&mut mask);
        let row = line_at(&mask, 20 * FOG_SUBDIV);
        assert_eq!(row[0], 255, "у края карты чернота");
        let mid = row[(20 * FOG_SUBDIV) as usize];
        assert_eq!(mid, 0, "в центре пятна прозрачно");
        let ramp: Vec<u8> = row.iter().copied().filter(|&a| a > 0 && a < 255).collect();
        let levels: std::collections::BTreeSet<u8> = ramp.iter().copied().collect();
        assert!(
            levels.len() >= 4,
            "скат должен быть многоступенчатым, а не 0/255: уровни {levels:?}"
        );
        // Скат ровно вокруг границы круга и не шире PCF-окна с обеих сторон.
        let half = (2 * FOG_PCF_RADIUS + 2) as usize;
        let first = row.iter().position(|&a| a < 255).expect("край есть");
        let solid = row.iter().position(|&a| a == 0).expect("центр есть");
        assert!(
            solid - first <= half,
            "скат {} текселей шире окна {half}",
            solid - first
        );
    }

    /// Круг в маске остаётся кругом: полуширина строк меняется плавно, без
    /// квадратных ступеней в целый тайл.
    #[test]
    fn mask_edge_moves_by_a_quarter_tile() {
        let mut a = FogMask::new(40, 40);
        a.rebuild(&[Source {
            x: 20.0,
            y: 20.0,
            dov: 10,
        }]);
        settle(&mut a);
        let mut b = FogMask::new(40, 40);
        b.rebuild(&[Source {
            x: 20.25,
            y: 20.0,
            dov: 10,
        }]);
        settle(&mut b);
        let (row_a, row_b) = (line_at(&a, 20 * FOG_SUBDIV), line_at(&b, 20 * FOG_SUBDIV));
        assert_ne!(
            row_a, row_b,
            "сдвиг источника на четверть тайла обязан двигать край"
        );
        let edge = |r: &[u8]| r.iter().rposition(|&v| v == 0).unwrap_or(0) as i32;
        assert_eq!(
            edge(&row_b) - edge(&row_a),
            1,
            "четверть тайла = один тексель маски"
        );
    }

    /// Временная часть: альфа не прыгает к цели за один кадр и доезжает
    /// примерно за постоянную времени.
    #[test]
    fn alpha_glides_instead_of_jumping() {
        let mut mask = FogMask::new(20, 20);
        // Первая сборка показывается сразу — иначе карта проявлялась бы.
        mask.rebuild(&[Source {
            x: 10.0,
            y: 10.0,
            dov: 5,
        }]);
        mask.advance(1.0 / 60.0, |_, _| {});
        assert!(mask.settled(), "первый штамп встаёт без перетекания");

        // Дальше — плавно: за один кадр 1/60 с проходится малая доля пути.
        mask.rebuild(&[Source {
            x: 10.0,
            y: 10.0,
            dov: 8,
        }]);
        let (w, _) = mask.size();
        // Точка в 6.5 тайла от источника: при обзоре 5 — темно, при 8 — видно.
        let probe = (10 * FOG_SUBDIV * w + 66) as usize;
        assert_eq!(mask.shown()[probe], 255, "точка ещё в темноте");
        assert_eq!(mask.target()[probe], 0, "но обзор до неё дошёл");
        mask.advance(1.0 / 60.0, |_, _| {});
        let after = mask.shown()[probe];
        assert!(
            after > 200 && after < 255,
            "за кадр альфа должна сдвинуться чуть-чуть, а не до цели: {after}"
        );
        // Постоянная времени: за FOG_LERP_SECS проходится ~63 % пути.
        let mut m2 = FogMask::new(20, 20);
        m2.rebuild(&[Source {
            x: 10.0,
            y: 10.0,
            dov: 5,
        }]);
        settle(&mut m2);
        m2.rebuild(&[Source {
            x: 10.0,
            y: 10.0,
            dov: 8,
        }]);
        let mut t = 0.0;
        while t < FOG_LERP_SECS {
            m2.advance(1.0 / 60.0, |_, _| {});
            t += 1.0 / 60.0;
        }
        let a = m2.shown()[probe] as f32;
        assert!(
            (60.0..=120.0).contains(&a),
            "через постоянную времени альфа должна пройти ~63 % пути 255→0: {a}"
        );
        settle(&mut m2);
        assert_eq!(m2.shown()[probe], 0, "и всё-таки доехать до цели");
    }

    /// Коллбэк отдаёт РОВНО изменившиеся тексели — по нему Bevy-слой правит
    /// байты текстуры, и лишние записи стоят кадров.
    #[test]
    fn advance_reports_only_moved_texels() {
        let mut mask = FogMask::new(20, 20);
        mask.rebuild(&[Source {
            x: 10.0,
            y: 10.0,
            dov: 5,
        }]);
        settle(&mut mask);
        let mut touched = 0usize;
        assert_eq!(
            mask.advance(1.0 / 60.0, |_, _| touched += 1),
            FogStep::Idle,
            "устоявшаяся маска не трогает текстуру"
        );
        assert_eq!(touched, 0);

        mask.rebuild(&[Source {
            x: 10.5,
            y: 10.0,
            dov: 5,
        }]);
        let mut seen: Vec<(usize, u8)> = Vec::new();
        assert_eq!(
            mask.advance(1.0 / 60.0, |i, a| seen.push((i, a))),
            FogStep::Moved
        );
        assert!(!seen.is_empty(), "край поехал — тексели обязаны прийти");
        for (i, a) in seen {
            assert_eq!(mask.shown()[i], a, "коллбэк отдаёт то, что легло в маску");
        }
    }

    /// Лестницы на краю нет: вдоль ИСТИННОЙ окружности обзора альфа держится
    /// у середины ската, а не скачет между 0 и 255.
    ///
    /// Это и есть пункт 13 списка владельца: до дробления маски (клетка в
    /// тайл, альфа только 0/255) любая точка окружности попадала либо в
    /// чёрное, либо в прозрачное — отсюда квадратные ступени, которых
    /// билинейная фильтрация не убирает.
    #[test]
    fn edge_has_no_tile_staircase() {
        let mut mask = FogMask::new(60, 60);
        let (cx, cy, dov) = (30.0f32, 30.0f32, 20);
        mask.rebuild(&[Source { x: cx, y: cy, dov }]);
        settle(&mut mask);
        let (w, _) = mask.size();
        let s = FOG_SUBDIV as f32;
        let r = dov as f32 * s;
        let (tcx, tcy) = (cx * s, cy * s);
        let mut alphas = Vec::new();
        for i in 0..720 {
            let a = i as f32 * std::f32::consts::TAU / 720.0;
            let x = (tcx + r * a.cos()).round() as i32;
            let y = (tcy + r * a.sin()).round() as i32;
            alphas.push(mask.shown()[(y * w + x) as usize] as f32);
        }
        let mean = alphas.iter().sum::<f32>() / alphas.len() as f32;
        let sd =
            (alphas.iter().map(|a| (a - mean).powi(2)).sum::<f32>() / alphas.len() as f32).sqrt();
        assert!(
            (90.0..=165.0).contains(&mean),
            "на самой окружности обзора должна быть середина ската: {mean}"
        );
        assert!(
            sd < 80.0,
            "разброс альфы вдоль окружности {sd} — край всё ещё лестница"
        );
        let hard = alphas.iter().filter(|&&a| a == 0.0 || a == 255.0).count();
        assert!(
            hard * 20 < alphas.len(),
            "{hard} из {} точек окружности вне ската — ступени",
            alphas.len()
        );
    }

    /// Толпа не разоряет пересчёт: сверх бюджета источники схлопываются
    /// грубее, но не грубее тайла (как было до дробления маски).
    #[test]
    fn crowd_falls_back_to_coarser_collapse() {
        let mut mask = FogMask::new(80, 80);
        let mut crowd = Vec::new();
        for i in 0..4000 {
            crowd.push(Source {
                x: 10.0 + (i % 200) as f32 * 0.3,
                y: 10.0 + (i / 200) as f32 * 0.3,
                dov: 20,
            });
        }
        mask.rebuild(&crowd);
        settle(&mut mask);
        // Картинка всё та же: центр толпы виден, дальний угол чёрен.
        let (w, _) = mask.size();
        let at = |x: i32, y: i32| mask.shown()[(y * w + x) as usize];
        assert_eq!(at(40 * FOG_SUBDIV, 20 * FOG_SUBDIV), 0, "центр толпы виден");
        assert_eq!(at(79 * FOG_SUBDIV, 79 * FOG_SUBDIV), 255, "угол в темноте");
    }

    /// Пустая маска (обзора нет) — сплошная чернота без промежуточных
    /// уровней: PCF не должен «подсвечивать» карту сам по себе.
    #[test]
    fn empty_mask_stays_black() {
        let mut mask = FogMask::new(16, 16);
        mask.rebuild(&[]);
        settle(&mut mask);
        assert!(mask.shown().iter().all(|&a| a == 255));
    }
}
