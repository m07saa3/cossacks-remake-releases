//! Добыча ресурсов крестьянами: объекты ресурсов и цикл
//! «идти к ресурсу → бить → идти на склад → сдать».
//!
//! Реверс (пути от `data\` Steam-копии):
//!
//! * приказ `gc_obj_order_type_gainres = 3` (dmscript.global:633), цикл —
//!   `_unit_TryExtractResource` (lib/unit.script:9669-9897): три ветки по
//!   результату `_unit_CheckReturnToStorehouse` (unit.script:9653-9665) —
//!   «не полон» (идти к ресурсу / бить), «полон» (идти на склад / сдать),
//!   «недоступно» (приказ снимается);
//! * НОША СЧИТАЕТСЯ В УДАРАХ, а не в единицах ресурса:
//!   `gc_resource_hitsneeded_food/wood/stone = 22/14/20`
//!   (dmscript.global:799-801, `_res_GetHitsNeeded` — res.script:348-358);
//! * за сдачу игроку начисляется
//!   `portion[res] * resefficiency / 100` (целочисленно,
//!   `_unit_GetPeasantAddResToPlayerAmountByIndex`, unit.script:9557-9561);
//!   `gc_obj_resource_portion_food/wood/stone = 45/28/40`
//!   (dmscript.global:803-806), `resefficiency` стартует со 100
//!   (player.script:109);
//! * удар отнимает 1 hp у объекта ресурса и добавляет 1 к `resamount`
//!   (`units/unit.inc/onaclanimationreachedwork.inc:33-50`); дерево при hp=0
//!   умирает (там же:34-35), камень заводится с hp = 10 000 000 и не
//!   кончается (`env/env.inc/initial.inc:94-97`);
//! * дотянуться до ресурса: `gc_obj_extract_*_radiusmax` = 80/40/50 px для
//!   food/wood/stone (dmscript.global:680-682; px→тайлы делением на 53.3333);
//! * сдача мгновенная, в радиусе `gc_gameplay_resourceDropRadiusSqr = 0.5`
//!   (то есть 0.7071 тайла) от ТОЧКИ РЕСУРСА склада — `objprop.resourcePoint`
//!   из `objcustom.cfg`, а не от центра и не от контура; локальная константа
//!   ЗАТЕНЯЕТ глобальную `gc_gameplay_resourceDropRadius = 3`
//!   (dmscript.global:210), которая к сдаче отношения не имеет
//!   (unit.script:9702-9713);
//! * склад выбирается ближайший среди зданий с `resourcebase[restype]` и
//!   `bbuilt` (`_unit_GetNearestStorehouse`, unit.script:9574-9604);
//! * одновременных добытчиков на объекте: food 3, wood 2, stone 3
//!   (`gc_gameplay_resource_maxattackers_*`, dmscript.global:222-225,
//!   применяется в unit.script:9860-9874);
//! * **приказ добычи цели не несёт** (`itrghnd = 0`, unit.script:5546): в нём
//!   только точка клика и вид ресурса, а конкретный объект каждый крестьянин
//!   выбирает сам, каждый тик — сначала радиусом 6, затем 13.5 с резервом
//!   (miscext.script:289-304), потом переспрашивает у самой цели радиусом
//!   1.5…12 (unit.script:9819-9832). Формула выбора и её два бага — в
//!   [`search_resource`]. Спека: `docs/spec/wood-stone-gathering.md` §3.3-3.6.
//!
//! # Осознанные расхождения (см. docs/design/m4-economy.md)
//!
//! 1. Темп ударов оригинала задаёт длина цикла анимации (движок). Берём
//!    длины из `data/animations/aaf/pea*.aaf` и переводим кадры (1/32 с) в
//!    тики: workwood/workstone 18 кадров → 11 тиков, workfood 22 → 14.
//! 2. Точка сдачи (`ResourcePoint` из `data/game/var/objcustom.cfg`) теперь
//!    импортирована и работает как в оригинале ([`drop_point`]). Осталось
//!    одно: у класса, собранного руками (тесты, сценарии), данных нет, и
//!    точкой сдачи служит [`approach_point`] по контуру.
//! 3. Порядок обхода кандидатов и порядок бросков `Rng` — наши: у оригинала
//!    список ячейки идёт в порядке рождения объектов, а `random` бросается
//!    движком. Побитового совпадения потока ГПСЧ с оригиналом не бывает по
//!    определению; наш обход детерминирован (сортировка по индексу узла +
//!    случайный старт), броски перечислены в [`search_resource`].
//! 4. Жизненный цикл поля пшеницы вынесен в [`crate::field`], доход шахт — в
//!    [`crate::mine`]: здесь остался только цикл «ходка крестьянина».

use crate::building::{Building, BuildingId};
use crate::class::NUM_RESOURCES;
use crate::fx::{Fx, V2};
use crate::map::Map;
use crate::world::{NodeId, Order, World};
use serde::{Deserialize, Serialize};

/// Индексы ресурсов ядра — порядок SetObjBasePrice (unit.script:493):
/// food, wood, stone, gold, iron, coal. В скриптах они же 1..6
/// (`gc_resource_type_*`, dmscript.global:791-797).
pub const RES_FOOD: u8 = 0;
pub const RES_WOOD: u8 = 1;
pub const RES_STONE: u8 = 2;
pub const RES_GOLD: u8 = 3;
pub const RES_IRON: u8 = 4;
pub const RES_COAL: u8 = 5;

/// Ударов до полной ноши (dmscript.global:799-801; для прочих ресурсов
/// `_res_GetHitsNeeded` даёт 10, но крестьянин их не добывает).
pub const HITS_NEEDED: [u16; NUM_RESOURCES] = [22, 14, 20, 10, 10, 10];

/// Сколько ресурса приносит полная ноша (dmscript.global:803-806;
/// `_unit_GetPeasantResPortion` по умолчанию 20 — unit.script:9544-9553).
pub const PORTION: [i64; NUM_RESOURCES] = [45, 28, 40, 20, 20, 20];

/// Одновременных добытчиков на объекте (dmscript.global:222-225).
/// Для золота/железа/угля стоит `gc_gameplay_resource_maxattackers_none = 4`
/// (dmscript.global:222), но эти слоты мертвы: залежь крестьянами не
/// добывается вовсе — над ней строят шахту ([`crate::mine`]).
pub const MAX_GATHERERS: [u8; NUM_RESOURCES] = [3, 2, 3, 4, 4, 4];

/// `maxsto` — сколько крестьян может быть ПРИПИСАНО к объекту, то есть идти к
/// нему или ждать очереди (`stolist`, unit.script:4090-4112): none 7, food 4,
/// wood 3, stone 7. Для золота/железа/угля берётся ветка `none` (крестьянин их
/// не добывает вовсе). Потолок мягкий: он лишь отсекает объект при ВЫБОРЕ,
/// уже приписанного крестьянина никто не снимает.
pub const MAX_ATTACHED: [u8; NUM_RESOURCES] = [4, 3, 7, 7, 7, 7];

/// `gc_resource_type_none` в роли «ЛЮБОЙ ресурс»: с ним
/// `_unit_SearchResourceInRadius` собирает еду, дерево и камень разом
/// (`bincludefood/wood/stone := (restype = none) or …`, unit.script:4113), а
/// залежи не берёт никогда (`bincludemines = False` там же). У оригинала
/// сентинел — ноль (dmscript.global:791), у нас нулём занят [`RES_FOOD`],
/// поэтому 255. Единственный вход — поиск ресурса у точки сбора при рождении
/// крестьянина ([`rally_resource`]).
pub const RES_ANY: u8 = 255;

/// Ветка `restype = none` таблицы лимитов (unit.script:4090-4096):
/// `maxatt = gc_gameplay_resource_maxattackers_none = 4` (dmscript.global:222),
/// `maxsto = 7`, `midatt = 1` — как у прочих видов.
const MAX_GATHERERS_ANY: u8 = 4;
const MAX_ATTACHED_ANY: u8 = 7;

/// `midatt` — с какого числа работников включается штраф в score
/// (unit.script:4093-4110: у всех видов 1).
const MID_ATT: u16 = 1;

/// Радиус поиска ресурса у точки сбора при рождении крестьянина —
/// `gc_obj_rally_resource_searchradius = 1.5` тайла (dmscript.global:661).
/// Вторая попытка идёт тем же радиусом ×1.5 = 2.25 и с резервом
/// (unit.script:4288-4290).
const RALLY_SEARCH_RADIUS_NUM: i64 = 3; // 1.5 = 3/2

/// Радиус второй попытки поиска по приказу: `gc_obj_res_searchradius*2.25`
/// (miscext.script:295). Идёт с «резервом» — берёт даже переполненный объект.
const SEARCH_RADIUS_WIDE_NUM: i64 = 27; // 13.5 = 27/2

/// Радиус пере-поиска «на месте»: `gc_obj_res_searchradius*0.25`
/// (unit.script:9821).
const RESEARCH_RADIUS_NUM: i64 = 3; // 1.5 = 3/2

/// Потолок радиуса пере-поиска у застоявшегося: `gc_obj_res_searchradius*2`
/// (unit.script:9826).
const RESEARCH_RADIUS_MAX: i64 = 12;

/// Порог «стоит» — `standtime > 0.1` с (unit.script:4053), 0.1 с = 2 тика.
const STAND_TICKS: u16 = 2;

/// Порог «застоялся»: `standtime >= 9` с (unit.script:9822) = 180 тиков.
const STUCK_TICKS: u16 = 180;

