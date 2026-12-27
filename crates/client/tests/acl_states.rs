//! ACL-машина клиента на ЖИВЫХ файлах игры: сходятся ли кадры, которые
//! проигрыватель клиента ([`client::logic::aclplay`]) берёт из привязки
//! импортёра, с числами разведки (`docs/design/nk16b-anim-binding.md` §2,
//! спека `docs/spec/acl-lod.md` §3.6, §5.3).
//!
//! Чистые правила проигрывателя (склейка имени, выбор перехода, петля,
//! случайный старт) закрыты юнит-тестами модуля; здесь второй конец — что на
//! настоящих `.acl`/`.aaf` получаются ИМЕННО те кадры удара и те длительности,
//! которые записаны в разведке. Без копии игры тест молча пропускается.

use client::logic::aclplay::{Action, ClassStates, Cursor, Move, Res, StateTag};
use importer::acl::{AnimBinder, HitScheme};
use std::path::PathBuf;

fn game_dir() -> Option<PathBuf> {
    importer::find_game_dir(None).ok()
}

/// Собрать таблицу состояний класса по sid.
fn states(binder: &AnimBinder, sid: &str) -> ClassStates {
    let anim = binder.object(sid).expect("объект есть в data/objects");
    let (cs, _warns) = ClassStates::compile(&anim);
    assert!(!cs.is_empty(), "{sid}: контроллер .acl обязан быть");
    cs
}

/// Курсор состояния «сам в себя» (петля), как его ставит аниматор.
fn loop_cursor(cs: &ClassStates, state: &str) -> Cursor {
    let s = cs.state(state).unwrap_or_else(|| panic!("нет {state}"));
    Cursor {
        trans: cs
            .enter(Some(s), s)
            .unwrap_or_else(|| panic!("нет петли {state}")),
        since: 0.0,
        seed: 0,
        phase01: 0.0,
    }
}

/// §2 разведки, табличные моменты удара: у схемы A событие в нулевой кадр
/// клипа, у схемы B — на границе половинок. Проверяется КЛИЕНТСКОЕ смещение
/// «сколько кадров от начала перехода до удара», а не число импортёра.
#[test]
fn hit_offsets_match_the_scouted_table() {
    let Some(dir) = game_dir() else { return };
    let binder = AnimBinder::load(&dir);

    // Пикинёр, схема A: удар на первом кадре `attack0` (32…46).
    let pike = states(&binder, "pikeman");
    let t = loop_cursor(&pike, "attack0").trans;
    let tr = pike.transition(t).expect("переход");
    assert_eq!(tr.hit.map(|h| h.frames), Some(0), "схема A — нулевой кадр");
    assert_eq!(tr.hit.map(|h| h.scheme), Some(HitScheme::BeforeClip));
    assert_eq!(tr.frames, 15, "attack0 пикинёра 32…46 = 15 кадров");

    // Татарин, схема B: `attack0before` 642…653 (12 кадров), удар на 654.
    let tatar = states(&binder, "tatar");
    let t = loop_cursor(&tatar, "attack0").trans;
    let tr = tatar.transition(t).expect("переход");
    assert_eq!(tr.hit.map(|h| h.scheme), Some(HitScheme::Split));
    assert_eq!(tr.hit.map(|h| h.frames), Some(12), "12 кадров замаха из 29");
    assert_eq!(tr.frames, 29, "before 12 + after 17");
    // Кадр удара — первый кадр половинки `after`.
    let cur = loop_cursor(&tatar, "attack0");
    let fs = tatar.frame_secs(1.0);
    let hit = tatar.hit_secs(cur.trans, fs).expect("момент удара");
    let s = tatar.sample(&cur, hit, fs).expect("сэмпл");
    assert_eq!(s.start, 654, "в момент удара играет attack0after");

    // Лучник, схема B: `attack0before` 130…147 (18 кадров), спуск на 148.
    let archer = states(&binder, "archer");
    let t = loop_cursor(&archer, "attack0").trans;
    assert_eq!(
        archer.transition(t).and_then(|tr| tr.hit).map(|h| h.frames),
        Some(18),
        "спуск тетивы на 18-м кадре из 28"
    );

    // Гренадёр, схема B на слоте 2: before 630…663 (34), бросок на 664.
    let gren = states(&binder, "grenadier");
    let t = loop_cursor(&gren, "attack2").trans;
    let tr = gren.transition(t).expect("переход");
    assert_eq!(tr.hit.map(|h| h.frames), Some(34), "бросок на 34-м из 50");
    assert_eq!(tr.frames, 50, "attack2before 34 + attack2after 16");
    let cur = loop_cursor(&gren, "attack2");
    let fs = gren.frame_secs(1.0);
    let hit = gren.hit_secs(cur.trans, fs).expect("момент броска");
    let s = gren.sample(&cur, hit, fs).expect("сэмпл");
    assert_eq!(s.start, 664, "не заглушка 153…154, а настоящий бросок");
}

