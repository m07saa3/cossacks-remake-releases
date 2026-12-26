//! Рамка партии: кто «в игре», когда игрок проиграл, когда матч кончился.
//!
//! Спека — `docs/spec/match-frame-victory.md` (планка **data**, допуск ноль),
//! разбор решений порта — `docs/design/ya7-victory.md`. Пути ссылок — от
//! `D:\SteamLibrary\steamapps\common\Cossacks 3\data\`.
//!
//! # Главный вывод разведки
//!
//! **Режимов победы в Cossacks 3 нет.** Условие ровно одно — аннигиляция (с
//! оговоркой про ратушу), плюс добровольная сдача. Список опций партии
//! `TMapSettingsAdditional` (classes.script:58-72) не содержит ни одного поля
//! про победу, лобби показывает 11 строк опций (showcustomgame.inc:843-853) —
//! тоже ни одной.
//!
//! # Три механизма и где они живут в оригинале
//!
//! 1. **Живость игрока** `gPlayer[i].bexists` — считается в стейт-машине
//!    ИГРОКА (`units/global.inc/progress.inc:37-148`), редко: раз в 8 с у
//!    живого и раз в 24 с у мёртвого;
//! 2. **Добивание** `_misc_KillPlayerUnits` (miscext.script:1299-1425) —
//!    армия проигравшего умирает НЕ мгновенно, а пачками по квотам на секцию;
//! 3. **Конец матча** `_misc_CheckEndGame` (miscext2.script:3770-3845) —
//!    считается в ГЛОБАЛЬНОМ прогрессе каждый кадр, на всех узлах.
//!
//! # Почему в песочнице ничего не происходит
//!
//! Пересчёт живости стоит за тройным гейтом (progress.inc:54):
//! `(not gScenario.bactive) and (gMap.gamestage > waitingloading) and
//! (gamemode = game или spectator)`. В редакторе `gamemode = editor`, и блок
//! не исполняется вовсе; `_misc_CheckEndGame` там формально зовётся, но его
//! шаг 1 читает `gMap.players[i].bexists`, а редакторский `initmap.inc:26-68`
//! этот флаг не ставит НИ ОДНОМУ слоту — проверка выходит на первой же
//! строке. Отсюда [`MatchStage::Sandbox`]: пока партия не объявлена
//! ([`World::start_match`]), рамки матча нет и ядро ведёт себя ровно как
//! прежде. Весь корпус золотых реплеев — именно песочница.
//!
//! [`World::start_match`]: crate::World::start_match

use crate::building::{USAGE_CENTER, USAGE_MINE};
use crate::building_combat::SLOW_DEATH_HP;
use crate::fx::Fx;
use crate::world::{MatchStage, UnitId, World, MAX_PLAYERS};
use serde::{Deserialize, Serialize};

// ---- Числа оригинала ------------------------------------------------------

/// `gc_global_TimeCheckExists = 0.01*200` = 2.0 с (dmscript.global:1484).
/// При нашем тике 1/20 с — 40 тиков.
pub const TIME_CHECK_EXISTS: u64 = 2 * crate::TICK_RATE as u64;

/// Период проверки живости у ЖИВОГО игрока: `gc_global_TimeCheckExists*4`
/// = 8.0 с (progress.inc:57-58) = 160 тиков.
pub const CHECK_PERIOD_ALIVE: u64 = 4 * TIME_CHECK_EXISTS;

/// Период проверки у уже МЁРТВОГО: `gc_global_TimeCheckExists*12` = 24.0 с
/// (progress.inc:59-60) = 480 тиков. Именно поэтому армия проигравшего тает
/// пачками раз в двадцать четыре секунды, а не сразу.
pub const CHECK_PERIOD_DEAD: u64 = 12 * TIME_CHECK_EXISTS;

/// Разнос проверки по слотам: `0.125*plInd` секунды (progress.inc:57-60) —
/// это 2.5 тика на индекс, целым числом тиков не выражается. Спека §13.1
/// предлагает три варианта и рекомендует «округлить вверх»: **2 тика на
/// индекс**. Разнос существует ради ровной загрузки CPU и наблюдаем только в
/// порядке, в котором игроки узнают о поражении при одновременной гибели
/// (спека §10.6). Вопрос владельцу — `docs/design/ya7-victory.md` §9.
pub const CHECK_STAGGER: u64 = 2;