/// Приказ снимается после `standtime > 59` с без цели (unit.script:9831)
/// = 1180 тиков.
const GIVE_UP_TICKS: u16 = 1180;

/// `gc_obj_res_searchwaitrnd = 0.65` (dmscript.global:663): стоящий крестьянин
/// вообще ищет замену лишь в 65 % тиков (unit.script:4053-4059).
const SEARCH_CHANCE_PERCENT: u64 = 65;

/// `bskipcheck := random > 0.75` (unit.script:4114) — 25 % вызовов.
const SKIP_CHECK_ONE_IN: u64 = 4;

/// «Застоялся» может сработать и случайно: `random > 0.9` (unit.script:9822)
/// — 10 % тиков.
const WIDEN_ONE_IN: u64 = 10;

/// Тиков между ударами. Оригинал бьёт по событию конца цикла анимации
/// (`OnAclAnimationReachedWork`, animations/acl/peasant.acl:2141-2166);
/// длины циклов — `animations/aaf/pea*.aaf`: workfood 22 кадра,
/// workwood 18, workstone 18. Кадр = 1/32 с, тик = 1/20 с ⇒ ×20/32.
pub const HIT_TICKS: [u16; NUM_RESOURCES] = [14, 11, 11, 11, 11, 11];

/// Радиус «дотянуться до ресурса» в пикселях
/// (`gc_obj_extract_*_radiusmax`, dmscript.global:680-682).
const EXTRACT_PX: [i64; NUM_RESOURCES] = [80, 40, 50, 50, 50, 50];

/// Радиус поиска следующего объекта того же вида
/// (`gc_obj_res_searchradius = 6`, dmscript.global:662).
const SEARCH_RADIUS: i64 = 6;

/// Запас ресурса «камня» — практически бесконечный (env/env.inc/initial.inc:96).
pub const STONE_HITS: i64 = 10_000_000;

/// px → тайлы: 1 тайл = 160/3 px (gc_pixels_to_tile, dmscript.global:172).
fn px_to_tiles(px: i64) -> Fx {
    Fx::from_num(px * 3) / Fx::from_num(160)
}

/// Радиус добычи вида ресурса, мировые единицы.
pub fn extract_radius(kind: u8) -> Fx {
    px_to_tiles(EXTRACT_PX[kind as usize % NUM_RESOURCES])
}

/// Квадрат радиуса сдачи: `gc_gameplay_resourceDropRadiusSqr = 0.5`
/// (локальная константа, unit.script:9704).
pub fn drop_radius_sq() -> Fx {
    Fx::ONE / 2
}

/// Объект ресурса на карте: дерево, камень, поле пшеницы, залежь.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceNode {
    pub generation: u32,
    pub alive: bool,
    /// Индекс ресурса (RES_*).
    pub kind: u8,
    /// ПОРОДА объекта — индекс таблицы `data::patterns::ENV_ART`; `0` =
    /// неизвестна. Оригинал ставит штампом не «дерево вообще», а конкретный
    /// объект (`pine1`, `spruce1`, `firsmall1`, `stones3`), и меш с текстурой
    /// у них разные. Ядру порода не нужна ни для одного правила — она едет
    /// здесь потому, что её выбирает ГЕНЕРАТОР карты, а генератор работает
    /// один раз на хосте: вывести породу заново на клиенте не из чего.
    ///
    /// Индексом, а не строкой: узлов на карте тысячи, узел лежит в снапшоте и
    /// в state-hash, а таблица одна на всю игру.
    #[serde(default)]
    pub art: u16,
    /// Исходные оси объекта штампа (N-K137). Не влияют на добычу и коллизию.
    pub matrix: Option<data::patterns::StampMatrix>,
    pub pos: V2,
    /// `TRes.hp` оригинала. У дерева и камня это ЧИСЛО УДАРОВ (удар снимает
    /// ровно 1, onaclanimationreachedwork.inc:33-45), у поля — запас в
    /// единицах (25000, удар снимает `resdec`, там же:24-26).
    pub hits: i64,
    /// Жизненный цикл поля пшеницы; `None` — обычный объект ресурса
    /// (дерево, камень) либо залежь золота/железа/угля.
    #[serde(default)]
    pub field: Option<crate::field::Field>,
    /// `TRes.resgrid` (`dmscript.global:1786`) — ячейка решётки окружения,
    /// вычисленная ОДИН РАЗ при рождении (`_res_ResGridAdd`,
    /// `res.script:80-104`) и не пересчитываемая никогда. `None` = `-1`
    /// оригинала: объект стоит на непроходимом тайле (`GetMapCollisionTag(x,
    /// z, False) <> 0`, `res.script:87`) либо вне решётки — тогда он невидим
    /// для ВСЕХ радиусных запросов по окружению: крестьянин его не найдёт и
    /// постановке здания он не помешает.
    ///
    /// Это состояние, а не производное: тайл может стать непроходимым уже
    /// ПОСЛЕ рождения объекта (рядом встало здание), и оригинал в этом случае
    /// объект из решётки не выкидывает.
    #[serde(default)]
    pub grid_cell: Option<(i32, i32)>,
    /// Дерево срублено «в ноль» и стало ПНЁМ (`hp = 0` → `essential_death` →
    /// `env/env.inc/ontagstates.inc:50-78`): меняются меш и материал, гаснет
    /// инерция столкновений — и **всё**. Объект не уничтожается, из ресурсной
    /// решётки не выходит, `brised` остаётся `True`, работники не
    /// разгоняются (`SendPeasantsToNextRes` зовётся только веткой поля,
    /// `:84`), а `hp` следующим ударом уходит в −1 и смерть (строгое `= 0`,
    /// `onaclanimationreachedwork.inc:34`) больше не срабатывает.
    ///
    /// То есть пень — валидное дерево с бесконечным запасом. Копируем по
    /// коду: провизорное решение владельца (ADR-0011 «сомневаешься —
    /// наследуй»), вопрос «так ли это в живой игре» — в
    /// `docs/port/questions.md`, спека §7 п. 1.
    #[serde(default)]
    pub stump: bool,
}

impl ResourceNode {
    /// `TRes.brised` — можно ли добывать и выбирать автопоиском
    /// (res.script:34: у дерева и камня всегда True; у поля — только пока
    /// оно созрело, ontagstates.inc:110).
    pub fn raised(&self) -> bool {
        match &self.field {
            Some(f) => f.raised(),
            None => true,
        }
    }

    /// Залежь золота/железа/угля: не истощается и крестьянами не добывается —
    /// её «добывает» шахта (спека §3.3).
    pub fn is_deposit(&self) -> bool {
        matches!(self.kind, RES_GOLD | RES_IRON | RES_COAL)
    }
}

/// НОША юнита: `TObj.restype` + `TObj.resamount` оригинала
/// (`unit.script:2687-2688` — при рождении `none`/0).
///
/// Живёт НА ЮНИТЕ, а не в приказе, и это принципиально: крестьянин, которому
/// посреди ходки дали «идти сюда», продолжает нести бревно (тег ресурса
/// ставится из `arg_obj.restype`, когда `resamount > 0`,
/// `settagstates.inc:123-131`, отсюда `walkwood`/`idlewood`), а вернувшись к
/// тому же виду ресурса — досчитывает ношу с того же места (`unit.script:5541-5545`:
/// `resamount := 0` ТОЛЬКО при смене `restype`).
///
/// Считается в УДАРАХ (`resamount := resamount+1`,
/// `onaclanimationreachedwork.inc:50`), потолок — [`HITS_NEEDED`] по виду
/// (`unit.script:9657-9661`). На сдаче обнуляется вместе с видом
/// (`unit.script:9712-9713`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Carry {
    /// Вид ресурса в руках; `None` = `gc_resource_type_none` (руки пусты).
    /// Бывает `Some` при `amount = 0` — это «взялся за камень, но ещё не
    /// ударил» (`unit.script:5543-5544`).
    pub kind: Option<u8>,
    /// Набитых ударов, 0..=`HITS_NEEDED[kind]`.
    pub amount: u16,
}

impl Carry {
    /// Пусто — `restype = none`, `resamount = 0`.
    pub const NONE: Carry = Carry {
        kind: None,
        amount: 0,
    };

    /// Ноша того же вида, что и новый приказ добычи (`unit.script:5541`).
    pub fn same_kind(&self, kind: u8) -> bool {
        self.kind == Some(kind)
    }

    /// Вид ресурса, КОТОРЫЙ ВИДНО в анимации: тег ресурса оригинал
    /// ставит только при `resamount > 0` (`settagstates.inc:123`).
    pub fn shown(&self) -> Option<u8> {
        self.kind.filter(|_| self.amount > 0)
    }

    /// Ноша полна — пора на склад (`unit.script:9658`).
    pub fn full(&self) -> bool {
        match self.kind {
            Some(k) => self.amount >= HITS_NEEDED[k as usize % NUM_RESOURCES],
            None => false,
        }
    }
}

