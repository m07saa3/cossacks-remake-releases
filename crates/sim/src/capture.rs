//! Захват объектов (`sim.capture`) — `_misc_CheckCapture`
//! (`lib/miscext.script:963-1185`) и смена владельца `_misc_ChangePlayer`
//! (`там же:892-959`).
//!
//! Спека — `docs/spec/artillery-capture.md` §4–§7, разбор решений —
//! `docs/design/ya3-artillery.md`.
//!
//! Механика одна на три категории объектов, и она НЕ про урон: объект не
//! убивают, а забирают себе.
//!
//! * **кого забирают** — `objprop.bcapture`: артиллерия (5 sid,
//!   unit.script:1721, 1753, 1785, 1812, 1843), крестьяне всех наций кроме
//!   `ukr`/`sco` (`:1199`, `:1214`, `:1219`) и здания с этим флагом плюс ЛЮБОЙ
//!   недострой (`units/building.inc/nothing.inc:298-304`);
//! * **кто забирает** — `objprop.bcancapture = (not bcapture) and (usage <>
//!   peasant)` (unit.script:2097), не наёмник (`:4656`);
//! * **кто мешает** — `objprop.bprotector = not bcapture` (unit.script:2094),
//!   и это НЕ здание (`:4630`): своя башня рядом захват не отменяет.
//!
//! Порог по числу захватчиков в оригинале ОТСУТСТВУЕТ: `bcapture := True`
//! ставится при первом же попадании в радиус (miscext.script:1020), а
//! `capturerCount` считается только ради ветки ИИ-подрыва. Один свой боевой
//! юнит в 7.9875 тайла отменяет захват любым числом врагов
//! (miscext.script:1064-1067).
//!
//! # Скан ВЕРОЯТНОСТНЫЙ: один кандидат на скан-ячейку
//!
//! Главная деталь механики (`capture-ally-army.md` §3.2), перенесённая
//! кирпичом N-K12. `_misc_CheckCapture` не перебирает всех врагов в радиусе:
//! он обходит ЯЧЕЙКИ скан-сетки 4×4 тайла (`gc_scangrid_size = 4`,
//! `dmscript.global:55`) окна 5×5 и берёт у каждой РОВНО ОДИН хендл
//! (`miscext.script:1004`). Ячейка (4 тайла) шире радиуса захвата (4.0125
//! тайла) — значит в одной ячейке помещаются и «внутри радиуса», и «снаружи»,
//! и жребий решает, заметит ли объект стоящего вплотную врага:
//!
//! * **захватчик** — `_unit_SearchCapturers` (unit.script:4641-4664) начинает
//!   перебор со СЛУЧАЙНОГО индекса `rndind = floor(random*count)` (`:4647`) и
//!   возвращает первого подходящего от него по кольцу (`Get(newind)`, `:4652`);
//! * **защитник** — `_unit_SearchProtectors` (unit.script:4617-4637) тоже
//!   отдаёт один хендл на ячейку, но из-за бага `Get(i)` вместо `Get(newind)`
//!   (`:4628`) это ВСЕГДА первый в порядке ячейки. Асимметрия настоящая:
//!   захватчик случайный, защитник детерминированный;
//! * `capturerCount` (нужен только ветке ИИ-подрыва) считает **ЯЧЕЙКИ**, а не
//!   бойцов, и не может превысить 25.
//!
//! Порядок объектов внутри ячейки в оригинале задаёт движок и из скриптов не
//! выводится (§7 п. 10); у нас он фиксирован — [`crate::grid::ScanGrid`].
//!
//! # Гейты ячейки — их ДВА, и они разные
//!
//! * захватчики: `enemyplmask(владельца) and fPlMask <> 0`
//!   (miscext.script:1001) — в ячейке есть хоть кто-то враждебный;
//! * защитники: `myplmask(владельца) and fPlMask <> 0` (miscext.script:1051) —
//!   в ячейке есть объект САМОГО владельца. Отсюда крайний случай спеки:
//!   союзник защищает («не враг», unit.script:4630), но только если в его
//!   ячейке стоит и мой объект тоже.
//!
//! # Осознанные расхождения (`docs/design/ya3-artillery.md` §4)
//!
//! 1. ~~Кандидаты перебираются все~~ — перенесено кирпичом N-K12, см. выше.
//! 2. ~~Мирного времени нет~~ — перенесено: `bneutral` (miscext.script:969-971)
//!    живёт в [`capturable_here`], территории — в [`crate::territory`].
//! 3. **Веток ИИ нет** (miscext.script:1073-1088, 1143-1173): подрыв
//!    окружённого орудия и «погибнуть, а не достаться» требуют игрока-ИИ,
//!    которого в ядре нет (`sim.ai-skirmish` — на полке решением владельца).
//! 4. **Стены** (`_unit_SearchCapturersForWall`, unit.script:4666-4691)
//!    не перенесены.
//! 5. **Защитник не тратит бросок ГПСЧ.** Оригинал считает `rndind` и в
//!    `_unit_SearchProtectors` (`unit.script:4623`), но из-за бага `:4628` не
//!    использует его; воспроизводить пустой расход бессмысленно — наш поток
//!    ГПСЧ с оригиналом всё равно не сверить (`ya3-artillery.md` §4.1 п. 5).

use crate::building::BuildingId;
use crate::class::UnitClass;
use crate::fx::{Fx, V2};
use crate::grid::ScanGrid;
use crate::world::{UnitId, World};

/// `gc_gameplay_captureradius = 214/gc_pixels_to_tile` (dmscript.global:208) —
/// 214 px = 4.0125 тайла.
pub fn capture_radius() -> Fx {
    px(214)
}

