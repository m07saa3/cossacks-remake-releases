//! Чистая игровая логика клиента — без Bevy-рантайма, покрыта тестами.
//!
//! Мост к симу — плоский снимок [`UnitView`]: индекс в снимке = индекс слота
//! в `World::units` (включая мёртвые слоты — они держат индексацию). f32
//! здесь разрешён: запрет float действует только в crates/sim и crates/data,
//! клиент — визуальный наблюдатель поверх детерминированного ядра.

pub mod aclplay;
pub mod ambient;
pub mod anim;
pub mod balloon;
pub mod buildplace;
pub mod construct;
pub mod detail;
pub mod endgame;
pub mod field;
pub mod footsteps;
pub mod fow;
pub mod guicolor;
pub mod hotkeys;
pub mod interp;
pub mod killcount;
pub mod loading;
pub mod logmsg;
pub mod mainmenu;
pub mod naval;
pub mod order_feedback;
pub mod orders;
pub mod outcome;
pub mod pacing;
pub mod paperwin;
pub mod pausemenu;
pub mod peacetime;
pub mod pick;
pub mod playercolor;
pub mod projectiles;
pub mod season;
pub mod select;
pub mod soundcat;
pub mod soundgrid;
pub mod uisound;
pub mod walls;
pub mod worldfx;
pub mod worldhud;

use sim::{Fx, Order, UnitId, World};

/// Активная работа юнита для звука (`docs/spec/sounds.md` §8.8). Идёт ОТДЕЛЬНО
/// от боя: рубка/добыча/стройка озвучиваются по «удару» цикла работы, а не по
/// кулдауну оружия. У жатвы поля и добычи руды (шахта) звука нет.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkKind {
    None,
    /// Жатва серпом на клетке поля (`workfood`, `peasant.acl:2141`).
    Food,
    /// Удар топором по дереву (`workwood`).
    Wood,
    /// Удар киркой по камню (`workstone`).
    Stone,
    /// Удар молотком при стройке/ремонте (`workconstruct`).
    Construct,
}

/// Плоский взгляд на слот юнита.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnitView {
    pub naval: naval::Naval,
    pub id: UnitId,
    pub alive: bool,
    pub owner: u8,
    /// Индекс класса в `World::classes`.
    pub class: u16,
    pub squad: Option<u16>,
    pub stand_ground: bool,
    /// `TObj.bsearchenemy` (`Unit::search_enemy`) — юнит сам ищет цель.
    /// Панель собирает по нему `bsearchvictim`/`bnosearchvictim`
    /// (`showunitcontrol.inc:330-331`, `:491-492`) — рамку «нажато» на
    /// кнопках `unit|enableattack` и `unit|disableattack` (`:1494-1495`).
    pub search_enemy: bool,
    /// Позиция в мировых единицах сима (1 тайл = 1.0).
    pub x: f32,
    pub y: f32,
    /// `Unit::facing` — куда юнит СМОТРИТ по мнению сима (единичный вектор в
    /// осях `(x, y = игровой Z)`). Рендер крутит юнита сам, по дельте позиций
    /// (`interp::update_facing`), но у ТОЛЬКО ЧТО РОДИВШЕГОСЯ дельты ещё нет —
    /// вот тут и берётся это поле. До кирпича «крестьяне спиной» его не было
    /// вовсе, и новорождённый получал константу «спиной к камере», из-за чего
    /// стартовые 18 крестьян (крен 180° — лицом к камере) стояли задом.
    pub facing: (f32, f32),
    /// Радиус тела класса — размер диска (клик идёт коробкой, [`pick_box`]).
    ///
    /// [`pick_box`]: UnitView::pick_box
    pub radius: f32,
    /// Коробка клика класса (`control.script:184`): у пехоты и конницы
    /// эталонная, у артиллерии — своя из `.prop`
    /// ([`pick::HitBox`], `objects/units/cannon.prop:49-54`). Единственное
    /// поле взгляда, которое ставится НЕ из мира: числа лежат в файлах
    /// игрока, поэтому [`view_units`] кладёт сюда эталон, а клиент сразу
    /// после сборки взглядов проставляет классовые
    /// ([`pick::apply_class_boxes`] в `game::pump`).
    pub pick_box: pick::HitBox,
    /// Доля оставшегося hp 0..1 — яркость диска.
    pub hp_frac: f32,
    /// Стрелок (range_max > 2 тайла) — палитра как в battle-viewer.
    pub ranged: bool,
    /// Тиков до готовности оружия (`Unit::cooldown`) — визуализация полоски
    /// перезарядки (`unitpanel::build`). Растёт и штрафными паузами БЕЗ
    /// выстрела (свои на линии огня, помеха/здание на линии, нехватка золота
    /// или боеприпаса, `blockshot` при захвате — `combat/fire.rs`,
    /// `capture.rs`), поэтому «удар» этим полем не детектируют — сигнал удара
    /// смотри [`UnitView::strike_seq`] (N-C136, круг 2).
    pub cooldown: u16,
    /// `Unit::strike_seq` — счётчик СОСТОЯВШИХСЯ ударов, растёт РОВНО в
    /// `combat::shoot`/`combat::shoot_point`. Сигнал attack-анимации для
    /// `logic::anim` и звука удара: смена значения (не «больше», поле
    /// оборачивается) = в этот тик был удар, штрафная пауза так не отмечена.
    pub strike_seq: u16,
    pub attack_state: Option<u8>,
    pub clip_ticks: u16,
    pub clip_after_strike: bool,
    pub prev_weapon_tag: Option<u8>,
    /// «Оружие в руках» (`Unit::weapon_ready`, тег `gc_statetag_weapon_0`):
    /// боевая стойка вместо походной. Ставится В МОМЕНТ ЗАПУСКА приказа —
    /// attack-move и атака, а не по контакту с врагом (`miscext.script:626`).
    /// Аниматор берёт по нему `idle0`/`walk0` вместо `idle`/`walk`
    /// (`unit.script:10928-10940`).
    pub weapon_ready: bool,
    /// `Unit::is_inside` — юнит спрятан ВНУТРИ (`visual_hide`): не рисуется,
    /// не выбирается, ОБЗОРА НЕ ДАЁТ (`_unit_GetVision` требует
    /// `GetGameObjectVisibleByHandle`, `unit.script:11590, 11610`) и не имеет
    /// точки на миникарте ([`crate::minimap`]). «Внутри» — это И здание
    /// (`Unit::inside`, шахта), И транспорт (`Unit::aboard`, паром): обе
    /// ветки приказа сходятся в одном `_unit_DoHideInside`
    /// (`miscext.script:385` → `unit.script:3087-3099`), который ставит один
    /// и тот же тег. Сюда же попадает НЕВИДИМАЯ фаза рождения — тик между
    /// созданием юнита в наружной точке выхода и телепортом внутрь контура
    /// ([`sim::birth`]).
    pub hidden: bool,
    /// Юнит идёт КОРИДОРОМ ВЫХОДА из своего здания
    /// (`gc_statetag_essential_birth`, [`sim::birth`], спека
    /// `unit-birth-exit.md` §3.5). Рисуется, но игроку ещё не принадлежит: не
    /// выбирается ни кликом, ни рамкой, ни «выделить всех», кольца под ним
    /// нет (`gui.script:3399`).
    pub birth: bool,
    /// Устойчивая стойка (`Unit::stance`): хоткей `G` переключает `Guard`↔
    /// `Normal` — по ней клиент решает, что отправить в `Command::SetStance`.
    pub stance: sim::Stance,
    /// `bguard` панели выделения — юнит ОХРАНЯЕТ прямо сейчас. Оригинал
    /// читает текущий приказ (`orders[0].itype = gc_obj_order_type_guard`,
    /// showunitcontrol.inc:410-411), и с кирпича N-K19 это и у нас приказ
    /// [`sim::Order::Guard`], а не стойка. По нему видна кнопка
    /// `unit|cancelguard` и работает вторая половина хоткея `G`
    /// ([`hotkeys::guard_press`]).
    pub guarding: bool,
    /// Приказ на конкретную цель с уже поднятым оружием.
    pub direct_attack: bool,
    /// `Unit::walking` (`gc_statetag_move_walk`) — юнит ИДЁТ прямо сейчас. По
    /// нему звук считает счётчики шагов ([`footsteps`], `sounds.md` §3.3).
    pub walking: bool,
    /// НОША юнита (`Unit::carry` = `TObj.restype`/`TObj.resamount`): что и
    /// сколько несёт в руках. Ноша живёт на юните, а не в приказе, поэтому
    /// крестьянин с бревном остаётся «с бревном», даже когда его отвлекли
    /// приказом идти. По ней аниматор берёт `walkwood`/`idlewood`
    /// (`settagstates.inc:123-131`, `acl-lod.md` §3.7).
    pub carry: sim::Carry,
    /// Индекс СЛОТА ОРУЖИЯ, выбранного симом (`Unit::weapon_slot`,
    /// `unit.script:7917-7922`): по нему аниматор берёт `attack0`/`attack1`/
    /// `attack2` — штык, мушкет, граната (`weapon-slots.md` §3.3, §4.4).
    pub weapon_slot: u8,
    /// Активная работа для звука ([`WorkKind`], `sounds.md` §8.8).
    pub work: WorkKind,
    /// Монотонный счётчик ударов текущей работы: у добычи — ноша юнита
    /// ([`UnitView::carry`], `TObj.resamount`), у
    /// стройки — фаза кулдауна молотка (`Build::cooldown`, 1/16 тика). Рост
    /// между тиками при том же [`WorkKind`] = случился удар ([`work_sound_events`]).
    pub work_beat: u16,
    /// Куда юнит СМОТРИТ, пока работает: позиция объекта работы (здание у
    /// стройки и ремонта, объект ресурса у добычи). В оригинале это `STO`
    /// приказа, и разворот на него делается ДО первого удара:
    /// `SetupRotatingToTarget` по `GetGameObjectPosition*` объекта
    /// (`u/ontagstates.inc:429-475`, `onendpointreached.inc:19-30`). Без этого
    /// строитель стоял бы спиной к зданию — он ведь пришёл на точку СНАРУЖИ
    /// контура (`gc_BuilderShift`), то есть шёл ОТ здания.
    pub work_face: Option<(f32, f32)>,
    /// ПРОСТАИВАЕТ: нет незавершённого приказа, работы или движения. Оригинал спрашивает то же
    /// тремя тегами состояния сразу — `action_none`, `move_idle`,
    /// `visual_none` — и `orders[0].itype = gc_obj_order_type_none`
    /// (`_control_SelectIdlePeasants`, control.script:460-463). Третий тег
    /// (`visual_none`, «не сидит внутри») у нас — отдельное поле
    /// [`UnitView::hidden`], поэтому здесь его нет.
    pub idle: bool,
}