/// Схема D (работа крестьянина): событие на ПОСЛЕДНЕМ кадре клипа, и длина
/// перехода равна периоду удара, замеренному ядром
/// (`crates/sim/src/construction.rs:50-75`: 13 кадров × 33 мс = 0.429 с).
#[test]
fn peasant_work_hits_on_the_last_frame() {
    let Some(dir) = game_dir() else { return };
    let binder = AnimBinder::load(&dir);
    let pea = states(&binder, "peaaus");
    for (state, frames) in [("construct", 13u32), ("workwood", 18), ("workstone", 18)] {
        let t = loop_cursor(&pea, state).trans;
        let tr = pea.transition(t).unwrap_or_else(|| panic!("{state}"));
        assert_eq!(tr.frames, frames, "{state}: длина цикла");
        assert_eq!(
            tr.hit.map(|h| h.scheme),
            Some(HitScheme::AfterClip),
            "{state}: схема D"
        );
        assert_eq!(
            tr.hit.map(|h| h.frames),
            Some(frames - 1),
            "{state}: удар на последнем кадре, а не на «конец + 1»"
        );
    }
    // Тот самый замер: цикл молотка = 0.429 с при Interval 33 мс.
    let t = loop_cursor(&pea, "construct").trans;
    assert_eq!(pea.duration_ms(t, 1.0), 429);
}

/// Склейка имени состояния из тега (спека §3.7) на живом классе: крестьянин с
/// деревом идёт `walkwood`, добывает `workwood`, строит `construct`.
#[test]
fn peasant_tag_names_resolve_to_real_states() {
    let Some(dir) = game_dir() else { return };
    let binder = AnimBinder::load(&dir);
    let pea = states(&binder, "peaaus");
    let named = |tag: StateTag| {
        pea.pick(&tag.names())
            .and_then(|s| pea.name_of(s))
            .map(str::to_string)
    };
    assert_eq!(
        named(StateTag {
            mv: Move::Walk,
            resource: Some(Res::Wood),
            ..Default::default()
        })
        .as_deref(),
        Some("walkwood")
    );
    assert_eq!(
        named(StateTag {
            action: Action::Extract,
            resource: Some(Res::Stone),
            ..Default::default()
        })
        .as_deref(),
        Some("workstone")
    );
    assert_eq!(
        named(StateTag {
            action: Action::Build,
            ..Default::default()
        })
        .as_deref(),
        Some("construct")
    );
}

/// Дыры оригинала (спека §6 п.1): пикинёр объявлен на `infantry.acl` со всеми
/// тремя слотами оружия, а клипы у него только нулевого. Проигрыватель обязан
/// деградировать, а не молчать и не падать.
#[test]
fn pikeman_missing_weapon_slots_degrade() {
    let Some(dir) = game_dir() else { return };
    let binder = AnimBinder::load(&dir);
    let anim = binder.object("pikeman").expect("pikeman.prop");
    let (pike, warns) = ClassStates::compile(&anim);
    assert!(
        !warns.is_empty(),
        "у пикинёра есть недостижимые состояния — они обязаны попадать в лог"
    );
    // Состояние объявлено, но играть нечего.
    let a1 = pike
        .state("attack1")
        .expect("attack1 объявлен контроллером");
    assert_eq!(pike.enter(None, a1), None, "клипа attack1 у пикинёра нет");
    // Тег «оружие 1» деградирует в тот замах, который у класса есть.
    let tag = StateTag {
        action: Action::Attack,
        weapon: Some(1),
        ..Default::default()
    };
    assert_eq!(
        pike.pick(&tag.names()).and_then(|s| pike.name_of(s)),
        Some("attack0")
    );
}