/// `gc_gameplay_captureblockshotradius = 160/gc_pixels_to_tile`
/// (dmscript.global:207) — 160 px = ровно 3 тайла.
pub fn blockshot_radius() -> Fx {
    px(160)
}

/// `gc_gameplay_protectionradius = 426/gc_pixels_to_tile`
/// (dmscript.global:209) — 426 px = 7.9875 тайла.
pub fn protection_radius() -> Fx {
    px(426)
}

/// `100*gc_frames_to_time` = 3.125 с (miscext.script:1038-1039): пауза, на
/// которую враг вплотную глушит орудие или башню. В тиках — 63 (кадры × 20/32
/// с округлением к ближайшему, как во всём ядре: 100·20/32 = 62.5 → 63).
pub const BLOCKSHOT_TICKS: u16 = 63;

/// `gc_player_mercenaryind = gc_MaxPlayerCount-1` (dmscript.global:776) —
/// слот наёмника; наёмники не захватывают (unit.script:4656, 4683).
pub const MERCENARY_SLOT: u8 = (crate::world::MAX_PLAYERS - 1) as u8;

fn px(v: i64) -> Fx {
    Fx::from_num(v * 3) / 160
}

/// Период проверки захвата в тиках: `gc_unit_TimeCheckCapture = 0.1*19-0.025`
/// = 1.875 с у всех и `gc_unit_TimeCheckCaptureArt = 0.1*5-0.025` = 0.475 с у
/// артиллерии (dmscript.global:1479-1480), плюс личная фаза `uniqrnd ∈ [0,1)`
/// секунды (`gametimewithrnd`, nothing.inc:297, 513-515).
///
/// Округление вверх: у оригинала проверка идёт при `gametime > lasttime`,
/// то есть на первом тике СТРОГО ПОСЛЕ срока.
pub(crate) fn period_ticks(class: &UnitClass, uniqrnd: Fx) -> u16 {
    let base = if class.is_artillery() {
        Fx::from_num(19) / 40 // 0.475 c
    } else {
        Fx::from_num(15) / 8 // 1.875 c
    };
    ticks_of(base + uniqrnd)
}

/// Период здания — всегда общий (`bld/nothing.inc:302`, `:315`).
pub(crate) fn building_period_ticks(uniqrnd: Fx) -> u16 {
    ticks_of(Fx::from_num(15) / 8 + uniqrnd)
}

fn ticks_of(seconds: Fx) -> u16 {
    (seconds * i64::from(crate::TICK_RATE))
        .ceil()
        .to_num::<i64>()
        .clamp(1, i64::from(u16::MAX)) as u16
}

/// Фаза тика: проверка захвата у всех, кому она положена.
///
/// Место в тике — сразу за боем и снарядами: захват не смотрит на hp, но
/// обязан идти по УЖЕ применённым смертям (мёртвого не захватывают), и его
/// `_unit_Stop` должен успеть отменить приказ до фаз экономики и стройки.
pub(crate) fn run(w: &mut World) {
    // Шаг 1: часы. Тикают у всех захватываемых, но собираем только тех, чья
    // проверка ПРИШЛА в этом тике — решётку строить незачем, если проверять
    // некому (миры без `bcapture`-объектов не платят за захват вовсе).
    let mut due_units: Vec<usize> = Vec::new();
    for i in 0..w.units.len() {
        if !w.units[i].is_playable() {
            continue;
        }
        // `visual_hide` (юнит в шахте) отсеян `is_playable` — оригинал в этом
        // месте пишет ошибку в лог и захват не делает (miscext.script:1180).
        if !w.classes[w.units[i].class as usize].bcapture {
            continue;
        }
        let left = w.units[i].capture_timer.saturating_sub(1);
        w.units[i].capture_timer = left;
        if left > 0 {
            continue;
        }
        let (uniqrnd, class) = (w.units[i].uniqrnd, w.units[i].class);
        w.units[i].capture_timer = period_ticks(&w.classes[class as usize], uniqrnd);
        // units/unit.inc/nothing.inc:507–519: срок уже обновлён. Любой
        // ненулевой тег оставляет проверку только для bArtillery.
        if w.capture_option() == 0 || w.classes[class as usize].is_artillery() {
            due_units.push(i);
        }
    }
    let mut due_buildings: Vec<usize> = Vec::new();
    for b in 0..w.buildings.len() {
        if !w.buildings[b].alive {
            continue;
        }
        // СТЕНА не переходит к врагу НИКОГДА: у неё своя ветка
        // (`_unit_SearchCapturersForWall`, unit.script:4666-4691), и успех в
        // ней означает не смену владельца, а `bDie := True`
        // (miscext.script:1106-1109). Ветка не перенесена (долг Я3), поэтому
        // стены просто выведены из проверки: «ничего не происходит» ближе к
        // оригиналу, чем «стена стала вражеской». Без этой строки недострой
        // стены захватывался бы по общему правилу ниже.
        if w.building_classes[w.buildings[b].class as usize].is_wall() {
            continue;
        }
        // Недострой захватывается ВСЕГДА, без `bcapture`
        // (units/building.inc/nothing.inc:298-304) — это единственный способ
        // отобрать башню или порт.
        let built = w.buildings[b].built;
        if built && !w.building_classes[w.buildings[b].class as usize].bcapture {
            continue;
        }
        let left = w.buildings[b].capture_timer.saturating_sub(1);
        w.buildings[b].capture_timer = left;
        if left > 0 {
            continue;
        }
        w.buildings[b].capture_timer = building_period_ticks(w.buildings[b].uniqrnd);
        // units/building.inc/nothing.inc:293–325, dmscript.global:1072–1075.
        // Недострой проходит при любом теге, готовый центр — только при 0 и 1.
        if !built
            || match w.capture_option() {
                0 | 1 => true,
                2 => {
                    w.building_classes[w.buildings[b].class as usize].usage
                        != crate::building::USAGE_CENTER
                }
                _ => false,
            }
        {
            due_buildings.push(b);
        }
    }
    if due_units.is_empty() && due_buildings.is_empty() {
        return;
    }
    // Шаг 2: скан-сетка на этот тик. Оригинал переприписывает объекты по
    // личному таймеру (до 2.7 с отставания, `perception.md` §4 п. 2), у нас
    // решётка точная — то же решение, что для [`crate::grid::Grid`].
    let mut sg = std::mem::take(&mut w.scratch.scan_grid);
    sg.rebuild(&w.map, &w.units, &w.buildings);
    for i in due_units {
        // Объект мог сменить владельца или погибнуть, пока разбирались
        // предыдущие: оригинал тоже идёт по объектам последовательно.
        if w.units[i].is_playable() {
            check_unit(w, &sg, i);
        }
    }
    for b in due_buildings {
        if w.buildings[b].alive {
            check_building(w, &sg, b);
        }
    }
    w.scratch.scan_grid = sg;
}