/// Первый срок проверки: `lastcheckexists := id*0.25 + gc_global_TimeCheckExists`
/// (player.script:138) = 2.0 с + 0.25·i. В тиках — [`TIME_CHECK_EXISTS`] плюс
/// `5·i`: четверть секунды делится на тики нацело, в отличие от разноса
/// периода.
pub const FIRST_CHECK_STAGGER: u64 = 5;

/// Порог «армия держит игрока без ратуши и без крестьян»: ветка обхода
/// работает при `(farmused>0) and (farmused<100)` (progress.inc:89). При
/// населении 100 и больше игрок жив «по населению» безо всяких проверок —
/// это оптимизация оригинала, а не правило игры (спека §2.2).
pub const ARMY_THRESHOLD: i64 = 100;

/// Квота добивания живых секций (крестьяне, боевые, артиллерия):
/// `Max(100, n div 6)` (miscext.script:1348, 1367, 1386).
pub const QUOTA_UNITS_MIN: usize = 100;
pub const QUOTA_UNITS_DIV: usize = 6;

/// Квота добивания шахт: `Max(3, n div 4)` (miscext.script:1399).
pub const QUOTA_MINES_MIN: usize = 3;
pub const QUOTA_MINES_DIV: usize = 4;

/// Квота добивания зданий: `Max(7, n div 5)` (miscext.script:1422).
pub const QUOTA_BUILDINGS_MIN: usize = 7;
pub const QUOTA_BUILDINGS_DIV: usize = 5;

/// `gc_BuildingSlowDeathRandom` (dmscript.global:130) — размах случайного
/// среза hp у здания с `bslowdeath`: `hp := 1999 - floor(RandomExt*300)`
/// (miscext.script:1412).
pub const SLOW_DEATH_RANDOM: i32 = 300;

// ---- Состояние ------------------------------------------------------------

/// `gPlayer[i].victorystate` (dmscript.global:777-779): 0 none, 1 win, 2 lose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Victory {
    /// `gc_player_victorystate_none` — итога ещё нет.
    #[default]
    None,
    /// `gc_player_victorystate_win`.
    Win,
    /// `gc_player_victorystate_lose`.
    Lose,
}

// ---- Фаза тика ------------------------------------------------------------

/// Рамка матча за один тик: проверка живости каждого слота, затем проверка
/// конца матча.
///
/// **Место в тике — последняя фаза, после `squad::post`.** У оригинала это
/// два РАЗНЫХ такта: живость считает стейт-машина игрока, конец матча —
/// глобальный прогресс (~50 Гц), и порядок между ними формально не задан. Мы
/// ставим обе проверки в конец тика, потому что живость обязана меряться по
/// уже применённым смертям этого тика: у оригинала `_unit_SetTagStates
/// (essential_death)` тоже не убивает объект мгновенно — движок доигрывает
/// анимацию смерти, то есть проверка всегда видит «осевшее» состояние.
pub(crate) fn run(w: &mut World) {
    // Быстрый выход, а не единственная защита: смысловой гейт — `present`
    // (в песочнице он не выставлен никому, и тик живости всё равно выходит
    // на первой строке). Мутационная проверка ya7-victory.md §11 показала,
    // что снятие ЭТОЙ строки в одиночку ничего не меняет — так и задумано.
    if w.stage() == MatchStage::Sandbox {
        return;
    }
    for owner in 0..MAX_PLAYERS as u8 {
        tick_player(w, owner);
    }
    if check_end_game(w) {
        w.set_match_over();
    }
}