/// Плоский взгляд на слот здания — пик кликом, панель выделения, ПКМ-приказы.
/// Индекс в снимке = индекс слота в `World::buildings` (включая мёртвые).
#[derive(Clone, Debug, PartialEq)]
pub struct BuildingView {
    pub id: sim::BuildingId,
    pub alive: bool,
    pub owner: u8,
    /// Индекс класса в `World::building_classes`.
    pub class: u16,
    /// Центр якорной полуклетки (`Building::pos`).
    pub x: f32,
    pub y: f32,
    /// Габарит футпринта в тайлах (полуклетки маски, делённые на 2), и его
    /// центр — прямоугольник пика кликом.
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
    pub hp: i32,
    pub maxhp: i32,
    /// Достроено (`bbuilt`); у фундамента панель показывает прогресс стройки.
    pub built: bool,
    /// Прогресс стройки 0..1 (`build_progress`).
    pub progress: f32,
    /// `obj.wallvariation` — номер меша `<sid>_NN` у сегмента стены и ворот
    /// (0 — обычное здание, меш по голому sid).
    pub variation: u8,
    /// Точка сбора (`Building::rally`): флажок `misc/rallypoint` у выделенного
    /// здания (`showrallypoints.inc:18-31`).
    pub rally: (f32, f32),
    /// `TObj.brally` (`showrallypoints.inc:22`): игрок ставил точку сбора
    /// руками. Поле ядра [`sim::Building::rally_set`] как есть — не догадка по
    /// координате: точка, поставленная РОВНО в дверь, флажок тоже зажигает.
    pub rally_set: bool,
    /// `bcansetrally` (`unit.script:583-591`): точка сбора есть у шахты
    /// (`peasantabsorber > 0`) и у здания, которое кого-то нанимает, кроме
    /// мельницы. У стены и дома её нет — и флажка над ними быть не должно.
    pub can_rally: bool,
    /// Классы юнитов, СИДЯЩИХ внутри (`Building::inside` → `Unit::class`), в
    /// порядке списка. По ним панель выделенной шахты рисует иконки «внутри»
    /// с числом (`showunitcontrol.inc:903-926`), а клик по иконке выпускает
    /// их наружу (`cBaseTagGoOutside`, `eventunitcontrol.inc:248-320`).
    pub inside: Vec<u16>,
    /// Для курсора и ПКМ важны только сидящие в шахте
    /// (`unit.script:10048-10098`). Резерв учитывает уже исполнитель
    /// (`player.script:1257-1262`), иначе повторный вход заменяется ходом.
    pub absorb_free: bool,
    /// Стена (`usage` hardwall/weakwall): звук достройки у стен подавлен
    /// (`not bwall`, `building.inc/ontagstates.inc:146`), в отличие от звука
    /// ВЫДЕЛЕНИЯ стены, который есть (`sounds.md` §3.5).
    pub is_wall: bool,
    /// Фактическая коробка клика ворот, независимо от маски проезда.
    pub gate_pick_box: Option<pick::GatePickBox>,
    /// Авторская коробка корпуса, независимая от стадии строительства.
    pub pick_box: Option<pick::OrientedPickBox>,
}

impl BuildingView {
    /// Точка внутри футпринта (прямоугольник маски, как хит-зона оригинала).
    pub fn contains(&self, at: (f32, f32)) -> bool {
        at.0 >= self.min_x && at.0 <= self.max_x && at.1 >= self.min_y && at.1 <= self.max_y
    }
}

/// Плоский взгляд на объект ресурса — ПКМ-Gather.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NodeView {
    pub id: sim::NodeId,
    pub alive: bool,
    /// Индекс ресурса (`RES_*`).
    pub kind: u8,
    /// Порода объекта — индекс `data::patterns::ENV_ART`, `0` = неизвестна
    /// ([`sim::economy::ResourceNode::art`]). Ею клиент выбирает МЕШ: сосна,
    /// сосенка, ель, ёлочка, дуб, россыпь `stones3`.
    pub art: u16,
    pub x: f32,
    pub y: f32,
    /// Залежь золота/железа/угля: крестьянами не добывается, только шахтой.
    pub deposit: bool,
    /// `TRes.brised` — созрело ли поле (обычный объект всегда true).
    pub raised: bool,
    /// Состояние клетки поля пшеницы (`None` — не поле). Клиент берёт отсюда
    /// фазу и визуальную стадию, чтобы выбрать материал
    /// ([`crate::logic::field::material`], `field-growth.md` §3.10).
    pub field: Option<sim::field::Field>,
    /// `TRes.hp` — запас узла. У поля это 0…25000 и он же задаёт стадию
    /// объеденности (`field`/`field5`/`field6`).
    pub hits: i64,
    /// Дерево срублено «в ноль» и стало ПНЁМ (`env/env.inc/ontagstates.inc:
    /// 50-78`): клиент меняет меш на `pinestump1..4` и материал, всё остальное
    /// (решётка, `raised`, работники) у оригинала не трогается.
    pub stump: bool,
    /// `GetMapCollisionTag(TRes.x, TRes.z, True) <> 0` — на полуклетке узла
    /// стои́т коллизия: здание, стена, рельеф. Оригинал спрашивает это
    /// ТРИЖДЫ, в трёх разных местах, и каждый раз ответ «занято» ОТМЕНЯЕТ
    /// ресурс: вес ресурса при выборе объекта под курсором
    /// (`control.script:204`), курсор добычи (`doupdatecursor.inc:80`) и сам
    /// приказ добычи по ПКМ (`onmousedown.inc:703`). Смысл — здание,
    /// поставленное поверх ресурса, перебивает остаточный ресурсный слой;
    /// снесли здание — тег снова 0, и ресурс снова добывается.
    pub blocked: bool,
}

/// Снимок всех слотов мира (O(n), зовётся раз в кадр и раз на тик).
pub fn view_units(world: &World) -> Vec<UnitView> {
    let ranged_limit = Fx::from_num(2);
    world
        .units
        .iter()
        .enumerate()
        .map(|(i, u)| {
            let class = &world.classes[u.class as usize];
            let (work, work_beat, work_face) = work_of(world, u);
            UnitView {
                naval: naval::Naval::of(&world.map, class, u),
                id: UnitId {
                    index: i as u32,
                    generation: u.generation,
                },
                alive: u.alive && !u.is_hidden_at_birth(),
                owner: u.owner,
                class: u.class,
                squad: u.squad,
                stand_ground: u.stand_ground,
                search_enemy: u.search_enemy,
                x: u.pos.x.to_num::<f32>(),
                y: u.pos.y.to_num::<f32>(),
                facing: (u.facing.x.to_num::<f32>(), u.facing.y.to_num::<f32>()),
                radius: class.radius.to_num::<f32>(),
                // Эталон шаблона: классовую коробку ставит клиент из `.prop`
                // игрока — миру она неизвестна ([`pick::apply_class_boxes`]).
                pick_box: pick::HitBox::UNIT,
                hp_frac: (u.hp.max(0) as f32 / class.maxhp.max(1) as f32).clamp(0.0, 1.0),
                ranged: class
                    .weapon
                    .as_ref()
                    .is_some_and(|w| w.range_max > ranged_limit),
                cooldown: u.cooldown,
                strike_seq: u.strike_seq,
                attack_state: u.attack_state,
                clip_ticks: u.clip_ticks,
                clip_after_strike: u.clip_after_strike,
                prev_weapon_tag: u.prev_weapon_tag,
                weapon_ready: u.weapon_ready,
                // `is_inside` — ОБА носителя сразу, здание и транспорт:
                // спрятанного в пароме прячет тот же `_unit_DoHideInside`
                // (`miscext.script:385`), что и ушедшего в шахту, а `inside`
                // в одиночку оставлял пассажира на экране и на миникарте.
                // Невидимая фаза рождения снимает юнита с ЭКРАНА целиком:
                // взгляд отдаёт его как несуществующего, и интерполятор
                // покажет юнита только со следующего тика — уже внутри
                // контура здания, откуда он и выйдет в ворота.
                hidden: u.is_inside() || u.is_hidden_at_birth(),
                birth: u.is_being_born(),
                stance: u.stance,
                guarding: matches!(u.order, Order::Guard { .. }),
                direct_attack: matches!(u.order, Order::Attack { lock: true, .. })
                    && u.weapon_ready,
                walking: u.walking,
                carry: u.carry,
                weapon_slot: u.weapon_slot,
                work,
                work_beat,
                work_face,
                idle: is_idle(u, class),
            }
        })
        .collect()
}