/// `bneutral` из `_misc_CheckCapture` (miscext.script:969-971): весь разбор
/// захвата стои́т под
///
/// ```text
/// bneutral := (not gbool_peacemode) or (owner ячейки <> pObj.pl)
/// ```
///
/// То есть **в мирное время объект на СВОЕЙ земле не захватывается** и даже не
/// глушится «врагом вплотную»: блок пропускается целиком. На чужой и ничейной
/// земле (там `owner ячейки <> pl`) захват идёт по обычной маске врагов.
///
/// Формально оригинал в этой ветке не выходит, а сужает маску захватчиков до
/// `gPlayer[owner ячейки].myPlMask` — но `owner ячейки = pl`, значит искать
/// пришлось бы захватчиков среди своих же, и захват стал бы переходом объекта
/// к самому себе. Наблюдаемо это ровно «ничего не происходит».
///
/// Мир без территорий (пустая сетка) идёт по букве: сетка из одних `owner = −1`
/// (dogenerate.inc:1377) чужая всем, `bneutral` истинно, захват работает как в
/// войне — см. [`crate::World::peace_cell_ok`] (срез снят кирпичом N-K24).
fn capturable_here(w: &World, owner: u8, pos: crate::fx::V2) -> bool {
    !w.peace_mode() || w.on_foreign_territory(owner, pos)
}

/// Кто заберёт объект игрока `owner`, стоящий в `pos` (§4.2, шаги 2–3 спеки).
///
/// Обход — по ЯЧЕЙКАМ окна 5×5 (`x` внешний, `y` внутренний, как
/// `miscext.script:999-1000`), у каждой прошедшей гейт ячейки берётся ОДИН
/// кандидат ([`search_capturers`]). Владельцем становится кандидат ПОСЛЕДНЕЙ
/// удачной ячейки: `capturerHnd` в цикле перезаписывается
/// (`miscext.script:1022`).
fn scan_capturers(w: &mut World, sg: &ScanGrid, owner: u8, pos: V2) -> Capturers {
    let r = capture_radius();
    let (r2, b2) = (r * r, blockshot_radius() * blockshot_radius());
    let mut out = Capturers::default();
    // `enemyplmask` владельца (player.script:115) — гейт ячейки `:1001`.
    let enemy_mask = w.player(owner).enemy_mask();
    let (cx, cy) = ScanGrid::cell_of(pos);
    let (l, t, right, bottom) = sg.window(cx, cy, ScanGrid::ring_radius(r));
    for x in l..=right {
        for y in t..=bottom {
            if sg.mask(x, y) & enemy_mask == 0 {
                continue;
            }
            let Some(j) = search_capturers(w, sg, x, y, owner) else {
                continue;
            };
            // `miscext.script:1011`: кандидата отбрасывает уже ВЫЗЫВАЮЩИЙ, если
            // тот сам захватываемый или водный. Ячейка при этом считается
            // израсходованной — второго кандидата в ней не ищут.
            let class = &w.classes[w.units[j].class as usize];
            if class.bcapture || is_water(class) {
                continue;
            }
            let d2 = (w.units[j].pos - pos).len_sq();
            if d2 >= r2 {
                continue;
            }
            // `capturerCount` считает ЯЧЕЙКИ, а не бойцов (`:1021`).
            out.cells += 1;
            out.who = Some(w.units[j].owner);
            if d2 < b2 {
                out.blockshot = true;
            }
        }
    }
    out
}

/// `_unit_SearchCapturers(x, y, plmask)` (unit.script:4641-4664): ОДИН хендл на
/// ячейку, перебор от случайного стартового индекса `rndind` (`:4647`) по
/// кольцу `(rndind+i) mod count` (`:4651-4652`).
///
/// Единственный расход ГПСЧ во всём захвате — по одному броску на ячейку,
/// прошедшую гейт `enemyplmask`.
fn search_capturers(w: &mut World, sg: &ScanGrid, cx: i32, cy: i32, owner: u8) -> Option<usize> {
    let count = sg.cell(cx, cy).len();
    if count == 0 {
        return None;
    }
    let start = w.rng.range(count as u64) as usize;
    for k in 0..count {
        let entry = sg.cell(cx, cy)[(start + k) % count];
        // `not bbuilding` (`:4653`): здание в ячейке место занимает, кандидатом
        // не становится.
        let Some(j) = ScanGrid::unit_of(entry) else {
            continue;
        };
        let u = &w.units[j];
        if !u.is_playable() {
            continue;
        }
        // `(gPlayer[pl].myplmask and plmask) <> 0` — кандидат враждебен
        // владельцу (`:4655`).
        if !w.is_enemy(owner, u.owner) {
            continue;
        }
        // `TObj(pobj).pl <> gc_player_mercenaryind` (`:4656`).
        if u.owner == MERCENARY_SLOT {
            continue;
        }
        if !w.classes[u.class as usize].bcancapture() {
            continue;
        }
        return Some(j);
    }
    None
}