/// Тик живости ОДНОГО слота (progress.inc:56-141).
///
/// Пустой слот пропускается целиком: у оригинала за него отвечает гейт
/// `(bai) or (gMap.players[i].bhuman)` (progress.inc:124) — слот, за которым
/// не сидит ни человек, ни ИИ, не добивается и поражения не получает.
fn tick_player(w: &mut World, owner: u8) {
    if !w.player(owner).present() {
        return;
    }
    // Троттлинг `_player_CheckProgressLastTimeAndIncrease`
    // (squad.script:756-784): срабатывает при `gametime > lasttime`, затем
    // `lasttime := gametime + addtime`.
    if w.tick <= w.player(owner).next_check() {
        return;
    }
    let in_game = w.player(owner).in_game();
    let period = if in_game {
        CHECK_PERIOD_ALIVE
    } else {
        CHECK_PERIOD_DEAD
    } + CHECK_STAGGER * u64::from(owner);
    let tick = w.tick;
    w.player_mut(owner).next_check = tick + period;

    // Ветка «сдался либо уже проиграл» (progress.inc:63-64 → :137-139): живость
    // больше не пересчитывается, объекты добиваются на каждой проверке.
    //
    // У оригинала это ДВА условия — `bnetsurrender = IsServer and bleave` и
    // `bsurrender = IsOffline and (victorystate = lose)`. В lockstep-ядре
    // сетевого и оффлайнового режимов не существует (узлы считают одно и то
    // же), поэтому оба сведены в дизъюнкцию; разбор — ya7-victory.md §4.
    if w.player(owner).left() || w.player(owner).victory() == Victory::Lose {
        if has_objects(w, owner) {
            kill_player_units(w, owner);
        }
        return;
    }

    let prev = in_game;
    let now = compute_in_game(w, owner);
    w.player_mut(owner).in_game = now;
    if now {
        return;
    }
    // progress.inc:124-135.
    if has_objects(w, owner) {
        kill_player_units(w, owner);
    }
    if prev {
        w.player_mut(owner).victory = Victory::Lose;
        if w.player(owner).victory_tick().is_none() {
            w.player_mut(owner).victory_tick = Some(tick);
        }
    }
}

/// `gPlayer[i].bexists` по правилу progress.inc:89-123.
///
/// | население `farmused` | жив? |
/// |---|---|
/// | 0 | НЕТ (ветка обхода недостижима: условие требует `farmused>0`) |
/// | 1..99 | да, если есть крестьянин ЛИБО достроенная ратуша |
/// | ≥ 100 | да, всегда — обхода не делается вовсе |
///
/// Следствие, которое легко проглядеть: **армия без крестьян и без
/// достроенной ратуши при населении меньше 100 считается проигравшей** и
/// добивается (спека §10.1). Это правило оригинала, а не наша вольность.
pub fn compute_in_game(w: &World, owner: u8) -> bool {
    let farmused = crate::population::used(w, owner);
    if farmused > 0 && farmused < ARMY_THRESHOLD {
        has_peasant(w, owner) || has_center(w, owner)
    } else {
        farmused > 0
    }
}

/// Крестьянин, спасающий игрока (progress.inc:93-106).
///
/// Оригинал считает годным крестьянина, у которого
/// `(statetag & visual_none) and (statetag & essential_none)` — то есть он не
/// спрятан и не в стадии рождения/смерти (ровно наш [`crate::Unit::is_playable`]),
/// **либо** (только у ЧЕЛОВЕКА) `insideofuid <> 0` — крестьянин сидит внутри
/// шахты.
///
/// В ядре нет деления «человек/ИИ» (ИИ отложен решением владельца), а
/// объединение двух веток — это просто «живой крестьянин», потому что
/// `is_playable = alive and not inside`. Поэтому здесь взята **человеческая**
/// ветка: крестьянин в шахте игрока спасает. Расхождение наблюдаемо только у
/// ИИ, которого у нас нет; запись — ya7-victory.md §4.
fn has_peasant(w: &World, owner: u8) -> bool {
    w.units
        .iter()
        .filter(|u| u.alive && u.owner == owner)
        .any(|u| w.classes[u.class as usize].is_peasant())
}

/// Достроенная ратуша (progress.inc:107-120): `bbuilding`,
/// `usage = gc_obj_usage_center` (dmscript.global:310) и `bbuilt`.
/// Ратуша В ПОСТРОЙКЕ не считается (спека §10.3).
fn has_center(w: &World, owner: u8) -> bool {
    w.buildings
        .iter()
        .filter(|b| b.alive && b.built && b.owner == owner)
        .any(|b| w.building_classes[b.class as usize].usage == USAGE_CENTER)
}