/// «Откуда вышли» решает, ЧТО играет: у пехоты `idle→walk0` — это отдельная
/// запись с клипом `prepare0` (`infantry.acl:162-187`), а не петля ходьбы.
/// Наивный `play(state)` дал бы одно и то же в обоих случаях.
#[test]
fn entering_walk_from_idle_plays_prepare() {
    let Some(dir) = game_dir() else { return };
    let binder = AnimBinder::load(&dir);
    let pike = states(&binder, "pikeman");
    let idle = pike.state("idle").expect("idle");
    let walk0 = pike.state("walk0").expect("walk0");
    let from_idle = pike.enter(Some(idle), walk0).expect("переход idle→walk0");
    let loop_walk = pike.enter(Some(walk0), walk0).expect("петля walk0");
    assert_ne!(from_idle, loop_walk, "play_from(idle, walk0) ≠ петля walk0");
    let entry = pike.transition(from_idle).expect("переход");
    let cycle = pike.transition(loop_walk).expect("петля");
    assert_ne!(
        entry.steps[0].start, cycle.steps[0].start,
        "вход достаёт оружие (prepare0), петля просто идёт"
    );
    // Доиграв вход, объект живёт в петле цели.
    let cur = Cursor {
        trans: from_idle,
        since: 0.0,
        seed: 0,
        phase01: 0.0,
    };
    let fs = pike.frame_secs(1.0);
    let after = pike
        .sample(&cur, (entry.frames as f32 + 0.5) * fs, fs)
        .expect("сэмпл");
    assert_eq!(
        after.start, cycle.steps[0].start,
        "переход сваливается в петлю"
    );
}

/// Конский покой (`hardhorse.acl:188-217`): `idle` ×10 + `idle_rest` ×1 и обе
/// случайные опции. Разброс обязан быть детерминированным и упираться в
/// кадры своих клипов.
#[test]
fn horse_idle_has_random_start_from_unit_seed() {
    let Some(dir) = game_dir() else { return };
    let binder = AnimBinder::load(&dir);
    // 17 век, тяжёлый конь: `hardhorse.acl` (спека §5.1 — 21 sid).
    let horse = states(&binder, "dragoon");
    let t = loop_cursor(&horse, "idle").trans;
    let tr = horse.transition(t).expect("петля покоя");
    assert!(tr.random_frame && tr.random_cycle, "acoRandomFrame/Cycle");
    assert_eq!(tr.steps.len(), 2, "idle ×10 и idle_rest ×1");
    assert_eq!(tr.steps[0].cycles, 10, "десять спокойных проходов");
    let fs = horse.frame_secs(1.0);
    let mut starts = std::collections::BTreeSet::new();
    for seed in 0..32u64 {
        let cur = Cursor {
            trans: t,
            since: 0.0,
            seed,
            // Разброс проверяется ТОЛЬКО от `acoRandomFrame`, без клиентского
            // сдвига фазы петли.
            phase01: 0.0,
        };
        let a = horse.sample(&cur, 0.0, fs).expect("сэмпл");
        let b = horse.sample(&cur, 0.0, fs).expect("сэмпл");
        assert_eq!(a, b, "сид один — кадр один");
        assert!(a.phase < a.len as f32);
        starts.insert(a.phase.floor() as u32);
    }
    assert!(starts.len() > 4, "кони дышат вразнобой: {}", starts.len());
}

