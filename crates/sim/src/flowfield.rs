//! Flow field: направление к цели из любой полуклетки за O(1) на юнита.
//!
//! # Почему поле по ПОЛУКЛЕТКАМ, а не по тайлам с агрегацией (решение Ф1)
//!
//! Решётка коллизий у оригинала полутайловая ([`crate::map`]), футпринты
//! зданий считаются в полуклетках, и обыденная в Cossacks постановка зданий
//! вплотную оставляет проходы шириной ровно в одну полуклетку. Поле по тайлам
//! с агрегацией «тайл занят, если занята хоть одна полуклетка» такие проходы
//! не видит — армия обходила бы застроенную базу кругом; агрегация «занят,
//! если заняты все четыре» пускала бы юнитов сквозь стены. Тело юнита (радиус
//! 0.1875 у пехоты) втрое у́же полуклетки, так что проход в полуклетку для
//! него настоящий. Цена — вчетверо больше ячеек в Дейкстре и в кэше; она
//! оплачивается тем, что поле считается один раз на точку приказа и меряется
//! бенчем гейта.
//!
//! Интеграционное поле строится Дейкстрой от полуклетки цели с целыми
//! стоимостями (прямо 5, диагональ 7 ≈ 5·√2). Направление клетки — к соседу с
//! минимальной стоимостью; диагональ «через угол» заблокированной клетки
//! запрещена и при поиске, и при выдаче направления.
//!
//! Снапшот хранит ключи полных полей в порядке LRU. Наличие поля влияет на
//! бюджет движения. Направления вычисляются из карты и ключа по требованию.

use std::collections::BTreeMap;

use crate::cellmask::CellMask;
use crate::fx::{fx_sqrt, Fx, V2};
use crate::map::{Locomotion, Map};

mod regions;

/// Ключ готовности связности для дальней замены места. Отдельный от
/// физических полей: один на всю маску и без вытеснения личных целей.
const CONNECTIVITY_KEY: u32 = u32::MAX;

/// Стоимость прямого шага.
const COST_STRAIGHT: u32 = 5;
/// Стоимость диагонального шага (≈ 5·√2).
const COST_DIAGONAL: u32 = 7;
/// Максимальная ёмкость кэша общих полей с вытеснением LRU.
const CAP: usize = 64;
/// Целевой объём массивов направлений общих полей, в байтах.
/// Поле занимает байт на полуклетку. Ёмкость зависит от площади карты и
/// ограничена `CAP_MIN..=CAP`. У точных полей отдельный лимит `EXACT_CAP`.
const CACHE_BUDGET: usize = 16 << 20;
/// Минимум общих полей в кэше при любом размере карты.
const CAP_MIN: usize = 4;
/// Редкий личный обход не вытесняет общие поля. Цена — до четырёх
/// массивов по байту на полуклетку, плюс метаданные.
const EXACT_CAP: usize = 4;
/// Раздел в том же списке ключей снапшота. Индекс полуклетки хранится в
/// младших битах, поэтому наличие личного поля переживает восстановление.
const EXACT_FIELD: u32 = 1 << 31;
/// «Направления нет»: клетка цели, заблокирована или недостижима.
const DIR_NONE: u8 = u8::MAX;
/// Сторона ГРУБОЙ ячейки ключа поля, в тайлах.
///
/// Личная цель (своё дерево, своя точка стройки, свой вход в шахту) как ключ
/// поля означала столько полей, сколько юнитов: сто крестьян у одной рощи —
/// сто Дейкстр по всей карте каждый тик (`perf-plan.md` §10.1, Г5). Ключом
/// служит грубая ячейка вокруг цели, а последний отрезок юнит идёт прямой —
/// ровно то правило, что уже действует у приказа `Move` («вдали поле к
/// общему якорю приказа, вблизи прямая в личный слот», `movement.rs:352`).
/// Оригинал делает то же грубее: путь считается по КВАДРОДЕРЕВУ областей
/// (`TopologyGetPathExt`, `progress/progress.inc/nothing.inc:150-177`), а не
/// по клеткам карты.
pub const COARSE_TILES: i32 = 8;
/// Сторона грубой ячейки в полуклетках.
const COARSE_HALF: i32 = COARSE_TILES * 2;
/// Радиус ЛОКАЛЬНОГО поля вокруг ЛИЧНОЙ цели, в тайлах.
///
/// Отдать последний отрезок прямой нельзя: между юнитом и его целью может
/// стоять здание (тест `nearest_matching_store_is_chosen` — мельница между
/// крестьянином и складом), и прямая упрётся в него. Поэтому вблизи работает
/// маленькое поле вокруг самой цели: 49×49 полуклеток вместо 640×640, то
/// есть ~2.4 КБ и ~170 раз меньше клеток Дейкстры. Такие поля можно держать
/// тысячами, поэтому личная цель перестаёт быть проблемой.
const LOCAL_TILES: i32 = 12;
/// Тот же радиус в полуклетках.
const LOCAL_HALF: i32 = LOCAL_TILES * 2;
/// Сторона окна локального поля в полуклетках.
const LOCAL_SIDE: i32 = LOCAL_HALF * 2 + 1;
/// Ёмкость кэша локальных полей.
const LOCAL_CAP: usize = 2048;
/// Бюджет новых полнокарточных полей на тик для бюджетированных запросов.
///
/// Пакет в `progress/progress.inc/nothing.inc:117-164` выбирает список
/// заявок юнитов (`unit.script:3326-3343`). Чётность важна только при наличии
/// обоих списков. Здесь юнит запрашивает направление на каждом шаге.
/// У нас лавина промахов исполнялась прямо в тике запроса: шесть новых
/// целей = шесть Дейкстр по всей карте = 292 мс в одном тике при бюджете 50.
/// Бюджет тратится в порядке обхода юнитов с продолжением от первого
/// отложенного запроса прошлого тика. При промахе без бюджета
/// `dir_shared` возвращает `ZERO`. Точный поиск возвращает `Pending`
/// и ждёт, пока поле появится в кэше или запрос получит бюджет.
const FIELD_BUDGET: u32 = 1;

/// Ожидание бюджета отличается от подтверждённого отсутствия пути.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RouteStep {
    Direction(V2),
    Pending,
    Unreachable,
}

/// Соседи клетки: первые 4 — прямые, остальные — диагонали. Порядок фиксирован:
/// от него зависит детерминированный выбор направления при равных стоимостях
/// (прямые предпочтительнее диагоналей).
const NB: [(i32, i32); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (1, -1),
    (-1, 1),
    (-1, -1),
];

/// Корзин очереди Дейла: весов ребра всего два ([`COST_STRAIGHT`] и
/// [`COST_DIAGONAL`]), поэтому расстояние, попадающее в очередь, всегда лежит
/// в окне `[cur, cur + COST_DIAGONAL]` — восьми корзин по модулю 8 хватает,
/// а модуль вырождается в маску. Двоичная куча на полном поле делала
/// ~500 тыс. просеиваний по массиву в 1.6 МБ; корзины дают ту же Дейкстру
/// без логарифма и с последовательным доступом.
const NBUCKETS: usize = 8;

fn nb_cost(k: usize) -> u32 {
    if k < 4 {
        COST_STRAIGHT
    } else {
        COST_DIAGONAL
    }
}

/// Локальное поле вокруг личной цели: окно `LOCAL_SIDE²` полуклеток.
#[derive(Clone, Debug)]
struct LocalField {
    used: u64,
    x0: i32,
    y0: i32,
    dir: Vec<u8>,
}

/// Запись кэша: поле и счётчик последнего обращения (для вытеснения LRU).
#[derive(Clone, Debug)]
struct Cached {
    used: u64,
    /// Индексы соседей NB по полуклеткам. Пусто до первого запроса после load.
    dir: Vec<u8>,
}