/// `GetPlayerGameObjectsCountByHandle(plHnd) > 0` (progress.inc:126, :138):
/// у игрока остался хоть один объект — юнит или здание.
fn has_objects(w: &World, owner: u8) -> bool {
    w.units.iter().any(|u| u.alive && u.owner == owner)
        || w.buildings.iter().any(|b| b.alive && b.owner == owner)
}

// ---- Добивание ------------------------------------------------------------

/// Секция стейт-машины оригинала (dmscript.global:1457-1464). У нас это не
/// «ведро планировщика», а признак категории: от неё зависит квота добивания.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    /// `gc_statemachine_interval_peasants = 135`; отбор по
    /// `usage = gc_obj_usage_peasant` (player.script:3126-3128).
    Peasants,
    /// `gc_statemachine_interval_units = 100`, он же
    /// `gc_statemachine_interval_default` (dmscript.global:1457-1458) — всё,
    /// что не крестьянин и не артиллерия: обычные боевые юниты.
    War,
    /// `gc_statemachine_interval_artillery = 60`; отбор по `objprop.bartillery`
    /// (`artind >= 0`, doprogressorders.inc:156).
    Artillery,
}

fn section_of(c: &crate::UnitClass) -> Section {
    if c.is_peasant() {
        Section::Peasants
    } else if c.is_artillery() {
        Section::Artillery
    } else {
        Section::War
    }
}

/// `_misc_KillPlayerUnits` (miscext.script:1299-1425) — ОДИН проход добивания.
///
/// Пять секций подряд, у каждой своя квота и свой счётчик `processed`. Обход
/// каждой секции идёт с КОНЦА (`for i:=count-1 downto 0`), поэтому пачка
/// съедает «последних» объектов списка.
///
/// Ловушка сравнения: у четырёх секций `break` стоит при `processed >` квоты,
/// а у шахт при `processed >=`. Значит крестьян, боевых, артиллерии и зданий
/// за проход гибнет **квота + 1**, а шахт ровно **квота**.
///
/// Ресурсов проигравшего процедура не трогает вовсе, и объекты никому не
/// переходят — они умирают (спека §3.1).
pub(crate) fn kill_player_units(w: &mut World, owner: u8) {
    kill_unit_section(w, owner, Section::Peasants);
    kill_unit_section(w, owner, Section::War);
    kill_unit_section(w, owner, Section::Artillery);
    kill_mines(w, owner);
    kill_buildings(w, owner);
}

/// Квота живой секции: `Max(100, n div 6)` (miscext.script:1348, 1367, 1386).
pub fn unit_quota(n: usize) -> usize {
    (n / QUOTA_UNITS_DIV).max(QUOTA_UNITS_MIN)
}

/// Квота шахт: `Max(3, n div 4)` (miscext.script:1399).
pub fn mine_quota(n: usize) -> usize {
    (n / QUOTA_MINES_DIV).max(QUOTA_MINES_MIN)
}

/// Квота зданий: `Max(7, n div 5)` (miscext.script:1422).
pub fn building_quota(n: usize) -> usize {
    (n / QUOTA_BUILDINGS_DIV).max(QUOTA_BUILDINGS_MIN)
}

/// Индексы живых юнитов игрока в одной секции, по возрастанию.
///
/// В список входят и НЕиграбельные (сидящие внутри шахты): у оригинала
/// `peaseccount` — это размер секции целиком, и он же делится на 6 в квоте, а
/// проверка `GetGameObjectPlayableObjectByHandle` стоит уже внутри цикла.
fn unit_section(w: &World, owner: u8, sec: Section) -> Vec<u32> {
    w.units
        .iter()
        .enumerate()
        .filter(|(_, u)| u.alive && u.owner == owner)
        .filter(|(_, u)| section_of(&w.classes[u.class as usize]) == sec)
        .map(|(i, _)| i as u32)
        .collect()
}

fn kill_unit_section(w: &mut World, owner: u8, sec: Section) {
    let list = unit_section(w, owner, sec);
    let quota = unit_quota(list.len());
    let mut processed = 0usize;
    for &i in list.iter().rev() {
        let id = UnitId {
            index: i,
            generation: w.units[i as usize].generation,
        };
        // `_unit_SetTagStates(essential_death)` ставится только играбельному
        // объекту (miscext.script:1338); ветка `essential_birth` (:1342) у нас
        // недостижима — стадии рождения в ядре нет.
        if w.unit(id).is_some_and(|u| u.is_playable()) {
            w.kill(id);
            processed += 1;
        }
        if processed > quota {
            break;
        }
    }
}