/// Темп кадра — `Interval` актёра (спека §5.3): 33 мс у пехоты и конницы.
/// Множитель интервала (`walkintervalfactor` 1.25 у пехоты, 0.8 у атаки)
/// ДЕЛИТ его (`Round(Interval / factor)`, кирпичи N-K139/N-K140/N-C138),
/// округление целым до умножения на кадры — а не наоборот.
#[test]
fn frame_interval_is_the_actor_number() {
    let Some(dir) = game_dir() else { return };
    let binder = AnimBinder::load(&dir);
    let pike = states(&binder, "pikeman");
    assert_eq!(pike.interval_ms, 33, "refobj.actor:82");
    assert!((pike.frame_secs(1.0) - 0.033).abs() < 1e-6);
    // Round(33 / 1.25) = 26 мс/кадр — короче, ходьба пехоты быстрее модели.
    assert!((pike.frame_secs(1.25) - 0.026).abs() < 1e-6, "walk ÷1.25");
    // Round(33 / 0.8) = 41 мс/кадр — длиннее, замах медленнее модели.
    assert!((pike.frame_secs(0.8) - 0.041).abs() < 1e-6, "attack ÷0.8");
    // Замах пикинёра: 15 кадров × 33 мс = 495 мс, с темпом атаки
    // (`Round(33 / 0.8) = 41`) — 615 мс, а не 396 (инверсия знака).
    let t = loop_cursor(&pike, "attack0").trans;
    assert_eq!(pike.duration_ms(t, 1.0), 495);
    assert_eq!(pike.duration_ms(t, 0.8), 615);
}

/// Сквозной путь до экрана: аниматор с ACL-таблицей татарина проигрывает удар
/// сима как переход `attack0→attack0` в кадре события схемы B.
#[test]
fn animator_plays_split_attack_at_the_strike_tick() {
    let Some(dir) = game_dir() else { return };
    let binder = AnimBinder::load(&dir);
    let anim = binder.object("tatar").expect("tatar.prop");
    let (cs, _) = ClassStates::compile(&anim);
    let frames = anim.cycles.iter().map(|c| c.end).max().unwrap_or(0) + 1;
    let (cycles, _) = client::logic::anim::resolve_cycles("tatar", &anim.cycles, frames, 30);

    let mut a = client::logic::anim::Animator::new();
    a.install_class(0, cycles);
    a.install_states(0, cs.clone());

    let prev = unit_view(0);
    let mut curr = unit_view(0);
    a.resync(std::slice::from_ref(&curr));
    // Тик удара: strike_seq изменился (N-C136 круг 2 — не `cooldown`, он
    // растёт и штрафными паузами без выстрела).
    curr.strike_seq = 1;
    a.on_tick(std::slice::from_ref(&prev), std::slice::from_ref(&curr));
    let hits = a.take_hits();
    assert_eq!(hits.len(), 1, "звук в тик удара");
    assert_eq!(hits[0].at, 0.);
    assert_eq!(a.sample(0, 0).unwrap().start, 654, "кадр контакта");
    a.on_tick(&[prev], &[curr]);
    assert!(a.take_hits().is_empty(), "повтор снимка");
    a.advance(2.);
    assert_eq!(a.sample(0, 0).unwrap().start, 654, "хвост не повторяется");
    a.resync(&[curr]);
    a.on_tick(&[prev], &[curr]);
    assert!(a.take_hits().is_empty(), "ресинхронизация");
    // На больших часах и при переполнении счётчика кадр контакта тот же.
    a.advance(3600.);
    let mut wrapped = curr;
    wrapped.strike_seq = u16::MAX;
    a.resync(&[wrapped]);
    let mut zero = wrapped;
    zero.strike_seq = 0;
    a.on_tick(&[wrapped], &[zero]);
    assert_eq!(a.take_hits().len(), 1);
    assert_eq!(a.sample(0, 0).unwrap().start, 654);
}