fn is_idle(u: &sim::Unit, class: &sim::UnitClass) -> bool {
    if u.walking
        || !u.queue.is_empty()
        || u.chase.is_some()
        || u.attack_state.is_some()
        || u.clip_ticks != 0
    {
        return false;
    }
    match u.order {
        Order::Idle => true,
        // movement::finish_move сохраняет arrived для остановки соседей.
        // До завершения доворота (refunit.prop:192) юнит ещё занят.
        Order::Move {
            arrived: true,
            attack: false,
            landing: false,
            runaway: false,
            dir,
            ..
        } => sim::rotate::step_toward(u.facing, dir, class.turn_step, Fx::from_num(10)).1,
        _ => false,
    }
}

/// Активная работа юнита, её счётчик ударов и точка, на которую юнит развёрнут
/// (`sounds.md` §8.8, `construction-visual.md` §4.2).
///
/// **Работа начинается с ПЕРВОГО УДАРА, а не с приказа.** У добычи это
/// `Order::Gather::hitting` — «юнит в `attlist` цели»
/// (`unit.script:9866-9873`), у стройки `Build::working`. До удара крестьянин
/// просто ИДЁТ, и анимация у него походная; с ношей в руках — походная с
/// ношей (`walkwood`/`walkfood`/`walkstone`, тег ресурса ставится по
/// `TObj.resamount`, `settagstates.inc:123-131`). Так и устроен оригинал: тег
/// группы `action` поднимается сменой состояния ACL-машины на удар, а не
/// приказом. Без этого гейта крестьянин рубил воздух всю дорогу до дерева и
/// всю дорогу обратно к складу (баг владельца 7).
///
/// Добыча дерева, камня и жатва поля дают
/// [`WorkKind::Wood`]/[`WorkKind::Stone`]/[`WorkKind::Food`] (руда —
/// `WorkKind::None`); стройка и ремонт — [`WorkKind::Construct`].
///
/// РАЗВОРОТ к объекту работы (третье поле) живёт по своему правилу и шире
/// работы: оригинал доворачивает юнита на цель, КАК ТОЛЬКО тот дошёл
/// (`SetupRotatingToTarget` по концу пути, `onendpointreached.inc:19-30`), то
/// есть ещё до первого удара и в очереди у занятого дерева. Признак «дошёл» —
/// `Order::Gather::stop`.
fn work_of(world: &World, u: &sim::Unit) -> (WorkKind, u16, Option<(f32, f32)>) {
    match u.order {
        Order::Gather {
            node,
            stop,
            hitting,
            ..
        } => {
            let n = world.nodes.get(node.index as usize);
            let kind = n
                .filter(|_| hitting)
                .map(|n| n.kind)
                .map(|k| match k {
                    // Еда — это жатва поля: тег работы у оригинала ставится по
                    // виду ресурса ровно так же, как у дерева и камня
                    // (`settagstates.inc:123-134`), и `workfood` у крестьянина
                    // есть (`peasant.acl:2141`). Без этой ветки жнец стоял в
                    // покое и не разворачивался к клетке.
                    sim::economy::RES_FOOD => WorkKind::Food,
                    sim::economy::RES_WOOD => WorkKind::Wood,
                    sim::economy::RES_STONE => WorkKind::Stone,
                    _ => WorkKind::None,
                })
                .unwrap_or(WorkKind::None);
            let face = stop
                .then(|| n.map(|n| (n.pos.x.to_num::<f32>(), n.pos.y.to_num::<f32>())))
                .flatten();
            // Счётчик ударов ходки — ноша юнита (`Unit::carry`,
            // `TObj.resamount`): с кирпича N-K28 он живёт там, а не в приказе.
            (kind, u.carry.amount, face)
        }
        Order::Build {
            working,
            cooldown,
            target,
            ..
        } if working => {
            // Разворот — на ПОЗИЦИЮ ОБЪЕКТА-здания (`GetGameObjectPosition*`
            // у STO, `u/ontagstates.inc:459`), то есть на центр якорной
            // полуклетки, а не на середину футпринта и не на свою точку.
            let face = world
                .building(target)
                .map(|b| b.pos())
                .map(|p| (p.x.to_num::<f32>(), p.y.to_num::<f32>()));
            (WorkKind::Construct, cooldown, face)
        }
        _ => (WorkKind::None, 0, None),
    }
}

/// Снимок слотов зданий (O(n), раз в кадр).
pub fn view_buildings(world: &World) -> Vec<BuildingView> {
    world
        .buildings
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let id = sim::BuildingId {
                index: i as u32,
                generation: b.generation,
            };
            let p = b.pos();
            let (x, y) = (p.x.to_num::<f32>(), p.y.to_num::<f32>());
            let bc = world.building_classes.get(b.class as usize);
            // Прямоугольник маски в полуклетках → тайлы (полуклетка = 0.5).
            let (mut lo, mut hi) = ((i32::MAX, i32::MAX), (i32::MIN, i32::MIN));
            if let Some(bc) = bc {
                for (hx, hz) in bc.footprint.cells_at(b.anchor) {
                    lo = (lo.0.min(hx), lo.1.min(hz));
                    hi = (hi.0.max(hx), hi.1.max(hz));
                }
            }
            let (min_x, min_y, max_x, max_y) = if lo.0 == i32::MAX {
                (x - 0.25, y - 0.25, x + 0.25, y + 0.25)
            } else {
                (
                    lo.0 as f32 * 0.5,
                    lo.1 as f32 * 0.5,
                    (hi.0 + 1) as f32 * 0.5,
                    (hi.1 + 1) as f32 * 0.5,
                )
            };
            BuildingView {
                id,
                alive: b.alive,
                owner: b.owner,
                class: b.class,
                x,
                y,
                min_x,
                min_y,
                max_x,
                max_y,
                hp: b.hp,
                maxhp: bc.map(|c| c.maxhp).unwrap_or(1),
                built: b.built,
                progress: b.build_progress.to_num::<f32>().clamp(0.0, 1.0),
                variation: b.variation,
                rally: (b.rally.x.to_num::<f32>(), b.rally.y.to_num::<f32>()),
                // `TObj.brally` как есть: у ядра для этого своё поле
                // (`Building::rally_set`), взводит его только
                // `Command::SetRally` (`_unit_SetRallyPoint`,
                // unit.script:11757-11761), а при постройке оно False
                // (`unit.script:2697`). Прежняя догадка «rally != exit_point»
                // врала в обе стороны: точку, поставленную ровно в дверь, она
                // считала «не поставленной» и флажок гасила
                // (`showrallypoints.inc:22`).
                rally_set: b.rally_set,
                can_rally: bc.is_some_and(|c| {
                    c.usage != sim::field::USAGE_MILL
                        && (c.peasant_absorber > 0 || !c.produces.is_empty())
                }),
                inside: b
                    .inside
                    .iter()
                    .filter_map(|u| world.unit(*u).map(|u| u.class))
                    .collect(),
                absorb_free: b.built
                    && bc.is_some_and(|c| c.peasant_absorber > 0)
                    && (b.inside.len() as i64) < sim::mine::capacity(world, i),
                is_wall: bc.is_some_and(|c| c.is_wall()),
                pick_box: bc.and_then(|c| pick::store_pick_box(&c.sid)),
                gate_pick_box: bc.filter(|c| c.bgate).and_then(|c| {
                    let variation = if b.variation == 0 {
                        c.gate_variation
                    } else {
                        b.variation
                    };
                    pick::GatePickBox::new(&c.sid, variation)
                }),
            }
        })
        .collect()
}