#[derive(Default)]
struct Capturers {
    /// Владелец кандидата последней удачной ЯЧЕЙКИ — он и станет хозяином
    /// (`capturerHnd` перезаписывается в цикле, miscext.script:1022).
    who: Option<u8>,
    /// `capturerCount` — число УДАЧНЫХ ЯЧЕЕК (не бойцов), максимум 25 при окне
    /// 5×5. Пока никем не читается: единственный потребитель у оригинала —
    /// ветка ИИ-подрыва окружённого орудия (`miscext.script:1073-1088`,
    /// `artillery-capture.md` §4.5 A), а игрока-ИИ в ядре нет. Считаем всё
    /// равно, чтобы ветка встала на готовое и с правильной семантикой.
    #[allow(dead_code)]
    cells: u32,
    blockshot: bool,
}

/// Есть ли рядом свой (или союзный) защитник: `_unit_SearchProtectors`
/// (unit.script:4617-4637) — `bprotector`, НЕ здание и НЕ враг владельца
/// (`(myplmask(кандидата) and enemyplmask(владельца)) = 0`, `:4630`), то есть
/// союзник и нейтрал защищают тоже.
///
/// Два свойства оригинала, без которых сцена ведёт себя иначе:
///
/// 1. **гейт ячейки — `myplmask` ВЛАДЕЛЬЦА** (miscext.script:1051): союзник в
///    ячейке, где нет ни одного объекта владельца, не защитит;
/// 2. **один кандидат на ячейку, и он ПЕРВЫЙ** (баг `Get(i)`, `:4628`): если
///    первый подходящий в ячейке стои́т дальше радиуса защиты, ячейка не
///    защищает, хотя второй в ней стои́т вплотную.
fn protected(w: &World, sg: &ScanGrid, owner: u8, pos: V2) -> bool {
    let r = protection_radius();
    let r2 = r * r;
    let my_mask = 1u16 << (owner as usize).min(crate::world::MAX_PLAYERS - 1);
    let (cx, cy) = ScanGrid::cell_of(pos);
    let (l, t, right, bottom) = sg.window(cx, cy, ScanGrid::ring_radius(r));
    for x in l..=right {
        for y in t..=bottom {
            if sg.mask(x, y) & my_mask == 0 {
                continue;
            }
            for entry in sg.cell(x, y) {
                let Some(j) = ScanGrid::unit_of(*entry) else {
                    continue;
                };
                let u = &w.units[j];
                if !u.is_playable()
                    || w.is_enemy(owner, u.owner)
                    || !w.classes[u.class as usize].bprotector()
                {
                    continue;
                }
                // Первый подходящий — и есть ответ ячейки (`Get(i)`, `:4628`).
                if (u.pos - pos).len_sq() < r2 {
                    return true;
                }
                break;
            }
        }
    }
    false
}

/// `media = gc_obj_media_water` (miscext.script:1011): корабль не захватывает.
/// Отдельного поля `media` в ядре нет — водный род войск определяется по
/// `usage` тем же классификатором, что у слоя армий
/// (`army::rod_of`, AIL:803-867).
fn is_water(class: &UnitClass) -> bool {
    crate::army::rod_of(class.usage) == crate::army::Rod::Ships
}

fn check_unit(w: &mut World, sg: &ScanGrid, i: usize) {
    let (owner, pos) = (w.units[i].owner, w.units[i].pos);
    if !capturable_here(w, owner, pos) {
        return;
    }
    let found = scan_capturers(w, sg, owner, pos);
    let Some(new_owner) = found.who else { return };
    // Шаг 4: враг вплотную ГЛУШИТ выстрел — но не крестьянину
    // (`usage <> gc_obj_usage_peasant`, miscext.script:1036).
    if found.blockshot && !w.classes[w.units[i].class as usize].is_peasant() {
        w.units[i].cooldown = w.units[i].cooldown.max(BLOCKSHOT_TICKS);
    }
    // Шаг 5: защитники отменяют захват без счёта.
    if protected(w, sg, owner, pos) {
        return;
    }
    change_unit_player(w, i, new_owner);
}