/// Фаза добытчика — часть [`Order::Gather`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GatherPhase {
    /// Идём к объекту ресурса и бьём.
    ToNode,
    /// Ноша полна — идём на склад и сдаём.
    ToStore {
        /// СКЛАД ХОДКИ — `STO` юнита на время сдачи (`_unit_SetSTO`,
        /// unit.script:9623 и :9641).
        ///
        /// Оригинал при ЖИВОМ складе заново его не ищет:
        /// `_unit_DoReturnToStorehouse` (unit.script:9608-9649) начинает с
        /// `bDoSearch := True` (`:9611`), но, найдя в `STO` живое здание
        /// нужного класса (`:9613` — объект, `:9616` — `bbuilding`, `:9618` —
        /// usage `storage`/`mill`/`center`, `:9620` — `not bdead`), гасит
        /// флаг (`:9622`) и лишь переставляет точку сдачи ТОГО ЖЕ склада
        /// (`_unit_SetSTP`, `:9626`). Пере-поиск идёт только под
        /// `if (bDoSearch)` (`:9633`, `_unit_GetNearestStorehouse` на `:9635`),
        /// то есть когда склад умер или его ещё не выбрали. Ни `bbuilt`, ни
        /// владелец в условии залипания не участвуют: `bbuilt` смотрит только
        /// поиск (`:9589`), а владельца — фаза сдачи (`:9690`).
        ///
        /// [`None`] — склада на момент наполнения ноши не нашлось; тогда
        /// поиск идёт каждый тик, как под `bDoSearch`.
        store: Option<BuildingId>,
    },
}

/// Занятость объектов ресурса: `attlist` (бьют прямо сейчас) и `stolist`
/// (приписаны — идут к объекту или ждут очереди), слоты 1-2 аргументов
/// стейт-машины ресурса (dmscript.global:831-834).
///
/// В оригинале это ДВА СПИСКА НА ОБЪЕКТЕ, у нас — счётчики, выведенные из
/// приказов юнитов в начале тика и обновляемые по ходу обхода. Причина:
/// списки на объекте — дублирующее состояние, которое обязано попасть в
/// снапшот и умеет разъезжаться с правдой (юнит умер, приказ сменился,
/// объект снесли); счётчики же по определению совпадают с приказами.
/// Наблюдаемое поведение то же: `_unit_SetSTO` в оригинале снимает юнита из
/// обоих списков прежней цели ровно тогда, когда мы уменьшаем счётчик
/// (unit.script:2978-2996).
///
/// «Приписан» = фаза [`GatherPhase::ToNode`]: крестьянин с полной ношей ушёл
/// на склад, и его STO — склад, а не дерево (unit.script:9686-9700).
struct Occupancy {
    sto: Vec<u16>,
    att: Vec<u16>,
    /// Индексы, которых счётчики касались с прошлой чистки. По ним чистится
    /// начало следующего тика: без списка пришлось бы обнулять ДВЕ `Vec`
    /// размером во все ноды, а их в партии десятки тысяч (кирпич N-P5).
    /// Повторы допустимы — обнуление идемпотентно.
    touched: Vec<u32>,
    /// Индексы живых юнитов с приказом добычи (ЛЮБОЙ фазы) — собираются ТЕМ
    /// ЖЕ проходом, что и счётчики. До кирпича N-P7 фаза шла по всем юнитам
    /// ДВАЖДЫ: один проход набивал `stolist`/`attlist`, второй искал
    /// добытчиков среди двадцати тысяч пикинёров. Список тот же и в том же
    /// порядке (по возрастанию индекса) — значит, и поведение то же.
    gatherers: Vec<u32>,
    /// Склады — наш ответ `gPlayer[pl].lists.storehouses` оригинала:
    /// `_unit_GetNearestStorehouse` обходит ИМЕННО ЕГО (unit.script:9585-9587),
    /// а не все здания подряд. Собирается раз в тик; вид ресурса фильтрует уже
    /// [`nearest_store`], ровно как оригинал (`:9589`). Владельца оригинал
    /// внутри обхода не проверяет — список у него ПЕРСОНАЛЬНЫЙ, по игроку
    /// (`gPlayer[TObj(pobj).pl].lists.storehouses`, `:9585`); у нас вместо
    /// списка на игрока общий список и фильтр владельца в [`nearest_store`] —
    /// замена равносильная, но список один на тик, а не по игроку.
    stores: Vec<u32>,
}

impl Occupancy {
    /// Взять буферы из [`crate::world::Scratch`] и набить их по приказам.
    /// Раньше здесь были две свежие `Vec` на весь список нод — аллокация и
    /// обнуление 40 000 ячеек КАЖДЫЙ тик; теперь буферы живут в мире, а
    /// чистятся по списку тронутых, то есть за O(добытчики).
    ///
    /// Наблюдаемое поведение прежнее: счётчики те же, порядок обхода тот же.
    fn take(w: &mut World) -> Self {
        let mut o = Occupancy {
            sto: std::mem::take(&mut w.scratch.occ_sto),
            att: std::mem::take(&mut w.scratch.occ_att),
            touched: std::mem::take(&mut w.scratch.occ_touched),
            gatherers: std::mem::take(&mut w.scratch.gatherers),
            stores: std::mem::take(&mut w.scratch.stores),
        };
        o.gatherers.clear();
        store_list(w, &mut o.stores);
        let touched = std::mem::take(&mut o.touched);
        for i in &touched {
            o.sto[*i as usize] = 0;
            o.att[*i as usize] = 0;
        }
        o.touched = touched;
        o.touched.clear();
        // Только РОСТ: список нод не укорачивается (свободные слоты уходят в
        // `free_nodes`), а новые ячейки приходят нулями.
        if o.sto.len() < w.nodes.len() {
            o.sto.resize(w.nodes.len(), 0);
            o.att.resize(w.nodes.len(), 0);
        }
        o.fill(w);
        o
    }

    /// Вернуть буферы миру. Счётчики остаются как есть — их обнулит
    /// [`Occupancy::take`] по списку тронутых.
    fn give_back(self, w: &mut World) {
        w.scratch.occ_sto = self.sto;
        w.scratch.occ_att = self.att;
        w.scratch.occ_touched = self.touched;
        w.scratch.gatherers = self.gatherers;
        w.scratch.stores = self.stores;
    }

    fn fill(&mut self, w: &World) {
        let o = self;
        for (i, u) in w.units.iter().enumerate() {
            if !u.alive {
                continue;
            }
            let Order::Gather {
                node,
                phase,
                hitting,
                ..
            } = u.order
            else {
                continue;
            };
            // Список добытчиков для [`run`] — тем же проходом (N-P7).
            o.gatherers.push(i as u32);
            // В счётчики идёт только фаза «к объекту»: у крестьянина с полной
            // ношей STO — склад, а не дерево (unit.script:9686-9700).
            if phase == GatherPhase::ToNode && w.node(node).is_some() {
                o.enter(node);
                if hitting {
                    o.start_hit(node);
                }
            }
        }
    }

    fn sto(&self, index: u32) -> u16 {
        self.sto.get(index as usize).copied().unwrap_or(0)
    }

    fn att(&self, index: u32) -> u16 {
        self.att.get(index as usize).copied().unwrap_or(0)
    }

    fn enter(&mut self, node: NodeId) {
        if let Some(s) = self.sto.get_mut(node.index as usize) {
            *s += 1;
            self.touched.push(node.index);
        }
    }

    fn start_hit(&mut self, node: NodeId) {
        if let Some(a) = self.att.get_mut(node.index as usize) {
            *a += 1;
            self.touched.push(node.index);
        }
    }

    /// Уйти с объекта: `_unit_SetSTO` снимает юнита и из `stolist`, и из
    /// `attlist` прежней цели (unit.script:2984-2990).
    fn leave(&mut self, node: NodeId, hitting: bool) {
        if let Some(s) = self.sto.get_mut(node.index as usize) {
            *s = s.saturating_sub(1);
        }
        if hitting {
            if let Some(a) = self.att.get_mut(node.index as usize) {
                *a = a.saturating_sub(1);
            }
        }
    }
}