#[test]
fn pikeman_prepares_before_confirmed_strike_and_cancels() {
    let Some(dir) = game_dir() else { return };
    let binder = AnimBinder::load(&dir);
    let anim = binder.object("pikeman").unwrap();
    let (cs, _) = ClassStates::compile(&anim);
    let frames = anim.cycles.iter().map(|c| c.end).max().unwrap_or(0) + 1;
    let (cycles, _) = client::logic::anim::resolve_cycles("pikeman", &anim.cycles, frames, 30);
    let mut a = client::logic::anim::Animator::new();
    a.install_class(0, cycles);
    a.install_states(0, cs);
    let idle = unit_view(0);
    a.resync(&[idle]);
    let mut prep = idle;
    prep.attack_state = Some(0);
    prep.clip_ticks = 8;
    a.on_tick(&[idle], &[prep]);
    assert_eq!(a.sample(0, 0).unwrap().start, 135);
    assert!(a.take_hits().is_empty());
    a.advance(0.05);
    let mut waiting = prep;
    waiting.clip_ticks = 0;
    a.on_tick(&[prep], &[waiting]);
    assert_eq!(a.sample(0, 0).unwrap().start, 135);
    assert_eq!(a.sample(0, 0).unwrap().phase, 9.);
    a.on_tick(&[waiting], &[idle]);
    assert_ne!(a.sample(0, 0).unwrap().start, 135);
    assert!(a.take_hits().is_empty());
    a.on_tick(&[idle], &[prep]);
    let mut strike = waiting;
    strike.strike_seq = 1;
    a.on_tick(&[prep], &[strike]);
    assert_eq!(a.sample(0, 0).unwrap().start, 32);
    assert_eq!(a.take_hits().len(), 1);
    let mut second = strike;
    second.strike_seq = 2;
    a.on_tick(&[strike], &[second]);
    assert_eq!(a.take_hits().len(), 1);
}

#[test]
fn combat_sync_weapon_swap_keeps_the_entered_slot_until_strike() {
    let Some(dir) = game_dir() else { return };
    let binder = AnimBinder::load(&dir);
    let anim = binder.object("grenadier").unwrap();
    let (cs, _) = ClassStates::compile(&anim);
    let frames = anim.cycles.iter().map(|c| c.end).max().unwrap_or(0) + 1;
    let (cycles, _) = client::logic::anim::resolve_cycles("grenadier", &anim.cycles, frames, 30);
    let mut a = client::logic::anim::Animator::new();
    a.install_class(0, cycles);
    a.install_states(0, cs);
    let mut class = sim::scenario::m1_classes().remove(0);
    let mut wp = class.weapon.clone().unwrap();
    wp.swap_ticks[1] = 10;
    class.weapons = vec![wp.clone(), wp];
    let world = sim::World::new(1, sim::Map::open(32, 32), vec![class]);
    let mut old = unit_view(0);
    old.attack_state = Some(1);
    old.weapon_slot = 1;
    old.weapon_ready = true;
    a.resync(&[old]);
    let mut prep = old;
    prep.attack_state = Some(0);
    prep.weapon_slot = 0;
    prep.prev_weapon_tag = Some(1);
    prep.clip_ticks = 10;
    a.on_tick_with_world(&[old], &[prep], Some(&world));
    // infantry.acl:849-880, grenadier.aaf:18 (trans10).
    assert_eq!(a.sample(0, 0).unwrap().start, 420);
    assert!(a.take_hits().is_empty());
    let mut mid = prep;
    mid.prev_weapon_tag = Some(0);
    mid.weapon_slot = 1;
    mid.clip_ticks = 9;
    a.advance(0.05);
    a.on_tick_with_world(&[prep], &[mid], Some(&world));
    assert_eq!(a.sample(0, 0).unwrap().start, 420);
    assert!(a.take_hits().is_empty());
    let mut strike = prep;
    strike.clip_ticks = 12;
    strike.clip_after_strike = true;
    strike.strike_seq = 1;
    strike.prev_weapon_tag = Some(0);
    a.advance(0.45);
    a.on_tick_with_world(&[mid], &[strike], Some(&world));
    // grenadier.aaf:9 (attack0).
    assert_eq!(a.sample(0, 0).unwrap().start, 126);
    let hits = a.take_hits();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].weapon_slot, 0);
    a.on_tick_with_world(&[mid], &[strike], Some(&world));
    assert!(a.take_hits().is_empty());
}