/// Кэш flow fields по полуклетке цели. В снапшот попадают порядок ключей
/// и индекс первого ожидающего нового поля.
#[derive(Clone, Debug)]
pub struct FlowCache {
    components: Option<regions::Components>,
    /// Ключ — линейный индекс полуклетки цели с признаком личного поля.
    fields: BTreeMap<u32, Cached>,
    /// Локальные поля по полуклетке ЛИЧНОЙ цели.
    locals: BTreeMap<u32, LocalField>,
    /// Якорь грубой ячейки: свободная полуклетка, ближайшая к её центру.
    /// `None` — ячейка непроходима целиком. Чистая функция карты, поэтому
    /// кэшируется и сбрасывается вместе с полями.
    anchors: BTreeMap<u32, Option<u32>>,
    /// Остаток бюджета полнокарточных полей в этом тике ([`FIELD_BUDGET`]).
    budget: u32,
    /// Текущий юнит и нижняя граница выдачи бюджета на этом тике.
    requester: u32,
    first_requester: u32,
    /// С какого индекса продолжить выдачу на следующем тике. Ноль —
    /// ожидания нет. Сохраняется в Scratch вместе с порядком LRU.
    pub(crate) next_requester: u32,
    /// Часы обращений: монотонный счётчик, по нему выбирается жертва LRU.
    /// Значим относительный порядок полных полей. Абсолютное время и
    /// порядок локальных полей на выбор направления не влияют.
    clock: u64,
    /// Единичные векторы направлений NB; диагонали — через fx_sqrt,
    /// float-константы в ядре запрещены.
    unit_dirs: [V2; 8],
    /// Маска ПРОХОДИМЫХ полуклеток под текущую карту (см. [`CellMask`]:
    /// `Map::blocked_half` — четыре массива на вопрос, а полное поле задаёт
    /// его миллионы раз). Пустая — пересчитать.
    mask: CellMask,
    /// Буфер стоимостей полнокарточной Дейкстры: 1.6 МБ, аллоцировать его
    /// заново на каждое поле — заметная часть цены.
    cost_buf: Vec<u32>,
    /// Переиспользуемые корзины Дейкстры ([`NBUCKETS`] штук). Порядок
    /// извлечения внутри корзины на результат не влияет: все её записи имеют
    /// ОДНО расстояние, а стоимость клетки — величина единственная.
    buckets: Vec<Vec<u32>>,
    /// Чью проходимость считает ЭТОТ кэш ([`CellMask`] и все поля над ней).
    /// Кэшей два — сухопутный и водный: у оригинала это два РАЗНЫХ
    /// квадродерева, `TopologyGetPathQuadTree` против
    /// `TopologyGetTopologyQuadTree` (`units/unit.inc/initial.inc:279-285`),
    /// и объект выбирает своё по `objprop.media` при рождении.
    loco: Locomotion,
}

impl Default for FlowCache {
    fn default() -> Self {
        let one = Fx::ONE;
        let z = Fx::ZERO;
        // 1/√2 = √(1/2) — только через целочисленный корень.
        let diag = fx_sqrt(one / 2);
        let unit_dirs = [
            V2::new(one, z),
            V2::new(-one, z),
            V2::new(z, one),
            V2::new(z, -one),
            V2::new(diag, diag),
            V2::new(diag, -diag),
            V2::new(-diag, diag),
            V2::new(-diag, -diag),
        ];
        FlowCache {
            components: None,
            fields: BTreeMap::new(),
            locals: BTreeMap::new(),
            anchors: BTreeMap::new(),
            budget: FIELD_BUDGET,
            requester: 0,
            first_requester: 0,
            next_requester: 0,
            clock: 0,
            mask: CellMask::default(),
            cost_buf: Vec::new(),
            unit_dirs,
            buckets: vec![Vec::new(); NBUCKETS],
            loco: Locomotion::Land,
        }
    }
}

impl FlowCache {
    /// От самого старого ключа к самому свежему. Порядок совпадает с выбором
    /// жертвы в field. Остаток бюджета сбрасывается в начале каждого тика.
    pub(crate) fn keys_lru(&self) -> Vec<u32> {
        let mut keys: Vec<_> = self.fields.iter().map(|(&k, c)| (c.used, k)).collect();
        keys.sort_unstable();
        keys.into_iter().map(|(_, k)| k).collect()
    }

    pub(crate) fn from_lru(keys: Vec<u32>, loco: Locomotion) -> Self {
        let mut cache = Self {
            loco,
            ..Self::default()
        };
        for key in keys {
            cache.clock += 1;
            cache.fields.insert(
                key,
                Cached {
                    used: cache.clock,
                    dir: Vec::new(),
                },
            );
        }
        cache
    }

    /// Перевести кэш на ВОДНУЮ проходимость (`Locomotion::Ship`).
    ///
    /// Зовётся раз в тик на втором экземпляре кэша из
    /// [`crate::world::Scratch`]: `Scratch` собирается `Default`, а у него
    /// локомоция сухопутная — поле с водной маской должно объявить себя само.
    /// Смена локомоции гасит всё накопленное: поля одной и той же цели у
    /// корабля и у пехоты РАЗНЫЕ.
    pub fn use_water(&mut self) {
        if self.loco != Locomotion::Ship {
            self.loco = Locomotion::Ship;
            self.clear();
        }
    }

    /// Направление движения из pos к goal: единичный вектор по полю клетки
    /// цели либо ZERO (в клетке цели, цель недостижима, вне карты).
    pub fn dir(&mut self, map: &Map, pos: V2, goal: V2) -> V2 {
        let (gx, gy) = crate::map::half_cell_of(goal);
        let Some(goal_idx) = map.half_idx(gx, gy) else {
            return V2::ZERO;
        };
        let (px, py) = crate::map::half_cell_of(pos);
        let Some(pos_idx) = map.half_idx(px, py) else {
            return V2::ZERO;
        };
        let d = self.field(map, goal_idx as u32)[pos_idx];
        if d == DIR_NONE {
            V2::ZERO
        } else {
            self.unit_dirs[d as usize]
        }
    }

    /// Начало тика: возобновить бюджет полнокарточных полей.
    pub fn begin_tick(&mut self) {
        self.budget = FIELD_BUDGET;
        self.requester = 0;
        self.first_requester = std::mem::take(&mut self.next_requester);
    }

    pub(crate) fn set_requester(&mut self, index: usize) {
        self.requester = index as u32;
    }

    /// Сброс кэша (обязателен при смене карты или её проходимости).
    pub fn clear(&mut self) {
        self.components = None;
        self.fields.clear();
        self.locals.clear();
        self.anchors.clear();
        self.mask.forget();
    }

    /// Точечное обесценивание: проходимость сменилась ровно в перечисленных
    /// полуклетках (`old_tags` — их теги ДО правки), остальная карта та же.
    ///
    /// Заменяет [`FlowCache::clear`] на постройке и сносе. Выброшено ровно то,
    /// что от изменившихся клеток зависит, а не весь кэш:
    ///
    /// * **маска** — переписаны биты изменившихся клеток вместо прохода по
    ///   409 600 клеткам карты;
    /// * **полнокарточные поля** — выброшены все и при ЛЮБОМ вызове, даже
    ///   когда для этой локомоции проходимость не сдвинулась: Дейкстра от цели
    ///   читает маску по всей карте, и доказать, что новое препятствие не
    ///   сдвинуло ни одного направления, дешевле пересчёта нельзя (см. ниже
    ///   про бюджет);
    /// * **локальные поля** — выброшены те, чьё ОКНО задевает изменившуюся
    ///   клетку. `compute_local` раскрывает только клетки окна, а соседа за
    ///   окном отбрасывает `at()` ещё до выбора направления, то есть значения
    ///   уцелевшего поля — те же биты, что дал бы пересчёт;
    /// * **якоря** — выброшены ячейки с изменившейся проходимостью для
    ///   этой локомоции. `anchor` смотрит только клетки своей ячейки.
    ///
    /// Бюджет полнокарточных полей ([`FIELD_BUDGET`] = 1 за тик) от этого не
    /// меняется: `fields` очищается в тех же вызовах, что раньше очищал
    /// [`FlowCache::clear`], значит и промахи в `dir_shared`, и порядок доноса
    /// остатка те же. Оставлять `fields`, когда СВОЯ маска не сдвинулась (дом
    /// на суше для водного кэша), нельзя, хотя по значениям поле — чистая
    /// функция маски: при промахе и выбранном бюджете `dir_shared` отдаёт
    /// `ZERO` и юнит идёт прямой, то есть само НАЛИЧИЕ поля наблюдаемо, и
    /// уцелевший водный кэш увёл бы корабли на тике постройки иначе, чем
    /// прежний `clear`.
    pub fn invalidate_cells(&mut self, map: &Map, cells: &[(i32, i32)], old_tags: &[u8]) {
        if self.mask.is_empty()
            || self.mask.width() != map.half_width()
            || self.mask.height() != map.half_height()
        {
            // Маски под эту карту нет — точечная правка не о чем; следующий
            // запрос построит всё заново.
            self.clear();
            return;
        }
        let mut changed: Vec<(i32, i32)> = Vec::new();
        for (&(x, y), &t0) in cells.iter().zip(old_tags.iter()) {
            let t1 = map.tag(x, y, crate::map::Layer::Units);
            if t0 == t1 {
                continue;
            }
            let v = crate::map::tag_passable(t1, self.loco);
            if self.mask.get(x, y) != v {
                self.mask.set(x, y, v);
                changed.push((x, y));
            }
        }
        // Полнокарточные поля гасит ЛЮБОЙ вызов — ровно там же, где раньше
        // звали `clear`. Наличие поля наблюдаемо через бюджет (промах при
        // выбранном FIELD_BUDGET = прямая, см. `dir_shared`), поэтому «своя
        // маска не сдвинулась» — не повод их оставить.
        self.fields.clear();
        if changed.is_empty() {
            // Для ЭТОЙ локомоции проходимость не сдвинулась (дом на суше для
            // водного кэша) — локальные поля и якоря вне правки остаются.
            return;
        }
        self.components = None;
        let cw = map.half_width().div_euclid(COARSE_HALF) + 1;
        for &(x, y) in &changed {
            let key = (y.div_euclid(COARSE_HALF) * cw + x.div_euclid(COARSE_HALF)) as u32;
            self.anchors.remove(&key);
        }
        self.locals.retain(|_, f| {
            !changed.iter().any(|&(x, y)| {
                x >= f.x0 && y >= f.y0 && x < f.x0 + LOCAL_SIDE && y < f.y0 + LOCAL_SIDE
            })
        });
    }