/// Фаза добычи после движения: выбор цели, удары, сдача.
/// Порядок обхода — по возрастанию индекса юнита (детерминизм).
pub(crate) fn run(w: &mut World, rejected_builders: &[usize]) {
    let mut occ = Occupancy::take(w);
    // Буфер кандидатов переиспользуется: поиск зовётся каждым добытчиком
    // каждый тик, и аллокация на вызов была бы заметна.
    let mut buf: Vec<Candidate> = Vec::new();
    // Обход — по списку, собранному [`Occupancy::fill`] (кирпич N-P7): тот же
    // порядок (по возрастанию индекса юнита) за один проход вместо двух.
    // Приказ добычи внутри фазы никому не выдаётся, так что список полон.
    let gatherers = std::mem::take(&mut occ.gatherers);
    for &gi in &gatherers {
        let i = gi as usize;
        // unit.script:9503–9512. Снятие стройки уже заняло проход приказа.
        if !w.units[i].alive || rejected_builders.binary_search(&i).is_ok() {
            continue;
        }
        let Order::Gather {
            mut node,
            point,
            kind,
            phase,
            mut cooldown,
            goal: _,
            stop: _,
            mut hitting,
            mut stand,
        } = w.units[i].order
        else {
            continue;
        };
        let owner = w.units[i].owner;
        let pos = w.units[i].pos;
        let kind_ix = kind as usize % NUM_RESOURCES;
        // Счётчик ходки — НОША ЮНИТА (`TObj.resamount`), а не поле приказа:
        // ровно поэтому его не теряет ни отмена приказа, ни «идти сюда»
        // посреди дороги (см. [`Carry`]). Вид ноши синхронизирует выдача
        // приказа (`World::order_gather`, unit.script:5541-5545), так что
        // чужой ношей здесь считать нечего.
        let mut hits = w.units[i].carry.amount;

        match phase {
            GatherPhase::ToNode => {
                // `_unit_CheckReturnToStorehouse` идёт ПЕРВЫМ (unit.script:9683,
                // 9653-9665): полная ноша отменяет всякую работу по цели.
                // Порог — [`Carry::full`], одна формула на весь крейт.
                if w.units[i].carry.full() {
                    // `resamount := hitsneeded` — потолок ставится ровно здесь
                    // (unit.script:9661).
                    w.units[i].carry = Carry {
                        kind: Some(kind),
                        amount: HITS_NEEDED[kind_ix],
                    };
                    // Снимаемся с цели ТОЛЬКО если она ещё та самая: слот
                    // мёртвого узла мог уйти под новый объект, и счётчики по
                    // этому индексу уже чужие.
                    if w.node(node).is_some() {
                        occ.leave(node, hitting);
                    }
                    // Склад ходки выбирается ОДИН РАЗ, здесь: на этом тике
                    // `STO` юнита — ещё объект ресурса, а не здание, значит
                    // условие залипания (`:9613`) ложно и оригинал идёт в
                    // поиск (`:9635`). Дальше склад только удерживается, пока
                    // жив (см. [`GatherPhase::ToStore`]).
                    let store = pick_store(w, owner, kind, pos, &occ.stores);
                    let goal = store_goal(w, store, pos).unwrap_or(pos);
                    w.units[i].order = Order::Gather {
                        node,
                        point,
                        kind,
                        phase: GatherPhase::ToStore { store },
                        cooldown: 0,
                        goal,
                        stop: false,
                        hitting: false,
                        stand: 0,
                    };
                    continue;
                }

                // Цели нет (или она пропала — снесли дерево, поле ушло
                // отдыхать): ищем по ТОЧКЕ ПРИКАЗА, радиус 6, затем 13.5 с
                // резервом (miscext.script:289-304). Оба поиска идут с
                // `waitrnd = 1`, то есть не пропускаются никогда (:293-295).
                if w.node(node).filter(|n| n.raised()).is_none() {
                    // Живая, но «не поднятая» цель (поле ушло отдыхать) в
                    // счётчиках есть; мёртвой там нет — см. Occupancy::new.
                    if w.node(node).is_some() {
                        occ.leave(node, hitting);
                    }
                    hitting = false;
                    let near = Fx::from_num(SEARCH_RADIUS);
                    let wide = Fx::from_num(SEARCH_RADIUS_WIDE_NUM) / 2;
                    let found = search_resource(
                        w, pos, point, near, kind, node, false, false, stand, &occ, &mut buf,
                    )
                    .or_else(|| {
                        search_resource(
                            w, pos, point, wide, kind, node, true, false, stand, &occ, &mut buf,
                        )
                    });
                    match found {
                        Some(next) => {
                            occ.enter(next);
                            node = next;
                            stand = 0;
                        }
                        None => {
                            // Оба поиска пусты — приказ снимается ТЕМ ЖЕ
                            // ТИКОМ, без всякого ожидания: ветка `gainres`
                            // зовёт `_unit_TryExtractResource(hnd, 0)`
                            // (miscext.script:302-303), а та с нулевой целью
                            // уходит в else → `targetnotvalid` → `SetSTO(0)` +
                            // `_unit_ClearOrders` (unit.script:9886-9893).
                            // Таймаут 59 с (`:9831`) живёт в ДРУГОЙ ветке —
                            // «цель есть, я у неё, пере-поиск пуст» (ниже).
                            // `_unit_ClearOrders` (`:9892`) сносит ВСЮ
                            // очередь, а не подтягивает следующий приказ.
                            crate::orders::clear_orders(&mut w.units[i]);
                            continue;
                        }
                    }
                }

                let node_pos = w.node(node).map(|n| n.pos).unwrap_or(pos);
                let r = extract_radius(kind);
                if (node_pos - pos).len_sq() > r * r {
                    // Далеко — идём в ЦЕНТР объекта (`SetSTP(поз_цели)`,
                    // unit.script:9773-9776): точек подхода у ресурса нет,
                    // где встать — решает коллизия.
                    if hitting {
                        occ.leave(node, true);
                        occ.enter(node);
                    }
                    w.units[i].order = Order::Gather {
                        node,
                        point,
                        kind,
                        phase,
                        cooldown: 0,
                        goal: node_pos,
                        stop: false,
                        hitting: false,
                        stand: 0,
                    };
                    continue;
                }

                // Дошли. Пока не начали бить — КАЖДЫЙ ТИК переспрашиваем, тот
                // ли это объект (unit.script:9819-9847). Радиус 1.5 тайла, а у
                // застоявшегося растёт до 12: именно так «лишний» крестьянин
                // уходит от занятого дерева к соседнему.
                if !hitting {
                    let widen = stand >= STUCK_TICKS || w.rng.range(WIDEN_ONE_IN) == 0;
                    let radius = if widen {
                        research_radius(stand)
                    } else {
                        Fx::from_num(RESEARCH_RADIUS_NUM) / 2
                    };
                    match search_resource(
                        w, pos, node_pos, radius, kind, node, false, true, stand, &occ, &mut buf,
                    ) {
                        // Поиск не дал ничего (в том числе когда его пропустил
                        // бросок 0.65) — стоим и ждём.
                        None => {
                            stand = stand.saturating_add(1);
                            if stand > GIVE_UP_TICKS {
                                // `targetnotvalid` сносит ВСЮ очередь
                                // (`_unit_ClearOrders`, unit.script:9892).
                                occ.leave(node, false);
                                crate::orders::clear_orders(&mut w.units[i]);
                            } else {
                                w.units[i].order = Order::Gather {
                                    node,
                                    point,
                                    kind,
                                    phase,
                                    cooldown,
                                    goal: node_pos,
                                    stop: true,
                                    hitting: false,
                                    stand,
                                };
                            }
                            continue;
                        }
                        // Нашёлся ДРУГОЙ объект — перецеливаемся и выходим
                        // (unit.script:9838-9845). ТОЧКА ПРИКАЗА ЕДЕТ ЗА
                        // ЦЕЛЬЮ: `orders[0].info.x/y := позиция новой цели`
                        // (`:9842-9843`), то есть дальше все радиусы
                        // отсчитываются от дерева, а не от места клика.
                        Some(other) if other != node => {
                            occ.leave(node, false);
                            occ.enter(other);
                            let other_pos = w.node(other).map(|n| n.pos).unwrap_or(pos);
                            w.units[i].order = Order::Gather {
                                node: other,
                                point: other_pos,
                                kind,
                                phase,
                                cooldown,
                                goal: other_pos,
                                stop: false,
                                hitting: false,
                                stand: stand.saturating_add(1),
                            };
                            continue;
                        }
                        // Цель подтвердилась: встаём в `attlist`, если там
                        // есть место (unit.script:9866-9873).
                        Some(_) => {
                            if occ.att(node.index) >= u16::from(MAX_GATHERERS[kind_ix]) {
                                stand = stand.saturating_add(1);
                                w.units[i].order = Order::Gather {
                                    node,
                                    point,
                                    kind,
                                    phase,
                                    cooldown,
                                    goal: node_pos,
                                    stop: true,
                                    hitting: false,
                                    stand,
                                };
                                continue;
                            }
                            // Начали бить — `standtime` обнуляется сменой
                            // состояния (settagstates.inc:77-78); ниже он и
                            // уходит в приказ нулём.
                            occ.start_hit(node);
                            hitting = true;
                        }
                    }
                }

                // Бьём.
                if cooldown == 0 {
                    hits += 1;
                    // `arg_obj.resamount := arg_obj.resamount+1` кадром удара
                    // (onaclanimationreachedwork.inc:50): ноша растёт НА ЮНИТЕ.
                    w.units[i].carry = Carry {
                        kind: Some(kind),
                        amount: hits,
                    };
                    // Период = HIT_TICKS: удар сейчас, следующий ровно через
                    // HIT_TICKS тиков (счётчик убывает начиная со следующего).
                    cooldown = HIT_TICKS[kind_ix].saturating_sub(1);
                    // Расход запаса за удар: у поля `resdec` от `fieldlife`
                    // (onaclanimationreachedwork.inc:24-26), у дерева и камня
                    // 1 (там же `:33` и `:42`).
                    //
                    // Второго вычета у еды НЕТ: состояние `DoExtract`
                    // (`env/env.inc/doextract.inc:9-10`, «−1 hp за удар»)
                    // мёртвое — во всей `data` его не зовёт никто, кроме
                    // объявления `env/env.aix:46`, и в корпусе `cossacks.exe`
                    // строки `DoExtract` нет. Переносить его нельзя (спека
                    // `explosions-and-env.md` §3.6, кирпич N-K98); сторож —
                    // тест `a_field_hit_costs_resdec_not_the_one_hp_of_dead_doextract`.
                    let dec = match w.node(node) {
                        // Залежь золота/железа/угля удар не тратит: в
                        // `case res.itype of` обработчика удара веток для них
                        // нет вовсе (onaclanimationreachedwork.inc:22-46) —
                        // это и есть «месторождения не истощаются».
                        Some(n) if n.is_deposit() => 0,
                        Some(n) if n.field.is_some() => w.player(owner).field_res_dec(),
                        _ => 1,
                    };
                    if let Some(n) = w.nodes.get_mut(node.index as usize) {
                        n.hits -= dec;
                        // Дерево на нуле становится ПНЁМ и остаётся ресурсом:
                        // ни решётки, ни `brised`, ни работников оригинал не
                        // трогает (env/env.inc/ontagstates.inc:50-78, спека
                        // §3.7). Ветка смерти есть ТОЛЬКО у дерева
                        // (onaclanimationreachedwork.inc:34-35; у камня её нет
                        // вовсе, `:40-45`), поэтому и флаг — только у дерева.
                        // Поле умирает не здесь: смерть при `hp < 0` разбирает
                        // его стейт-машина (crate::field::run).
                        if n.kind == RES_WOOD && n.field.is_none() && n.hits <= 0 {
                            n.stump = true;
                        }
                    }
                } else {
                    cooldown -= 1;
                }
                if w.units[i].carry.full() {
                    occ.leave(node, hitting);
                    // Склад ходки выбирается ОДИН РАЗ, здесь: на этом тике
                    // `STO` юнита — ещё объект ресурса, а не здание, значит
                    // условие залипания (`:9613`) ложно и оригинал идёт в
                    // поиск (`:9635`). Дальше склад только удерживается, пока
                    // жив (см. [`GatherPhase::ToStore`]).
                    let store = pick_store(w, owner, kind, pos, &occ.stores);
                    let goal = store_goal(w, store, pos).unwrap_or(pos);
                    w.units[i].order = Order::Gather {
                        node,
                        point,
                        kind,
                        phase: GatherPhase::ToStore { store },
                        cooldown: 0,
                        goal,
                        stop: false,
                        hitting: false,
                        stand: 0,
                    };
                } else {
                    w.units[i].order = Order::Gather {
                        node,
                        point,
                        kind,
                        phase,
                        cooldown,
                        goal: node_pos,
                        stop: true,
                        hitting,
                        stand: 0,
                    };
                }
            }
            GatherPhase::ToStore { store } => {
                // СКЛАД ХОДКИ НЕ МЕНЯЕТСЯ ПО ДОРОГЕ, пока он жив: у
                // `_unit_DoReturnToStorehouse` живой склад в `STO` гасит
                // `bDoSearch` (unit.script:9620-9622), и до пере-поиска
                // (`:9633`, `:9635`) дело не доходит. Мёртвый склад (наш
                // гейт `World::building` = жив и то же поколение) снимает
                // залипание ровно как `bdead` оригинала.
                let store = match store.filter(|&s| w.building(s).is_some()) {
                    Some(s) => Some(s),
                    None => pick_store(w, owner, kind, pos, &occ.stores),
                };
                // Точка сдачи пересчитывается каждый тик, но У ТОГО ЖЕ
                // СКЛАДА (`_unit_SetSTP`, unit.script:9626): подход мог
                // стать недостижимым.
                let drop = store_goal(w, store, pos);
                let (Some(sid), Some(drop)) = (store, drop) else {
                    // Склада нет — `_unit_DoReturnToStorehouse` возвращает 0,
                    // `_unit_CheckReturnToStorehouse` даёт `notavailable`
                    // (unit.script:9662-9663), и приказ СНИМАЕТСЯ целиком
                    // (`targetnotvalid`, `:9889-9894`). Крестьянин остаётся
                    // стоять с ношей и без приказа (спека §5 п. 4).
                    // В счётчиках его нет: с ношей STO — склад, а не дерево.
                    crate::orders::clear_orders(&mut w.units[i]);
                    continue;
                };
                // Владелец склада проверяется ОТДЕЛЬНО от залипания:
                // ветка сдачи целиком под `GetGameObjectPlayerHandleByHandle(
                // storehouseHnd) = ...(goHnd)` (unit.script:9690). Захваченный
                // по дороге склад ношу не примет, но и другого оригинал не
                // ищет — `STO` остался живым складом, `bDoSearch` погас.
                let mine = w.building(sid).is_some_and(|b| b.owner == owner);
                if mine && (drop - pos).len_sq() < drop_radius_sq() {
                    // `portion * resefficiency div 100` (unit.script:9557-9561);
                    // resefficiency растёт апгрейдами `effect*`
                    // (player.script:1812-1828), база 100.
                    let eff = i64::from(w.player(owner).efficiency(kind));
                    let amount = PORTION[kind_ix] * eff / 100;
                    w.add_resource(owner, kind, amount);
                    // `stat.restotal[restype] += amount` — вторая строка
                    // `_unit_PeasantAddResToPlayerByIndex` (unit.script:9569),
                    // ровно за начислением.
                    w.stat_mut(owner).add_total(kind, amount);
                    // Руки пусты: `restype := none; resamount := 0` ровно за
                    // начислением (unit.script:9712-9713). Вид ноши вернёт
                    // первый же удар по объекту
                    // (`arg_obj.restype := TRes(pres).itype`,
                    // onaclanimationreachedwork.inc:49).
                    w.units[i].carry = Carry::NONE;
                    // Возвращаемся к ТОЙ ЖЕ цели, если она жива
                    // (`resHnd := trgHnd`, unit.script:9715); иначе ищем новую
                    // у точки приказа (`:9721-9725`).
                    let next = if w.node(node).filter(|n| n.raised()).is_some() {
                        Some(node)
                    } else {
                        let near = Fx::from_num(SEARCH_RADIUS);
                        search_resource(
                            w,
                            pos,
                            point,
                            near,
                            kind,
                            NodeId::NONE,
                            false,
                            true,
                            0,
                            &occ,
                            &mut buf,
                        )
                    };
                    let node = next.unwrap_or(NodeId::NONE);
                    if let Some(n) = next {
                        occ.enter(n);
                    }
                    let goal = w.node(node).map(|n| n.pos).unwrap_or(point);
                    // И здесь точка приказа едет за целью (`orders[0].info.x/y
                    // := позиция цели`, unit.script:9729-9730).
                    let point = if next.is_some() { goal } else { point };
                    w.units[i].order = Order::Gather {
                        node,
                        point,
                        kind,
                        phase: GatherPhase::ToNode,
                        cooldown: 0,
                        goal,
                        stop: false,
                        hitting: false,
                        stand: 0,
                    };
                } else {
                    w.units[i].order = Order::Gather {
                        node,
                        point,
                        kind,
                        // Склад ходки едет дальше в приказе: раз он жив,
                        // пере-поиска не будет (unit.script:9620-9622).
                        phase: GatherPhase::ToStore { store },
                        cooldown,
                        goal: drop,
                        stop: false,
                        hitting: false,
                        stand: 0,
                    };
                }
            }
        }
    }
    occ.gatherers = gatherers;
    occ.give_back(w);
}