/// `_misc_ChangePlayer` для юнита (miscext.script:892-959) плюс `_unit_Stop`
/// (`:1112` → unit.script:4767-4774): приказы сносятся, юнит встаёт на месте.
///
/// `artcount` и население игрока у нас держатся дельтой — их правят
/// `stats::unit_removed`/`stats::unit_added` ([`crate::stats`], кирпич N-P5),
/// поэтому «перенести счётчик» = пара снять/поставить плюс смена `owner`
/// (`counter.built` по-прежнему считается проходом, [`crate::access`]).
/// Прямое следствие оригинала
/// сохраняется: `artcount` нового владельца может превысить `artlimit`
/// (unit.script:3832-3833 против player.script:375-376), а население — `farm`.
fn change_unit_player(w: &mut World, i: usize, new_owner: u8) {
    leave_squad(w, i);
    // `_misc_ChangePlayer` (miscext.script:914, 919) снимает объект со
    // счётчиков старого владельца и ставит на счётчики нового с
    // `bCapture = True`: `produced`/`killed` при этом НЕ растут (гейты
    // `not bcaptured`, unit.script:3813, 3899), а очки идут с коэффициентом 5
    // у обеих сторон (:3838, :3941) — спека §10.14.
    let (old_owner, cid, class) = (w.units[i].owner, w.units[i].cid, w.units[i].class);
    crate::stats::unit_removed(w, old_owner, cid, class, true);
    crate::stats::unit_added(w, new_owner, cid, class, true);
    let u = &mut w.units[i];
    u.owner = new_owner;
    // `_misc_ChangePlayer` сам по себе оставил бы приказы Move
    // (miscext.script:908-911, [`crate::orders::keep_move_only`]), но у
    // захвата следом идёт `_unit_Stop` (miscext.script:1112 → unit.script:4769),
    // который сносит очередь целиком — для юнита остаётся именно он.
    crate::orders::clear_orders(u);
    u.chase = None;
    u.stand_ground = false;
    // Личная фаза проверки остаётся прежней (`uniqrnd` — константа
    // экземпляра), но отсчёт начинается заново.
    let (uniqrnd, class) = (u.uniqrnd, u.class);
    w.units[i].capture_timer = period_ticks(&w.classes[class as usize], uniqrnd);
}

/// Юнит выбывает из отряда старого владельца (unit.script:3909-3925); отряд,
/// потерявший командира, расформировывается.
///
/// Часть `_unit_RemoveObjFromPlayerCounters`, а значит и всякой смены
/// владельца: и захвата (miscext.script:1112), и ухода наёмника в бунт
/// (`_misc_ChangePlayer:914` → [`crate::upkeep`]).
pub(crate) fn leave_squad(w: &mut World, i: usize) {
    let Some(s) = w.units[i].squad else { return };
    let s = s as usize;
    let id = UnitId {
        index: i as u32,
        generation: w.units[i].generation,
    };
    w.units[i].squad = None;
    let sq = &mut w.squads[s];
    sq.soldiers.retain(|m| *m != id);
    if sq.officer == Some(id) || sq.drummer == Some(id) {
        // Уход командира — `_misc_DisbandSquad` (`misc.script:2893-2935`) →
        // `TPlayer.DisbandSquad` (`classes.script:3747-3769`) →
        // `TSquadList.Delete` (`:1140-1157`) → `TSquad.Destroy` (`:911-923`),
        // где КАЖДОМУ члену `TObj(pObj).squad := -1` (`:919`). Погасить
        // отряд, оставив рядовым ссылку на него, значит навсегда вычеркнуть
        // их из пополнения: `fill_squad` берёт только `squad.is_none()`
        // (кирпич N-K124).
        crate::squad::disband(w, s);
    }
}