/// Один объект декора земли ([`sim::decor::DecorObject`]): порода и место.
///
/// Отдельный взгляд, а не `NodeView` с пустыми полями: у декора нет ни
/// запаса, ни владельца, ни цели курсора — за траву в оригинале ресурс не
/// берётся. Список НЕИЗМЕНЕН всю партию, поэтому пересобирается не каждый
/// кадр, как узлы, а раз на приход карты ([`crate::game::Game::decor`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecorView {
    /// Порода — индекс `data::patterns::ENV_ART`, из него клиент берёт `.prop`.
    pub art: u16,
    pub x: f32,
    pub y: f32,
}

/// Снимок декора земли (раз на приход карты, не на кадр).
pub fn view_decor(world: &World) -> Vec<DecorView> {
    world
        .decor
        .iter()
        .map(|d| DecorView {
            art: d.art,
            x: d.pos.x.to_num::<f32>(),
            y: d.pos.y.to_num::<f32>(),
        })
        .collect()
}

/// Снимок объектов ресурса (O(n), раз в кадр).
pub fn view_nodes(world: &World) -> Vec<NodeView> {
    world
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| NodeView {
            id: sim::NodeId {
                index: i as u32,
                generation: n.generation,
            },
            alive: n.alive,
            kind: n.kind,
            art: n.art,
            x: n.pos.x.to_num::<f32>(),
            y: n.pos.y.to_num::<f32>(),
            deposit: n.is_deposit(),
            raised: n.raised(),
            field: n.field,
            hits: n.hits,
            stump: n.stump,
            // `GetMapCollisionTag(x, z, True)`: сравнение строго с НУЛЁМ,
            // поэтому спрашиваем сам тег, а не проходимость (проходимый
            // `TAG_STRETCHLAND` = 85 — тоже не ноль).
            //
            // Третий параметр движка зовётся `buselayers` (`0x00687f04`) и
            // значит «к тегу рельефа домешать слои ОБЪЕКТОВ»: реализация
            // (`FUN_00689c24`) берёт тег клетки и, если флаг взведён, сводит
            // его со значениями всех слоёв, нарисованных на клетке. У нас
            // объекты сидят в счётчиках `occupied`/`occupied_wall`, и
            // [`sim::Map::tag`] сводит их с рельефом сам — то есть уже
            // `buselayers = True`.
            //
            // Слой — `Buildings`, а не `Units`: рельеф (уклон 101, вода 87)
            // лежит в обоих, а вот ПОЛОСА БЕРЕГА (`TAG_LANDBORDER`,
            // `Map::set_shores_collision`) — только в слое юнитов. У движка
            // тег рельефа ОДИН, полосу берега он тоже пишет в него, и по
            // букве скриптов дерево у воды осталось бы без топора; наша
            // двуслойная модель этого не воспроизводит, и портить топор на
            // берегу ради буквальности мы не стали. Вопрос владельцу (кадр
            // «крестьяне + лес у воды») — `docs/port/questions.md`.
            blocked: {
                let (hx, hz) = sim::map::half_cell_of(n.pos);
                world.map.tag(hx, hz, sim::map::Layer::Buildings) != sim::map::TAG_NONE
            },
        })
        .collect()
}

/// Плоский взгляд на отряд — то, из чего кисть протяжки строит РАСКЛАДКУ
/// МАСКИ (`gui.script:3533-3562`: пока кисть жива, оригинал каждый кадр
/// прогоняет `_squad_RebuildGrid` вхолостую на точке кисти, отдаёт сетку
/// отряда кисти через `_group_Initialize(grHnd, pSquad)` и тут же
/// ВОССТАНАВЛИВАЕТ `arGrid`). Клиент повторяет это тем же кодом ядра —
/// [`sim::squad::rebuild_grid`], см. `order_feedback::squad_grid`.
#[derive(Clone, Debug, PartialEq)]
pub struct SquadView {
    /// Последний солдат отряда для _unit_GetSquadUnit (unit.script:9940–9946).
    pub representative: Option<UnitId>,
    pub alive: bool,
    pub owner: u8,
    /// Индекс маски в `data::formation::CATALOG` (`TSquad.fFormation`).
    pub formation: u16,
    /// Текущий фронт отряда — по нему пересборка решает «разворот кругом».
    pub dir: (f32, f32),
    /// `TSquad.arGrid` как есть, row-major `width × height`.
    pub grid: Vec<Option<UnitId>>,
    pub officer: Option<UnitId>,
    pub drummer: Option<UnitId>,
    /// `TSquad.fNeedRebuild` — свежий отряд раздаёт клетки по позициям.
    pub need_rebuild: bool,
}

/// Снимок отрядов (индекс = индекс в `World::squads`).
pub fn view_squads(world: &World) -> Vec<SquadView> {
    world
        .squads
        .iter()
        .map(|s| SquadView {
            representative: s.soldiers.last().copied(),
            alive: s.alive,
            owner: s.owner,
            formation: s.formation,
            dir: (s.dir.x.to_num::<f32>(), s.dir.y.to_num::<f32>()),
            grid: s.grid.clone(),
            officer: s.officer,
            drummer: s.drummer,
            need_rebuild: s.need_rebuild,
        })
        .collect()
}

/// Yaw фронта живых отрядов (индекс = индекс в `World::squads`).
pub fn squad_yaws(world: &World) -> Vec<Option<f32>> {
    world
        .squads
        .iter()
        .map(|s| {
            s.alive
                .then(|| yaw_from_dir(s.dir.x.to_num::<f32>(), s.dir.y.to_num::<f32>()))
        })
        .collect()
}

/// `gPlayer[pl].counter.workersonres[i]` оригинала — скобка прихода в полосе
/// ресурсов (`showresourcepanel.inc:105-113`): сколько человек СЕЙЧАС работает
/// на каждом ресурсе. В ядре такого счётчика нет (он чисто интерфейсный),
/// поэтому считаем проходом по состоянию: добытчики с приказом `Gather` — по
/// ВИДУ РЕСУРСА ПРИКАЗА, шахтёры — по тем, кто сидит внутри
/// (`Building::inside`), с разнесением по `produce` класса шахты.
///
/// Вид берётся из приказа, а не из объекта под ударом, потому что так считает
/// оригинал: `workersonres[TObj(pobj).orders[0].info.restype] + 1`
/// (`doprogress.inc:310, 332`) — цели у приказа может не быть вовсе
/// ([`sim::NodeId::NONE`], `unit.script:5546`), а `restype` есть всегда.
/// Пока мы считали по узлу, крестьянин между целями (дерево кончилось, новое
/// ещё не выбрано — а это КАЖДАЯ ходка к складу и обратно) из скобки прихода
/// выпадал, и она мигала.
///
/// Шахтёр считается ОДИН раз — по своему ресурсу шахты. Ресурс определяется
/// как у соседа `sim::mine::income`: первый ненулевой слот `BuildingClass::
/// produce`. У оригинала он ровно один (`objprop.produce[res] := 13` ставит
/// одна ветка `commonsid+'gol'/'iro'/'coa'`, unit.script:2319-2321), но
/// массив допускает несколько, и суммирование по всем слотам посчитало бы
/// одного человека дважды. У `income` суммирование по слотам правильное:
/// там складывается ставка каждого ресурса, а здесь — люди.
pub fn workers_on_res(world: &World, owner: u8) -> [i64; sim::NUM_RESOURCES] {
    let mut out = [0i64; sim::NUM_RESOURCES];
    for u in world.units.iter().filter(|u| u.alive && u.owner == owner) {
        if let sim::Order::Gather { kind, .. } = u.order {
            if let Some(slot) = out.get_mut(kind as usize) {
                *slot += 1;
            }
        }
    }
    for b in world
        .buildings
        .iter()
        .filter(|b| b.alive && b.owner == owner && !b.inside.is_empty())
    {
        let Some(bc) = world.building_classes.get(b.class as usize) else {
            continue;
        };
        let Some(res) = bc.produce.iter().position(|p| *p > 0) else {
            continue;
        };
        if let Some(slot) = out.get_mut(res) {
            *slot += b.inside.len() as i64;
        }
    }
    out
}

/// Yaw (радианы, для `Quat::from_rotation_y`) из направления на земле сима.
///
/// Конвенция координат клиента: sim (x, y) → Bevy (x, 0, z = y), «перёд»
/// модели — −Z Bevy (стандарт glTF/Bevy). Отсюда yaw = atan2(−dx, −dy).
pub fn yaw_from_dir(dx: f32, dy: f32) -> f32 {
    (-dx).atan2(-dy)
}

/// Боевые события тика по паре снимков: (выстрелы, удары стали, смерти).
///
/// Удар = смена `strike_seq` (оружие только что сработало — тот же сигнал,
/// что у аниматора атаки, `logic::anim`, N-C136 круг 2; `cooldown` для этого
/// не годится — он растёт и штрафными паузами без выстрела); выстрел/сталь
/// различаются флагом `ranged`. Смерть — слот был жив и перестал. Потребитель
/// — звук.
pub fn combat_events(prev: &[UnitView], curr: &[UnitView]) -> (u32, u32, u32) {
    let (mut shots, mut melee, mut deaths) = (0u32, 0u32, 0u32);
    for (p, c) in prev.iter().zip(curr.iter()) {
        if p.alive && !c.alive {
            deaths += 1;
        }
        if c.alive && c.strike_seq != p.strike_seq {
            if c.ranged {
                shots += 1;
            } else {
                melee += 1;
            }
        }
    }
    (shots, melee, deaths)
}

