//! Классы юнитов — статы, с которыми работает ядро (целые и fixed-point).
//! Источник значений: конвертация из data::UnitSpec вне ядра либо встроенные
//! сценарии (scenario.rs). Часть состояния мира.

use crate::fx::Fx;
use serde::{Deserialize, Serialize};

/// Виды урона — индексы в protection (порядок SetObjBaseProtection,
/// unit.script:510-518). Нумерация НАША: она совпадает с порядком СТОЛБЦОВ
/// `SetObjBaseProtection`, а не со значениями `gc_obj_weapon_kind_*`
/// (dmscript.global:278-288), где `pike = 1`, а `cannonball = 7`.
pub const KIND_PIKE: u8 = 0;
pub const KIND_SWORD: u8 = 1;
pub const KIND_BULLET: u8 = 2;
pub const KIND_CANNISTER: u8 = 3;
pub const KIND_ARROW: u8 = 4;
pub const KIND_CANNONBALL: u8 = 5;
/// Столько столбцов заполняет `SetObjBaseProtection` — длина массива защиты.
pub const NUM_KINDS: usize = 6;

/// Виды урона БЕЗ столбца защиты. `SetObjBaseProtection` заполняет только
/// шесть индексов, поэтому `protection[firearrow]`, `protection[mortarball]`
/// и `protection[none]` в оригинале всегда 0 (`docs/spec/projectiles.md` §6.2).
/// Они всё равно нужны как ЗНАЧЕНИЯ `weapkind`: огненная стрела не получает
/// бонус строя атакующего (`miscext2.script:421`), а осколки после взрыва
/// раздают урон с `weaponkind = none` (`miscext2.script:632`).
pub const KIND_FIREARROW: u8 = 6;
pub const KIND_MORTARBALL: u8 = 7;
pub const KIND_NONE: u8 = 8;
/// `gc_obj_weapon_kind_heal = 9` (dmscript.global:288) — «оружие» священника
/// (`unit.script:1154`, `1167`, `1175`, `1184`). Столбца защиты у него нет:
/// `_misc_DoDamage` в ветке `bpriest` не вычитает НИЧЕГО — ни `protection`, ни
/// `shield`, ни бонусы строя (`miscext2.script:388-398`), а прибавляет сырой
/// `indamage` к `hp` цели. Номер 9 выбран равным номеру скрипта: столбцов
/// защиты он всё равно не занимает, а совпадение избавляет от ещё одной
/// таблицы перекодировки.
pub const KIND_HEAL: u8 = 9;

/// `objbase.protection[weapkind]` цели; виды без столбца защиты дают 0.
pub fn protection_of(protection: &[i32; NUM_KINDS], kind: u8) -> i32 {
    protection.get(kind as usize).copied().unwrap_or(0)
}

/// `gc_obj_material_*` (dmscript.global:267-276). Материал определяет, кто по
/// объекту вообще может бить: `_unit_CanKill` = `mmask(цели) and kmask(бьющего)`
/// (unit.script:193-198).
pub const MATERIAL_NONE: u8 = 0;
pub const MATERIAL_BODY: u8 = 1;
pub const MATERIAL_BUILDING: u8 = 2;
pub const MATERIAL_WOOD: u8 = 3;
pub const MATERIAL_SHIP: u8 = 4;
pub const MATERIAL_IRON: u8 = 5;
pub const MATERIAL_WOODWALL: u8 = 6;
pub const MATERIAL_WATER: u8 = 7;
/// `gc_obj_material_count` (dmscript.global:267).
pub const NUM_MATERIALS: usize = 9;

/// `objprop.mmask := 1 shl objprop.material` (unit.script:2592).
pub fn mmask(material: u8) -> u32 {
    1u32 << (material as u32 % 32)
}