/// Радиус пере-поиска у застоявшегося: `6*(0.3 + standtime/5)`, клип `6*2`
/// (unit.script:9824-9826). `standtime` в секундах, у нас — в тиках по 1/20 с,
/// значит `1.8 + stand*6/100`.
fn research_radius(stand: u16) -> Fx {
    let r = Fx::from_num(18) / 10 + Fx::from_num(stand) * 6 / 100;
    r.min(Fx::from_num(RESEARCH_RADIUS_MAX))
}

/// Кандидат обхода: индекс узла, его позиция и `brised`.
type Candidate = (u32, V2, bool);

/// `_unit_SearchResourceInRadius` (unit.script:4043-4181) — ВЕСЬ выбор цели
/// добычи, вместе с двумя багами оригинала, которые мы копируем сознательно
/// (ADR-0011 «сомневаешься — наследуй»; спека §3.5, §7 п. 6).
///
/// Порядок шагов и бросков ГПСЧ:
///
/// 1. **Пропуск поиска** (`:4052-4060`): если юнит стоит дольше 0.1 с и
///    `random >= waitrnd`, поиска не будет вовсе. У `waitrnd = 0.65`
///    (`wait_rnd = true`) это 35 % тиков; ветка приказа зовёт с `waitrnd = 1`
///    (`wait_rnd = false`) — там пропуска нет и броска тоже.
/// 2. Список кандидатов вида `kind` в круге радиуса `radius` вокруг `center`
///    (`_misc_MakeListEnvironmentInRadius` с `bcheckdist = True`, `:4113`).
///    Порядок — по индексу узла: у оригинала это порядок рождения объектов в
///    ячейке решётки, у нас обязан быть детерминированным (CLAUDE.md, п. 2).
/// 3. `bskipcheck := random > 0.75` (`:4114`) — бросок ВТОРОЙ.
/// 4. `rndind := floor(random*count)` (`:4120-4124`) — бросок ТРЕТИЙ, обход
///    идёт по кругу от случайного места.
/// 5. score каждого кандидата (`:4131-4145`):
///    `(1 + dstMy/5)(1 + dstRes/4)(1 + stofactor)(1 + attfactor)`.
///
/// **Баг A** (`:4073`, `:4141-4142`): `attfactor`/`stofactor` объявлены ОДИН
/// раз до цикла и присваиваются только под `count >= midatt`. У кандидата без
/// работников они не обнуляются, а НАСЛЕДУЮТСЯ от предыдущего кандидата
/// обхода — штраф «размазывается» по соседям. Копируем: без этого крестьяне
/// лягут ровнее, чем в игре.
///
/// **Баг B** (`:4148-4157`): в Pascal `and` крепче `or`, поэтому условие
/// читается как `bskipcheck OR (влезает и лучше)`. При `bskipcheck` (25 %
/// вызовов) годным считается КАЖДЫЙ кандидат, и «лучшим» остаётся ПОСЛЕДНИЙ
/// по обходу — то есть раз в четыре вызова функция возвращает равномерно
/// случайный объект, игнорируя и расстояние, и переполнение. Это главный
/// источник разбегания крестьян по роще.
///
/// `best_possible` — резерв (`:4160-4167`): объект, не прошедший отбор,
/// запоминается отдельно и возвращается, если ничего лучше нет. Резервом
/// становится ПЕРВЫЙ такой по обходу: `minBestPossibleTrgDist` стартует с −1
/// (`:4069`) и присваивается −1 (`:4164`), так что охраняющее условие
/// пропускает ровно одну запись.
#[allow(clippy::too_many_arguments)]
fn search_resource(
    w: &mut World,
    unit_pos: V2,
    center: V2,
    radius: Fx,
    kind: u8,
    cur: NodeId,
    best_possible: bool,
    wait_rnd: bool,
    stand: u16,
    occ: &Occupancy,
    buf: &mut Vec<Candidate>,
) -> Option<NodeId> {
    if wait_rnd && stand > STAND_TICKS && w.rng.range(100) >= SEARCH_CHANCE_PERCENT {
        return None;
    }
    buf.clear();
    {
        let nodes = &w.nodes;
        let rr = radius * radius;
        w.for_each_node_near(center, radius, |i| {
            let n = &nodes[i as usize];
            // `restype = none` ([`RES_ANY`]) берёт еду, дерево и камень разом,
            // но НЕ залежи (`bincludemines = False`, unit.script:4113).
            let kind_ok = if kind == RES_ANY {
                !n.is_deposit()
            } else {
                n.kind == kind
            };
            if !n.alive || !kind_ok {
                return;
            }
            if (n.pos - center).len_sq() > rr {
                return;
            }
            // `brised` проверяется не здесь, а при ОТБОРЕ (`:4148`): у
            // оригинала неподнятый объект всё равно успевает испортить
            // множители штрафа (баг A).
            buf.push((i, n.pos, n.raised()));
        });
    }
    if buf.is_empty() {
        return None;
    }
    buf.sort_unstable_by_key(|c| c.0);
    let skip_check = w.rng.range(SKIP_CHECK_ONE_IN) == 0;
    let start = w.rng.range(buf.len() as u64) as usize;
    let index = pick_candidate(
        buf,
        unit_pos,
        center,
        kind,
        cur,
        occ,
        skip_check,
        start,
        best_possible,
    )?;
    Some(NodeId {
        index,
        generation: w.nodes[index as usize].generation,
    })
}