fn check_building(w: &mut World, sg: &ScanGrid, b: usize) {
    let (owner, pos) = (w.buildings[b].owner, w.buildings[b].pos());
    if !capturable_here(w, owner, pos) {
        return;
    }
    let found = scan_capturers(w, sg, owner, pos);
    let Some(new_owner) = found.who else { return };
    // Башня — не крестьянин, значит враг вплотную глушит и её
    // (miscext.script:1036-1040).
    if found.blockshot {
        w.buildings[b].cooldown = w.buildings[b].cooldown.max(BLOCKSHOT_TICKS);
    }
    if protected(w, sg, owner, pos) {
        return;
    }
    let id = BuildingId {
        index: b as u32,
        generation: w.buildings[b].generation,
    };
    // Очередь найма ВОЗВРАЩАЕТСЯ СТАРОМУ владельцу, а не переходит новому:
    // `_unit_ProduceUnit(..., amount, False, False, True)` — последний аргумент
    // «возврат» (miscext.script:1116-1126). Апгрейд в постройке отменяется
    // (`:1129-1130`), приказы сносятся (`:1132-1133`).
    crate::production::refund_queue(w, b);
    crate::upgrade::cancel_at(w, b);
    w.buildings[b].chase = None;
    // Очки переезжают с коэффициентом 5, но ТОЛЬКО у достроенного здания:
    // гейт `bcaptured and TObj.bbuilt` (unit.script:3798, 3884). Недострой
    // захватывается, а в счётчиках его не было и нет.
    let (class, built) = (w.buildings[b].class, w.buildings[b].built);
    if built {
        crate::stats::building_removed(w, owner, class, true);
        crate::stats::building_added(w, new_owner, class, true);
        w.unregister_building(id);
        w.register_building(id);
    }
    w.buildings[b].owner = new_owner;
    // Сидящие внутри (шахта, транспорт) меняют владельца вместе с объектом
    // (miscext.script:923-947) — тем же рекурсивным `_misc_ChangePlayer`,
    // значит и очки за них переезжают.
    let inside = w.buildings[b].inside.clone();
    for u in inside {
        let Some(unit) = w.unit(u) else { continue };
        let (uo, cid, uc) = (unit.owner, unit.cid, unit.class);
        crate::stats::unit_removed(w, uo, cid, uc, true);
        crate::stats::unit_added(w, new_owner, cid, uc, true);
        if let Some(unit) = w.unit_mut(u) {
            unit.owner = new_owner;
        }
    }
    // Rally-точка и прочее состояние здания не трогаются — в оригинале их
    // тоже никто не переставляет.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_after_cell_changes_matches_a_cold_snapshot() {
        use crate::scenario::{m1_classes, m1_store_class, CLASS_MUSKETEER, CLASS_PIKEMAN};
        let mut classes = m1_classes();
        classes[CLASS_MUSKETEER as usize].bcapture = true;
        let mut w = World::new(42, crate::Map::open(32, 32), classes)
            .with_building_classes(vec![m1_store_class()]);
        w.spawn(0, CLASS_MUSKETEER, V2::from_int(16, 16));
        w.spawn(1, CLASS_PIKEMAN, V2::from_int(20, 16));
        w.spawn(2, CLASS_PIKEMAN, V2::from_int(17, 16));
        w.place_building_forced(2, 0, V2::from_int(19, 19)).unwrap();
        w.scratch.scan_grid.rebuild(&w.map, &w.units, &w.buildings);
        w.units[1].pos = V2::from_int(18, 16);
        w.units[0].capture_timer = 1;
        let mut restored = crate::snapshot::load(&crate::snapshot::save(&w).unwrap()).unwrap();
        let mut expected_rng = w.rng.clone();
        expected_rng.range(4);
        run(&mut w);
        run(&mut restored);
        assert_eq!(w.rng, expected_rng);
        assert_eq!(w.rng, restored.rng);
        assert_ne!(w.units[0].owner, 0);
        assert_eq!(w.units[0].owner, restored.units[0].owner);
        assert_eq!(
            crate::snapshot::state_hash(&w),
            crate::snapshot::state_hash(&restored)
        );
    }

    /// game-lobby.md §20.1. Проверяем владельца и новый срок даже при
    /// запрете. У недостроя и готового здания одна и та же категория центра.
    #[test]
    fn capture_options_filter_due_checks_for_both_sides() {
        use crate::scenario::{m1_classes, m1_store_class, CLASS_MUSKETEER, CLASS_PIKEMAN};
        for option in 0..=3 {
            for owner in [0, 1] {
                let other = 1 - owner;
                let at = V2::from_int(16, 16);
                let enemy = V2::from_int(19, 16);
                for (usage, artind, allowed) in [
                    (crate::class::USAGE_PEASANT, -1, option == 0),
                    (0, -1, option == 0), // не фильтр по usage крестьянина
                    (0, 0, true),
                ] {
                    let mut classes = m1_classes();
                    let target = &mut classes[CLASS_MUSKETEER as usize];
                    target.bcapture = true;
                    target.usage = usage;
                    target.artind = artind;
                    let mut w = World::new(1, crate::Map::open(32, 32), classes);
                    w.set_capture_option(option);
                    let id = w.spawn(owner, CLASS_MUSKETEER, at);
                    w.spawn(other, CLASS_PIKEMAN, enemy);
                    let period = w.unit(id).unwrap().capture_timer;
                    w.unit_mut(id).unwrap().capture_timer = 1;
                    run(&mut w);
                    let u = w.unit(id).unwrap();
                    assert_eq!(
                        u.owner,
                        if allowed { other } else { owner },
                        "tag {option}, usage {usage}, artind {artind}"
                    );
                    assert_eq!(u.capture_timer, period);
                }
                for (usage, built, bcapture, allowed) in [
                    (crate::building::USAGE_CENTER, true, true, option <= 1),
                    (0, true, true, option <= 2),
                    (crate::building::USAGE_CENTER, false, true, true),
                    (crate::building::USAGE_CENTER, false, false, true),
                ] {
                    let mut class = m1_store_class();
                    class.usage = usage;
                    class.bcapture = bcapture;
                    let mut w = World::new(1, crate::Map::open(32, 32), m1_classes())
                        .with_building_classes(vec![class]);
                    w.set_capture_option(option);
                    let id = w.place_building_forced(owner, 0, at).unwrap();
                    w.spawn(other, CLASS_PIKEMAN, enemy);
                    let b = &mut w.buildings[id.index as usize];
                    b.built = built;
                    let period = b.capture_timer;
                    b.capture_timer = 1;
                    run(&mut w);
                    let b = w.building(id).unwrap();
                    assert_eq!(
                        b.owner,
                        if allowed { other } else { owner },
                        "tag {option}, usage {usage}, built {built}"
                    );
                    assert_eq!(b.capture_timer, period);
                }
            }
        }
    }

    /// §9.1 спеки, строки 1, 2, 4: радиусы в тайлах, допуск ноль.
    #[test]
    fn radii_match_the_original() {
        assert_eq!(capture_radius(), Fx::from_num(40125) / 10000); // 4.0125
        assert_eq!(blockshot_radius(), Fx::from_num(3)); // ровно 3 тайла
        assert_eq!(protection_radius(), Fx::from_num(79875) / 10000); // 7.9875
    }

    /// Захват НЕ обнуляет личный счётчик фрагов (кирпич N-K20):
    /// `_misc_ChangePlayer` меняет ровно одно поле — `TObj(pobj).pl`
    /// (miscext.script:917), а единственное `obj.kill := 0` во всей игре стоит
    /// в `_unit_InitObj` (unit.script:2686), то есть в РОЖДЕНИИ объекта.
    /// Значит захваченная пушка приносит новому хозяину свои прежние фраги.
    #[test]
    fn capture_keeps_the_kill_counter() {
        let mut w = World::new(
            1,
            crate::map::Map::open(32, 32),
            crate::scenario::m1_classes(),
        );
        let u = w.spawn(
            0,
            crate::scenario::CLASS_PIKEMAN,
            crate::fx::V2::from_int(4, 4),
        );
        w.unit_mut(u).unwrap().kills = 7;
        change_unit_player(&mut w, u.index as usize, 1);
        assert_eq!(w.unit(u).unwrap().owner, 1, "владелец сменился");
        assert_eq!(w.unit(u).unwrap().kills, 7, "счётчик уехал вместе с юнитом");
        // Захват — переход между счётчиками живых (кирпич N-P5): у прежнего
        // хозяина юнита больше нет, у нового появился.
        w.ensure_counts_for_test();
        change_unit_player(&mut w, u.index as usize, 0);
        assert_eq!(w.alive_by_owner(0), 1);
        assert_eq!(w.alive_by_owner(1), 0);
        w.check_derived_caches()
            .expect("счётчики живых после захвата разошлись с пересчётом");
    }

    /// Гейт `bneutral` (miscext.script:970) в трёх мирах, кирпич N-K24.
    ///
    /// Без перемирия захват открыт везде; в территориальном мире объект на
    /// СВОЕЙ земле не захватывается, а на чужой и ничейной — да; в мире БЕЗ
    /// территорий сетка ничейная целиком (dogenerate.inc:1377), `owner <> pl`
    /// истинно всюду, и захват работает как в войне — перемирие не защищает
    /// никого.
    #[test]
    fn peace_gate_follows_the_owner_cell() {
        let at = crate::fx::V2::from_int;
        let world = || {
            let mut w = World::new(
                1,
                crate::map::Map::open(48, 48),
                crate::scenario::m1_classes(),
            );
            w.start_match(&[0, 1]);
            w
        };
        // (1) Перемирия нет — гейт всегда открыт.
        let w = world();
        assert!(capturable_here(&w, 0, at(8, 22)));

        // (2) Перемирие с территориями: дома нельзя, за границей можно.
        let mut w = world();
        w.set_peacetime_option(1);
        w.fill_territory(&[(at(6, 22), 0), (at(42, 22), 1)]);
        assert!(!capturable_here(&w, 0, at(8, 22)), "дома не захватывают");
        assert!(capturable_here(&w, 0, at(42, 22)), "в гостях захватывают");

        // (3) Перемирие БЕЗ территорий: вся карта ничейная — захват открыт.
        let mut w = world();
        w.set_peacetime_option(1);
        assert!(w.peace_mode() && w.territory().is_empty());
        assert!(capturable_here(&w, 0, at(8, 22)));
        assert!(capturable_here(&w, 1, at(42, 22)));
    }

    /// Кирпич N-K120, путь «смена владельца».
    ///
    /// Постановка кирпича ждала, что смена владельца раскладывает отряд, как
    /// «стоп». По файлам оригинала это НЕ смена владельца вообще: пара
    /// `_player_SetSquadPosition(..., bCenter = True, ..., mode =
    /// gc_obj_order_move_mode_default, ...)` + `_player_StopSquad`
    /// (`data/scripts/lib/scenario.script:2297-2298`) висит ровно на одном
    /// действии редактора триггеров —
    /// `gc_trigger_action_player_unitsChangePlayer` (`:2250`), — и надстроена
    /// над `_misc_SquadChangePlayer` (miscext.script:1189-1214 — тело целиком,
    /// чтобы отрицательный вывод «раскладки внутри нет» был доказан, а не
    /// объявлен), который переносит к новому владельцу ОТРЯД ЦЕЛИКОМ: заводит
    /// отряд в списке нового игрока (`gPlayer[newPlInd].squads.Add`, `:1196`),
    /// копирует его (`TSquad.Assign`, `:1198`), обходит членов (`:1201-1207`),
    /// ставит `fPlIndex`, группу и коллизии (`:1209-1211`) и возвращает новый
    /// отряд (`Result := pNewSquad`, `:1212`). Ни `_squad_GetCentralPosAndDir`,
    /// ни `_player_SetSquadPosition`, ни `_player_StopSquad` в этих 26 строках
    /// нет. Второй и последний вызов той же
    /// функции — чит-команда чата (`miscext2.script:3219`, внутри
    /// `_misc_ProcessMessage`, `:2819`) — раскладки за собой НЕ делает: значит
    /// раскладка принадлежит действию триггера, а не смене владельца.
    ///
    /// Отрядной смены владельца у нас нет и взяться ей неоткуда: тик сценария
    /// с триггерами — отдельный непортированный кирпич N-K107, чата с читами
    /// нет. Единственная смена владельца в ядре — захват, и он ПОШТУЧНЫЙ
    /// `_misc_ChangePlayer` (miscext.script:894-959): боец выбывает из отряда
    /// старого владельца (`_unit_RemoveObjFromPlayerCounters`,
    /// unit.script:3869 → `:3902` → `TSquad.Remove`, `:3916`), отряд остаётся
    /// у прежнего хозяина, и ни раскладки, ни пересчёта фронта нет. Тест
    /// закрепляет именно это.
    ///
    /// Чего тест НЕ утверждает: что клетка захваченного обязана остаться за
    /// ним. Тут у нас ОТСТУПЛЕНИЕ, и оно ровно в этой точке: оригинальный
    /// `TSquad.Remove` (classes.script:1010-1026) делает две вещи разом —
    /// обнуляет клетку (`arGrid[i, j] := 0`, `:1016-1019`) и снимает
    /// `TObj.squad` (`:1023`), причём на пути захвата этот вызов живой (гейт
    /// `not bcaptured` на `unit.script:3899` закрывает только счётчик
    /// `killed`). Владелец утвердил очистку при следующей пересборке сетки
    /// ([`leave_squad`], `cc10cb2`, `squad-slot-lazy-cleanup`).
    /// Тест N-K120 проверяет, что ни одна клетка не получила нового жильца.
    #[test]
    fn capturing_a_squad_member_does_not_relay_the_squad() {
        use crate::formation::FormationKind;
        use crate::map::Map;
        use crate::scenario::{CLASS_DRUMMER, CLASS_OFFICER, CLASS_PIKEMAN};
        use crate::Command;

        let mut w = World::new(3, Map::open(96, 96), crate::scenario::m1_classes());
        let soldiers: Vec<_> = (0..36)
            .map(|k| w.spawn(0, CLASS_PIKEMAN, Map::tile_center(30 + k % 8, 30 + k / 8)))
            .collect();
        let officer = w.spawn(0, CLASS_OFFICER, Map::tile_center(28, 30));
        let drummer = w.spawn(0, CLASS_DRUMMER, Map::tile_center(28, 32));
        w.step(&[Command::FormSquad {
            officer,
            drummer,
            soldiers: soldiers.clone(),
            kind: FormationKind::Line,
        }]);
        assert!(w.squads[0].alive, "отряд обязан собраться");

        let grid_before = w.squads[0].grid.clone();
        let dir_before = w.squads[0].dir;
        let victim = soldiers[3];
        assert_eq!(w.unit(victim).unwrap().squad, Some(0));

        change_unit_player(&mut w, victim.index as usize, 1);

        assert_eq!(w.unit(victim).unwrap().owner, 1, "владелец сменился");
        assert_eq!(
            w.unit(victim).unwrap().squad,
            None,
            "захваченный выбывает из отряда старого владельца"
        );
        assert_eq!(
            w.squads[0].owner, 0,
            "сам отряд остаётся у прежнего хозяина"
        );
        assert!(
            w.squads.iter().all(|s| !s.alive || s.owner == 0),
            "у нового владельца отряда не появляется: _misc_SquadChangePlayer у нас нет"
        );
        assert_eq!(
            w.squads[0].dir, dir_before,
            "фронт не пересчитывается: _squad_GetCentralPosAndDir здесь не зовут"
        );
        for (cell, (now, was)) in w.squads[0].grid.iter().zip(grid_before.iter()).enumerate() {
            assert!(
                now.is_none() || now == was,
                "клетка {cell} получила нового жильца — значит смена владельца отряд разложила"
            );
        }
    }
    /// Кирпич N-K124: уход командира распускает отряд ЦЕЛИКОМ, как
    /// `TSquad.Destroy` (`classes.script:911-923`, `TObj(pObj).squad := -1`
    /// на `:919`), — рядовые снова свободны и пополнение их берёт. До правки
    /// отряд гас (`alive = false`), а `Unit::squad` рядовых оставался `Some`
    /// на мёртвом отряде, и они навсегда выпадали из `FillSquad`.
    #[test]
    fn losing_the_officer_frees_the_soldiers_for_refill() {
        use crate::formation::FormationKind;
        use crate::map::Map;
        use crate::scenario::{CLASS_DRUMMER, CLASS_OFFICER, CLASS_PIKEMAN};
        use crate::Command;

        let mut w = World::new(3, Map::open(96, 96), crate::scenario::m1_classes());
        let soldiers: Vec<_> = (0..36)
            .map(|k| w.spawn(0, CLASS_PIKEMAN, Map::tile_center(30 + k % 8, 30 + k / 8)))
            .collect();
        let officer = w.spawn(0, CLASS_OFFICER, Map::tile_center(28, 30));
        let drummer = w.spawn(0, CLASS_DRUMMER, Map::tile_center(28, 32));
        w.step(&[Command::FormSquad {
            officer,
            drummer,
            soldiers: soldiers.clone(),
            kind: FormationKind::Line,
        }]);
        assert!(w.squads[0].alive, "отряд обязан собраться");

        change_unit_player(&mut w, officer.index as usize, 1);
        assert!(!w.squads[0].alive, "без офицера отряд распущен");
        assert!(
            soldiers
                .iter()
                .all(|id| w.unit(*id).unwrap().squad.is_none()),
            "рядовые освобождены (`TObj.squad := -1`, classes.script:919)"
        );

        // Наблюдаемое действие: второй отряд, потерявший дюжину, добирает
        // штат из бывших рядовых первого — `_player_FillSquad` берёт только
        // свободных (`TObj.squad < 0`, unit.script:6233-6250), а других
        // свободных пикинёров на карте нет.
        let core: Vec<_> = (0..36)
            .map(|k| w.spawn(0, CLASS_PIKEMAN, Map::tile_center(42 + k % 8, 30 + k / 8)))
            .collect();
        let officer2 = w.spawn(0, CLASS_OFFICER, Map::tile_center(40, 30));
        let drummer2 = w.spawn(0, CLASS_DRUMMER, Map::tile_center(40, 32));
        w.step(&[Command::FormSquad {
            officer: officer2,
            drummer: drummer2,
            soldiers: core.clone(),
            kind: FormationKind::Line,
        }]);
        let s2 = w
            .squads
            .iter()
            .position(|s| s.alive && s.officer == Some(officer2))
            .expect("второй отряд");
        for id in core.iter().take(12) {
            w.kill(*id);
        }
        w.step(&[]);
        let before = w.squads[s2]
            .soldiers
            .iter()
            .filter(|id| w.unit(**id).is_some())
            .count();
        w.step(&[Command::FillSquad {
            units: vec![core[35]],
        }]);
        let taken = soldiers
            .iter()
            .filter(|id| w.unit(**id).unwrap().squad == Some(s2 as u16))
            .count();
        let after = w.squads[s2]
            .soldiers
            .iter()
            .filter(|id| w.unit(**id).is_some())
            .count();
        assert!(
            taken > 0 && after > before,
            "пополнение взяло освобождённых рядовых: taken={taken}, {before}→{after}"
        );
    }
}