/// Индексы живых зданий игрока: шахты (`usage = gc_obj_usage_mine`,
/// player.script:3130-3132) отдельно от всего прочего (:3135-3136).
fn building_section(w: &World, owner: u8, mines: bool) -> Vec<u32> {
    w.buildings
        .iter()
        .enumerate()
        .filter(|(_, b)| b.alive && b.owner == owner)
        .filter(|(_, b)| (w.building_classes[b.class as usize].usage == USAGE_MINE) == mines)
        .map(|(i, _)| i as u32)
        .collect()
}

/// Шахты (miscext.script:1390-1401): ни `bslowdeath`, ни стадии рождения —
/// просто смерть, и `break` при `processed >=` квоты.
fn kill_mines(w: &mut World, owner: u8) {
    let list = building_section(w, owner, true);
    let quota = mine_quota(list.len());
    let mut processed = 0usize;
    for &i in list.iter().rev() {
        let id = crate::building::BuildingId {
            index: i,
            generation: w.buildings[i as usize].generation,
        };
        if w.building(id).is_some() {
            w.demolish_building(id);
            processed += 1;
        }
        if processed >= quota {
            break;
        }
    }
}

/// Здания (miscext.script:1403-1424): достроенное здание с `bslowdeath` НЕ
/// убивают — ему срезают hp до `1999 - floor(RandomExt*300)` и оставляют
/// догорать штатной медленной смертью
/// ([`crate::building_combat`], `bld/nothing.inc:456-470`).
///
/// Здание с `hp <= 1999` при этом не трогают вовсе — но квоту оно съедает:
/// `processed` растёт в обеих ветках (:1413). Это буквальное поведение
/// оригинала, а не упущение.
fn kill_buildings(w: &mut World, owner: u8) {
    let list = building_section(w, owner, false);
    let quota = building_quota(list.len());
    let mut processed = 0usize;
    for &i in list.iter().rev() {
        let id = crate::building::BuildingId {
            index: i,
            generation: w.buildings[i as usize].generation,
        };
        if w.building(id).is_some() {
            let slow = {
                let b = &w.buildings[i as usize];
                w.building_classes[b.class as usize].bslowdeath && b.built
            };
            if slow {
                if w.buildings[i as usize].hp > SLOW_DEATH_HP {
                    // `hp := gc_BuildingSlowDeathHP - floor(RandomExt*300)`
                    // (miscext.script:1412): бросок ГПСЧ делается ТОЛЬКО в
                    // этой ветке — порядок бросков обязан совпадать.
                    let r = crate::projectile::random_unit(w);
                    let cut = (r * Fx::from_num(SLOW_DEATH_RANDOM))
                        .floor()
                        .to_num::<i32>();
                    w.buildings[i as usize].hp =
                        SLOW_DEATH_HP - cut.clamp(0, SLOW_DEATH_RANDOM - 1);
                    crate::combat::mark_hurt_building(w, i as usize);
                }
            } else {
                w.demolish_building(id);
            }
            processed += 1;
        }
        if processed > quota {
            break;
        }
    }
}

// ---- Конец матча ----------------------------------------------------------