/// `bCheckRes` при рождении юнита: ресурс У ТОЧКИ СБОРА
/// (`_unit_GetBuildingExitData`, unit.script:4286-4291; `bCheckRes :=
/// TObj(pownerobj).brally`, player.script:3505 и
/// building.inc/doprogressorders.inc:364).
///
/// Две попытки подряд, обе с `restype = none` (то есть любой ресурс, кроме
/// залежей): радиусом [`RALLY_SEARCH_RADIUS_NUM`]/2 = 1.5 тайла и, если пусто,
/// радиусом ×1.5 = 2.25 «с резервом» (`bBestPossible = True`, unit.script:4290)
/// — то есть второй заход берёт цель даже сверх лимита работников.
///
/// `unit_pos` — позиция новорождённого (у оригинала это `exitGOHnd`, юнит уже
/// создан), `rally` — `rallytmpx/rallytmpy` здания. Броски ГПСЧ те же, что у
/// обычного поиска: `standtime` новорождённого равен нулю, поэтому пропуск по
/// `waitrnd` не срабатывает и лишнего броска не делает (unit.script:4052-4060).
pub(crate) fn rally_resource(w: &mut World, unit_pos: V2, rally: V2) -> Option<NodeId> {
    let occ = Occupancy::take(w);
    let mut buf: Vec<Candidate> = Vec::new();
    let near = Fx::from_num(RALLY_SEARCH_RADIUS_NUM) / 2;
    let wide = near * 3 / 2;
    let found = search_resource(
        w,
        unit_pos,
        rally,
        near,
        RES_ANY,
        NodeId::NONE,
        false,
        false,
        0,
        &occ,
        &mut buf,
    )
    .or_else(|| {
        search_resource(
            w,
            unit_pos,
            rally,
            wide,
            RES_ANY,
            NodeId::NONE,
            true,
            false,
            0,
            &occ,
            &mut buf,
        )
    });
    occ.give_back(w);
    found
}

/// Обход кандидатов и отбор — сердце `_unit_SearchResourceInRadius`
/// (`unit.script:4126-4178`) без единого броска ГПСЧ: `skip_check` и `start`
/// приходят готовыми. Так оба бага оригинала (см. [`search_resource`])
/// проверяются юнит-тестом на сконструированном примере.
#[allow(clippy::too_many_arguments)]
fn pick_candidate(
    buf: &[Candidate],
    unit_pos: V2,
    center: V2,
    kind: u8,
    cur: NodeId,
    occ: &Occupancy,
    skip_check: bool,
    start: usize,
    best_possible: bool,
) -> Option<u32> {
    let count = buf.len();
    if count == 0 {
        return None;
    }
    // Лимиты берутся по ВИДУ ПРИКАЗА, а не по виду кандидата (`case restype of`
    // стоит до сбора списка, unit.script:4089-4111).
    let (max_att, max_sto) = if kind == RES_ANY {
        (u16::from(MAX_GATHERERS_ANY), u16::from(MAX_ATTACHED_ANY))
    } else {
        let kind_ix = kind as usize % NUM_RESOURCES;
        (
            u16::from(MAX_GATHERERS[kind_ix]),
            u16::from(MAX_ATTACHED[kind_ix]),
        )
    };
    // Баг A: множители живут ВНЕ цикла и между кандидатами не обнуляются.
    let mut att_factor = Fx::ZERO;
    let mut sto_factor = Fx::ZERO;
    let mut best: Option<(u32, Fx)> = None;
    let mut reserve: Option<u32> = None;
    for k in 0..count {
        let (index, node_pos, raised) = buf[(start + k) % count];
        let att = occ.att(index);
        // Своя цель штрафа за приписанных не даёт: `stocount := 0`, если
        // кандидат и есть мой STO (`:4137-4139`).
        let sto = if cur.index == index {
            0
        } else {
            occ.sto(index)
        };
        if att >= MID_ATT {
            att_factor = Fx::ONE + Fx::from_num(att) * 3 / 2;
        }
        if sto >= MID_ATT {
            sto_factor = Fx::ONE + Fx::from_num(sto) * 3 / 2;
        }
        let score = (Fx::ONE + (unit_pos - node_pos).len() / 5)
            * (Fx::ONE + (center - node_pos).len() / 4)
            * (Fx::ONE + sto_factor)
            * (Fx::ONE + att_factor);
        if !raised {
            continue;
        }
        let fits = att < max_att && sto < max_sto && best.is_none_or(|(_, b)| score < b);
        if skip_check || fits {
            best = Some((index, score));
        } else if best_possible && reserve.is_none() {
            // Резерв — ПЕРВЫЙ по обходу, а не последний: `minBestPossibleTrgDist`
            // и заведён нулём-минус-единицей, и присваивается −1
            // (unit.script:4069, 4164), поэтому охраняющее условие
            // `bestPossibleHnd = 0` проходит ровно один раз.
            reserve = Some(index);
        }
    }
    best.map(|(i, _)| i).or(reserve)
}

/// Ближайший достроенный склад владельца, принимающий этот вид ресурса
/// (`_unit_GetNearestStorehouse`, unit.script:9574-9604).
///
/// Меряется расстояние до ТОЧКИ СДАЧИ, а не до центра здания
/// (`...PositionX + resourcePoint.x`, unit.script:9591).
///
/// Обходится СПИСОК СКЛАДОВ ([`store_list`]), а не все здания подряд, — так
/// же, как у оригинала (`gPlayer[pl].lists.storehouses`, unit.script:9585-9587):
/// кирпич N-P7. `resourcebase[restype]` и «достроен» фильтруются здесь, внутри
/// обхода, как у оригинала (`:9589`). Владельца оригинал внутри обхода НЕ
/// фильтрует: его список персональный, по игроку (`:9585`). У нас вместо
/// списка на игрока — общий список и фильтр владельца здесь же; отбор тот же,
/// а собирать список приходится один раз на тик, а не на каждого игрока.
///
/// Tie-break — МЕНЬШИЙ индекс здания (условие строгое, список идёт вверх).
/// Оригинал идёт по своему списку ВНИЗ (`for i := ...GetCount-1 downto 0`,
/// unit.script:9585) и при равенстве расстояний оставляет склад, добавленный
/// в список ПОЗЖЕ. Расхождение досталось от прежнего прямого обхода зданий и
/// здесь сознательно не трогается: ничья требует побитового равенства двух
/// расстояний, а её цена — смена state-hash всех голденов
/// (`docs/port/bricks/N-P7.md`, «Долги»).
pub(crate) fn nearest_store(
    w: &World,
    owner: u8,
    kind: u8,
    from: V2,
    stores: &[u32],
) -> Option<u32> {
    let mut best: Option<(Fx, u32)> = None;
    for &i in stores {
        let Some(b) = w.buildings.get(i as usize) else {
            continue;
        };
        if !b.alive || !b.built || b.owner != owner {
            continue;
        }
        let bc = &w.building_classes[b.class as usize];
        if !bc.resource_base[kind as usize % NUM_RESOURCES] {
            continue;
        }
        // У рукодельного класса точки нет — остаётся центр; точку подхода
        // здесь считать нельзя, она стоит обхода контура на КАЖДОЕ здание.
        let d2 = (b.pos() + bc.resource_point.unwrap_or(V2::ZERO) - from).len_sq();
        if best.is_none_or(|(bd, _)| d2 < bd) {
            best = Some((d2, i));
        }
    }
    best.map(|(_, i)| i)
}