/// `objprop.kmask` из аргументов `SetObjBaseMaterialCanKill(objprop, material,
/// ck0..ck4)` (unit.script:548-569, 2594-2597).
///
/// **Ловушка оригинала, переносится буквально:** в цикле `for i := 0 to
/// gc_obj_material_count-1` индексом массива служит ЗНАЧЕНИЕ аргумента, а не
/// позиция: `objprop.cankill[ck] := True`. Нулевой аргумент не «пропускается»,
/// а гасит `cankill[0]`. Для `i > 4` `ck` в скрипте не присваивается вовсе
/// (ветвей `case` только пять) и остаётся нулём — то есть снова гасит
/// `cankill[0]`. Итог: включены ровно те материалы, что перечислены
/// ненулевыми аргументами.
///
/// `args` — сырой `material_can_kill` спека: `[material, ck0, ck1, ck2, ck3, ck4]`.
pub fn kmask_from_can_kill(args: &[i64]) -> u32 {
    let mut mask = 0u32;
    for ck in args.iter().skip(1).take(5) {
        if *ck > 0 && (*ck as usize) < NUM_MATERIALS {
            mask |= 1u32 << *ck;
        }
    }
    mask
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeaponClass {
    pub damage: i32,
    /// Пауза между ударами, в тиках.
    pub pause_ticks: u16,
    /// ЗАМАХ перед ПЕРВЫМ ударом после входа в контакт, в тиках (кирпич
    /// N-K30). Переход `idle → attackN` контроллера `.acl` не содержит ни
    /// одного `actExecuteState`, то есть удара в нём нет: он лишь проигрывает
    /// клип `prepare{N}` (`animations/acl/infantry.acl:408-441`, та же запись
    /// `From = walk` — `:595-627`). У пикинёра `prepare0` = 135..144
    /// (`animations/aaf/pikeman.aaf:7`) — 10 кадров × 41 мс = 410 мс, то
    /// есть 8 тиков. Такт кадра в действии атаки — `Round(33 / 0.8)` = 41 мс:
    /// множитель темпа ДЕЛИТ интервал (`classgen::ATTACK_INTERVAL_FACTOR`,
    /// кирпич N-K139).
    ///
    /// 0 — замаха нет (переход играет сам клип атаки либо данных анимации у
    /// спека нет). Считает [`crate::classgen`], читает [`crate::combat`].
    #[serde(default)]
    pub windup_ticks: u16,
    /// ЦЕНА СМЕНЫ СТВОЛА в бою, в тиках: `swap_ticks[M]` — переход в ЭТОТ
    /// ствол (`attack{N}`) из состояния со стволом `M` (кирпич N-K90).
    ///
    /// У оригинала запись `.acl` ищется по ПАРЕ (откуда, куда), и пара со
    /// сменой ЦИФРЫ ствола — своя, с клипом `trans{M}{N}` вместо
    /// `prepare{N}`: `Name = attack0, From = idle1` играет `trans10`
    /// (`animations/acl/infantry.acl:848-881`), `From = attack1` — тот же
    /// клип (`:1078-1111`). `actExecuteState` в этих записях нет, значит
    /// время клипа проходит без ударов. У мушкетёра XVIII века `trans10` =
    /// 420..431 (`animations/aaf/musketeer18.aaf:17`) — 12 кадров × 41 мс =
    /// 492 мс, то есть 10 тиков; `trans01` = 408..420 (`:16`) — 13 кадров,
    /// 533 мс, 11 тиков.
    ///
    /// `swap_ticks[N]` (свой же слот) — всегда ноль: пары `attack{N} From
    /// idle{N}` в `.acl` нет вовсе, вход идёт прямо в петлю (инвариант
    /// кирпича N-K31). Ноль и там, где перехода нет в данных: у пушки и
    /// галеры стволов два, а клипов `trans*` нет ни одного, и смена ствола у
    /// них ДЕЙСТВИТЕЛЬНО бесплатна (спека `weapon-swap.md` §5 п.10).
    ///
    /// ИНДЕКС ЗДЕСЬ — НОМЕР СЛОТА ИГРЫ (`args[0]` вызова `SetObjBaseWeapon`,
    /// см. `classgen::slot_of`), тогда как [`crate::world::Unit::weapon_slot`]
    /// и `prev_weapon_tag` — позиция в ПЛОТНОМ `class.weapons`. Совпадают они
    /// потому, что у всех многоствольных sid слоты идут без разрывов
    /// (`0..n-1`), а односоставные закорочены веткой `from == to` в
    /// `combat::fire::enter_attack` (мушкетёр XVII века — один ствол под
    /// номером 1, `unit.script:773-774`, и до чтения массива дело не доходит).
    ///
    /// Считает [`crate::classgen`], читает [`crate::combat`].
    #[serde(default)]
    pub swap_ticks: [u16; 3],
    /// Мин/макс дальность атаки, мировые единицы.
    pub range_min: Fx,
    /// Прибавка к радиусу огня в move_idle (unit.script:779,951,8026–8028).
    #[serde(default)]
    pub idle_bonus: Fx,
    pub range_max: Fx,
    /// Радиус самостоятельного поиска цели.
    pub detect: Fx,
    /// `objprop.weapon[i].detectradiusmin` (`unit.script:533-534`) — БЛИЖНЯЯ
    /// граница окна, в котором это оружие вообще рассматривается:
    /// `_unit_GetWeaponToAttackIndex` требует `dist >= detectradiusmin`
    /// (`unit.script:6354`). Это не то же самое, что `range_min`: слот с
    /// негодной дистанцией не выбирается ВОВСЕ, то есть цель в «мёртвой зоне»
    /// не становится целью, а не «становится, но по ней не стреляют».
    /// У башни 550 px (`unit.script:2227`), у всей пехоты m1 — ноль.
    #[serde(default)]
    pub detect_min: Fx,
    /// `objprop.weapon[i].detectradiusmax` (`unit.script:534-535`) — ДАЛЬНЯЯ
    /// граница того же окна: `dist <= detectradiusmax + rbonus`
    /// (`unit.script:7896`, `6354`). У пушки окна ядра и картечи стыкуются
    /// ровно по 550 px, и без этого числа выбор ствола не воспроизводится.
    ///
    /// **Ноль = «не задано»**, и тогда верхней границы нет. В оригинале ноль
    /// означал бы «ствол годится только вплотную», но `SetObjBaseWeapon`
    /// задаёт `detectradiusmax` у каждого ствола шиппящейся игры (обычно
    /// 50000…100000 px), поэтому ноль у нас бывает только у классов, собранных
    /// руками (`scenario.rs`, тесты) и у спеков без извлечённого окна.
    #[serde(default)]
    pub detect_max: Fx,
    /// `objprop.weapon[i].attmask` — «принудительное оружие»: маска материалов,
    /// по которым этот ствол выбирается ДАЖЕ ЕСЛИ `kmask` объекта их не берёт
    /// (`unit.script:7863-7885`). 0 — обычный ствол.
    ///
    /// В `kmask` намеренно не вливается (`unit.script:2603-2606`), поэтому
    /// лучник сам здание не ищет, но по приказу игрока бьёт огненной стрелой.
    /// Носителей ровно 20 sid (`extracted/units.ron`): мушкетёры XVIII
    /// (`body|woodwall` = 66), лучники, татарин и гренадёры
    /// (`building|wood|woodwall` = 76), галера (68).
    #[serde(default)]
    pub attmask: u32,
    /// `objprop.weapon[i].cost[res]` — расход ЭТОГО ствола на выстрел
    /// (`_unit_ApplyWeaponCost(weapInd)`, `unit.script:7429-7451`): у пушки
    /// ядро 20 Fe + 40 C, картечь 24 Fe + 21 C (`unit.script:1705-1706`,
    /// `1712-1713`). Списывается со счёта владельца ВЫБРАННЫМ стволом.
    #[serde(default)]
    pub shot_cost: [i64; NUM_RESOURCES],
    /// KIND_* — какой protection цели вычитается из урона.
    pub kind: u8,
    /// `objprop.weapon[i].weaponid` — индекс типа снаряда в
    /// [`crate::World::weapons`] (`unit.script:2608-2609`).
    /// [`crate::weapon::WEAPON_NONE`] — снаряда нет, урон мгновенный
    /// (пики, сабли, штыки).
    #[serde(default)]
    pub weapon_type: u16,
    /// `objbase.weapon[i].dispertion` — разброс, ХРАНИТСЯ В ТАЙЛАХ, как в
    /// оригинале (`_misc_PixelsToTiles` при присваивании). Формула
    /// `_weapon_CalcShotDispertion` домножает его обратно на
    /// `gc_pixels_to_tile`, поэтому эффективно
    /// `maxdisp_тайлы = dist_тайлы · disp_px / 2000` (`weapon.script:627-646`).
    /// 0 — разброса нет (мушкеты, пики).
    #[serde(default)]
    pub dispersion: Fx,
}

/// Число видов ресурсов; порядок как в SetObjBasePrice оригинала
/// (и в extracted/units.ron): food, wood, stone, gold, iron, coal.
pub const NUM_RESOURCES: usize = 6;

/// `gc_obj_usage_peasant` (dmscript.global:330). Строить умеет ТОЛЬКО этот
/// usage: `_unit_TryBuild` выходит на любом другом (unit.script:9409), и
/// `_player_OrderUnitsToBuild` раздаёт точки строителя тоже только ему
/// (player.script:1164). Остальное выделение молча игнорируется.
pub const USAGE_PEASANT: i64 = 23;

/// `objbase.fishingmax` и `fishingspeed` (unit.script:1865–1866).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FishingStats {
    pub capacity: i64,
    /// Целых единиц еды за секунду хода к месту лова.
    pub rate: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitClass {
    pub sid: String,
    pub maxhp: i32,
    /// Мировых единиц в секунду.
    pub speed: Fx,
    /// Радиус тела (separation, контакт).
    pub radius: Fx,
    pub protection: [i32; NUM_KINDS],
    /// Цена спавна [food, wood, stone, gold, iron, coal] — списывается
    /// с ресурсов владельца при Command::Spawn.
    pub price: [i64; NUM_RESOURCES],
    /// Ствол «для панели»: самый дальнобойный из включённых слотов. Ядро
    /// стреляет НЕ из него, а из выбранного [`select_weapon`] слота
    /// ([`UnitClass::slots`]); поле остаётся ради клиента (иконка урона и
    /// признак «стрелок») и как запасной путь для классов, собранных руками.
    pub weapon: Option<WeaponClass>,
    /// `objprop.weapon[0..3]` — ВСЕ включённые стволы, индекс = номер слота
    /// оригинала (`unit.script:520-546`). Пусто у классов, собранных руками:
    /// тогда [`UnitClass::slots`] отдаёт единственный [`UnitClass::weapon`].
    ///
    /// Ствол включается фактом вызова `SetObjBaseWeapon` (`enabled := True`
    /// первой строкой, `:522`), поэтому «есть слот» = «есть запись здесь».
    #[serde(default)]
    pub weapons: Vec<WeaponClass>,
    /// objprop.minattackradius до обнуления малого минимума слота
    /// (unit.script:272–285,541–545). Для ручных классов вычисляется по слотам.
    #[serde(default)]
    pub search_min: Option<Fx>,
    /// Время найма в тиках. `buildtime` юнита ставится
    /// `SetObjBaseSearchBuildVisionScore` (unit.script:571-581) в КАДРАХ
    /// оригинала; секунды = кадры × `gc_frames_to_time` (0.03125,
    /// dmscript.global:174), тики = кадры × 20/32. Множитель
    /// `gc_buildtime_modifier = 10` (`_misc_BuildtimeToTime`,
    /// misc.script:478-482) относится к ЗДАНИЯМ и к найму НЕ применяется.
    /// 0 — класс не нанимается (или время не извлечено).
    pub build_ticks: u32,
    /// `objprop.costpercent` в СОТЫХ ПРОЦЕНТА (10000 = 100 %, 10050 = 100.5 %
    /// у `archerdip`, unit.script:1051). Каждый следующий экземпляр дороже в
    /// `(costpercent/100)^count` (`_unit_GetCostByID`, unit.script:5652-5690);
    /// база — 100 % (classes.script:3661).
    pub cost_percent: u32,
    #[serde(default)]
    pub fishing: FishingStats,
    /// `objprop.bmercenary`: множитель цены клипуется двойкой и считается
    /// вместе с парным наёмником (unit.script:5660-5675).
    pub mercenary: bool,
    /// `gc_obj_usage_*` из SetObjBaseUsage (dmscript.global:307-338). Ядру
    /// нужен ради [`UnitClass::is_peasant`]: приказ на стройку получает только
    /// крестьянин (unit.script:9409, player.script:1164).
    pub usage: i64,
    /// `objprop.aiforce` — ВЕС юнита в военных решениях ИИ (`_ai_GetArmyForce`
    /// суммирует его, `ai.script:2249-2267`). Шкала НЕ боевая: пикинёр 10,
    /// мушкетёр 3, кирасир 70, пушка 1, а мортира/четыре конных стрелка/башни —
    /// ноль (спека `ai-army.md` §6.2). Умолчание 0 явное — `TObjProp.Create`
    /// его не задаёт (classes.script:3656-3668). Читает [`crate::army`].
    #[serde(default)]
    pub aiforce: i64,
    /// `unitlock`: сколько экземпляров этого типа игрок может иметь
    /// одновременно; 0 — лимита нет. Секция UNIT LOCK нации
    /// (country.script:3118-3129) в шиппящейся игре содержит ровно две записи,
    /// и у обеих `id = lockid` (country.script:3123, 3129) — то есть тип
    /// заперт СВОИМ же счётчиком, поэтому число живёт прямо на классе.
    /// Из юнитов лимит есть только у парома: 10 (country.script:3129).
    pub unit_lock: u32,
    /// `objbase.shield` — плоская броня, вычитается из урона ДО бонусов строя
    /// и до `protection[kind]` (`miscext2.script:339-342`). У пехоты нулевая,
    /// растёт апгрейдами академии (`player.script:1799-1805`).
    #[serde(default)]
    pub shield: i32,
    /// `objprop.material` — `gc_obj_material_*` (обычно `body`).
    #[serde(default = "default_material_body")]
    pub material: u8,
    /// `objprop.kmask` — по каким материалам этот класс вообще может бить
    /// ([`kmask_from_can_kill`]). 0 — не может бить никого.
    #[serde(default)]
    pub kmask: u32,
    /// `objprop.artind` — слот лимита артиллерии, [`crate::access::ARTIND_NONE`]
    /// (= −1) у всего неартиллерийского. `gc_obj_artind_*`
    /// (dmscript.global:449-453): cannon 0, howitzer 1, mortar 2,
    /// multicannon 3; `framegun` делит слот 3 с многостволкой
    /// (unit.script:1852).
    pub artind: i8,
    /// Шаг поворота корпуса за ОДИН тик, в градусах: `rotatespeed * 2.225`
    /// (`units/unit.inc/ontagstates.inc:454`, `459`, `530`). Интервал шага —
    /// `TurnStepInterval = 50` мс (`data/objects/ref/refunit.prop:191`), то
    /// есть ровно наш тик при 20 Гц, поэтому пересчёта нет. Значения:
    /// пушка и рамная 2.225 (rotatespeed 1), гаубица и мортира 8.9 (4),
    /// органка и вся пехота 11.125 (5, `gc_obj_rotatespeed_default`,
    /// dmscript.global:622).
    #[serde(default = "default_turn_step")]
    pub turn_step: Fx,
    /// `TrackPointTurnStep` ЦИКЛА ХОДЬБЫ из `.acl` — на сколько градусов
    /// объект доворачивает КОРПУС ПО ХОДУ ДВИЖЕНИЯ за шаг
    /// `TurnStepInterval = 50` мс (`data/objects/ref/refunit.prop:191`), то
    /// есть за наш тик.
    ///
    /// Это НЕ [`UnitClass::turn_step`]: тот — разворот на цель перед
    /// выстрелом (`rotatespeed·2.225`, `objprop.rotatespeed`), а этот —
    /// свойство анимации хода (`refspeed.acl`: `fishboatwalk` 1.1125 (`:74-78`),
    /// `galleywalk` 4.45 (`:113-118`), остальные корабельные пресеты 2.225 — спека
    /// `naval.md` §5.1). Умолчание 10 — `data/animations/ref/refunit.acl:9`.
    ///
    /// **Читается только водными классами** ([`crate::movement`]): сухопутный
    /// юнит у нас по-прежнему поворачивается мгновенно по факту сдвига
    /// (долг `sim.object-direction`), и включать ему постепенный доворот —
    /// отдельная работа с пересчётом всех голденов.
    #[serde(default = "default_move_turn_step")]
    pub move_turn_step: Fx,
    /// `MoveStepInterval` объекта в миллисекундах — период ОДНОГО шага
    /// движения (`data/objects/ref/refunit.prop:177` = 25 мс; корабельные
    /// `.prop` его не перекрывают, спека `naval.md` §5.1).
    ///
    /// Само по себе число в скорость не входит: [`UnitClass::speed`] уже
    /// посчитана как `movestep*1000/interval`. Оно нужно апгрейду скорости:
    /// `MoveStepInterval := Floor(interval*objbase.speed)`
    /// (`units/unit.inc/initial.inc:233-234`, `player.script:1930`, `:1940-1941`) —
    /// ОКРУГЛЕНИЕ ВНИЗ, из-за которого +40 % дают не ×1.4, а ×25/17
    /// ([`crate::upgrade::speed_of`]).
    #[serde(default = "default_move_step_interval_ms")]
    pub move_step_interval_ms: u16,
    /// `objprop.bcapture` — объект не убивают, а ЗАБИРАЮТ СЕБЕ. В шиппящейся
    /// игре это ровно две категории юнитов: артиллерия (5 sid) и крестьяне
    /// всех наций, кроме `ukr` и `sco` (unit.script:1199, 1214, 1219).
    /// Из него выводятся [`UnitClass::bprotector`] и
    /// [`UnitClass::bcancapture`] (unit.script:2094-2098).
    #[serde(default)]
    pub bcapture: bool,
    /// `objprop.bartprepare` — доступен приказ «Обстрел местности»
    /// (`_player_OrderUnitsToAttackPoint`, player.script:2456-2463). Это НЕ
    /// развёртывание: режима prepare/deploy в Cossacks 3 нет вовсе
    /// (`docs/spec/artillery-capture.md` §3.4). С кирпича N-K18 это
    /// ЕДИНСТВЕННЫЙ гейт приказа «обстрел точки» и читается ядром
    /// (`World::order_attack_point`, world.rs); панели клиента то же
    /// поле нужно, чтобы кнопка бралась из данных, а не из списка sid.
    #[serde(default)]
    pub bartprepare: bool,
    /// `objprop.weapon[i].cost[res]` ВЫБРАННОГО ствола — расход на выстрел
    /// (unit.script:1705-1706, 1741-1742, 1774-1775, 1802-1803, 1832-1833).
    /// Не хватает — выстрел откладывается (`_unit_EnoughResForShot`,
    /// unit.script:7404-7427, 8205-8221). У всего, кроме артиллерии, нули.
    #[serde(default)]
    pub shot_cost: [i64; NUM_RESOURCES],
    /// `objprop.bturnoff` — «объект отключается без золота»: при золоте игрока
    /// меньше 4 выстрел откладывается на 100 кадров и сообщение
    /// `cantshootnogold` (unit.script:8185-8201).
    ///
    /// Флаг стоит РОВНО у тринадцати боевых классов юнита: офицеры
    /// (unit.script:1071, `officer18` :1108), барабанщики и волынщик (:1119),
    /// пять орудий (:1723, :1755, :1787, :1814, :1845) и корабли (:1894,
    /// :1979, :2086). У зданий он есть у башен и стен (:2169, :2238, :2263,
    /// :2297) — их расход у нас пока не перенесён вовсе
    /// (`building_combat::try_attack`, долг `ya2-damage.md` §7).
    ///
    /// Важно, что это НЕ синоним `shot_cost`: у мушкетёра и лучника расход на
    /// выстрел есть, а `bturnoff` нет — без золота они стреляют; у офицера
    /// наоборот.
    #[serde(default)]
    pub bturnoff: bool,
    /// `objprop.score` — четвёртый аргумент `SetObjBaseSearchBuildVisionScore`
    /// (unit.script:571-581, пикинёр — 10 в unit.script:636). Очки игрока:
    /// `+score` за появление объекта, `−score*2` за потерю, `+score*2`
    /// убийце (`counter.scores`, [`crate::stats`]).
    #[serde(default)]
    pub score: i64,
    /// `objprop.vision` — пятый аргумент `SetObjBaseSearchBuildVisionScore`
    /// (`unit.script:577-578`), целое 0…8. Радиус тумана войны —
    /// `20 + 4*vision` тайлов ([`UnitClass::vision_tiles`], `_unit_GetVision`,
    /// `unit.script:11565-11613`), и это ТРЕТЬЕ, ни на что не похожее число:
    /// у мушкетёра `searchradius = 15`, `radiusmax = 15`, а обзор 28 тайлов
    /// (`perception.md` §8.3).
    ///
    /// Ядром пока не читается: карта видимости — отдельная запись реестра
    /// (`sim.fog-of-war`). Число живёт в классе, чтобы клиенту и будущему
    /// туману не пришлось угадывать его заново.
    #[serde(default)]
    pub vision: u8,
    /// `objprop.consume[res]` — СОДЕРЖАНИЕ юнита (не расход на выстрел!):
    /// непрерывный отток из казны владельца (`_unit_AddObjToPlayerCounters`,
    /// unit.script:3809-3810). Индекс — НАШ (food = 0), но ключи в `extra`
    /// приходят в нумерации скрипта (`consume[1]` еда … `consume[6]` уголь).
    /// К еде юнита без [`UnitClass::nohungry`] прибавляется ещё
    /// `gc_obj_foodperunit = 30` (unit.script:3820-3821) — это делает
    /// [`crate::upkeep`], а не хранится в поле. У большинства пехоты нули,
    /// у конницы `consume[gold]`, у наёмников — только золото.
    #[serde(default)]
    pub consume: [i64; NUM_RESOURCES],
    /// `objprop.bnohungry` (unit.script:471 у зданий, у наёмников/артиллерии/
    /// кораблей — в мастер-`case`): «еду не ест». У кого он стоит, тот не
    /// прибавляет 30 еды к содержанию и НЕ умирает от голода
    /// (`nothing.inc:454`). У обычной пехоты и конницы флага нет.
    #[serde(default)]
    pub nohungry: bool,
    /// `objprop.bpriest := True` (unit.script:1158) — священник: он не бьёт, а
    /// ЛЕЧИТ. Флаг стоит ровно у четырёх sid (`priest`, `pope`, `mullah`,
    /// `padre`) и в оригинале разводит три места:
    ///
    /// 1. автопоиск идёт в режиме `scanmode = 1` — «свой раненый», а не враг
    ///    (`unit.script:5488-5489`, `4925-4936`);
    /// 2. `_misc_DoDamage` вместо урона прибавляет `hp` (`miscext2.script:
    ///    371-398`) и не поднимает тревогу (`:362`);
    /// 3. священник исключён из перебора армии ИИ (`WAI:1010`).
    ///
    /// В оригинале флаг и вид оружия [`KIND_HEAL`] всегда идут парой, но
    /// решают РАЗНЫЕ ветки, поэтому переносятся оба.
    #[serde(default)]
    pub bpriest: bool,
    /// Интервал стейт-машины юнита в миллисекундах — период БРОСКА голода/бунта
    /// (`StateMachineInterval`, refunit.prop:169). У обычного юнита 100,
    /// у крестьянина 135 (peaaus.prop:19), у артиллерии и кораблей 60
    /// (cannon.prop:19). Прямо в данных ядра его нет (это `.prop`, а не
    /// скрипт), поэтому [`crate::classgen`] выводит его из класса. Каданс в
    /// наших тиках держит целочисленный накопитель [`crate::world::Unit::sm_acc`]
    /// (спека §7.4).
    #[serde(default = "default_sm_interval")]
    pub sm_interval_ms: u16,
    /// `objprop.media` (`unit.script:1860`) — среда объекта:
    /// `gc_obj_media_land = 0`, `gc_obj_media_water = 1`, `gc_obj_media_fly = 2`
    /// (`dmscript.global:290-292`). Прямое присваивание в мастер-`case`,
    /// экстрактор кладёт его в `extra`; ключа нет — ноль (суша), потому что
    /// `gObjProp` обнуляется перед `_unit_InitBase` (player.script:160, 194).
    ///
    /// ВЫВЕСТИ ИЗ МАТЕРИАЛА НЕЛЬЗЯ: у рыбацкой лодки `media = water` при
    /// `material = wood` (`unit.script:1860-1863`). В шиппящейся игре признак
    /// стоит ровно у девяти sid: `battleship`, `chaika`, `ferry`, `fishboat`,
    /// `frigate`, `galley`, `xebec`, `yacht`, `yachttur`; `fly` не встречается
    /// ни разу.
    #[serde(default)]
    pub media: u8,
    /// `objprop.bshowdelay` — показывать ли индикатор перезарядки над
    /// объектом. Прямое присваивание в мастер-`case`, экстрактор кладёт его в
    /// `extra`; в поставке стои́т у 57 sid.
    ///
    /// Не путать со СМЫСЛОВЫМ признаком «стреляет снарядом»: на шиппящихся
    /// данных они совпадают, но это совпадение, а не определение — клиент
    /// обязан читать флаг (кирпич N-K72).
    #[serde(default)]
    pub show_delay: bool,
    // ---- море, второй слой (кирпич N-K81b, спека naval.md §6-§8) --------
    /// `objprop.transport` — вместимость десанта ПОШТУЧНО (список `inside`
    /// считается юнитами, а не «очками», `_unit_UnitsCanGoInside`,
    /// unit.script:10078). Присваивается в `unit.script` ровно один раз — у
    /// парома: `80+40 = 120` (`:2043`). Ноль у всех остальных = «не
    /// транспорт»; ровно так гейтит `_unit_CanGoInside` (`:10055`).
    #[serde(default)]
    pub transport: u32,
    /// `objprop.exitMaxDelay` в ТИКАХ — пауза между выпуском двух юнитов из
    /// транспорта (`_unit_TryExitUnits`, unit.script:12181). У парома
    /// `0.375` с (`:2048`) = 7.5 тика, округление вверх → 8 (та же
    /// конверсия, что у зданий, [`crate::classgen`]).
    #[serde(default)]
    pub exit_delay_ticks: u16,
    /// `objprop.bshotdirection` — стрельба с доворотом на борт
    /// (`_unit_TryAttack`, unit.script:8226-8255; `_unit_TryAttackPoint`,
    /// `:7620-7649`). Стои́т у всех вооружённых кораблей: `yacht`/`yachttur`
    /// (`:1898`), `galley` (`:1953`), `frigate`/`xebec`/`battleship` (`:1983`);
    /// у `chaika` наследуется от блока `yacht` (`:2024-2029` меняют только
    /// секторы).
    #[serde(default)]
    pub shot_direction: bool,
    /// Включённые секторы залпа — маска [`SHOT_FORWARD`] | [`SHOT_LEFT`] |
    /// [`SHOT_RIGHT`] | [`SHOT_BACK`] (`bshotforward`, `bshotleftflank`,
    /// `bshotrightflank`, `bshotback`). По кораблям (`unit.script`):
    /// `yacht`/`yachttur` — оба борта (`:1899-1902`), `galley` — только нос
    /// (`:1954-1957`), `frigate`/`xebec`/`battleship` — оба борта
    /// (`:1984-1987`), `chaika` — нос и корма (`:2026-2029`).
    #[serde(default)]
    pub shot_sectors: u8,
    /// `objprop.explradius`, тайлы — «взрывной радиус» ЦЕЛИ: снаряд с
    /// площадным уроном (кроме стрелы) задевает объект при `dist < r +
    /// explradius` (`_misc_DoRoundDamage`, miscext2.script:589). У кораблей
    /// это и есть размер корпуса: `fishboat` 25 px, `yacht`/`yachttur` 50,
    /// `galley` 75, `frigate`/`xebec` 80, `chaika` 50, `battleship` 105,
    /// `ferry` 95 (`unit.script:1871`, `:1897`, `:1952`, `:1982`, `:2011`,
    /// `:2025`, `:2047`); у артиллерии 25-50 px (`:1729`, `:1761`, `:1819`,
    /// `:1851`), у пехоты и конницы не присваивается (ноль).
    #[serde(default)]
    pub explradius: Fx,
    /// `objprop.explmedia` (`classes.script:3614`) — СРЕДА ВЗРЫВА объекта:
    /// по ней взрыв, попавший в этот объект, выбирает список потомков
    /// `customexplosions[explmedia]` (`doexplode.inc:92-93`, `:120`).
    /// [`EXPLMEDIA_SHIP`] у девяти водных классов, [`EXPLMEDIA_WOOD`] у пяти
    /// артиллерийских, у остальных не присваивается вовсе
    /// ([`EXPLMEDIA_DEFAULT`], `classes.script:3662`); здания среду не
    /// хранят — она у них общая ([`EXPLMEDIA_BUILDING`], `unit.script:464`).
    #[serde(default)]
    pub explmedia: u8,
    /// Секция `ExitPoints` объекта (`objcustom.cfg`) — смещения от центра в
    /// ЛОКАЛЬНЫХ осях, тайлы. У юнитов есть только у парома:
    /// `(0, 0)` и `(5.5, 0)` (`objcustom.cfg:26628-26639`) — центр и конец
    /// аппарели. В мир точка переводится поворотом на угол курса:
    /// `VectorRotateY(angle(dir))` (`_unit_GetExitPoint`, unit.script:4196-4201)
    /// переводит локальную +X в направление корпуса ([`UnitClass::exit_point_abs`]).
    #[serde(default)]
    pub exit_points: Vec<crate::fx::V2>,
    /// `CustomAABB` объекта (`objcustom.cfg:26606-27266`) — габарит корпуса
    /// для луча «свой на линии огня» (`_misc_IsBuildingInRay`,
    /// misc.script:2343-2346) и для «пробоя» снаряда ([`crate::impact`]):
    /// `[minx, maxx, miny, maxy, minz, maxz]` в локальных осях МОДЕЛИ, тайлы,
    /// в порядке ключей файла (`objcustom.cfg:26619-26627` — паром `X ±1`,
    /// `Y −0.2…1`, `Z ±3.5`). Лучу высоты не нужны (он идёт на +0.5 у обоих
    /// концов, unit.script:7690, и у всех девяти корпусов этот уровень внутри
    /// `miny..maxy`), «пробою» — нужны: без них крутая дуга сталкивалась бы с
    /// корпусом, над которым проходит (кирпич N-K142).
    /// У `fishboat` нули намеренно («ships would ignore
    /// fishboats in friendonline check», комментарий файла). `None` — секции
    /// нет: сухопутный юнит луч не держит.
    #[serde(default)]
    pub custom_aabb: Option<[Fx; 6]>,
}

/// `objprop.bshotforward` — сектор залпа «нос».
pub const SHOT_FORWARD: u8 = 1;
/// `objprop.bshotleftflank` — сектор залпа «левый борт».
pub const SHOT_LEFT: u8 = 2;
/// `objprop.bshotrightflank` — сектор залпа «правый борт».
pub const SHOT_RIGHT: u8 = 4;
/// `objprop.bshotback` — сектор залпа «корма».
pub const SHOT_BACK: u8 = 8;

/// `gc_obj_media_land` (`dmscript.global:290`).
pub const MEDIA_LAND: u8 = 0;
/// `gc_obj_media_water` (`dmscript.global:291`).
pub const MEDIA_WATER: u8 = 1;
/// `gc_obj_media_fly` (`dmscript.global:292`) — в шиппящейся игре не
/// встречается ни у одного объекта.
pub const MEDIA_FLY: u8 = 2;

// ---- `gc_obj_explmedia_*` (`dmscript.global:294-301`) ------------------
//
// СРЕДА ВЗРЫВА — это не среда движения ([`MEDIA_LAND`]): по ней взрыв
// выбирает, во что превратиться (`customexplosions[explmedia]`,
// `doexplode.inc:120`). У объекта она лежит в `objprop.explmedia`
// (`classes.script:3614`), у точки взрыва считается по воде и тегу карты
// (`doexplode.inc:91-111`).

/// `gc_obj_explmedia_default = 0` — «не определено»: у пехоты и конницы
/// `objprop.explmedia` не присваивается вовсе (`classes.script:3662`).
pub const EXPLMEDIA_DEFAULT: u8 = 0;
/// `gc_obj_explmedia_water = 1`.
pub const EXPLMEDIA_WATER: u8 = 1;
/// `gc_obj_explmedia_building = 2` — у КАЖДОГО здания
/// (`SetObjBuildingBaseSettings`, `unit.script:464`).
pub const EXPLMEDIA_BUILDING: u8 = 2;
/// `gc_obj_explmedia_ship = 3` — девять водных классов (`unit.script:1870`,
/// `:1896`, `:1951`, `:1981`, `:2046` и близнецы).
pub const EXPLMEDIA_SHIP: u8 = 3;
/// `gc_obj_explmedia_grass = 4` — среда точки, а не объекта.
pub const EXPLMEDIA_GRASS: u8 = 4;
/// `gc_obj_explmedia_wood = 5` — артиллерия (`unit.script:1728`, `:1760`,
/// `:1790`, `:1818`, `:1850`: cannon, howitzer, mortar, multicannon,
/// framegun).
pub const EXPLMEDIA_WOOD: u8 = 5;
/// `gc_obj_explmedia_rock = 6` — в поставке не присвоена ни одному объекту.
pub const EXPLMEDIA_ROCK: u8 = 6;
/// `gc_obj_explmedia_count = 7` — размер массива `customexplosions`
/// (`classes.script:4325`) и верхняя граница ветки потомков
/// (`doexplode.inc:112`).
pub const EXPLMEDIA_COUNT: u8 = 7;

/// `StateMachineInterval` по умолчанию — 100 мс (refunit.prop:169).
fn default_sm_interval() -> u16 {
    100
}

/// `gc_obj_rotatespeed_default * 2.225` = 11.125 °/тик.
fn default_turn_step() -> Fx {
    Fx::from_num(11125) / 1000
}

/// `MoveStepInterval` по умолчанию — 25 мс (`ref/refunit.prop:177`).
fn default_move_step_interval_ms() -> u16 {
    25
}

/// `TurnStepInterval` — 50 мс (`ref/refunit.prop:191`), ровно наш тик при
/// 20 Гц. Величина общая для всех объектов: ни один `.prop` её не
/// переопределяет, поэтому она константа модуля, а не поле класса.
pub const TURN_STEP_INTERVAL_MS: i64 = 50;

/// `TrackPointTurnStep` по умолчанию — 10 °/шаг
/// (`data/animations/ref/refunit.acl:9`).
fn default_move_turn_step() -> Fx {
    Fx::from_num(10)
}

fn default_material_body() -> u8 {
    MATERIAL_BODY
}

impl UnitClass {
    /// Крестьянин (`usage = gc_obj_usage_peasant`, dmscript.global:330).
    pub fn is_peasant(&self) -> bool {
        self.usage == USAGE_PEASANT
    }

    /// `objprop.media = gc_obj_media_water` (`dmscript.global:291`) — объект
    /// живёт на воде. Ступень «корабли» фильтра выделения
    /// (`onselection.inc:15`) читает именно это.
    pub fn is_water(&self) -> bool {
        self.media == crate::class::MEDIA_WATER
    }

    /// Транспорт десанта — `objprop.transport > 0` (`_unit_CanGoInside`,
    /// unit.script:10055; `_unit_CheckTransportOpenTrap`, `:11802`). В
    /// поставке это ровно паром (`:2043`).
    pub fn is_transport(&self) -> bool {
        self.transport > 0
    }

    /// Точка выхода №`ind` в МИРЕ — `_unit_GetAbsExitPoint(hnd, ind, rotate =
    /// true)` (unit.script:4239-4247): смещение из `objcustom.cfg` повёрнуто
    /// на угол курса и прибавлено к позиции. `VectorRotateY(angle)` с `angle =
    /// _misc_GetDirAngleToXVector(dir)` (`:4196-4201`, `misc.script:1475-1487`)
    /// переводит локальную ось +X в `dir`, а +Z — в `(-dir.y, dir.x)`
    /// (матрица `x' = x·cos + z·sin`, `z' = z·cos − x·sin` при `cos = dir.x`,
    /// `sin = −dir.y`, см. [`crate::rotate`]). `None` — точки с таким номером
    /// нет.
    pub fn exit_point_abs(
        &self,
        pos: crate::fx::V2,
        dir: crate::fx::V2,
        ind: usize,
    ) -> Option<crate::fx::V2> {
        let p = *self.exit_points.get(ind)?;
        let perp = crate::fx::V2::new(-dir.y, dir.x);
        Some(pos + dir.scale(p.x) + perp.scale(p.y))
    }

    /// ПОСЛЕДНЯЯ точка выхода в мире — `_unit_GetAbsLastExitPoint`
    /// (unit.script:4255-4270): у парома это конец аппарели, к нему идёт
    /// десант и от него он сходит на берег.
    pub fn last_exit_point_abs(
        &self,
        pos: crate::fx::V2,
        dir: crate::fx::V2,
    ) -> Option<crate::fx::V2> {
        self.exit_point_abs(pos, dir, self.exit_points.len().checked_sub(1)?)
    }

    /// Способ передвижения класса: `media = water` — по водному квадродереву
    /// (`TopologyGetTopologyQuadTree`, `unit.inc/initial.inc:279-285`) и с
    /// приоритетом коллизии `gc_collisiontag_water = 87`
    /// (`squad.script:727-730`), всё прочее — по суше.
    ///
    /// Ровно этот выбор делает `case gObjProp[...].media of` при рождении
    /// объекта (`initial.inc:279-284`): корабль и пехота ходят по РАЗНЫМ
    /// решёткам проходимости, а не по одной с разными штрафами.
    pub fn locomotion(&self) -> crate::map::Locomotion {
        if self.is_water() {
            crate::map::Locomotion::Ship
        } else {
            crate::map::Locomotion::Land
        }
    }

    /// Включённые стволы по номеру слота. Пустой [`UnitClass::weapons`]
    /// (класс собран руками) читается как один слот [`UnitClass::weapon`].
    pub fn slots(&self) -> &[WeaponClass] {
        if self.weapons.is_empty() {
            self.weapon.as_slice()
        } else {
            &self.weapons
        }
    }

    /// Ствол по номеру слота (`gc_statetag_weapon_0/1/2`, unit.script:7918).
    pub fn slot(&self, ix: u8) -> Option<&WeaponClass> {
        self.slots().get(ix as usize)
    }

    /// `_unit_GetMaxAttackRadius` (unit.script:288-311) — максимальный
    /// `radiusmax` по включённым стволам, «на сколько объект вообще достаёт».
    pub fn max_attack_radius(&self) -> Fx {
        self.slots()
            .iter()
            .map(|s| s.range_max)
            .fold(Fx::ZERO, |a, b| if b > a { b } else { a })
    }

    /// `_unit_GetMinAttackRadiusByObjProp` (unit.script:270-286) — минимальный
    /// `radiusmin` по включённым стволам. Он же граница «рукопашник /
    /// стрелок» (`minattackradius < 3.5`, unit.script:5150, 5462, 7189).
    pub fn min_attack_radius(&self) -> Fx {
        if let Some(min) = self.search_min {
            return min;
        }
        self.slots()
            .iter()
            .map(|s| s.range_min)
            .min()
            .unwrap_or(Fx::ZERO)
    }

    /// `objprop.searchradius` — радиус автопоиска врага. Число ОБЪЕКТА, а не
    /// ствола (`SetObjBaseSearchBuildVisionScore`, unit.script:573-574);
    /// у нас оно продублировано в каждый слот, поэтому берётся из первого.
    pub fn search_radius(&self) -> Fx {
        self.slots().first().map_or(Fx::ZERO, |s| s.detect)
    }

    /// Радиус тумана войны в тайлах: `floor(20 + 4*vision)`
    /// (`_unit_GetVision`, unit.script:11569-11570).
    pub fn vision_tiles(&self) -> u32 {
        20 + 4 * u32::from(self.vision)
    }

    /// `_unit_CanKill` (unit.script:193-198): `mmask(цели) and kmask(меня)`.
    pub fn can_kill(&self, target_material: u8) -> bool {
        self.kmask & mmask(target_material) != 0
    }

    /// `objprop.bArtillery`. Флаг живёт в движке рядом с `artind`, и сам
    /// оригинал приравнивает одно к другому: `var bArtillery : Boolean =
    /// (artind>=0)` (units/building.inc/doprogressorders.inc:156). Нужен
    /// бонусу дальности от высоты: артиллерии он вчетверо, остальным вдвое
    /// (unit.script:7856-7859).
    pub fn is_artillery(&self) -> bool {
        self.artind > crate::access::ARTIND_NONE
    }

    /// `objprop.bprotector := not objprop.bcapture` (unit.script:2094) — юнит
    /// МЕШАЕТ захвату соседа. Артиллерия и захватываемые крестьяне не мешают,
    /// украинский и шотландский крестьянин — мешает.
    pub fn bprotector(&self) -> bool {
        !self.bcapture
    }

    /// `objprop.bcancapture := (not bcapture) and (usage <> peasant)`
    /// (unit.script:2097) — юнит МОЖЕТ забрать чужой объект себе. Крестьянин
    /// не может никогда: у большинства наций из-за `bcapture`, у `ukr`/`sco` —
    /// из-за второй половины условия.
    pub fn bcancapture(&self) -> bool {
        !self.bcapture && self.usage != USAGE_PEASANT
    }
}

/// `gc_obj_rotatespeed_default * 2.225` — шаг поворота всего, чему
/// `objprop.rotatespeed` не присвоен (dmscript.global:622).
pub const TURN_STEP_DEFAULT_MILLI: i64 = 11_125;

/// `gc_unit_meleeattackradius = 3.5` (dmscript.global:197) — граница
/// «рукопашное оружие»: только стволу ДАЛЬШЕ неё достаётся бонус высоты
/// (`unit.script:7870`, `8014`).
fn melee_radius() -> Fx {
    Fx::from_num(7) / 2
}

/// Окно пригодности ствола: `dist >= detectradiusmin` и
/// `dist <= detectradiusmax + rbonus` (`unit.script:6354`, `7896`). Нулевой
/// `detect_max` читается как «границы нет» (см. [`WeaponClass::detect_max`]).
fn in_detect_window(s: &WeaponClass, dist: Fx, rbonus: Fx) -> bool {
    dist >= s.detect_min && (s.detect_max <= Fx::ZERO || dist <= s.detect_max + rbonus)
}

/// Выбор ствола на дистанции `dist` по цели с материалом `target_mmask`.
///
/// Один код на две функции оригинала, различающиеся ДВУМЯ строками
/// (`weapon-slots.md` §4.2):
///
/// * `building_rules = false` — инлайн внутри `_unit_TryAttack`
///   (`unit.script:7852-7915`): `break` первого прохода стоит ВНЕ `if attmask
///   and mmask` (`:7883`), поэтому первый же слот с ненулевым `attmask`
///   исключается из второго прохода, совпал он с целью или нет. Отсюда
///   «гренадёр не кидает гранату в пехоту»: её `attmask` не содержит `body`,
///   а из общего прохода она выброшена;
/// * `building_rules = true` — `_unit_GetWeaponToAttackIndex`
///   (`:6376-6451`): там `break` стоит внутри совпадения, и несовпавший
///   `attmask`-слот участвует во втором проходе наравне со всеми.
///
/// Три буквальности, общие для обеих веток:
///
/// 1. ближняя граница рассмотрения — `detectradiusmin`, а НЕ `radiusmin`
///    (`dist >= detectradiusmin`, `:7896`): слот, не попавший в окно детекта,
///    не рассматривается вовсе — это и есть «мёртвая зона»;
/// 2. попадание в окно огня `[radiusmin, radiusmax+rbonus]` во втором проходе
///    побеждает НЕМЕДЛЕННО (`break`, `:7906`), даже если `attmask`-слот дал
///    меньшую `nearestWeaponDist`;
/// 3. `rbonus` (бонус высоты) достаётся только стволу с
///    `radiusmax > gc_unit_meleeattackradius` (`:7870`).
///
/// `None` — «ствола нет»: у оригинала это `weapon = -1`, то есть
/// `targetnotvalid` и снятие приказа (`:8168-8175`).
pub fn select_weapon(
    slots: &[WeaponClass],
    target_mmask: u32,
    kmask: u32,
    dist: Fx,
    bonus_rng: Fx,
    building_rules: bool,
) -> Option<usize> {
    let mut weapon: Option<usize> = None;
    let mut nearest = Fx::MAX;
    let mut att_ind: Option<usize> = None;
    let rbonus = |s: &WeaponClass| {
        if s.range_max > melee_radius() {
            bonus_rng
        } else {
            Fx::ZERO
        }
    };

    // Проход 1: «принудительное оружие».
    for (i, s) in slots.iter().enumerate() {
        if s.attmask == 0 {
            continue;
        }
        if !building_rules {
            att_ind = Some(i);
        }
        if s.attmask & target_mmask != 0 {
            if building_rules {
                att_ind = Some(i);
            }
            let rb = rbonus(s);
            if in_detect_window(s, dist, rb) {
                let tmp = (s.range_min - dist)
                    .abs()
                    .min((s.range_max + rb - dist).abs());
                if tmp < nearest {
                    weapon = Some(i);
                    nearest = tmp;
                }
            }
            if building_rules {
                break;
            }
        }
        if !building_rules {
            break;
        }
    }

    // Проход 2: обычные стволы — только если материал цели вообще берётся.
    if kmask & target_mmask != 0 {
        for (i, s) in slots.iter().enumerate() {
            if att_ind == Some(i) {
                continue;
            }
            let rb = rbonus(s);
            if !in_detect_window(s, dist, rb) {
                continue;
            }
            let tmp = if dist < s.range_min {
                s.range_min - dist
            } else if dist > s.range_max + rb {
                dist - (s.range_max + rb)
            } else {
                return Some(i); // в окне огня — берём и выходим (:7906)
            };
            if tmp < nearest {
                weapon = Some(i);
                nearest = tmp;
            }
        }
    }
    weapon
}

/// Выбор ствола для стрельбы ПО ТОЧКЕ — `_unit_GetWeaponToAttackIndexByPoint`
/// (`unit.script:6327-6371`). Это ОТДЕЛЬНАЯ функция оригинала, а не
/// [`select_weapon`] с фиктивной целью, и различий ровно три:
///
/// 1. **материала нет вовсе**: ни `attmask`, ни `kmask` не участвуют — у точки
///    нет `mmask`, поэтому первого прохода «принудительное оружие» здесь нет, а
///    второй идёт по ВСЕМ включённым стволам (`:6352`);
/// 2. верхняя граница окна огня СТРОГАЯ: `dist < radiusmax + rbonus`
///    (`:6356`) — у [`select_weapon`] она нестрогая (`:7902`);
/// 3. кандидат перезаписывается ещё и по третьей альтернативе — «попал в окно
///    огня» (`(nearestWeaponInd = −1) or (tmp < nearest) or bDistanceOk`,
///    `:6358`), и только после записи цикл прерывается (`:6362-6363`).
///
/// **`bonus_rng` здесь НЕ клипуется нулём.** Функция оригинала считает свой
/// бонус сама и БЕЗ `MaxFloat`: `bonusrng := (py − dstHeight)*2` (`:6339`) —
/// в отличие от дистанционных гейтов `_unit_TryAttackPoint`, где стои́т
/// `MaxFloat(..., 0)` (`:7552`). Значит при стрельбе ВВЕРХ бонус
/// ОТРИЦАТЕЛЬНЫЙ и СУЖАЕТ оба окна — и детекта (`:6354`), и огня (`:6356`).
/// У пушки окна стволов состыкованы встык (картечь `[0, 550]`, ядро
/// `[550, 100000]` px, `unit.script:1703`, `:1710`), поэтому подъём цели на
/// тайл разрывает стык и образует дыру, в которой ствол не выбирается вовсе.
/// Аргументом бонус приходит только потому, что карта живёт в `World`, а эта
/// функция чистая.
///
/// `rbonus` достаётся только стволу с `radiusmax > gc_unit_meleeattackradius`
/// (`:6348-6351`), как и везде.
///
/// `None` — ствола нет: у оригинала `weapon = -1` (`:6368`, тело функции
/// `:6327-6372`), то есть `res := 2` и снятие приказа обстрела
/// (`unit.script:7740-7746`).
pub fn select_weapon_by_point(slots: &[WeaponClass], dist: Fx, bonus_rng: Fx) -> Option<usize> {
    let mut weapon: Option<usize> = None;
    let mut nearest = Fx::MAX;
    for (i, s) in slots.iter().enumerate() {
        let rb = if s.range_max > melee_radius() {
            bonus_rng
        } else {
            Fx::ZERO
        };
        if !in_detect_window(s, dist, rb) {
            continue;
        }
        let distance_ok = dist >= s.range_min && dist < s.range_max + rb;
        let tmp = (s.range_min - dist)
            .abs()
            .min((s.range_max + rb - dist).abs());
        if weapon.is_none() || tmp < nearest || distance_ok {
            weapon = Some(i);
            nearest = tmp;
            if distance_ok {
                break;
            }
        }
    }
    weapon
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(v: i64) -> Fx {
        Fx::from_num(v * 3) / 160
    }

    /// Слот с окнами оригинала: `[radiusmin, radiusmax]` и
    /// `[detectradiusmin, detectradiusmax]` в пикселях.
    fn slot(rmin: i64, rmax: i64, dmin: i64, dmax: i64, attmask: u32) -> WeaponClass {
        WeaponClass {
            damage: 1,
            pause_ticks: 10,
            windup_ticks: 0,
            range_min: {
                let r = px(rmin);
                // `gbool_use_nomeleeminradius` (dmscript.source:69).
                if r < melee_radius() {
                    Fx::ZERO
                } else {
                    r
                }
            },
            range_max: px(rmax),
            detect_min: px(dmin),
            detect_max: px(dmax),
            attmask,
            ..Default::default()
        }
    }

    /// Пушка (`unit.script:1703`, `1710`): слот 0 — ядро, окно детекта
    /// `[550, 100000] px`, окно огня `[550, 2160] px`; слот 1 — картечь,
    /// детект `[0, 550] px`, огонь `[0, 450] px`. Окна стыкуются ровно.
    fn cannon() -> Vec<WeaponClass> {
        vec![slot(550, 2160, 550, 100_000, 0), slot(0, 450, 0, 550, 0)]
    }

    /// Таблица `weapon-slots.md` §4.5: 5 тайлов — картечь, 9 — картечь
    /// (подойти), 10.3125 — ядро, 45 — ядро (подойти). Это и есть закрытие
    /// долга «пушка молчит ближе 10.3 тайла».
    #[test]
    fn cannon_windows_join_without_gap() {
        let c = cannon();
        let body = mmask(MATERIAL_BODY);
        let pick = |d: Fx| select_weapon(&c, body, body, d, Fx::ZERO, false);
        assert_eq!(pick(Fx::from_num(5)), Some(1), "5 тайлов — картечь");
        assert_eq!(pick(Fx::from_num(9)), Some(1), "9 тайлов — всё ещё картечь");
        assert_eq!(pick(px(550)), Some(0), "ровно 10.3125 — ядро (dist >= min)");
        assert_eq!(pick(Fx::from_num(45)), Some(0), "45 тайлов — ядро");
        // Зазора между окнами нет: на любой дистанции ствол выбирается.
        for d in 0..=60 {
            assert!(
                pick(Fx::from_num(d)).is_some(),
                "на {d} тайлах ствол не выбран"
            );
        }
    }

    /// Гренадёр (`unit.script:1228-1240`): слот 0 штык (`attmask = 0`),
    /// слот 1 мушкет, слот 2 граната (`attmask = building|wood|woodwall`).
    fn grenadier() -> Vec<WeaponClass> {
        vec![
            slot(25, 80, 0, 400, 0),
            slot(400, 900, 400, 50_000, 0),
            slot(
                200,
                500,
                0,
                50_000,
                mmask(MATERIAL_BUILDING) | mmask(MATERIAL_WOOD) | mmask(MATERIAL_WOODWALL),
            ),
        ]
    }

    /// `break` первого прохода стоит ВНЕ `if attmask and mmask`
    /// (`unit.script:7883`): слот 2 запоминается как `AttMaskInd` и выпадает
    /// из второго прохода — по пехоте граната не выбирается никогда.
    #[test]
    fn grenade_never_goes_at_infantry_but_always_at_buildings() {
        let g = grenadier();
        let body = mmask(MATERIAL_BODY);
        let building = mmask(MATERIAL_BUILDING);
        // По пехоте: 3 тайла — штык, 10 тайлов — мушкет, гранаты нет нигде.
        for d in 0..=16 {
            let pick = select_weapon(&g, body, body, Fx::from_num(d), Fx::ZERO, false);
            assert_ne!(pick, Some(2), "граната по пехоте на {d} тайлах");
        }
        assert_eq!(
            select_weapon(&g, body, body, Fx::from_num(3), Fx::ZERO, false),
            Some(0)
        );
        assert_eq!(
            select_weapon(&g, body, body, Fx::from_num(10), Fx::ZERO, false),
            Some(1)
        );
        // По зданию: `kmask` пехоты здания не берёт, второй проход выключен —
        // остаётся только граната.
        assert_eq!(
            select_weapon(&g, building, body, Fx::from_num(5), Fx::ZERO, false),
            Some(2)
        );
        // На 20 тайлах граната всё ещё ЕДИНСТВЕННЫЙ кандидат (окно детекта
        // 0..50000 px), но её окно огня 3.75..9.375 не выполнено — юнит
        // подойдёт (проверка дистанции — уже в `combat::attack`).
        assert_eq!(
            select_weapon(&g, building, body, Fx::from_num(20), Fx::ZERO, false),
            Some(2)
        );
    }

    /// Разница юнита и здания в две строки (`weapon-slots.md` §4.2):
    /// у здания несовпавший `attmask`-слот участвует во втором проходе.
    #[test]
    fn building_rules_keep_unmatched_attmask_slot() {
        // Слот 0 с `attmask = building`, слот 1 обычный, оба достают цель.
        let s = vec![
            slot(0, 800, 0, 50_000, mmask(MATERIAL_BUILDING)),
            slot(0, 900, 0, 50_000, 0),
        ];
        let body = mmask(MATERIAL_BODY);
        // Юнит: слот 0 исключён из второго прохода — остаётся слот 1.
        assert_eq!(
            select_weapon(&s, body, body, Fx::from_num(5), Fx::ZERO, false),
            Some(1)
        );
        // Здание: `AttMaskInd` остался -1, побеждает слот 0 (первый в окне).
        assert_eq!(
            select_weapon(&s, body, body, Fx::from_num(5), Fx::ZERO, true),
            Some(0)
        );
    }

    /// Мушкетёр XVIII (`unit.script:943-946`): штык `attmask = body|woodwall`,
    /// детект 0..400 px, огонь 0..65 px; мушкет детект 400..50000 px.
    #[test]
    fn musketeer18_bayonet_and_musket_share_the_border() {
        let m = vec![
            slot(
                35,
                65,
                0,
                400,
                mmask(MATERIAL_BODY) | mmask(MATERIAL_WOODWALL),
            ),
            slot(400, 900, 400, 50_000, 0),
        ];
        let body = mmask(MATERIAL_BODY);
        let building = mmask(MATERIAL_BUILDING);
        // 3 тайла: штык (мушкет вне окна детекта).
        assert_eq!(
            select_weapon(&m, body, body, Fx::from_num(3), Fx::ZERO, false),
            Some(0)
        );
        // Ровно 7.5 тайла (400 px): штык вне детекта, мушкет в окне огня.
        assert_eq!(
            select_weapon(&m, body, body, px(400), Fx::ZERO, false),
            Some(1)
        );
        // По ЗДАНИЮ ствола нет вовсе: ни `kmask`, ни `attmask` штыка его не
        // берут — приказ снимается (`unit.script:8168-8175`).
        assert_eq!(
            select_weapon(&m, building, body, Fx::from_num(3), Fx::ZERO, false),
            None
        );
        // По ДЕРЕВЯННОЙ СТЕНЕ: второго прохода нет (`kmask` только body),
        // но `attmask` штыка содержит `woodwall`.
        assert_eq!(
            select_weapon(
                &m,
                mmask(MATERIAL_WOODWALL),
                body,
                Fx::from_num(1),
                Fx::ZERO,
                false
            ),
            Some(0)
        );
    }

    /// Бонус высоты достаётся только НЕ рукопашному стволу
    /// (`radiusmax > 3.5`, unit.script:7870).
    #[test]
    fn height_bonus_only_for_ranged_slot() {
        let s = vec![slot(0, 100, 0, 100, 0), slot(400, 900, 400, 50_000, 0)];
        let body = mmask(MATERIAL_BODY);
        let bonus = Fx::from_num(4);
        // 18 тайлов — дальше окна огня мушкета (16.875), но бонус 4 его
        // накрывает: ствол выбран с попаданием в окно.
        assert_eq!(
            select_weapon(&s, body, body, Fx::from_num(18), bonus, false),
            Some(1)
        );
        // Рукопашному слоту тот же бонус не помогает: его окно детекта
        // 0..1.875 тайла.
        assert!(!in_detect_window(&s[0], Fx::from_num(18), bonus));
    }

    /// `min_attack_radius` = минимум по слотам, `max_attack_radius` = максимум
    /// (`unit.script:270-311`).
    #[test]
    fn radii_are_aggregated_over_slots() {
        let mut c = UnitClass {
            sid: "test".into(),
            maxhp: 1,
            speed: Fx::ZERO,
            radius: Fx::ZERO,
            protection: [0; NUM_KINDS],
            price: [0; NUM_RESOURCES],
            weapon: None,
            weapons: cannon(),
            search_min: None,
            build_ticks: 0,
            cost_percent: 0,
            fishing: Default::default(),
            mercenary: false,
            usage: 0,
            aiforce: 0,
            unit_lock: 0,
            shield: 0,
            material: MATERIAL_BODY,
            kmask: 0,
            artind: -1,
            turn_step: Fx::ZERO,
            move_turn_step: Fx::ZERO,
            move_step_interval_ms: 25,
            bcapture: false,
            bartprepare: false,
            shot_cost: [0; NUM_RESOURCES],
            bturnoff: false,
            score: 0,
            vision: 1,
            consume: [0; NUM_RESOURCES],
            nohungry: false,
            bpriest: false,
            sm_interval_ms: 100,
            media: crate::class::MEDIA_LAND,
            show_delay: false,
            transport: 0,
            exit_delay_ticks: 0,
            shot_direction: false,
            shot_sectors: 0,
            explradius: crate::fx::Fx::ZERO,
            explmedia: crate::class::EXPLMEDIA_DEFAULT,
            exit_points: Vec::new(),
            custom_aabb: None,
        };
        assert_eq!(c.max_attack_radius(), px(2160));
        assert_eq!(c.min_attack_radius(), Fx::ZERO, "картечь бьёт от нуля");
        assert_eq!(c.vision_tiles(), 24);
        // Пустой список слотов читается как единственный `weapon`.
        c.weapons.clear();
        c.weapon = Some(slot(550, 2160, 550, 100_000, 0));
        assert_eq!(c.slots().len(), 1);
        assert_eq!(c.max_attack_radius(), px(2160));
        assert_eq!(c.min_attack_radius(), px(550));
    }
}