    /// Перестроить маску проходимости, если она пуста или карта сменила
    /// размер. Инвариант тот же, что у кэша полей: изменение проходимости
    /// обязано сопровождаться [`FlowCache::clear`] либо точечным
    /// [`FlowCache::invalidate_cells`].
    fn ensure_mask(&mut self, map: &Map) {
        if self.mask.is_empty()
            || self.mask.width() != map.half_width()
            || self.mask.height() != map.half_height()
        {
            let pred: fn(u8) -> bool = match self.loco {
                Locomotion::Land => |t| crate::map::tag_passable(t, Locomotion::Land),
                Locomotion::Ship => |t| crate::map::tag_passable(t, Locomotion::Ship),
            };
            self.mask.rebuild(map, pred);
        }
    }

    /// Направление к цели по ОБЩЕМУ полю грубой ячейки.
    ///
    /// `ZERO` значит «иди прямой», в том числе при исчерпании бюджета
    /// или отсутствии направления. Это не признак отсутствия пути.
    pub fn dir_shared(&mut self, map: &Map, pos: V2, goal: V2) -> V2 {
        let (gx, gy) = crate::map::half_cell_of(goal);
        let near = Fx::from_num(LOCAL_TILES);
        if (goal - pos).len_sq() <= near * near {
            let (px, py) = crate::map::half_cell_of(pos);
            return match self.local_dir(map, gx, gy, px, py) {
                Some(d) => self.unit_dirs[d as usize],
                None => V2::ZERO,
            };
        }
        let Some(anchor) = self.anchor(map, gx, gy) else {
            // Вся ячейка непроходима, включая саму цель. Поле к ней
            // содержало бы только DIR_NONE и строилось бы в обход бюджета.
            return V2::ZERO;
        };
        let (px, py) = crate::map::half_cell_of(pos);
        let Some(pos_idx) = map.half_idx(px, py) else {
            return V2::ZERO;
        };
        match self.budgeted_field_dir(map, anchor, pos_idx) {
            RouteStep::Direction(dir) => dir,
            RouteStep::Pending | RouteStep::Unreachable => V2::ZERO,
        }
    }

    /// Можно ли получить направление в окне поля вокруг личной цели.
    pub(crate) fn in_local_window(pos: V2, goal: V2) -> bool {
        let (gx, gy) = crate::map::half_cell_of(goal);
        let (px, py) = crate::map::half_cell_of(pos);
        px.abs_diff(gx).max(py.abs_diff(gy)) <= LOCAL_HALF as u32
    }

    /// Личный обход в пределах локального окна без запроса полного поля.
    pub(crate) fn local_route(&mut self, map: &Map, pos: V2, goal: V2) -> Option<V2> {
        if !Self::in_local_window(pos, goal) {
            return None;
        }
        let (gx, gy) = crate::map::half_cell_of(goal);
        let (px, py) = crate::map::half_cell_of(pos);
        let d = self.local_dir(map, gx, gy, px, py)?;
        Some(self.unit_dirs[d as usize])
    }

    /// Локальный обход личной цели, затем точное поле при необходимости.
    pub(crate) fn route(&mut self, map: &Map, pos: V2, goal: V2) -> RouteStep {
        self.local_route(map, pos, goal)
            .map(RouteStep::Direction)
            .unwrap_or_else(|| self.exact_route(map, pos, goal))
    }

    /// Направление к общему якорю Move с проверкой бюджета при промахе.
    pub(crate) fn group_route(&mut self, map: &Map, pos: V2, goal: V2) -> RouteStep {
        self.move_route(map, pos, goal, false)
    }

    /// Дальняя часть пути к личному месту через якорь его грубой ячейки.
    /// Это разделение кэша проекта, а не разбиение карты на зоны движка.
    /// Общее поле годится только при наличии пути от якоря до самого места
    /// в локальном окне. Иначе за преградой потребуется точное поле.
    pub(crate) fn shared_approach(&mut self, map: &Map, pos: V2, goal: V2) -> Option<RouteStep> {
        let (gx, gy) = crate::map::half_cell_of(goal);
        let anchor = self.anchor(map, gx, gy)?;
        let (px, py) = crate::map::half_cell_of(pos);
        let pos_idx = map.half_idx(px, py)?;
        let width = map.half_width() as u32;
        let (ax, ay) = ((anchor % width) as i32, (anchor / width) as i32);
        // Для проверки связи якоря и места достаточно одного пути. Если
        // свободен весь прямоугольник между ними, путь по осям лежит в
        // локальном окне. Не строим поле 49×49 для каждого бойца группы.
        if anchor != map.half_idx(gx, gy)? as u32
            && !(ay.min(gy)..=ay.max(gy))
                .all(|y| (ax.min(gx)..=ax.max(gx)).all(|x| !map.blocked_half_loco(x, y, self.loco)))
        {
            self.local_dir(map, gx, gy, ax, ay)?;
        }
        Some(self.budgeted_field_dir(map, anchor, pos_idx))
    }

    /// Точный обход к личному месту с тем же бюджетом новых полей.
    pub(crate) fn exact_route(&mut self, map: &Map, pos: V2, goal: V2) -> RouteStep {
        self.move_route(map, pos, goal, true)
    }

    fn move_route(&mut self, map: &Map, pos: V2, goal: V2, exact: bool) -> RouteStep {
        let (gx, gy) = crate::map::half_cell_of(goal);
        let (px, py) = crate::map::half_cell_of(pos);
        let (Some(goal_idx), Some(pos_idx)) = (map.half_idx(gx, gy), map.half_idx(px, py)) else {
            return RouteStep::Unreachable;
        };
        if map.blocked_half_loco(gx, gy, self.loco) {
            return RouteStep::Unreachable;
        }
        if pos_idx == goal_idx {
            let dir = if exact { (goal - pos).norm() } else { V2::ZERO };
            return RouteStep::Direction(dir);
        }
        let mut key = goal_idx as u32;
        // Готовое поле к той же полуклетке подходит и для личного маршрута.
        if exact && !self.fields.contains_key(&key) {
            key |= EXACT_FIELD;
        }
        self.budgeted_field_dir(map, key, pos_idx)
    }

    fn reserve_field(&mut self, key: u32) -> bool {
        if !self.fields.contains_key(&key) {
            // Готовые поля доступны всем. При постоянном вытеснении
            // первые EXACT_CAP + 1 целей иначе забирают весь бюджет.
            if self.requester < self.first_requester {
                return false;
            }
            if self.budget == 0 {
                if self.next_requester == 0 {
                    self.next_requester = self.requester;
                }
                return false;
            }
            self.budget -= 1;
        }
        true
    }

    /// Старший бит резервирует личные поля. Последний ключ остаётся свободен
    /// для разметки, пока последний индекс клетки строго меньше 2³¹−1.
    pub(crate) fn supports_connectivity(map: &Map) -> bool {
        map.half_cells() < EXACT_FIELD as usize
    }

    /// Подготовить доказательство связности для дальней замены места.
    /// После загрузки готовый ключ восстанавливает разметку без расхода бюджета.
    pub(crate) fn prepare_connectivity(&mut self, map: &Map) -> bool {
        if !self.reserve_field(CONNECTIVITY_KEY) {
            return false;
        }
        self.ensure_mask(map);
        if self.components.is_none() {
            let side = self.mask.width().max(self.mask.height());
            self.components = Some(regions::Components::build(&self.mask, side));
        }
        if self.fields.contains_key(&CONNECTIVITY_KEY) {
            return true;
        }
        self.clock += 1;
        self.fields.insert(
            CONNECTIVITY_KEY,
            Cached {
                used: self.clock,
                dir: Vec::new(),
            },
        );
        true
    }

    pub(crate) fn connected(&self, from: usize, to: usize) -> bool {
        self.components.as_ref().is_some_and(|c| c.linked(from, to))
    }

    fn budgeted_field_dir(&mut self, map: &Map, key: u32, pos_idx: usize) -> RouteStep {
        if !self.reserve_field(key) {
            return RouteStep::Pending;
        }
        let d = self.field(map, key)[pos_idx];
        if d == DIR_NONE {
            RouteStep::Unreachable
        } else {
            RouteStep::Direction(self.unit_dirs[d as usize])
        }
    }