/// Список складов — наш ответ `gPlayer[pl].lists.storehouses` оригинала
/// (unit.script:9585-9587).
///
/// Оригинал держит его на игроке и правит на постройке и смерти здания
/// (`unit.script:3767` — `Add`, `:3730` — `Remove`); у нас он собирается раз в
/// тик в начале [`run`] и живёт в [`crate::world::Scratch`] — производное
/// состояние, в снапшот и state-hash не идёт (`perf-plan.md` §6.4). Проход по
/// ВСЕМ зданиям стоит O(здания) РАЗ В ТИК, а не на каждого несущего ношу
/// крестьянина, как было до кирпича N-P7.
///
/// Порядок — по возрастанию индекса здания, то есть тот же, что у прежнего
/// прямого обхода: `nearest_store` берёт СТРОГО меньшее расстояние, значит при
/// равенстве побеждает меньший индекс — ответ побитово прежний.
///
/// Владельца здесь не фильтруем: вместо списка на игрока держим ОДИН общий
/// список, а своих отбирает `nearest_store`. Замена равносильная — отбор тот
/// же, только список собирается раз в тик, а не по игроку.
///
/// Условие попадания в список — `resource_base.any()`, и это ровно тот же
/// набор классов, что у оригинала даёт `usage in {storage, center, mill}`
/// (`unit.script:3767`/`:3730`): по всему `unit.script` флаг `resourcebase`
/// выставляется ТОЛЬКО в трёх местах — `:2145` (`mil`, usage `mill`, food),
/// `:2208-2209` (`sto`, usage `storage`, wood и stone) и `:2372-2374` (`cen`,
/// usage `center`, food, wood, stone). Пустого `resourcebase` ни у одного из
/// трёх классов нет, и ни у одного другого класса флаг не взводится, так что
/// предикаты совпадают поимённо, а не по аналогии.
fn store_list(w: &World, out: &mut Vec<u32>) {
    out.clear();
    for (i, b) in w.buildings.iter().enumerate() {
        if !b.alive || !b.built {
            continue;
        }
        let Some(bc) = w.building_classes.get(b.class as usize) else {
            continue;
        };
        if bc.resource_base.iter().any(|&r| r) {
            out.push(i as u32);
        }
    }
}

/// ТОЧКА ПОДХОДА: ближайший к юниту ПРОХОДИМЫЙ тайл, соседний с футпринтом
/// здания (в само здание войти нельзя — его тайлы заняты).
///
/// Сдачей ресурса это БОЛЬШЕ НЕ РУКОВОДИТ: там правит `ResourcePoint` из
/// `objcustom.cfg` ([`drop_point`]). Точка подхода осталась входом внутрь
/// здания ([`crate::mine::entry_point`]) и запасным вариантом для классов
/// без данных оригинала.
///
/// Тайл берётся ЦЕЛИКОМ ([`crate::Map::is_blocked`]), поэтому точка стоит не
/// ближе полутайла от края футпринта — на этом и погорела сдача: до правки
/// крестьянин засчитывал ношу за 2.48 тайла от центра склада `eursto` вместо
/// 1.80 у оригинала (`docs/design/m4-economy.md` §«Точка сдачи»).
pub(crate) fn approach_point(w: &World, store: u32, from: V2) -> Option<V2> {
    let b = &w.buildings[store as usize];
    let f = &w.building_classes[b.class as usize].footprint;
    let mut best: Option<(Fx, (i32, i32))> = None;
    for (hx, hz) in f.cells_at(b.anchor) {
        let (tx, tz) = crate::building::tile_of_half(hx, hz);
        for dz in -1..=1 {
            for dx in -1..=1 {
                let (nx, nz) = (tx + dx, tz + dz);
                if w.map.is_blocked(nx, nz) {
                    continue;
                }
                let c = Map::tile_center(nx, nz);
                let d2 = (c - from).len_sq();
                if best.is_none_or(|(bd, bt)| d2 < bd || (d2 == bd && (nx, nz) < bt)) {
                    best = Some((d2, (nx, nz)));
                }
            }
        }
    }
    best.map(|(_, (tx, tz))| Map::tile_center(tx, tz))
}

/// ТОЧКА СДАЧИ ресурса у склада — и цель движения, и центр круга зачисления.
///
/// Оригинал берёт `objprop.resourcePoint` — точку у крыльца, заданную в
/// `data/game/var/objcustom.cfg` ([`crate::BuildingClass::resource_point`]):
/// туда ставится цель движения (`_unit_SetSTP`, unit.script:9626 и :9642) и
/// от неё же меряется порог зачисления (unit.script:9702). Точка лежит вне
/// маски здания и потому достижима: движок ругается в лог, если она попала на
/// коллизию (`ErrorLog('resourcepoint on collision')`, unit.script:9624).
///
/// [`None`] у класса — данных `objcustom.cfg` нет (рукодельный класс тестов и
/// сценариев): тогда целью служит ТОЧКА ПОДХОДА по контуру
/// ([`approach_point`]) — наше приближение, а не правило оригинала.
pub(crate) fn drop_point(w: &World, store: u32, from: V2) -> Option<V2> {
    let b = w.buildings.get(store as usize)?;
    match w.building_classes[b.class as usize].resource_point {
        Some(off) => Some(b.pos() + off),
        None => approach_point(w, store, from),
    }
}

/// Склад ходки: [`nearest_store`] плюс поколение здания — то, что оригинал
/// кладёт юниту в `STO` (`_unit_SetSTO(goHnd, trgHnd)`, unit.script:9641).
///
/// Поколение — наш ответ на переиспользование слота: `w.buildings[i]` мёртвого
/// склада может уйти под новое здание, а хэндл оригинала так не «оживает».
fn pick_store(w: &World, owner: u8, kind: u8, from: V2, stores: &[u32]) -> Option<BuildingId> {
    let index = nearest_store(w, owner, kind, from, stores)?;
    let generation = w.buildings.get(index as usize)?.generation;
    Some(BuildingId { index, generation })
}

/// Точка сдачи склада ходки — `_unit_SetSTP` (unit.script:9626 и :9642).
fn store_goal(w: &World, store: Option<BuildingId>, from: V2) -> Option<V2> {
    drop_point(w, store?.index, from)
}