#[test]
fn combat_sync_weapon_none_point_has_no_strike() {
    let Some(dir) = game_dir() else { return };
    let binder = AnimBinder::load(&dir);
    let anim = binder.object("pikeman").unwrap();
    let (cs, _) = ClassStates::compile(&anim);
    let frames = anim.cycles.iter().map(|c| c.end).max().unwrap_or(0) + 1;
    let (cycles, _) = client::logic::anim::resolve_cycles("pikeman", &anim.cycles, frames, 30);
    let mut a = client::logic::anim::Animator::new();
    a.install_class(0, cycles);
    a.install_states(0, cs);
    let mut class = sim::scenario::m1_classes().remove(0);
    // Разрешаем путь AttackPoint для штатного WEAPON_NONE пикинёра.
    class.bartprepare = true;
    assert_eq!(class.slot(0).unwrap().weapon_type, sim::weapon::WEAPON_NONE);
    let mut world = sim::World::new(1, sim::Map::open(32, 32), vec![class]);
    let id = world.spawn(0, 0, sim::V2::from_int(10, 10));
    // Изолируем переход из покоя в prepare0 от доворота. За время
    // доворота пикинёр уже успевает достать оружие и меняет входной клип.
    let unit = world.unit(id).unwrap();
    let point = unit.pos + unit.facing;
    let mut prev = client::logic::view_units(&world);
    a.resync(&prev);
    let mut saw_prepare = false;
    let mut pauses = 0;
    for i in 0..60 {
        if i == 0 {
            world.step(&[sim::Command::AttackPoint {
                units: vec![id],
                point,
            }]);
        } else {
            world.step(&[]);
        }
        let curr = client::logic::view_units(&world);
        a.advance(0.05);
        a.on_tick_with_world(&prev, &curr, Some(&world));
        assert_eq!(curr[0].strike_seq, 0);
        assert!(a.take_hits().is_empty());
        assert!(!curr[0].clip_after_strike);
        if curr[0].clip_ticks == 8 && curr[0].cooldown == 0 {
            saw_prepare = true;
            assert_eq!(a.sample(0, 0).unwrap().start, 135);
        }
        if curr[0].cooldown == 12 {
            pauses += 1;
            assert_ne!(a.sample(0, 0).unwrap().start, 135);
        }
        prev = curr;
    }
    assert!(saw_prepare);
    assert!(pauses >= 2);
}

/// Покой пехотинца идёт из ACL-петли `idle→idle`, а не из наивного выбора
/// цикла по имени: у пикинёра это `idle` 209…258 (`pikeman.aaf`).
#[test]
fn animator_idles_through_the_acl_loop() {
    let Some(dir) = game_dir() else { return };
    let binder = AnimBinder::load(&dir);
    let anim = binder.object("pikeman").expect("pikeman.prop");
    let (cs, _) = ClassStates::compile(&anim);
    let frames = anim.cycles.iter().map(|c| c.end).max().unwrap_or(0) + 1;
    let (cycles, _) = client::logic::anim::resolve_cycles("pikeman", &anim.cycles, frames, 30);
    let idle_loop = cs
        .enter(cs.state("idle"), cs.state("idle").expect("idle"))
        .expect("петля покоя");
    let want = cs.transition(idle_loop).expect("переход").steps[0].start;

    let mut a = client::logic::anim::Animator::new();
    a.install_class(0, cycles);
    a.install_states(0, cs);
    let v = unit_view(0);
    a.resync(std::slice::from_ref(&v));
    a.on_tick(std::slice::from_ref(&v), std::slice::from_ref(&v));
    a.advance(0.1);
    let s = a.sample(0, 0).expect("сэмпл");
    assert_eq!(s.start, want, "кадры покоя даёт ACL-петля");
}