    /// Индекс направления по локальному полю цели, `None` — стоять/прямая.
    fn local_dir(&mut self, map: &Map, gx: i32, gy: i32, px: i32, py: i32) -> Option<u8> {
        let key = map.half_idx(gx, gy)? as u32;
        self.clock += 1;
        if let Some(f) = self.locals.get_mut(&key) {
            f.used = self.clock;
        } else {
            while self.locals.len() >= LOCAL_CAP {
                let victim = self
                    .locals
                    .iter()
                    .min_by_key(|(k, f)| (f.used, **k))
                    .map(|(k, _)| *k);
                match victim {
                    Some(k) => {
                        self.locals.remove(&k);
                    }
                    None => break,
                }
            }
            self.ensure_mask(map);
            let clock = self.clock;
            let FlowCache { mask, buckets, .. } = &mut *self;
            let f = compute_local(mask, gx, gy, clock, buckets);
            self.locals.insert(key, f);
        }
        let f = self.locals.get(&key)?;
        let (lx, ly) = (px - f.x0, py - f.y0);
        if lx < 0 || ly < 0 || lx >= LOCAL_SIDE || ly >= LOCAL_SIDE {
            return None;
        }
        let d = f.dir[(ly * LOCAL_SIDE + lx) as usize];
        (d != DIR_NONE).then_some(d)
    }

    /// Якорь грубой ячейки, содержащей полуклетку (gx, gy).
    fn anchor(&mut self, map: &Map, gx: i32, gy: i32) -> Option<u32> {
        if gx < 0 || gy < 0 {
            return None;
        }
        let (cx, cy) = (gx.div_euclid(COARSE_HALF), gy.div_euclid(COARSE_HALF));
        let cw = map.half_width().div_euclid(COARSE_HALF) + 1;
        let key = (cy * cw + cx) as u32;
        if let Some(&a) = self.anchors.get(&key) {
            return a;
        }
        let (x0, y0) = (cx * COARSE_HALF, cy * COARSE_HALF);
        let (ccx, ccy) = (x0 + COARSE_HALF / 2, y0 + COARSE_HALF / 2);
        let (xe, ye) = (
            (x0 + COARSE_HALF).min(map.half_width()),
            (y0 + COARSE_HALF).min(map.half_height()),
        );
        // Ближайшая к центру свободная полуклетка; при равенстве — меньший
        // индекс. Обход по (y, x) фиксирован, результат детерминирован.
        let mut best: Option<(i64, u32)> = None;
        for y in y0..ye {
            for x in x0..xe {
                // Та же проходимость, что у поля. Водное дерево —
                // progress/progress.inc/nothing.inc:161-162.
                if map.blocked_half_loco(x, y, self.loco) {
                    continue;
                }
                let Some(idx) = map.half_idx(x, y) else {
                    continue;
                };
                let dx = i64::from(x - ccx);
                let dy = i64::from(y - ccy);
                let cand = (dx * dx + dy * dy, idx as u32);
                match best {
                    None => best = Some(cand),
                    Some(b) if cand < b => best = Some(cand),
                    _ => {}
                }
            }
        }
        let a = best.map(|(_, idx)| idx);
        self.anchors.insert(key, a);
        a
    }

    /// Число закэшированных полей (для тестов).
    pub fn cached(&self) -> usize {
        self.fields.len()
    }

    fn field(&mut self, map: &Map, key: u32) -> &[u8] {
        // Смена размеров карты — весь кэш недействителен. (Изменение
        // проходимости при тех же размерах требует явного clear().)
        if !self.mask.is_empty()
            && (self.mask.width() != map.half_width() || self.mask.height() != map.half_height())
        {
            self.clear();
        }
        self.clock += 1;
        if let Some(c) = self.fields.get_mut(&key) {
            c.used = self.clock;
            if !c.dir.is_empty() {
                return &self.fields[&key].dir;
            }
            // Ключ уже занял место до снапшота. Восстановление массива
            // не требует нового места и не расходует FIELD_BUDGET.
        } else {
            let (range, cap) = if key & EXACT_FIELD != 0 {
                (EXACT_FIELD..=CONNECTIVITY_KEY - 1, EXACT_CAP)
            } else {
                (
                    0..=EXACT_FIELD - 1,
                    (CACHE_BUDGET / map.half_cells().max(1)).clamp(CAP_MIN, CAP),
                )
            };
            while self.fields.range(range.clone()).count() >= cap {
                let victim = self
                    .fields
                    .range(range.clone())
                    .min_by_key(|(k, c)| (c.used, **k))
                    .map(|(k, _)| *k)
                    .expect("полный кэш не пуст");
                self.fields.remove(&victim);
            }
        }
        self.ensure_mask(map);
        let FlowCache {
            mask,
            cost_buf,
            buckets,
            ..
        } = &mut *self;
        let dir = compute(mask, key & !EXACT_FIELD, cost_buf, buckets);
        self.fields.insert(
            key,
            Cached {
                used: self.clock,
                dir,
            },
        );
        &self.fields[&key].dir
    }
}

/// Разрешён ли шаг с (tx, ty) на соседа k: сосед в карте и свободен, а для
/// диагонали свободны обе смежные прямые полуклетки (запрет среза угла).
/// Непроходима ли полуклетка по маске (вне карты — да, как у
/// `Map::blocked_half`).
#[inline(always)]
fn blocked(mask: &CellMask, x: i32, y: i32) -> bool {
    !mask.get(x, y)
}

#[inline(always)]
fn step_allowed(mask: &CellMask, tx: i32, ty: i32, k: usize) -> bool {
    let (dx, dy) = NB[k];
    if blocked(mask, tx + dx, ty + dy) {
        return false;
    }
    if k >= 4 && (blocked(mask, tx + dx, ty) || blocked(mask, tx, ty + dy)) {
        return false;
    }
    true
}

/// Дейкстра в ОКНЕ вокруг личной цели. Та же математика, что у полного поля,
/// но клетки за окном не раскрываются вовсе: цена ~170 раз меньше, а на
/// последнем отрезке дальше окна юниту и не надо.
fn compute_local(
    mask: &CellMask,
    gx: i32,
    gy: i32,
    used: u64,
    buckets: &mut [Vec<u32>],
) -> LocalField {
    let (x0, y0) = (gx - LOCAL_HALF, gy - LOCAL_HALF);
    let n_cells = (LOCAL_SIDE * LOCAL_SIDE) as usize;
    let mut cost = vec![u32::MAX; n_cells];
    let mut dir = vec![DIR_NONE; n_cells];
    let at = |x: i32, y: i32| -> Option<usize> {
        let (lx, ly) = (x - x0, y - y0);
        (lx >= 0 && ly >= 0 && lx < LOCAL_SIDE && ly < LOCAL_SIDE)
            .then_some((ly * LOCAL_SIDE + lx) as usize)
    };
    for b in buckets.iter_mut() {
        b.clear();
    }
    let mut queued = 0usize;
    let mut goal = usize::MAX;
    if !blocked(mask, gx, gy) {
        if let Some(g) = at(gx, gy) {
            goal = g;
            cost[g] = 0;
            buckets[0].push(g as u32);
            queued = 1;
        }
    }
    let mut cur = 0u32;
    while queued > 0 {
        let b = (cur as usize) & (NBUCKETS - 1);
        while let Some(t) = buckets[b].pop() {
            queued -= 1;
            let t = t as usize;
            if cost[t] != cur {
                continue; // устаревшая запись (ленивое удаление)
            }
            let tx = x0 + (t as i32) % LOCAL_SIDE;
            let ty = y0 + (t as i32) / LOCAL_SIDE;
            let mut best = u32::MAX;
            let mut best_k = DIR_NONE;
            for (k, (dx, dy)) in NB.iter().enumerate() {
                if !step_allowed(mask, tx, ty, k) {
                    continue;
                }
                let Some(n) = at(tx + dx, ty + dy) else {
                    continue;
                };
                let cn = cost[n];
                if cn < best {
                    best = cn;
                    best_k = k as u8;
                }
                let nc = cur + nb_cost(k);
                if nc < cn {
                    cost[n] = nc;
                    buckets[(nc as usize) & (NBUCKETS - 1)].push(n as u32);
                    queued += 1;
                }
            }
            if t != goal {
                dir[t] = best_k;
            }
        }
        cur += 1;
    }
    LocalField { used, x0, y0, dir }
}