/// `_misc_CheckEndGame` (miscext2.script:3770-3845). `true` — среди живых и
/// не ушедших осталась одна команда (и в лобби было хотя бы две).
///
/// Три ловушки оригинала, каждая перенесена дословно:
///
/// 1. шаг 1 читает `gMap.players[i].bexists` (слот ЗАНЯТ в лобби), шаг 2 —
///    `gPlayer[i].bexists` (игрок ЖИВ); это разные флаги с одинаковым именем.
///    У нас — [`crate::PlayerState::present`] и
///    [`crate::PlayerState::in_game`];
/// 2. матч, где все в одной команде, не кончается НИКОГДА: шаг 1 выходит
///    (:3790);
/// 3. если все погибли на одном тике, шаг 3 не даёт `win` никому — матч
///    «зависает» в состоянии «все проиграли» (спека §10.6). Функция при этом
///    всё равно возвращает `true`.
///
/// Шаги 4 и 5 оригинала (:3820-3835) НЕ перенесены: оба требуют
/// `gMap.players[i].lanid > 0`, то есть работают только в сетевой партии,
/// где авторитет по `victorystate` у сервера. Разбор — ya7-victory.md §5.
fn check_end_game(w: &mut World) -> bool {
    // Шаг 1 (:3776-3789): есть ли в ЛОББИ хотя бы две разные команды.
    let mut first: Option<u8> = None;
    let mut second_team = false;
    for i in 0..MAX_PLAYERS as u8 {
        let p = w.player(i);
        if !p.present() {
            continue;
        }
        match first {
            None => first = Some(p.team()),
            Some(t) => {
                if t != p.team() {
                    second_team = true;
                    break;
                }
            }
        }
    }
    if !second_team {
        return false;
    }

    // Шаг 2 (:3792-3804): осталась ли одна команда среди ЖИВЫХ и не ушедших.
    let standing = |w: &World, i: u8| {
        let p = w.player(i);
        p.in_game() && !p.left()
    };
    for i in 0..MAX_PLAYERS as u8 {
        if !standing(w, i) {
            continue;
        }
        for j in 0..MAX_PLAYERS as u8 {
            if i != j && standing(w, j) && w.player(i).team() != w.player(j).team() {
                return false;
            }
        }
    }

    // Шаг 3 (:3810-3818): победа всем живым и не ушедшим.
    let tick = w.tick;
    for i in 0..MAX_PLAYERS as u8 {
        if standing(w, i) && w.player(i).victory() != Victory::Win {
            w.player_mut(i).victory = Victory::Win;
            if w.player(i).victory_tick().is_none() {
                w.player_mut(i).victory_tick = Some(tick);
            }
        }
    }
    true
}

// ---- Сдача ----------------------------------------------------------------

/// `_misc_Surrender`, оффлайновая ветка (miscext2.script:3888-3894):
/// `bleave := True`, `victorystate := lose`, время фиксируется один раз,
/// затем `_misc_CheckEndGame`.
///
/// Сама проверка конца матча тут не зовётся: она и так идёт в конце ТОГО ЖЕ
/// тика ([`run`]), поэтому противник получает победу на том же тике, что и у
/// оригинала (спека §14.4).
///
/// Присваивание `lose` у оригинала БЕЗУСЛОВНОЕ — сдавшийся победитель
/// становится проигравшим (:3891). Перенесено буквально.
pub(crate) fn surrender(w: &mut World, owner: u8) {
    if w.stage() == MatchStage::Sandbox || !w.player(owner).present() {
        return;
    }
    let tick = w.tick;
    let p = w.player_mut(owner);
    p.left = true;
    p.victory = Victory::Lose;
    if p.victory_tick.is_none() {
        p.victory_tick = Some(tick);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Числа периодов — прямо из констант оригинала (спека §9).
    #[test]
    fn check_periods_are_two_eight_and_twentyfour_seconds() {
        assert_eq!(TIME_CHECK_EXISTS, 40, "gc_global_TimeCheckExists = 2 с");
        assert_eq!(CHECK_PERIOD_ALIVE, 160, "8 с у живого");
        assert_eq!(CHECK_PERIOD_DEAD, 480, "24 с у мёртвого");
    }

    /// Квоты добивания: `Max(100, n/6)`, `Max(3, n/4)`, `Max(7, n/5)`
    /// (miscext.script:1348, 1399, 1422).
    #[test]
    fn quotas_match_the_original() {
        assert_eq!(unit_quota(0), 100);
        assert_eq!(unit_quota(600), 100, "600/6 = 100 — ровно порог");
        assert_eq!(unit_quota(601), 100, "601/6 = 100 (целочисленно)");
        assert_eq!(unit_quota(1200), 200);
        assert_eq!(mine_quota(0), 3);
        assert_eq!(mine_quota(12), 3, "12/4 = 3 — ровно порог");
        assert_eq!(mine_quota(40), 10);
        assert_eq!(building_quota(0), 7);
        assert_eq!(building_quota(35), 7);
        assert_eq!(building_quota(50), 10);
    }
}