/// Снимок юнита-фикстуры: живой, стоит, оружие убрано.
fn unit_view(index: u32) -> client::logic::UnitView {
    client::logic::UnitView {
        naval: Default::default(),
        facing: (0.0, -1.0),
        id: sim::UnitId {
            index,
            generation: 0,
        },
        alive: true,
        owner: 0,
        class: 0,
        squad: None,
        stand_ground: false,
        search_enemy: true,
        x: 0.0,
        y: 0.0,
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

/// Реестр против кода: КАЖДЫЙ класс, который клиент действительно строит
/// (`sim::classgen::build` → `World::classes` → `render::setup_vat`), обязан
/// доезжать до ACL-проигрывателя, а его библиотека клипов — стоять в
/// `coverage/anim.ron` со статусом `client`.
///
/// Это единственная опора статуса: глазами ночью не сверялись, значит цифра
/// покрытия обязана держаться тестом, а не памятью агента.
#[test]
#[ignore = "requires the internal coverage registry"]
fn every_built_class_reaches_the_acl_player() {
    let Some(dir) = game_dir() else { return };
    let db = sim::classgen::SpecDb::load(std::path::Path::new("../../extracted/units.ron"))
        .expect("extracted/units.ron");
    let classes = sim::classgen::build(&db);
    let binder = AnimBinder::load(&dir);
    let mut libs: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut orphans: Vec<String> = Vec::new();
    for c in &classes {
        let Some(anim) = binder.object(&c.sid) else {
            // `archerscodip` — sid спека без своего `.prop` (данные оригинала).
            orphans.push(c.sid.clone());
            continue;
        };
        let (cs, _) = ClassStates::compile(&anim);
        assert!(
            !cs.is_empty(),
            "{}: у боевого класса обязан быть контроллер .acl",
            c.sid
        );
        assert!(
            cs.state("idle").is_some(),
            "{}: без состояния покоя юнит нечем показать",
            c.sid
        );
        libs.insert(anim.aaf_lib.clone().unwrap_or_else(|| {
            panic!("{}: класс без библиотеки клипов", c.sid);
        }));
    }
    assert_eq!(orphans, vec!["archerscodip"], "новый класс без .prop");
    // 110 = 101 сухопутная + девять водных классов ядра (N-K81): battleship,
    // chaika, ferry, fishboat, frigate, galley, xebec, yacht, yachttur — у
    // каждого корабля своя библиотека клипов, общих между ними нет.
    assert_eq!(
        libs.len(),
        110,
        "библиотек под ACL-проигрывателем: {libs:?}"
    );

    // Каждая из них обязана стоять в реестре как `client`. Обратную сторону
    // («ни одной лишней») держит `tests/anim_libs.rs`: боевые классы — не
    // единственный потребитель библиотек, у клиента их три (N-C41).
    let ron = std::fs::read_to_string("../../coverage/anim.ron").expect("coverage/anim.ron");
    let mut marked: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut key = String::new();
    for line in ron.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix('"') {
            if let Some(name) = rest.split('"').next() {
                key = name.to_string();
            }
        }
        if t == "state: client," && !key.is_empty() {
            marked.insert(key.clone());
        }
    }
    let lost: Vec<&String> = libs.difference(&marked).collect();
    assert!(
        lost.is_empty(),
        "coverage/anim.ron: класс играет, а библиотека не `client`: {lost:?}"
    );
}

/// Кадры ACL и кадры VAT — ОДИН источник. Проигрыватель отдаёт рендеру номера
/// строк VAT-текстуры, а берёт их из `.aaf` актёра; модель толпы печётся из
/// того же актёра (`importer::load_unit_parts`). Разъедься эти два пути — юнит
/// молча заиграл бы чужой кусок анимации, и заметить это можно было бы только
/// глазами. Здесь оба конца сверяются числами.
#[test]
fn acl_frames_are_the_frames_of_the_baked_model() {
    let Some(dir) = game_dir() else { return };
    let binder = AnimBinder::load(&dir);
    for sid in ["pikeman", "tatar", "peaaus"] {
        let anim = binder.object(sid).expect(".prop");
        let parts = importer::load_unit_parts(&dir, sid).expect("модель");
        let model = &parts[0].model;
        let frames = model.frame_count() as u32;
        let (cs, _) = ClassStates::compile(&anim);
        for t in cs.transitions() {
            for s in &t.steps {
                if s.len == 0 {
                    continue; // дыра — клипа нет, играть нечего
                }
                let end = s.start + s.len - 1;
                assert!(
                    end < frames,
                    "{sid}: кадр {end} за пределами модели ({frames} кадров)"
                );
                assert!(
                    model
                        .cycles
                        .iter()
                        .any(|c| c.start == s.start && c.end == end),
                    "{sid}: диапазон {}..{end} не совпал ни с одним циклом модели",
                    s.start
                );
            }
        }
    }
}