/// Позиционированное звуковое событие мира — вид + точка (тайлы сима).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldCue {
    pub cue: soundgrid::Cue,
    pub x: f32,
    pub y: f32,
}

/// Звуковой «паспорт» класса юнита — из чего звучит его удар и смерть.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassSnd {
    /// `WeaponClass::kind` панельного ствола (`KIND_*`) или `KIND_NONE`.
    pub weapon_kind: u8,
    /// Артиллерия (`artind != ARTIND_NONE`) — своя смерть (`deathart`).
    pub artillery: bool,
    /// Конница (`usage` fasthorse/hardhorse/horseshooter): пика конника
    /// озвучена как `sabre`, а не `pike` (`sounds.md` §3.5, `onaclanimation
    /// reachedattack.inc:36-52`).
    pub cavalry: bool,
    /// Тип шага для счётчиков ходьбы ([`footsteps`], `sounds.md` §3.3).
    pub step: footsteps::StepType,
}

// `gc_obj_usage_*` конницы (dmscript.global) — для признака `cavalry`.
const USAGE_FASTHORSE: i64 = 8;
const USAGE_HARDHORSE: i64 = 22;
const USAGE_HORSESHOOTER: i64 = 24;

/// Таблица звуковых паспортов по индексу класса (`World::classes`).
pub fn class_sound_table(world: &World) -> Vec<ClassSnd> {
    world
        .classes
        .iter()
        .map(|c| ClassSnd {
            weapon_kind: c
                .weapon
                .as_ref()
                .map(|w| w.kind)
                .unwrap_or(sim::class::KIND_NONE),
            artillery: c.artind != sim::access::ARTIND_NONE,
            cavalry: matches!(
                c.usage,
                USAGE_FASTHORSE | USAGE_HARDHORSE | USAGE_HORSESHOOTER
            ),
            step: footsteps::classify(c.usage, c.protection[sim::class::KIND_CANNISTER as usize]),
        })
        .collect()
}

/// Кого класс способен РАНИТЬ и из чего он сам сделан — клиентская копия
/// `objprop.kmask`/`objprop.mmask` (`unit.script:2592`, `:2603-2606`). Нужна
/// приказу ПКМ: атака выдаётся только тому, кого выделение может убить
/// (`_unit_SelectedUnitsCanAttack` → `_unit_CanKillIncludeAttMask`,
/// `unit.script:10127-10160`, `:202-218`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KillMasks {
    /// Одиночный священник лечит, даже если его маска совпала с целью.
    pub priest: bool,
    /// `kmask` объекта ПЛЮС `attmask` всех включённых стволов: «принудительное
    /// оружие» берёт цель, которой сам `kmask` не берёт (`unit.script:2603-2606`
    /// не вливает `attmask` в `kmask` намеренно, зато `_unit_CanKillIncludeAttMask`
    /// его учитывает — огненная стрела лучника по зданию).
    pub kill: u32,
    /// `mmask = 1 shl material` — чем является сам объект как ЦЕЛЬ.
    pub mmask: u32,
}

/// Маски «кто кого может ранить» по индексам классов мира.
///
/// Пустая таблица (класс неизвестен) читается РАЗРЕШИТЕЛЬНО: без данных
/// клиент не вправе гасить приказ игрока — ядро всё равно отсеет того, кто не
/// может (`_unit_CanKill` в `sim::combat`).
#[derive(Clone, Debug, Default)]
pub struct KillTable {
    /// Индекс = [`UnitView::class`].
    pub units: Vec<KillMasks>,
    /// Индекс = [`BuildingView::class`]; здание как цель — только `mmask`
    /// (чем бьёт башня, приказу игрока не нужно).
    pub buildings: Vec<u32>,
}

impl KillTable {
    pub fn is_priest(&self, class: u16) -> bool {
        self.units.get(class as usize).is_some_and(|m| m.priest)
    }

    /// Может ли класс юнита `attacker` нанести урон материалу с маской
    /// `target_mmask`. Неизвестный класс или нулевая маска цели — «может»
    /// (см. про разрешительное чтение выше).
    pub fn unit_can_kill(&self, attacker_class: u16, target_mmask: u32) -> bool {
        let Some(m) = self.units.get(attacker_class as usize) else {
            return true;
        };
        target_mmask == 0 || m.kill & target_mmask != 0
    }

    /// `mmask` цели-юнита.
    pub fn unit_mmask(&self, class: u16) -> u32 {
        self.units.get(class as usize).map_or(0, |m| m.mmask)
    }

    /// `mmask` цели-здания.
    pub fn building_mmask(&self, class: u16) -> u32 {
        self.buildings.get(class as usize).copied().unwrap_or(0)
    }
}

/// Таблица масок по классам мира (`World::classes`, `World::building_classes`).
pub fn kill_table(world: &World) -> KillTable {
    KillTable {
        units: world
            .classes
            .iter()
            .map(|c| KillMasks {
                priest: c.bpriest,
                kill: c.slots().iter().fold(c.kmask, |acc, w| acc | w.attmask),
                mmask: sim::class::mmask(c.material),
            })
            .collect(),
        buildings: world
            .building_classes
            .iter()
            .map(|b| sim::class::mmask(b.material))
            .collect(),
    }
}

/// Вид звука удара по паспорту класса. Снаряды (стрела, ядро, картечь, мортира,
/// огненная стрела) НЕ звучат от стрелка — их звук идёт от рождения снаряда
/// ([`projectile_shot_cue`], `sounds.md` §3.5); от стрелка звучат только
/// мгновенные и ближний бой. Пика КОННИКА звучит саблей (§3.5).
pub fn strike_cue(snd: ClassSnd) -> Option<soundgrid::Cue> {
    use sim::class::{KIND_BULLET, KIND_PIKE, KIND_SWORD};
    match snd.weapon_kind {
        KIND_PIKE if snd.cavalry => Some(soundgrid::Cue::Sabre),
        KIND_PIKE => Some(soundgrid::Cue::Pike),
        KIND_SWORD => Some(soundgrid::Cue::Sabre),
        KIND_BULLET => Some(soundgrid::Cue::Musket),
        _ => None,
    }
}

/// Позиционированные боевые звуки тика: удары (по виду оружия класса) и смерти.
/// `snd` — таблица [`class_sound_table`] (индекс = `UnitView::class`).
///
/// С кирпича N-C24 кадр игры зовёт её с `strikes = false`: удар звучит не в
/// тик, а на СВОЁМ кадре замаха — момент даёт ACL-машина
/// ([`anim::StrikeHit`], схемы `.acl`, спека §3.6). Схема A от этого ничего
/// не теряет (там кадр удара нулевой), а татарин и лучник перестают звенеть
/// саблей до того, как её занесли.
pub fn combat_sound_events(
    prev: &[UnitView],
    curr: &[UnitView],
    snd: &[ClassSnd],
    strikes: bool,
    out: &mut Vec<WorldCue>,
) {
    for (p, c) in prev.iter().zip(curr.iter()) {
        let paspt = snd.get(c.class as usize).copied();
        if p.alive && !c.alive {
            // `_misc_GetUnitType` различает пехоту, конницу и артиллерию
            // (`u/ontagstates.inc:601-611`): у конницы свой крик `deathcav`.
            if matches!(p.naval, naval::Naval::Ship { fishing: true, .. }) {
                continue;
            }
            let cue = match paspt {
                _ if p.naval.is_water() => soundgrid::Cue::DeathShip,
                Some(s) if s.artillery => soundgrid::Cue::DeathArt,
                Some(s) if s.cavalry => soundgrid::Cue::DeathCav,
                _ => soundgrid::Cue::DeathInf,
            };
            out.push(WorldCue {
                cue,
                x: p.x,
                y: p.y,
            });
        }
        // N-C136 круг 2: тот же сигнал, что у `combat_events`/`logic::anim` —
        // `strike_seq`, не `cooldown` (штрафные паузы без выстрела не звучат).
        if strikes && c.alive && c.strike_seq != p.strike_seq {
            if let Some(cue) = paspt.and_then(strike_cue) {
                out.push(WorldCue {
                    cue,
                    x: c.x,
                    y: c.y,
                });
            }
        }
    }
}