/// Дейкстра от клетки цели + выбор направления на полуклетку.
fn compute(
    mask: &CellMask,
    goal_idx: u32,
    cost: &mut Vec<u32>,
    buckets: &mut [Vec<u32>],
) -> Vec<u8> {
    let stride = mask.width() as u32;
    let cells = mask.width() as usize * mask.height() as usize;
    // Линейные смещения допустимы после проверки координат. Порядок
    // битов маски соседей совпадает с NB, включая правило ничьих.
    let offsets = NB.map(|(dx, dy)| (dy * mask.width() + dx) as isize);
    cost.clear();
    cost.resize(cells, u32::MAX);
    let mut dir = vec![DIR_NONE; cells];

    let gx = (goal_idx % stride) as i32;
    let gy = (goal_idx / stride) as i32;
    for b in buckets.iter_mut() {
        b.clear();
    }
    let mut queued = 0usize;
    if !blocked(mask, gx, gy) {
        cost[goal_idx as usize] = 0;
        buckets[0].push(goal_idx);
        queued = 1;
    }
    // Направление клетки считается ЗДЕСЬ ЖЕ, на её извлечении, а не вторым
    // проходом по всей карте. Это законно: клетка извлекается со СВОЕЙ
    // окончательной стоимостью `cur`, а у соседа с окончательной стоимостью
    // <= cur она к этому моменту тоже окончательна (веса рёбер строго
    // положительны, значит все клетки со стоимостью <= cur уже размечены).
    // Соседи со стоимостью > cur в минимуме проиграть не могут: у любой
    // не-целевой клетки минимум по соседям <= её собственная стоимость.
    // Правило выбора то же: минимальная стоимость соседа, при равенстве —
    // первый в порядке NB.
    let mut cur = 0u32;
    while queued > 0 {
        let b = (cur as usize) & (NBUCKETS - 1);
        while let Some(t) = buckets[b].pop() {
            queued -= 1;
            if cost[t as usize] != cur {
                continue; // устаревшая запись (ленивое удаление)
            }
            let tx = (t % stride) as i32;
            let ty = (t / stride) as i32;
            let mut allowed = 0u8;
            for (k, (dx, dy)) in NB.iter().enumerate() {
                if !blocked(mask, tx + dx, ty + dy) {
                    allowed |= 1 << k;
                }
            }
            // Только у препятствия или края карты диагоналям нужны
            // дополнительные проверки обеих боковых полуклеток.
            if allowed & 0b1111 != 0b1111 {
                for (k, (dx, dy)) in NB.iter().enumerate().skip(4) {
                    if blocked(mask, tx + dx, ty) || blocked(mask, tx, ty + dy) {
                        allowed &= !(1 << k);
                    }
                }
            }
            let mut best = u32::MAX;
            let mut best_k = DIR_NONE;
            while allowed != 0 {
                let k = allowed.trailing_zeros() as usize;
                allowed &= allowed - 1;
                // Сосед свободен ⇒ он в границах карты.
                let n = (t as usize).wrapping_add_signed(offsets[k]);
                let cn = cost[n];
                if cn < best {
                    best = cn;
                    best_k = k as u8;
                }
                let nc = cur + nb_cost(k);
                if nc < cn {
                    cost[n] = nc;
                    buckets[(nc as usize) & (NBUCKETS - 1)].push(n as u32);
                    queued += 1;
                }
            }
            if t != goal_idx {
                dir[t as usize] = best_k;
            }
        }
        cur += 1;
    }

    dir
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{Layer, Map, TAG_WATER, TAG_WATERBORDER};

    #[test]
    fn connectivity_spends_one_request_and_survives_snapshot_and_mask_changes() {
        use crate::map::{half_cell_center, TAG_BUILDING, TAG_NONE, TAG_WALL};
        use crate::snapshot::{load, save, state_hash};
        use crate::World;

        let mut map = Map::open(40, 10);
        for y in 0..map.half_height() {
            if y != 8 {
                map.set_tag_both(36, y, TAG_WALL);
            }
        }
        let from = map.half_idx(2, 8).unwrap();
        let to = map.half_idx(70, 8).unwrap();
        let mut w = World::new(1, map, crate::scenario::m1_classes());
        let flow = &mut w.scratch.flow;
        assert!(flow.prepare_connectivity(&w.map));
        assert!(flow.connected(from, to));
        assert_eq!(flow.budget, 0);
        assert_eq!(flow.keys_lru(), [CONNECTIVITY_KEY]);
        flow.set_requester(4);
        let start = half_cell_center(2, 8);
        let end = half_cell_center(70, 8);
        assert_eq!(flow.group_route(&w.map, start, end), RouteStep::Pending);
        let mut restored = load(&save(&w).unwrap()).unwrap();
        for run in [&mut w, &mut restored] {
            let flow = &mut run.scratch.flow;
            flow.begin_tick();
            assert!(flow.prepare_connectivity(&run.map));
            assert_eq!(flow.budget, FIELD_BUDGET);
            assert!(flow.connected(from, to));
            assert!(!flow.connected(from, run.map.half_idx(36, 7).unwrap()));
            flow.set_requester(4);
            assert!(matches!(
                flow.group_route(&run.map, start, end),
                RouteStep::Direction(_)
            ));
            for (before, after) in [
                (TAG_NONE, TAG_BUILDING),
                (TAG_BUILDING, TAG_NONE),
                (TAG_NONE, TAG_WALL),
                (TAG_WALL, TAG_NONE),
            ] {
                run.map.set_tag_both(36, 8, after);
                run.invalidate_passability_cells(&[(36, 8)], &[before], true);
                let flow = &mut run.scratch.flow;
                assert!(flow.keys_lru().is_empty());
                assert!(!flow.prepare_connectivity(&run.map));
                flow.begin_tick();
                flow.set_requester(4);
                assert!(flow.prepare_connectivity(&run.map));
                assert_eq!(flow.connected(from, to), after == TAG_NONE);
            }
        }
        assert_eq!(state_hash(&w), state_hash(&restored));
    }

    #[test]
    fn connectivity_does_not_evict_personal_fields_or_spend_twice() {
        use crate::map::half_cell_center;
        let map = Map::open(48, 8);
        let mut flow = FlowCache::default();
        let start = half_cell_center(2, 4);
        for key in 0..EXACT_CAP as i32 {
            flow.begin_tick();
            let goal = half_cell_center(70 + key, 4);
            assert!(matches!(
                flow.exact_route(&map, start, goal),
                RouteStep::Direction(_)
            ));
        }
        let original = flow.keys_lru();
        flow.begin_tick();
        assert!(flow.prepare_connectivity(&map));
        let mut restored = FlowCache::from_lru(flow.keys_lru(), Locomotion::Land);
        for cache in [&mut flow, &mut restored] {
            cache.begin_tick();
            assert!(cache.prepare_connectivity(&map));
            assert!(cache.prepare_connectivity(&map));
            assert_eq!(cache.budget, FIELD_BUDGET);
            assert_eq!(&cache.keys_lru()[..EXACT_CAP], &original);
            let goal = half_cell_center(78, 4);
            assert!(matches!(
                cache.exact_route(&map, start, goal),
                RouteStep::Direction(_)
            ));
            assert_eq!(&cache.keys_lru()[..EXACT_CAP - 1], &original[1..]);
            assert_eq!(cache.keys_lru()[EXACT_CAP - 1], CONNECTIVITY_KEY);
            assert_eq!(cache.keys_lru().len(), EXACT_CAP + 1);
        }
        assert_eq!(flow.keys_lru(), restored.keys_lru());
    }

    #[test]
    fn connectivity_matches_every_small_corner_mask() {
        use crate::map::TAG_TERRAIN;
        let mut map = Map::open(2, 2);
        let mut flow = FlowCache::default();
        for pattern in 0..(1 << 16) {
            for i in 0..16 {
                map.set_tag_both(
                    i % 4,
                    i / 4,
                    if pattern & (1 << i) == 0 {
                        0
                    } else {
                        TAG_TERRAIN
                    },
                );
            }
            flow.clear();
            flow.begin_tick();
            assert!(flow.prepare_connectivity(&map));
            let connected = flow.components.take().unwrap();
            for goal in 0..16 {
                let dir = flow.field(&map, goal);
                for (pos, &d) in dir.iter().enumerate() {
                    assert_eq!(
                        connected.linked(pos, goal as usize),
                        d != DIR_NONE || (pos == goal as usize && pattern & (1 << goal) == 0)
                    );
                }
            }
        }
    }

    #[test]
    fn full_field_matches_local_search_for_all_corner_masks() {
        // Всё поле помещается в окно любой цели. Локальная Дейкстра
        // проверяет шаги независимо, включая внешние края и ничьи.
        let mut map = Map::open(3, 2);
        let mut mask = CellMask::default();
        let mut buckets = vec![Vec::new(); NBUCKETS];
        let mut costs = Vec::new();
        for pattern in 0..256 {
            for (k, &(dx, dy)) in NB.iter().enumerate() {
                map.set_tag_both(
                    2 + dx,
                    2 + dy,
                    if pattern & (1 << k) == 0 {
                        0
                    } else {
                        crate::map::TAG_TERRAIN
                    },
                );
            }
            mask.rebuild(&map, crate::topology::land_passable);
            for goal in [0, 14, 23] {
                let full = compute(&mask, goal, &mut costs, &mut buckets);
                let local = compute_local(&mask, goal as i32 % 6, goal as i32 / 6, 0, &mut buckets);
                for (i, &d) in full.iter().enumerate() {
                    let x = i as i32 % 6 - local.x0;
                    let y = i as i32 / 6 - local.y0;
                    assert_eq!(
                        d,
                        local.dir[(y * LOCAL_SIDE + x) as usize],
                        "mask {pattern} goal {goal} cell {i}"
                    );
                }
            }
        }
    }

    #[test]
    fn exact_detour_keeps_the_full_group_cache_warm() {
        let map = Map::open(16, 16);
        let start = Map::tile_center(15, 15);
        let goal = |k: usize| Map::tile_center((k % 8) as i32, (k / 8) as i32);
        let mut host = FlowCache::default();
        let group_dirs: Vec<_> = (0..CAP)
            .map(|k| {
                host.begin_tick();
                let route = host.group_route(&map, start, goal(k));
                assert!(matches!(route, RouteStep::Direction(dir) if dir != V2::ZERO));
                assert_eq!(route, RouteStep::Direction(host.dir(&map, start, goal(k))));
                route
            })
            .collect();
        let group_keys = host.keys_lru();

        for k in CAP..CAP + EXACT_CAP + 1 {
            host.begin_tick();
            assert!(matches!(
                host.exact_route(&map, start, goal(k)),
                RouteStep::Direction(_)
            ));
            assert_eq!(host.group_route(&map, start, goal(k)), RouteStep::Pending);
            for (g, expected) in group_dirs.iter().enumerate() {
                assert_eq!(&host.group_route(&map, start, goal(g)), expected);
            }
            assert_eq!(host.budget, 0);
        }
        assert_eq!(host.cached(), CAP + EXACT_CAP);
        assert_eq!(
            host.keys_lru()
                .into_iter()
                .filter(|key| key & EXACT_FIELD == 0)
                .collect::<Vec<_>>(),
            group_keys
        );

        let mut restored = FlowCache::from_lru(host.keys_lru(), Locomotion::Land);
        for cache in [&mut host, &mut restored] {
            cache.begin_tick();
            let k = CAP + EXACT_CAP + 1;
            assert!(matches!(
                cache.group_route(&map, start, goal(k)),
                RouteStep::Direction(_)
            ));
            assert!(matches!(
                cache.exact_route(&map, start, goal(k - 1)),
                RouteStep::Direction(_)
            ));
            assert_eq!(
                cache.exact_route(&map, start, goal(k + 1)),
                RouteStep::Pending
            );
        }
        assert_eq!(host.keys_lru(), restored.keys_lru());
    }

    #[test]
    fn distant_slots_share_a_field_only_when_the_anchor_can_reach_them() {
        let mut map = Map::open(64, 32);
        for y in 0..32 {
            map.set_blocked(35, y, true);
        }
        let pos = Map::tile_center(4, 16);
        let mut cache = FlowCache::default();
        cache.begin_tick();
        // Обе цели в ячейке 32..40. Якорь справа, за сплошной стеной.
        assert_eq!(
            cache.shared_approach(&map, pos, Map::tile_center(34, 16)),
            None
        );
        assert_eq!(cache.budget, FIELD_BUDGET);
        assert_eq!(cache.cached(), 0);
        assert_eq!(
            cache.shared_approach(&map, pos, Map::tile_center(37, 16)),
            Some(RouteStep::Unreachable)
        );
        assert_eq!(cache.cached(), 1);
        assert_eq!(cache.budget, 0);
        assert_eq!(
            cache.shared_approach(&map, pos, Map::tile_center(38, 16)),
            Some(RouteStep::Unreachable)
        );
        assert_eq!(cache.cached(), 1);
    }

    #[test]
    fn personal_detour_can_leave_the_local_window_without_reversing() {
        use crate::map::{TAG_NONE, TAG_TERRAIN};
        use crate::scenario::{m1_classes, CLASS_PIKEMAN};
        use crate::{Order, World};

        let mut map = Map::open(64, 64);
        for y in 0..map.half_height() {
            for x in 0..map.half_width() {
                map.set_tag_both(x, y, TAG_TERRAIN);
            }
        }
        // Две ветки ведут к (72,72). К личному месту короче западная,
        // к якорю грубой ячейки — восточная.
        for (x0, y0, x1, y1) in [
            (46, 64, 54, 64),
            (46, 36, 46, 64),
            (46, 36, 72, 36),
            (72, 36, 72, 96),
            (54, 96, 72, 96),
            (54, 64, 54, 96),
            (72, 72, 76, 72),
            (76, 64, 76, 72),
        ] {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    map.set_tag_both(x, y, TAG_NONE);
                }
            }
        }
        let mut w = World::new(7, map, m1_classes());
        let start = V2::from_int(24, 32);
        let goal = V2::from_int(36, 32);
        let id = w.spawn(0, CLASS_PIKEMAN, start);
        w.unit_mut(id).unwrap().order = Order::Move {
            goal,
            field: V2::from_int(38, 32),
            loose_slot: true,
            arrived: false,
            attack: false,
            dir: V2::ZERO,
            landing: false,
            runaway: false,
        };
        w.step(&[]);
        let first = w.unit(id).unwrap().pos;
        assert_ne!(first, start);
        w.step(&[]);
        assert_ne!(w.unit(id).unwrap().pos, start, "возврат к границе окна");
        for _ in 0..1000 {
            w.step(&[]);
            let unit = w.unit(id).unwrap();
            assert!(!w.map.blocked_at(unit.pos));
            if matches!(unit.order, Order::Move { arrived: true, .. }) {
                assert_eq!(unit.pos, goal);
                return;
            }
        }
        panic!("личный обход не завершён");
    }

    #[test]
    fn separated_slots_progress_in_multiple_groups_without_rebuilding_each_tick() {
        use crate::scenario::{m1_classes, CLASS_PIKEMAN};
        use crate::snapshot::{load, save, state_hash};
        use crate::{Command, Order, World};

        // Первая стена закрывает прямой марш, вторая отделяет часть
        // личных мест от якоря приказа. Все шесть групп обходят обе стены.
        for (groups, size, attack) in [(1, 24, true), (6, 6, false)] {
            let mut map = Map::open(96, 96);
            for y in 9..87 {
                map.set_blocked(32, y, true);
                map.set_blocked(64, y, true);
            }
            let mut w = World::new(7, map, m1_classes());
            let mut commands = Vec::new();
            for group in 0..groups {
                let y = 18 + 9 * group;
                let units = (0..size)
                    .map(|i| w.spawn(0, CLASS_PIKEMAN, Map::tile_center(8 + i / 8, y - 4 + i % 8)))
                    .collect();
                commands.push(Command::Move {
                    units,
                    goal: Map::tile_center(65, y),
                    dir: V2::from_int(1, 0),
                    attack,
                });
            }
            w.step(&commands);
            assert_eq!(w.scratch.flow.cached(), 1);
            for _ in 1..20 {
                w.step(&[]);
            }
            // Все ключи прогреты. Снимок сохраняет порядок, но массивы
            // направлений восстанавливаются при первом обращении.
            let mut restored = load(&save(&w).unwrap()).unwrap();
            let mut waits = vec![0; w.units.len()];
            for _ in 20..2000 {
                let before: Vec<_> = w.units.iter().map(|u| u.pos).collect();
                w.step(&[]);
                restored.step(&[]);
                for (i, u) in w.units.iter().enumerate() {
                    assert!(!w.map.blocked_at(u.pos));
                    if matches!(u.order, Order::Move { arrived: false, .. }) && u.pos == before[i] {
                        waits[i] += 1;
                        assert!(waits[i] <= groups * 2, "повторное ожидание поля у {i}");
                    } else {
                        waits[i] = 0;
                    }
                }
                if w.units
                    .iter()
                    .all(|u| matches!(u.order, Order::Move { arrived: true, .. }))
                {
                    break;
                }
            }
            assert!(w
                .units
                .iter()
                .all(|u| matches!(u.order, Order::Move { arrived: true, .. })));
            assert_eq!(state_hash(&w), state_hash(&restored));
        }
    }

    #[test]
    fn group_move_detours_with_local_fields_and_survives_snapshot() {
        use crate::map::TAG_BUILDING;
        use crate::scenario::{m1_classes, CLASS_PIKEMAN};
        use crate::snapshot::{load, save, state_hash};
        use crate::{Command, Order, World};

        let mut map = Map::open(32, 32);
        for x in 24..=26 {
            for y in 17..=25 {
                map.set_tag(x, y, Layer::Units, TAG_BUILDING);
            }
        }
        let mut world = World::new(1, map, m1_classes());
        let units: Vec<_> = (0..16)
            .map(|i| world.spawn(0, CLASS_PIKEMAN, Map::tile_center(8 + i / 4, 9 + i % 4)))
            .collect();
        world.step(&[Command::Move {
            units: units.clone(),
            goal: Map::tile_center(17, 11),
            attack: false,
            dir: V2::from_int(1, 0),
        }]);
        let goals: Vec<_> = units
            .iter()
            .map(|&id| match world.unit(id).unwrap().order {
                Order::Move { goal, .. } => {
                    assert!(!world.map.blocked_at(goal));
                    goal
                }
                _ => panic!("Command::Move should assign a slot to every unit"),
            })
            .collect();
        for (i, goal) in goals.iter().enumerate() {
            assert!(!goals[..i].contains(goal));
        }

        let mut local_fields = world.scratch.flow.locals.len();
        for _ in 0..15 {
            world.step(&[]);
            assert_eq!(world.scratch.flow.cached(), 0);
            local_fields = local_fields.max(world.scratch.flow.locals.len());
        }
        let mut restored = load(&save(&world).unwrap()).unwrap();
        for _ in 15..600 {
            for run in [&mut world, &mut restored] {
                run.step(&[]);
                assert_eq!(run.scratch.flow.cached(), 0);
                local_fields = local_fields.max(run.scratch.flow.locals.len());
                for &id in &units {
                    let unit = run.unit(id).unwrap();
                    assert!(!run.map.blocked_at(unit.pos));
                }
            }
        }
        assert!(
            (2..=goals.len()).contains(&local_fields),
            "{local_fields} local fields"
        );
        eprintln!(
            "{} units, peak {local_fields} local fields and 0 full fields",
            units.len()
        );
        for (&id, &goal) in units.iter().zip(&goals) {
            let unit = world.unit(id).unwrap();
            assert_eq!(unit.pos, goal, "unit {id:?}, order {:?}", unit.order);
            assert!(matches!(unit.order, Order::Move { arrived: true, .. }));
        }
        assert_eq!(state_hash(&world), state_hash(&restored));
    }

    #[test]
    fn water_move_requests_run_on_both_ticks_with_or_without_land() {
        use crate::class::MEDIA_WATER;
        use crate::scenario::{m1_classes, CLASS_PIKEMAN};
        use crate::{Command, World};

        // N-K105. Фиксируем наблюдаемую работу кэшей за тик мира.
        // Выбор пакета progress/progress.inc/nothing.inc:117–129 идёт
        // по отдельному счётчику в 20 мс (objects.lib:63).
        let mut map = Map::open(64, 64);
        for z in 0..map.half_height() {
            for x in 0..64 {
                map.set_tag_both(x, z, TAG_WATER);
            }
        }
        let mut classes = m1_classes();
        let mut boat = classes[CLASS_PIKEMAN as usize].clone();
        boat.media = MEDIA_WATER;
        let ship = classes.len() as u16;
        classes.push(boat);
        for tick in 0..=1 {
            for with_land in [false, true] {
                let mut world = World::new(7, map.clone(), classes.clone());
                for _ in 0..tick {
                    world.step(&[]);
                }
                let mut commands = Vec::new();
                for (class, x) in [(CLASS_PIKEMAN, 48), (ship, 8), (ship, 16)] {
                    if class == CLASS_PIKEMAN && !with_land {
                        continue;
                    }
                    let id = world.spawn(0, class, Map::tile_center(x, 4));
                    commands.push(Command::Move {
                        units: vec![id],
                        goal: Map::tile_center(x, 52),
                        dir: V2::from_int(0, 1),
                        attack: false,
                    });
                }
                world.step(&commands);
                assert_eq!(world.scratch.flow.cached(), usize::from(with_land));
                assert_eq!(world.scratch.flow_water.cached(), 2);
            }
        }
    }

    #[test]
    fn shared_water_requests_spend_one_field_per_tick() {
        let mut map = Map::open(40, 40);
        for y in 0..map.half_height() {
            for x in 0..COARSE_HALF {
                map.set_tag_both(x, y, TAG_WATER);
            }
        }
        let mut water = FlowCache::default();
        water.use_water();
        let start = Map::tile_center(1, 1);
        let first = Map::tile_center(2, 25);
        let second = Map::tile_center(2, 33);
        water.begin_tick();
        assert_ne!(water.dir_shared(&map, start, first), V2::ZERO);
        // Соседняя личная цель в той же ячейке пользуется готовым полем.
        assert_ne!(
            water.dir_shared(&map, start, Map::tile_center(3, 25)),
            V2::ZERO
        );
        assert_eq!(water.dir_shared(&map, start, second), V2::ZERO);
        assert_eq!(water.cached(), 1);
        water.begin_tick();
        assert_ne!(water.dir_shared(&map, start, second), V2::ZERO);
        assert_eq!(water.cached(), 2);

        // Суша не должна строить пустые поля к каждой точке в озере.
        let mut land = FlowCache::default();
        let shore = Map::tile_center(10, 1);
        for goal in [first, second] {
            assert_eq!(land.dir_shared(&map, shore, goal), V2::ZERO);
        }
        assert_eq!(land.cached(), 0);
        assert_eq!(land.budget, FIELD_BUDGET);
    }

    #[test]
    fn water_zero_direction_alone_cannot_confirm_an_empty_track() {
        let mut map = Map::open(32, 32);
        for z in 0..map.half_height() {
            for x in 0..map.half_width() {
                if x != 32 {
                    map.set_tag_both(x, z, TAG_WATER);
                }
            }
        }
        let mut cache = FlowCache::default();
        cache.use_water();
        let pos = Map::tile_center(4, 4);
        let other_side = Map::tile_center(24, 4);
        let outside = Map::tile_center(32, 4);
        for goal in [pos, other_side, outside] {
            assert_eq!(cache.dir(&map, pos, goal), V2::ZERO);
        }
        assert_eq!(
            cache.exact_route(&map, pos, pos),
            RouteStep::Direction(V2::ZERO)
        );
        assert_eq!(
            cache.exact_route(&map, pos, outside),
            RouteStep::Unreachable
        );
        cache.clear();
        cache.begin_tick();
        assert!(matches!(
            cache.exact_route(&map, pos, Map::tile_center(4, 25)),
            RouteStep::Direction(_)
        ));
        assert_eq!(cache.exact_route(&map, pos, other_side), RouteStep::Pending);
        cache.begin_tick();
        assert_eq!(
            cache.exact_route(&map, pos, other_side),
            RouteStep::Unreachable
        );
    }

    #[test]
    fn water_anchor_tracks_the_ship_mask_at_the_coast() {
        let mut map = Map::open(40, 40);
        // Узкий канал рядом с сухим центром грубой ячейки.
        let x = COARSE_HALF / 2 + 1;
        for y in 0..map.half_height() {
            map.set_tag_both(x, y, TAG_WATER);
        }
        let mut water = FlowCache::default();
        water.use_water();
        let start = crate::map::half_cell_center(x, 1);
        let y = COARSE_HALF * 2 + COARSE_HALF / 2;
        let goal = crate::map::half_cell_center(x, y - 1);
        water.begin_tick();
        assert_ne!(water.dir_shared(&map, start, goal), V2::ZERO);
        assert_eq!(
            water.anchor(&map, x, y - 1),
            map.half_idx(x, y).map(|i| i as u32)
        );

        // Вода стала берегом. Для суши обе метки непроходимы.
        map.set_tag_both(x, y, TAG_WATERBORDER);
        water.invalidate_cells(&map, &[(x, y)], &[TAG_WATER]);
        water.begin_tick();
        assert_ne!(water.dir_shared(&map, start, goal), V2::ZERO);
        assert_eq!(
            water.anchor(&map, x, y - 1),
            map.half_idx(x, y - 1).map(|i| i as u32)
        );
    }

    #[test]
    fn restored_keys_preserve_budget_and_invalidate_before_first_use() {
        let map = Map::open(40, 40);
        let start = Map::tile_center(1, 1);
        let goal = Map::tile_center(32, 32);
        let mut host = FlowCache::default();
        let expected = host.dir_shared(&map, start, goal);
        assert_ne!(expected, V2::ZERO);
        let mut restored = FlowCache::from_lru(host.keys_lru(), Locomotion::Land);
        let mut cleared = restored.clone();
        cleared.invalidate_cells(&map, &[], &[]);
        assert_eq!(cleared.cached(), 0);

        // Занять весь бюджет другим полем. Потеря ключа на загрузке
        // заставила бы идти прямо (ZERO), как у контрольного пустого кэша.
        for cache in [&mut host, &mut restored, &mut cleared] {
            cache.begin_tick();
            cache.dir_shared(&map, start, Map::tile_center(1, 32));
            assert_eq!(cache.budget, 0);
        }
        assert_eq!(cleared.dir_shared(&map, start, goal), V2::ZERO);
        assert_eq!(host.dir_shared(&map, start, goal), expected);
        assert_eq!(restored.dir_shared(&map, start, goal), expected);
        assert_eq!(host.keys_lru(), restored.keys_lru());
    }

    #[test]
    fn restored_full_cache_evicts_the_same_key_after_direct_moves() {
        let map = Map::open(16, 16);
        let start = Map::tile_center(15, 15);
        let goal = |k: usize| Map::tile_center((k % 8) as i32, (k / 8) as i32);
        let mut host = FlowCache::default();
        for k in 0..CAP {
            host.dir(&map, start, goal(k));
        }
        host.dir(&map, start, goal(0));
        let before = host.keys_lru();
        let mut restored = FlowCache::from_lru(before.clone(), Locomotion::Land);
        for cache in [&mut host, &mut restored] {
            cache.dir(&map, start, goal(2));
            assert_eq!(cache.cached(), CAP);
            assert!(cache.fields.contains_key(&before[0]));
            cache.dir(&map, start, goal(CAP));
            assert_eq!(cache.cached(), CAP);
            assert!(!cache.fields.contains_key(&before[0]));
        }
        assert_eq!(host.keys_lru(), restored.keys_lru());
    }

    #[test]
    fn snapshot_and_views_preserve_both_movement_layers() {
        use crate::snapshot::{load, save, state_hash};
        let mut map = Map::open(32, 32);
        for x in 0..16 {
            for y in 0..map.half_height() {
                map.set_tag_both(x, y, crate::map::TAG_WATER);
            }
        }
        let mut host = crate::World::new(1, map, crate::scenario::m1_classes());
        let mut dst = host.view_clone();
        let (p, g) = (Map::tile_center(3, 1), Map::tile_center(3, 28));
        host.scratch.flow_water.use_water();
        let expected = host.scratch.flow_water.dir(&host.map, p, g);
        assert_ne!(expected, V2::ZERO);
        host.scratch
            .flow
            .dir(&host.map, Map::tile_center(20, 1), Map::tile_center(25, 28));
        assert_ne!(state_hash(&host), state_hash(&dst));
        host.view_clone_into(&mut dst);
        for mut copy in [load(&save(&host).unwrap()).unwrap(), host.view_clone(), dst] {
            assert_eq!(host, copy);
            assert_eq!(state_hash(&host), state_hash(&copy));
            copy.scratch.flow_water.use_water();
            assert_eq!(copy.scratch.flow_water.cached(), 1);
            assert_eq!(copy.scratch.flow_water.dir(&copy.map, p, g), expected);
            assert_eq!(state_hash(&host), state_hash(&copy));
        }
    }

    /// Точечное обесценивание обязано оставить кэш В ТОЧНОСТИ таким, каким
    /// его дал бы честный пересчёт с нуля: маска — бит в бит, уцелевшие
    /// локальные поля — направление в направление, уцелевшие якоря — те же
    /// клетки. Иначе юнит пойдёт по карте, которой больше нет.
    #[test]
    fn point_invalidation_leaves_a_cache_equal_to_a_fresh_one() {
        let mut map = Map::open(40, 40);
        let mut a = FlowCache::default();
        // Цели: ближняя (полуклетка 20,20) и дальняя (70,70). Окно
        // локального поля — LOCAL_SIDE вокруг цели.
        let near = Map::tile_center(10, 10);
        let far = Map::tile_center(35, 35);
        for g in [near, far] {
            a.begin_tick();
            // < 12 тайлов до цели — считается ЛОКАЛЬНОЕ поле.
            let p = g + V2::new(Fx::from_num(2), Fx::ZERO);
            a.dir_shared(&map, p, g);
            // И полнокарточное поле к якорю грубой ячейки той же цели.
            a.begin_tick();
            a.dir_shared(&map, Map::tile_center(1, 1), g);
        }
        assert_eq!(a.locals.len(), 2, "локальных полей должно быть два");
        assert!(a.cached() > 0, "полнокарточное поле не посчиталось");

        // «Постройка»: занять полуклетки 60..64 — они внутри окна дальней
        // цели (46..95) и вне окна ближней (−4..44).
        let cells: Vec<(i32, i32)> = (60..64)
            .flat_map(|x| (60..64).map(move |y| (x, y)))
            .collect();
        let old: Vec<u8> = cells
            .iter()
            .map(|&(x, y)| map.tag(x, y, Layer::Units))
            .collect();
        for &(x, y) in &cells {
            map.add_occupancy_tagged(x, y, 1, false);
        }
        a.invalidate_cells(&map, &cells, &old);

        assert_eq!(a.cached(), 0, "полнокарточные поля обязаны уйти все");
        assert_eq!(
            a.locals.len(),
            1,
            "уйти обязано ровно одно локальное поле — то, чьё окно задето"
        );

        // Маска: бит в бит с честной пересборкой по всей карте.
        let mut fresh = CellMask::default();
        fresh.rebuild(&map, |t| crate::map::tag_passable(t, Locomotion::Land));
        for y in 0..map.half_height() {
            for x in 0..map.half_width() {
                assert_eq!(
                    a.mask.get(x, y),
                    fresh.get(x, y),
                    "маска разошлась в полуклетке ({x}, {y})"
                );
            }
        }

        // Уцелевшие локальные поля: те же направления, что даёт пересчёт.
        let mut buckets = vec![Vec::new(); NBUCKETS];
        let w = map.half_width();
        for (&key, f) in a.locals.iter() {
            let (gx, gy) = (key as i32 % w, key as i32 / w);
            let r = compute_local(&fresh, gx, gy, 0, &mut buckets);
            assert_eq!((f.x0, f.y0), (r.x0, r.y0), "окно поля цели ({gx}, {gy})");
            assert_eq!(f.dir, r.dir, "уцелевшее поле цели ({gx}, {gy}) устарело");
        }

        // Уцелевшие якоря: те же клетки, что даёт пересчёт с нуля.
        let cw = w.div_euclid(COARSE_HALF) + 1;
        let mut b = FlowCache::default();
        let keys: Vec<(u32, Option<u32>)> = a.anchors.iter().map(|(k, v)| (*k, *v)).collect();
        for (key, want) in keys {
            let (cx, cy) = (key as i32 % cw, key as i32 / cw);
            let got = b.anchor(&map, cx * COARSE_HALF, cy * COARSE_HALF);
            assert_eq!(got, want, "якорь грубой ячейки ({cx}, {cy}) устарел");
        }
    }

    /// Правка проходимости на СУШЕ водному кэшу почти безразлична: уцелеть
    /// обязаны ЛОКАЛЬНЫЕ поля и якоря вне правки (тег 80 для корабля
    /// непроходим, как и рельеф до него). Полнокарточные поля в этот список
    /// НЕ входят: их гасит любой вызов `invalidate_cells` — так же, как их
    /// гасил прежний `clear`, потому что бюджет делает наличие поля
    /// наблюдаемым.
    #[test]
    fn a_house_on_land_keeps_the_water_locals_and_anchors() {
        let mut map = Map::open(40, 40);
        for hz in 0..map.half_height() {
            for hx in 0..20 {
                map.set_tag_both(hx, hz, crate::map::TAG_WATER);
            }
        }
        let mut a = FlowCache::default();
        a.use_water();
        let g = Map::tile_center(5, 5);
        a.begin_tick();
        a.dir_shared(&map, g + V2::new(Fx::from_num(2), Fx::ZERO), g);
        assert_eq!(a.locals.len(), 1);
        // Дальний запрос по воде: полнокарточное поле и якорь грубой ячейки
        // цели (полуклетка (10,10) — ячейка (0,0), правка ляжет в (3,3)).
        a.begin_tick();
        a.dir_shared(&map, Map::tile_center(5, 30), g);
        assert!(a.cached() > 0, "полнокарточное поле не посчиталось");
        let anchors_before: Vec<(u32, Option<u32>)> =
            a.anchors.iter().map(|(k, v)| (*k, *v)).collect();
        assert!(!anchors_before.is_empty(), "якорь не посчитался");

        let cells: Vec<(i32, i32)> = (60..64)
            .flat_map(|x| (60..64).map(move |y| (x, y)))
            .collect();
        let old: Vec<u8> = cells
            .iter()
            .map(|&(x, y)| map.tag(x, y, Layer::Units))
            .collect();
        for &(x, y) in &cells {
            map.add_occupancy_tagged(x, y, 1, false);
        }
        a.invalidate_cells(&map, &cells, &old);
        assert_eq!(a.locals.len(), 1, "водное локальное поле выброшено зря");
        let anchors_after: Vec<(u32, Option<u32>)> =
            a.anchors.iter().map(|(k, v)| (*k, *v)).collect();
        assert_eq!(
            anchors_after, anchors_before,
            "якорь вне правки выброшен зря"
        );
        assert_eq!(
            a.cached(),
            0,
            "полнокарточные поля обязан гасить любой вызов: наличие поля наблюдаемо через бюджет"
        );
    }
}