/// Здание-склад ли это для вида ресурса (для клиента и тестов).
pub fn is_store_for(b: &Building, classes: &[crate::BuildingClass], kind: u8) -> bool {
    b.alive
        && b.built
        && classes
            .get(b.class as usize)
            .is_some_and(|c| c.resource_base[kind as usize % NUM_RESOURCES])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Занятость руками: `sto[i]`/`att[i]` — сколько приписано и сколько бьёт.
    fn occupancy(list: &[(u16, u16)]) -> Occupancy {
        Occupancy {
            sto: list.iter().map(|(s, _)| *s).collect(),
            att: list.iter().map(|(_, a)| *a).collect(),
            touched: Vec::new(),
            gatherers: Vec::new(),
            stores: Vec::new(),
        }
    }

    /// Список складов, как его собирает начало фазы.
    fn stores_of(w: &World) -> Vec<u32> {
        let mut v = Vec::new();
        store_list(w, &mut v);
        v
    }

    /// Кандидат на оси X, `brised = True`.
    fn cand(index: u32, x: i32) -> Candidate {
        (index, V2::from_int(x, 0), true)
    }

    /// **Баг A оригинала** (unit.script:4073, 4141-4142): множители штрафа не
    /// обнуляются между кандидатами, поэтому ПУСТОЕ дерево наследует штраф
    /// предыдущего в обходе.
    ///
    /// Обход: №0 (два лесоруба, сам не годен) → №1 (пусто, 1 тайл) →
    /// №2 (один лесоруб, 6 тайлов) → №3 (пусто, 2 тайла).
    /// С багом: №1 получает `attfactor = 1+2·1.5 = 4` от №0 и даёт score 7.5,
    /// а №3 — только 2.5 от №2 и даёт 7.35, то есть побеждает ДАЛЬНЕЕ дерево.
    /// Без бага победил бы №1 (1.5 против 2.1) — на этом расхождении тест и
    /// стоит: почини мы оригинал, ответ стал бы №1.
    #[test]
    fn penalty_leaks_from_the_previous_candidate() {
        let occ = occupancy(&[(0, 2), (0, 0), (0, 1), (0, 0)]);
        // Знак по X роли не играет: обе дистанции считаются от нуля.
        let buf = [cand(0, 1), cand(1, -1), cand(2, 6), cand(3, -2)];
        let pick = pick_candidate(
            &buf,
            V2::ZERO,
            V2::ZERO,
            RES_WOOD,
            NodeId::NONE,
            &occ,
            false,
            0,
            false,
        );
        assert_eq!(pick, Some(3), "штраф №2 достался пустому №3");
    }

    /// **Баг B оригинала** (unit.script:4148-4157): при `bskipcheck` условие
    /// вырождается в «годен каждый», и лучшим остаётся ПОСЛЕДНИЙ по обходу —
    /// даже если он переполнен и стоит дальше всех.
    #[test]
    fn skipcheck_returns_the_last_of_the_walk() {
        let occ = occupancy(&[(0, 0), (0, 0), (7, 2)]);
        let buf = [cand(0, 1), cand(1, 2), cand(2, 9)];
        for start in 0..3 {
            let pick = pick_candidate(
                &buf,
                V2::ZERO,
                V2::ZERO,
                RES_WOOD,
                NodeId::NONE,
                &occ,
                true,
                start,
                false,
            );
            assert_eq!(pick, Some(((start + 2) % 3) as u32), "старт обхода {start}");
        }
    }

    /// Резерв `bBestPossible` — ПЕРВЫЙ переполненный по обходу, а не
    /// последний: `minBestPossibleTrgDist` стартует с −1 (unit.script:4069) и
    /// присваивается −1 (`:4164`), поэтому запись проходит ровно один раз.
    #[test]
    fn reserve_is_the_first_of_the_walk() {
        let occ = occupancy(&[(0, 2), (0, 2), (0, 2)]);
        let buf = [cand(0, 1), cand(1, 2), cand(2, 3)];
        for start in 0..3 {
            let pick = pick_candidate(
                &buf,
                V2::ZERO,
                V2::ZERO,
                RES_WOOD,
                NodeId::NONE,
                &occ,
                false,
                start,
                true,
            );
            assert_eq!(pick, Some(start as u32), "старт обхода {start}");
        }
    }

    /// Потолки `maxatt = 2` и `maxsto = 3` у дерева (dmscript.global:224,
    /// unit.script:4104-4105): переполненный объект не выбирается вовсе, но
    /// при `bBestPossible` возвращается резервом (`:4160-4167`) — иначе
    /// крестьянин с приказом остался бы без цели.
    #[test]
    fn full_object_is_taken_only_as_a_reserve() {
        for occ in [occupancy(&[(1, 2)]), occupancy(&[(3, 0)])] {
            let buf = [cand(0, 1)];
            let strict = pick_candidate(
                &buf,
                V2::ZERO,
                V2::ZERO,
                RES_WOOD,
                NodeId::NONE,
                &occ,
                false,
                0,
                false,
            );
            assert_eq!(strict, None, "переполненный объект не выбирается");
            let reserve = pick_candidate(
                &buf,
                V2::ZERO,
                V2::ZERO,
                RES_WOOD,
                NodeId::NONE,
                &occ,
                false,
                0,
                true,
            );
            assert_eq!(reserve, Some(0), "с резервом берётся и переполненный");
        }
    }

    /// Своя цель не штрафуется собственным `stolist` (unit.script:4137-4139):
    /// дерево с тремя приписанными для чужого закрыто, а для своего — открыто.
    #[test]
    fn own_target_ignores_its_own_stolist() {
        let occ = occupancy(&[(3, 0), (0, 0)]);
        let buf = [cand(0, 1), cand(1, 5)];
        let mine = NodeId {
            index: 0,
            generation: 0,
        };
        let stranger = pick_candidate(
            &buf,
            V2::ZERO,
            V2::ZERO,
            RES_WOOD,
            NodeId::NONE,
            &occ,
            false,
            0,
            false,
        );
        assert_eq!(stranger, Some(1), "чужому переполненное дерево закрыто");
        let owner = pick_candidate(
            &buf,
            V2::ZERO,
            V2::ZERO,
            RES_WOOD,
            mine,
            &occ,
            false,
            0,
            false,
        );
        assert_eq!(owner, Some(0), "своё дерево остаётся своим");
    }

    /// Незрелое поле (`brised = False`) целью не становится, но множители
    /// штрафа портит — оригинал считает score ДО проверки (`:4131-4148`).
    #[test]
    fn unraised_candidate_is_never_picked() {
        let occ = occupancy(&[(0, 0), (0, 0)]);
        let buf = [(0u32, V2::from_int(1, 0), false), cand(1, 5)];
        let pick = pick_candidate(
            &buf,
            V2::ZERO,
            V2::ZERO,
            RES_WOOD,
            NodeId::NONE,
            &occ,
            false,
            0,
            false,
        );
        assert_eq!(pick, Some(1));
    }

    /// Радиус пере-поиска растёт со временем стояния и упирается в 12 тайлов
    /// (unit.script:9824-9826).
    #[test]
    fn research_radius_grows_and_clips() {
        assert_eq!(research_radius(0), Fx::from_num(18) / 10);
        // 9 с = 180 тиков: 6*(0.3 + 9/5) = 12.6 → клип 12.
        assert_eq!(research_radius(STUCK_TICKS), Fx::from_num(12));
        assert_eq!(research_radius(u16::MAX), Fx::from_num(12));
        // 5 с стояния: 6*(0.3+1) = 7.8
        assert_eq!(research_radius(100), Fx::from_num(78) / 10);
    }

    /// Ближайший склад меряется от ТОЧКИ СДАЧИ, а не от центра здания
    /// (`...PositionX + resourcePoint.x`, unit.script:9591).
    ///
    /// Два одинаковых склада стоят симметрично по обе стороны от крестьянина:
    /// по ЦЕНТРАМ они равноудалены, и выбор ушёл бы к меньшему индексу. Но
    /// крыльцо у обоих смотрит на юг (`eursto` — `z = -1.69`, objcustom.cfg),
    /// поэтому у южного склада оно ближе — он и обязан выиграть.
    #[test]
    fn nearest_store_is_measured_from_the_resource_point() {
        let mut c = crate::BuildingClass::simple("eursto", 10_000, crate::Footprint::rect(2, 2));
        c.resource_base[RES_WOOD as usize] = true;
        c.clearance = 0;
        c.resource_point = Some(V2::new(Fx::ZERO, Fx::from_num(-169) / 100));
        let mut w = World::new(11, Map::open(64, 64), crate::scenario::m1_classes())
            .with_building_classes(vec![c]);
        let north = w.place_building(0, 0, Map::tile_center(30, 20)).unwrap();
        let south = w.place_building(0, 0, Map::tile_center(30, 40)).unwrap();
        // Ровно посередине между центрами: якорь здания снапится в полутайл,
        // поэтому центр тайла серединой не является.
        let (pn, ps) = (
            w.buildings[north.index as usize].pos(),
            w.buildings[south.index as usize].pos(),
        );
        let from = V2::new(pn.x, (pn.y + ps.y) / 2);
        assert_eq!(
            (w.buildings[north.index as usize].pos() - from).len_sq(),
            (w.buildings[south.index as usize].pos() - from).len_sq(),
            "центры обязаны быть равноудалены, иначе тест ничего не ловит"
        );
        assert!(
            north.index < south.index,
            "по центрам ничья ушла бы северному — он раньше в списке"
        );
        assert_eq!(
            nearest_store(&w, 0, RES_WOOD, from, &stores_of(&w)),
            Some(south.index),
            "крыльцо южного склада ближе: 40-1.69 против 20-1.69"
        );
    }

    /// Пиннит побитовое равенство «список складов == прямой обход зданий»
    /// (кирпич N-P7): ответ обязан совпасть на КАЖДОЙ точке и КАЖДОМ виде
    /// ресурса, включая ничьи (там побеждает меньший индекс) и здания, которые
    /// в список не попали — недостроенные, мёртвые и не склады вовсе.
    #[test]
    fn store_list_answers_exactly_like_a_full_walk() {
        /// Прежний обход: все здания подряд, без списка.
        fn by_full_walk(w: &World, owner: u8, kind: u8, from: V2) -> Option<u32> {
            let mut best: Option<(Fx, u32)> = None;
            for (i, b) in w.buildings.iter().enumerate() {
                if !b.alive || !b.built || b.owner != owner {
                    continue;
                }
                let bc = &w.building_classes[b.class as usize];
                if !bc.resource_base[kind as usize % NUM_RESOURCES] {
                    continue;
                }
                let d2 = (b.pos() + bc.resource_point.unwrap_or(V2::ZERO) - from).len_sq();
                if best.is_none_or(|(bd, _)| d2 < bd) {
                    best = Some((d2, i as u32));
                }
            }
            best.map(|(_, i)| i)
        }

        let mut sto = crate::BuildingClass::simple("eursto", 10_000, crate::Footprint::rect(2, 2));
        sto.resource_base[RES_WOOD as usize] = true;
        sto.clearance = 0;
        let mut mill =
            crate::BuildingClass::simple("eurmill", 10_000, crate::Footprint::rect(2, 2));
        mill.resource_base[RES_FOOD as usize] = true;
        mill.clearance = 0;
        // Не склад вовсе: в список не попадает никогда.
        let mut barr =
            crate::BuildingClass::simple("eurbarr", 10_000, crate::Footprint::rect(2, 2));
        barr.clearance = 0;
        let mut w = World::new(7, Map::open(64, 64), crate::scenario::m1_classes())
            .with_building_classes(vec![sto, mill, barr]);
        let mut placed = Vec::new();
        for (k, (class, owner)) in [(0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (0, 0)]
            .into_iter()
            .enumerate()
        {
            let pos = Map::tile_center(8 + 8 * (k as i32 % 3), 8 + 8 * (k as i32 / 3));
            placed.push(w.place_building(owner, class, pos).unwrap());
        }
        // Один склад недостроен (в него сдавать нельзя), один снесён.
        w.buildings[placed[5].index as usize].built = false;
        w.buildings[placed[1].index as usize].alive = false;
        let stores = stores_of(&w);
        assert_eq!(
            stores,
            vec![placed[0].index, placed[3].index, placed[4].index],
            "в списке только живые достроенные склады, по возрастанию индекса"
        );
        for owner in 0..2u8 {
            for kind in [RES_FOOD, RES_WOOD, RES_STONE] {
                for tx in 0..16 {
                    for tz in 0..16 {
                        let from = Map::tile_center(tx * 4, tz * 4);
                        assert_eq!(
                            nearest_store(&w, owner, kind, from, &stores),
                            by_full_walk(&w, owner, kind, from),
                            "склад разошёлся с прямым обходом: игрок {owner}, ресурс {kind}, тайл ({tx}, {tz})"
                        );
                    }
                }
            }
        }
    }
}