/// Позиционированные РАБОЧИЕ звуки тика (`sounds.md` §8.8): удар топором/киркой
/// при добыче, удар молотком при стройке. «Удар» — момент, когда счётчик работы
/// вырос при неизменном [`WorkKind`] (у добычи это очередной набитый удар, у
/// стройки — сброс кулдауна молотка вверх). Так темп задаёт цикл работы сима, а
/// не случайный тик оригинала.
///
/// Звук запрашивается ДВАЖДЫ: разово при входе в состояние работы
/// (`u/ontagstates.inc:303-319, 359-360` — переключение анимации на рабочую) и
/// затем по концу каждого цикла (`reachedconstruct.inc:42-43`,
/// `reachedwork.inc:37-44`).
pub fn work_sound_events(prev: &[UnitView], curr: &[UnitView], out: &mut Vec<WorldCue>) {
    for (p, c) in prev.iter().zip(curr.iter()) {
        // Сидящий внутри здания молчит: звук работы у оригинала
        // висит на КАДРЕ АНИМАЦИИ (`onaclanimationreachedwork.inc`), а у
        // скрытого анимации нет вовсе ([`anim::Animator::on_tick`]).
        if !c.alive || c.hidden || p.id != c.id || c.work == WorkKind::None {
            continue;
        }
        let started = p.work != c.work;
        if !started && c.work_beat <= p.work_beat {
            continue;
        }
        let cue = match c.work {
            WorkKind::Wood => soundgrid::Cue::WorkWood,
            WorkKind::Stone => soundgrid::Cue::WorkStone,
            WorkKind::Construct => soundgrid::Cue::WorkConstruct,
            // Жатва БЕЗ звука, и это не забывчивость: строка
            // `_unit_RequestPlaySound(myHnd, gc_snd_ind_workfood)` в оригинале
            // ЗАКОММЕНТИРОВАНА (`onaclanimationreachedwork.inc:28`), в отличие
            // от соседних строк дерева (:38) и камня (:44).
            WorkKind::Food => continue,
            WorkKind::None => continue,
        };
        out.push(WorldCue {
            cue,
            x: c.x,
            y: c.y,
        });
    }
}

/// Имя интерфейсного звука постройки — `bld<последние 3 буквы sid>`; для
/// `turcen`/`algcen`/`turtem`/`algtem` добавляется `tur`
/// (`showunitcontrol.inc:1018-1020`). Звук выделения готового здания и звук
/// его достройки берут одно и то же имя (`sounds.md` §3.5).
pub fn building_sound_name(sid: &str) -> String {
    let tail = &sid[sid.len().saturating_sub(3)..];
    let mut name = format!("bld{tail}");
    if matches!(sid, "turcen" | "algcen" | "turtem" | "algtem") {
        name.push_str("tur");
    }
    name
}

/// Вид звука выстрела по форме снаряда (стрела против ядра). Импакт/разрыв —
/// [`projectile_burst_cue`].
pub fn projectile_shot_cue(arrow: bool) -> soundgrid::Cue {
    if arrow {
        soundgrid::Cue::Arrow
    } else {
        soundgrid::Cue::Cannon
    }
}

/// Вид звука разрыва по форме снаряда.
pub fn projectile_burst_cue(arrow: bool) -> soundgrid::Cue {
    if arrow {
        soundgrid::Cue::ArrowImpact
    } else {
        soundgrid::Cue::Explosion
    }
}

/// Заготовки взглядов для тестов соседних модулей: [`UnitView`] полей много,
/// и каждому тесту переписывать их целиком — лишний повод разъехаться.
#[cfg(test)]
pub mod tests_support {
    use super::*;

    /// Взгляд на живого юнита класса `class` в точке `(x, y)`; всё остальное —
    /// нули и эталонная коробка клика.
    pub fn unit_at(class: u16, x: f32, y: f32) -> UnitView {
        UnitView {
            naval: Default::default(),
            id: UnitId {
                index: 0,
                generation: 0,
            },
            alive: true,
            owner: 0,
            class,
            squad: None,
            stand_ground: false,
            search_enemy: true,
            x,
            y,
            facing: (0.0, -1.0),
            radius: 0.2,
            pick_box: pick::HitBox::UNIT,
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
            work: WorkKind::None,
            work_beat: 0,
            work_face: None,
            idle: false,
        }
    }

    /// То же в начале координат.
    pub fn unit_of_class(class: u16) -> UnitView {
        unit_at(class, 0.0, 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `TObj.brally` снимается с поля ядра `Building::rally_set`
    /// ([`view_buildings`]), а не выводится сравнением точки сбора с точкой
    /// выхода. Тест НА НАСТОЯЩЕМ `World` держит обе границы: свежему зданию
    /// флажка не положено, а точка, поставленная ровно в точку выхода, флажок
    /// зажигает — прежняя догадка по координате его тут гасила.
    /// Спека `worldhud.md` §6.2.
    #[test]
    fn rally_set_comes_from_the_core_flag_not_from_the_coordinate() {
        use sim::building::{BuildingClass, Footprint};
        use sim::map::Map;
        use sim::{Command, Fx, V2};

        // Класс с НЕнулевой точкой выхода: rally при постройке = pos + exit,
        // и «не трогали» обязано отличаться от «поставили в центр здания».
        let mut cls = BuildingClass::simple("denbar", 1000, Footprint::rect(4, 4));
        cls.exit_point = V2::new(Fx::from_num(2), Fx::from_num(1));
        // Казарма кого-то нанимает — иначе `bcansetrally` False
        // (`CanSetRallyPointByObjBase`, unit.script:583-591), команду
        // `SetRally` глушит гейт `checkFlag` (unit.script:11755, кирпич
        // N-K13d) и тест проверял бы пустоту.
        cls.produces = vec![sim::production::ProduceEntry::new(0, 0, 0)];
        let mut w =
            sim::World::new(1, Map::open(64, 64), Vec::new()).with_building_classes(vec![cls]);
        let pos = Map::tile_center(20, 20);
        let id = w.place_building(0, 0, pos).expect("здание встало");

        let fresh = &view_buildings(&w)[id.index as usize];
        assert!(
            !fresh.rally_set,
            "свежее здание точку сбора не получало — флажка быть не должно"
        );
        let exit = sim::production::exit_point(&w, id.index as usize);
        assert_eq!(
            fresh.rally,
            (exit.x.to_num::<f32>(), exit.y.to_num::<f32>()),
            "rally при постройке = точка выхода (world.rs:1734)"
        );

        // Игрок ставит точку в стороне — `_unit_SetRallyPoint` с setRally=True.
        w.step(&[Command::SetRally {
            buildings: vec![id],
            pos: Map::tile_center(26, 24),
        }]);
        let moved = &view_buildings(&w)[id.index as usize];
        assert!(moved.rally_set, "точку двигали — флажок обязан появиться");
        assert_ne!(moved.rally, fresh.rally);

        // И точка, поставленная РОВНО в точку выхода, флажок НЕ гасит:
        // `brally := setRally` взводится всегда (unit.script:11757-11761).
        w.step(&[Command::SetRally {
            buildings: vec![id],
            pos: exit,
        }]);
        let back = &view_buildings(&w)[id.index as usize];
        assert_eq!(back.rally, fresh.rally, "координата вернулась в дверь");
        assert!(
            back.rally_set,
            "игрок ткнул в саму дверь — флажок обязан гореть (brally=True)"
        );
    }

    /// Три состояния крестьянина (баг владельца 7): идёт — походная
    /// анимация, бьёт — рабочая, несёт — походная с ношей. Работу включает
    /// первый удар (`Order::Gather::hitting`), а не приказ.
    #[test]
    fn gather_work_starts_at_the_first_hit() {
        use sim::fx::{Fx, V2};
        let mut w = World::new(1, sim::Map::open(64, 64), sim::scenario::m1_classes());
        let tree = w.spawn_resource_node(
            sim::economy::RES_WOOD,
            V2::new(Fx::from_num(10), Fx::from_num(10)),
            100,
        );
        let id = w.spawn(0, 0, V2::new(Fx::from_num(4), Fx::from_num(4)));
        let order = |stop: bool, hitting: bool| Order::Gather {
            node: tree,
            point: V2::new(Fx::from_num(10), Fx::from_num(10)),
            kind: sim::economy::RES_WOOD,
            phase: sim::economy::GatherPhase::ToNode,
            cooldown: 0,
            goal: V2::new(Fx::from_num(10), Fx::from_num(10)),
            stop,
            hitting,
            stand: 0,
        };

        // Идёт к дереву: работы нет, разворота к дереву тоже (он ещё в пути).
        w.units[id.index as usize].order = order(false, false);
        let v = &view_units(&w)[id.index as usize];
        assert_eq!(v.work, WorkKind::None, "по дороге к дереву — походная");
        assert_eq!(v.work_face, None);

        // Дошёл, но очередь занята: работы всё ещё нет, а развернуться к
        // дереву оригинал уже велит (`onendpointreached.inc:19-30`).
        w.units[id.index as usize].order = order(true, false);
        let v = &view_units(&w)[id.index as usize];
        assert_eq!(v.work, WorkKind::None, "стои́т в очереди — не рубит");
        assert!(v.work_face.is_some(), "но смотрит на дерево");

        // Бьёт.
        w.units[id.index as usize].order = order(true, true);
        assert_eq!(view_units(&w)[id.index as usize].work, WorkKind::Wood);

        // Несёт бревно на склад: работы снова нет — анимация походная, а
        // ношу покажет `UnitView::carry`.
        w.units[id.index as usize].order = order(false, false);
        w.units[id.index as usize].carry = sim::Carry {
            kind: Some(sim::economy::RES_WOOD),
            amount: 3,
        };
        let v = &view_units(&w)[id.index as usize];
        assert_eq!(v.work, WorkKind::None, "с бревном домой — походная");
        assert_eq!(v.carry.shown(), Some(sim::economy::RES_WOOD));
    }

    /// Четвёртый параметр — `strike_seq` (N-C136 круг 2): сигнал удара для
    /// `combat_events`/`combat_sound_events` — смена значения, не рост
    /// `cooldown`. `cooldown` сам по себе тестам здесь не нужен.
    fn uv(index: u32, alive: bool, ranged: bool, strike_seq: u16) -> UnitView {
        UnitView {
            naval: Default::default(),
            facing: (0.0, -1.0),
            id: UnitId {
                index,
                generation: 0,
            },
            alive,
            owner: 0,
            class: 0,
            squad: None,
            stand_ground: false,
            search_enemy: true,
            x: 0.0,
            y: 0.0,
            radius: 0.2,
            pick_box: crate::logic::pick::HitBox::UNIT,
            hp_frac: 1.0,
            ranged,
            cooldown: 0,
            strike_seq,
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
            work: WorkKind::None,
            work_beat: 0,
            work_face: None,
            idle: false,
        }
    }

    /// Классификация звука удара по виду оружия класса: сабля/пика/мушкет
    /// звучат от юнита, снаряды (стрела/ядро) — молчат (их звук от снаряда),
    /// смерть артиллерии отделена от пехотной.
    #[test]
    fn combat_sound_events_by_weapon_and_death_kind() {
        use sim::class::{KIND_ARROW, KIND_BULLET, KIND_SWORD};
        let mk = |weapon_kind: u8, artillery: bool| ClassSnd {
            weapon_kind,
            artillery,
            cavalry: false,
            step: footsteps::StepType::InfantryCloth,
        };
        let snd = vec![
            mk(KIND_SWORD, false),           // класс 0 — сабля
            mk(KIND_BULLET, false),          // класс 1 — мушкет
            mk(KIND_ARROW, false),           // класс 2 — лучник
            mk(sim::class::KIND_NONE, true), // класс 3 — пушка
        ];
        let u = |index, class, alive, cd| {
            let mut v = uv(index, alive, false, cd);
            v.class = class;
            v
        };
        let prev = [
            u(0, 0, true, 0), // сабля ударит
            u(1, 1, true, 0), // мушкет выстрелит
            u(2, 2, true, 0), // лучник «выстрелит» — но молча (снаряд озвучит)
            u(3, 3, true, 5), // пушка умрёт
        ];
        let curr = [
            u(0, 0, true, 9),
            u(1, 1, true, 9),
            u(2, 2, true, 9),
            u(3, 3, false, 0),
        ];
        let mut out = Vec::new();
        combat_sound_events(&prev, &curr, &snd, true, &mut out);
        let cues: Vec<_> = out.iter().map(|c| c.cue).collect();
        assert!(cues.contains(&soundgrid::Cue::Sabre), "{cues:?}");
        assert!(cues.contains(&soundgrid::Cue::Musket), "{cues:?}");
        assert!(cues.contains(&soundgrid::Cue::DeathArt), "пушка — deathart");
        assert!(
            !cues.contains(&soundgrid::Cue::Arrow),
            "лучник от удара молчит — стрелу озвучит снаряд"
        );
        assert_eq!(out.len(), 3, "сабля + мушкет + смерть пушки: {out:?}");
    }

    /// §3.5: конница умирает своим криком (`deathcav`), пехота — `deathinf`,
    /// артиллерия — `deathart`. Разделение по `_misc_GetUnitType`.
    #[test]
    fn death_cue_splits_infantry_cavalry_artillery() {
        let mk = |artillery: bool, cavalry: bool| ClassSnd {
            weapon_kind: sim::class::KIND_NONE,
            artillery,
            cavalry,
            step: footsteps::StepType::InfantryCloth,
        };
        let snd = vec![mk(false, false), mk(false, true), mk(true, false)];
        let u = |index, class, alive| {
            let mut v = uv(index, alive, false, 0);
            v.class = class;
            v
        };
        let prev = [u(0, 0, true), u(1, 1, true), u(2, 2, true)];
        let curr = [u(0, 0, false), u(1, 1, false), u(2, 2, false)];
        let mut out = Vec::new();
        combat_sound_events(&prev, &curr, &snd, false, &mut out);
        assert_eq!(
            out.iter().map(|c| c.cue).collect::<Vec<_>>(),
            vec![
                soundgrid::Cue::DeathInf,
                soundgrid::Cue::DeathCav,
                soundgrid::Cue::DeathArt
            ]
        );
    }

    /// Каталог и «паспорт класса» обязаны сходиться: имя семейства смерти из
    /// [`soundcat`] — то же, что берёт вид [`soundgrid::Cue`].
    #[test]
    fn death_cue_names_match_catalogue() {
        use soundcat::DeathKind;
        assert_eq!(
            soundgrid::Cue::DeathInf.lib(),
            soundcat::death_sound(DeathKind::Infantry)
        );
        assert_eq!(
            soundgrid::Cue::DeathCav.lib(),
            soundcat::death_sound(DeathKind::Cavalry)
        );
        assert_eq!(
            soundgrid::Cue::DeathArt.lib(),
            soundcat::death_sound(DeathKind::Artillery)
        );
        assert_eq!(
            soundgrid::Cue::DeathBuilding.lib(),
            soundcat::death_sound(DeathKind::Building)
        );
    }

    #[test]
    fn combat_events_detects_strikes_and_deaths() {
        let prev = [
            uv(0, true, true, 0),  // выстрелит (strike_seq изменился)
            uv(1, true, false, 2), // сталь: strike_seq изменился
            // N-C136 круг 2: штрафная пауза без удара (например `refuse_shot`)
            // растит только `cooldown` — `strike_seq` тот же, событие не
            // рождается.
            uv(2, true, false, 3),
            uv(3, true, false, 0), // умрёт
        ];
        let curr = [
            uv(0, true, true, 20),
            uv(1, true, false, 9),
            uv(2, true, false, 3),
            uv(3, false, false, 0),
        ];
        assert_eq!(combat_events(&prev, &curr), (1, 1, 1));
    }

    /// N-C81: «спрятан» — это ОБА носителя. Тег `visual_hide` ставит один
    /// `_unit_DoHideInside` (`unit.script:3087-3099`), и зовут его из ОДНОЙ
    /// ветки приказов `gotomine`/`gototransport` (`miscext.script:361-385`),
    /// поэтому пассажир парома для взгляда так же невидим, как шахтёр: ни
    /// модели, ни обзора, ни точки на миникарте. Пока здесь стоял один
    /// `inside`, пассажир оставался нарисованным.
    #[test]
    fn passenger_is_hidden_like_a_miner() {
        use sim::Map;

        let mut w = World::new(1, Map::open(64, 64), sim::scenario::m1_classes());
        let miner = w.spawn(0, 0, Map::tile_center(9, 9));
        let rider = w.spawn(0, 0, Map::tile_center(11, 9));
        let ferry = w.spawn(0, 0, Map::tile_center(13, 9));

        let seen = |w: &World, u: sim::UnitId| view_units(w)[u.index as usize].hidden;
        assert!(!seen(&w, miner), "снаружи видны оба");
        assert!(!seen(&w, rider));

        // Шахта: `Unit::inside`.
        w.units[miner.index as usize].inside = Some(sim::BuildingId {
            index: 0,
            generation: 0,
        });
        // Паром: `Unit::aboard` — тот же `visual_hide`.
        w.units[rider.index as usize].aboard = Some(ferry);
        w.units[ferry.index as usize].passengers = vec![rider];

        assert!(seen(&w, miner), "шахтёр спрятан");
        assert!(seen(&w, rider), "пассажир парома спрятан ровно так же");
        assert!(!seen(&w, ferry), "сам паром виден");
    }

    /// Скобка прихода считает ЛЮДЕЙ: шахтёр учитывается один раз даже у
    /// класса, у которого `produce` стоит сразу у двух ресурсов.
    #[test]
    fn workers_on_res_counts_miner_once() {
        use sim::building::{BuildingClass, Footprint};
        use sim::economy::{RES_GOLD, RES_IRON};
        use sim::Map;

        let mut mine = BuildingClass::simple("eurgol", 2500, Footprint::rect(2, 2));
        mine.usage = sim::building::USAGE_MINE;
        mine.peasant_absorber = 5;
        mine.clearance = 0;
        mine.produce[RES_GOLD as usize] = 13;
        mine.produce[RES_IRON as usize] = 13; // так у оригинала не бывает — но массив это позволяет
        let mut w = World::new(1, Map::open(64, 64), Vec::new()).with_building_classes(vec![mine]);
        let b = w
            .place_building(0, 0, Map::tile_center(10, 10))
            .expect("шахта поставлена");
        w.buildings[b.index as usize].inside = vec![
            UnitId {
                index: 0,
                generation: 0,
            },
            UnitId {
                index: 1,
                generation: 0,
            },
        ];

        let got = workers_on_res(&w, 0);
        assert_eq!(got[RES_GOLD as usize], 2, "два шахтёра — на золоте");
        assert_eq!(got[RES_IRON as usize], 0, "и их же не считаем на железе");
    }

    /// Взгляд шахты несёт то, чем живут курсор `crGoInside`, ПКМ-приказ
    /// «войти» и ряд иконок «внутри» (баг владельца 8): классы сидящих и
    /// «есть ли ещё место» по физическому заполнению.
    #[test]
    fn mine_view_reports_inside_and_free_slot() {
        use sim::building::{BuildingClass, Footprint};
        use sim::Map;

        let mut mine = BuildingClass::simple("eurgol", 2500, Footprint::rect(2, 2));
        mine.usage = sim::building::USAGE_MINE;
        mine.peasant_absorber = 2;
        mine.clearance = 0;
        let mut w = World::new(1, Map::open(64, 64), sim::scenario::m1_classes())
            .with_building_classes(vec![mine]);
        let b = w
            .place_building(0, 0, Map::tile_center(10, 10))
            .expect("шахта поставлена");

        // Пусто — место есть, иконок «внутри» нет.
        let v = &view_buildings(&w)[b.index as usize];
        assert!(v.absorb_free, "пустая шахта берёт крестьян");
        assert!(v.inside.is_empty());

        // Один внутри — место ещё есть, иконка одна.
        let u = w.spawn(0, 0, Map::tile_center(9, 9));
        w.buildings[b.index as usize].inside = vec![u];
        w.units[u.index as usize].inside = Some(b);
        let v = &view_buildings(&w)[b.index as usize];
        assert!(v.absorb_free, "вместимость 2, сидит один");
        assert_eq!(v.inside, vec![0], "класс сидящего виден панели");

        // Даже если последнее место уже обещано, в GUI это всё ещё вход.
        let walker = w.spawn(0, 0, Map::tile_center(12, 10));
        w.units[walker.index as usize].order = sim::Order::GoInside {
            target: b,
            goal: Map::tile_center(10, 10),
            index: 0,
            entry_latched: None,
        };
        assert_eq!(sim::mine::occupied(&w, b.index as usize), 2);
        assert!(view_buildings(&w)[b.index as usize].absorb_free);

        // Забита — места нет.
        let u2 = w.spawn(0, 0, Map::tile_center(9, 10));
        w.buildings[b.index as usize].inside = vec![u, u2];
        w.units[u2.index as usize].inside = Some(b);
        assert!(
            !view_buildings(&w)[b.index as usize].absorb_free,
            "полная шахта больше не берёт"
        );

        // Фундамент не берёт никого, сколько бы места ни было
        // (`_unit_IsUnitCanAbsorbInside` требует `bbuilt`).
        w.buildings[b.index as usize].inside.clear();
        w.buildings[b.index as usize].built = false;
        assert!(
            !view_buildings(&w)[b.index as usize].absorb_free,
            "недострой"
        );
    }

    /// Крестьянин БЕЗ ЦЕЛИ (`NodeId::NONE` — приказ добычи цели не несёт,
    /// `unit.script:5546`) обязан считаться скобкой прихода по виду ресурса
    /// ПРИКАЗА, как считает оригинал (`doprogress.inc:310`). Раньше счётчик
    /// брал вид у узла под ударом, и каждая ходка к складу (цель на это время
    /// сбрасывается) роняла число в панели до нуля.
    #[test]
    fn workers_on_res_survives_a_gatherer_without_a_target() {
        use sim::economy::{GatherPhase, RES_STONE, RES_WOOD};
        use sim::{Map, NodeId, Order, V2};

        // Класс нужен только как слот: приказ мы ставим руками, тик не гоняем,
        // поэтому берём минимальный спек крестьянина через ту же сборку
        // классов, что и остальной клиент.
        let mut db = sim::classgen::SpecDb::default();
        let mut peasant = sim::classgen::UnitSpec {
            sid: "peasant".into(),
            maxhp: 100,
            ..Default::default()
        };
        peasant
            .extra
            .insert("usage".into(), sim::class::USAGE_PEASANT);
        db.units.insert("peasant".into(), peasant);
        let mut w = World::new(1, Map::open(64, 64), sim::classgen::build(&db));
        let gather = |kind: u8, node: NodeId| Order::Gather {
            node,
            point: V2::ZERO,
            kind,
            phase: GatherPhase::ToNode,
            cooldown: 0,
            goal: V2::ZERO,
            stop: false,
            hitting: false,
            stand: 0,
        };
        // Два дровосека без цели и один каменотёс с целью, которой в мире нет.
        for _ in 0..2 {
            let id = w.spawn(0, 0, Map::tile_center(10, 10));
            w.units[id.index as usize].order = gather(RES_WOOD, NodeId::NONE);
        }
        let id = w.spawn(0, 0, Map::tile_center(11, 11));
        w.units[id.index as usize].order = gather(
            RES_STONE,
            NodeId {
                index: 7,
                generation: 0,
            },
        );

        let got = workers_on_res(&w, 0);
        assert_eq!(got[RES_WOOD as usize], 2, "цели нет — но приказ есть");
        assert_eq!(got[RES_STONE as usize], 1, "узел исчез — приказ остался");
    }

    #[test]
    fn combat_events_quiet_when_nothing_changed() {
        let snap = [uv(0, true, false, 5), uv(1, false, false, 0)];
        assert_eq!(combat_events(&snap, &snap), (0, 0, 0));
    }

    /// Пика КОННИКА звучит саблей, пика пехотинца — пикой (§3.5).
    #[test]
    fn cavalry_pike_sounds_as_sabre() {
        use sim::class::KIND_PIKE;
        let cav = ClassSnd {
            weapon_kind: KIND_PIKE,
            artillery: false,
            cavalry: true,
            step: footsteps::StepType::CavSlow,
        };
        let foot = ClassSnd {
            cavalry: false,
            ..cav
        };
        assert_eq!(strike_cue(cav), Some(soundgrid::Cue::Sabre));
        assert_eq!(strike_cue(foot), Some(soundgrid::Cue::Pike));
    }

    /// Рабочий звук — по РОСТУ счётчика ударов при неизменном виде работы:
    /// добыча дерева/камня и стройка звучат, ходьба к объекту и смена вида — нет.
    #[test]
    fn work_events_fire_on_beat_growth() {
        let work = |index: u32, kind: WorkKind, beat: u16| {
            let mut v = uv(index, true, false, 0);
            v.work = kind;
            v.work_beat = beat;
            v.x = index as f32;
            v
        };
        let prev = [
            work(0, WorkKind::Wood, 3),      // топор ударит (3→4)
            work(1, WorkKind::Stone, 7),     // кирка не бьёт (счётчик тот же)
            work(2, WorkKind::Construct, 5), // молоток ударит (сброс кулдауна вверх)
            work(3, WorkKind::Wood, 9),      // ноша полна: Wood→None, не удар
        ];
        let curr = [
            work(0, WorkKind::Wood, 4),
            work(1, WorkKind::Stone, 7),
            work(2, WorkKind::Construct, 104),
            {
                let mut v = work(3, WorkKind::None, 0);
                v.x = 3.0;
                v
            },
        ];
        let mut out = Vec::new();
        work_sound_events(&prev, &curr, &mut out);
        let cues: Vec<_> = out.iter().map(|c| c.cue).collect();
        assert_eq!(
            cues,
            vec![soundgrid::Cue::WorkWood, soundgrid::Cue::WorkConstruct]
        );
        assert_eq!(out[0].x, 0.0, "звук у дерева");
    }

    /// Вход в работу озвучен разово (`ontagstates.inc:303-319, 359-360`) —
    /// это звук ПЕРЕКЛЮЧЕНИЯ анимации, а не удара, поэтому счётчик при нём
    /// расти не обязан.
    #[test]
    fn work_start_plays_its_own_cue() {
        let walking = uv(0, true, false, 0);
        let mut started = uv(0, true, false, 0);
        started.work = WorkKind::Construct;
        started.work_beat = 115; // полный период до первого удара

        let mut out = Vec::new();
        work_sound_events(&[walking], &[started], &mut out);
        assert_eq!(
            out.iter().map(|c| c.cue).collect::<Vec<_>>(),
            vec![soundgrid::Cue::WorkConstruct],
            "молоток звучит уже на входе в стройку"
        );

        // Следующий тик: счётчик пошёл ВНИЗ — это ещё не удар, тишина.
        let mut ticking = started;
        ticking.work_beat = 99;
        out.clear();
        work_sound_events(&[started], &[ticking], &mut out);
        assert!(out.is_empty(), "{out:?}");
    }

    /// Имя звука постройки — bld + три последние буквы sid, с суффиксом tur
    /// для турецких/алжирских ратуш и храмов (§3.5).
    #[test]
    fn building_sound_name_takes_last_three() {
        assert_eq!(building_sound_name("eurmil"), "bldmil");
        assert_eq!(building_sound_name("eurcen"), "bldcen");
        assert_eq!(building_sound_name("turcen"), "bldcentur");
        assert_eq!(building_sound_name("algtem"), "bldtemtur");
    }
}
