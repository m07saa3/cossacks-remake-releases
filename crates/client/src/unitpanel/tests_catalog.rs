//! Сплошная сверка каталога апгрейдов Австрии — кирпич N-C25.
//!
//! Для 239 достижимых записей построек нации 0 проверяются клетка сетки
//! (`showunitcontrol.inc:1908`), иконка (`_misc_GetUpgradeIconNameBySID`,
//! misc.script:975-1015), бейдж уровня (`:1916-1917`), подсказка с ценником
//! (`:1861-1894`), гейт доступности (`:1842`, `:1846`, `:1850`) и серость
//! «не хватает ресурсов» (`:1919-1921`, `:1939-1940`).
//!
//! Ход проверки — ВОЛНАМИ по живым данным игры: пока в каталоге есть
//! доступный апгрейд, он проверяется в панели своей постройки и применяется,
//! открывая связи (`player.script:1986-2000`). Из 255 SID вне прохода должны
//! остаться ровно 15 отключённых записей и один апгрейд юнита-парома.
//!
//! Для обязательного прогона с таблицами и копией игры задать
//! `REQUIRE_AUSTRIA_CATALOG=1`. В CI без локальных ресурсов тесты необязательны.

use super::tests_upgrades::live_world;
use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// Австрия — нация-образец каталога (`cid = 0`).
const AUSTRIA: u8 = 0;

/// Записей в каталоге Австрии (`coverage/upgrades.ron` — 255 боевых плюс
/// сторожевой `null`, country.script:3431).
const CATALOG: usize = 255;

/// Кнопки, которых НЕТ И В ОРИГИНАЛЕ: их некому включить. Лесенка
/// `_country_AddUpgradeLinkRange(…, 1, 6, linkind)` заводит связи 1→2 … 5→6
/// (country.script:3747 для `art.cannon.1`, :3752 для `art.cannon.2`, :3799 и
/// :3804 для гаубицы), а следующие три строки после каждого вызова обнуляют
/// три ПОСЛЕДНИЕ связи — `country.upgradelinks[linkind-1][1] := ''` и соседи
/// `linkind-2`, `linkind-3` (country.script:3748-3750, :3753-3755, :3800-3802,
/// :3805-3807). У драгун то же делает явный цикл под комментарием
/// `// disabling upgrades past 4th one` (country.script:1658-1666): он гасит
/// связь от `sta.dragoon.1.3`. Записи в таблице остаются, `enabled` у них
/// `False`, связи ведут в пустоту — игрок этих кнопок не видит никогда, и
/// клиент обязан вести себя так же. Спека `upgrades.md` §7.5 подтверждает
/// обрыв цепочки артиллерии на третьем уровне.
const NEVER_ENABLED: [&str; 15] = [
    "ausart.cannon.1.4",
    "ausart.cannon.1.5",
    "ausart.cannon.1.6",
    "ausart.cannon.2.4",
    "ausart.cannon.2.5",
    "ausart.cannon.2.6",
    "ausart.howitzer.1.4",
    "ausart.howitzer.1.5",
    "ausart.howitzer.1.6",
    "ausart.howitzer.2.4",
    "ausart.howitzer.2.5",
    "ausart.howitzer.2.6",
    "aussta.dragoon.1.4",
    "aussta.dragoon.1.5",
    "aussta.dragoon.1.6",
];

/// Единственная запись каталога, чья панель — не постройка, а ЮНИТ: паром.
/// Отдельный проход с кликами и исполнением приказа — `naval_ferry_upgrade`.
const UNIT_PLACE: &str = "ferry.1";

/// Все записи каталога нации 0: (индекс в `upgrade_defs`, sid).
fn austria(w: &sim::World) -> Vec<u16> {
    w.upgrade_defs
        .iter()
        .enumerate()
        .filter(|(_, d)| d.cid == AUSTRIA)
        .map(|(i, _)| i as u16)
        .collect()
}

fn catalog_data<T>(value: Option<T>, missing: &str) -> Option<T> {
    assert!(
        value.is_some() || std::env::var_os("REQUIRE_AUSTRIA_CATALOG").is_none(),
        "{missing}"
    );
    value
}

/// Атлас Steam-копии: имена, иконки и локаль как в игре. Нет копии — `None`.
pub(super) fn live_atlas() -> Option<HudAtlasRes> {
    let dir = catalog_data(importer::find_game_dir(None).ok(), "нет каталога игры")?;
    let atlas = HudAtlasRes::load(Some(&dir));
    catalog_data(atlas.is_ready().then_some(atlas), "нет атласа")
}

/// Стенд: живой мир Австрии со ВСЕМИ постройками-панелями каталога и всеми
/// постройками, которые каталог требует (`accesscontrol`). Возвращает карту
/// «sid панели → выделенная постройка».
fn stand() -> Option<(sim::World, BTreeMap<String, BuildingId>)> {
    let mut w = catalog_data(live_world(), "нет таблиц")?;
    let defs = austria(&w);

    // Классы, которые надо поставить: панели каталога и здания-требования.
    let mut places: BTreeSet<String> = BTreeSet::new();
    let mut req_classes: BTreeSet<u16> = BTreeSet::new();
    for def in &defs {
        let d = &w.upgrade_defs[*def as usize];
        places.insert(d.place.clone());
        for r in &d.requirements {
            for c in &r.buildings {
                req_classes.insert(*c);
            }
        }
    }

    let mut spot = 0usize;
    let mut next_tile = || {
        let t = (8 + 7 * (spot % 11) as i32, 8 + 7 * (spot / 11) as i32);
        spot += 1;
        t
    };

    let mut out: BTreeMap<String, BuildingId> = BTreeMap::new();
    for sid in &places {
        if out.contains_key(sid) {
            continue;
        }
        let Some(class) = sim::classgen::building_index_for(&w.building_classes, AUSTRIA, sid)
        else {
            continue; // панели у нации нет — запись останется непройденной
        };
        if w.building_classes[class as usize].is_wall() {
            continue; // стены уже расставлены
        }
        let (tx, ty) = next_tile();
        let id = w
            .place_building_forced(AUSTRIA, class, sim::Map::tile_center(tx, ty))
            .expect("постройка-панель встала");
        w.buildings[id.index as usize].built = true;
        out.insert(sid.clone(), id);
    }

    // Склад — вход в режим стены (`country.script:2947`), без него команда
    // `BuildWall` отказывает ещё до расстановки сегментов.
    if let Some(class) = sim::classgen::building_index_for(&w.building_classes, AUSTRIA, "eursto") {
        let (tx, ty) = next_tile();
        if let Some(id) = w.place_building_forced(AUSTRIA, class, sim::Map::tile_center(tx, ty)) {
            w.buildings[id.index as usize].built = true;
        }
    }

    // Здания-требования: ставим по одному каждого класса.
    for class in req_classes {
        let sid = w.building_classes[class as usize].sid.clone();
        if out.contains_key(&sid) {
            continue;
        }
        let (tx, ty) = next_tile();
        if let Some(id) = w.place_building_forced(AUSTRIA, class, sim::Map::tile_center(tx, ty)) {
            w.buildings[id.index as usize].built = true;
        }
    }
    // Стены — последними и в свою полосу карты: панель ворот появляется только
    // у СРЕДНЕГО из трёх достроенных сегментов подряд, а четвёртая стена в
    // радиусе 1.85 тайла её закрыла бы (`_misc_GetGateBaseSprite`).
    let mut wall_x = 10;
    for sid in &places {
        let Some(class) = sim::classgen::building_index_for(&w.building_classes, AUSTRIA, sid)
        else {
            continue;
        };
        if !w.building_classes[class as usize].is_wall() {
            continue;
        }
        let id = wall_run(&mut w, class, wall_x, 80)
            .unwrap_or_else(|| panic!("{sid}: три сегмента стены не собрались"));
        out.insert(sid.clone(), id);
        wall_x += 12;
    }
    w.set_resources(AUSTRIA, [10_000_000; sim::class::NUM_RESOURCES]);
    Some((w, out))
}

/// Три достроенных сегмента стены в ряд: у среднего есть база ворот
/// (`_misc_GetGateBaseSprite`), и только у него панель апгрейда не пуста
/// (`:1909-1910`).
fn wall_run(w: &mut sim::World, class: u16, tx: i32, ty: i32) -> Option<BuildingId> {
    w.set_resources(AUSTRIA, [10_000_000; sim::class::NUM_RESOURCES]);
    w.step(&[sim::Command::BuildWall {
        owner: AUSTRIA,
        class,
        vertices: vec![(tx, ty), (tx + 2, ty)],
        builders: Vec::new(),
    }]);
    for i in 0..w.buildings.len() {
        if w.buildings[i].alive && w.buildings[i].class == class {
            w.buildings[i].hp = w.building_classes[class as usize].maxhp;
        }
    }
    w.step(&[]);
    (0..w.buildings.len())
        .map(|i| BuildingId {
            index: i as u32,
            generation: w.buildings[i].generation,
        })
        .find(|id| {
            w.building(*id).is_some_and(|b| b.class == class)
                && sim::wall::gate_base_sprite(w, *id).is_some()
        })
}

/// Клетка апгрейда в панели своей постройки.
fn slot_of(w: &sim::World, id: BuildingId, atlas: &HudAtlasRes, def: u16) -> Option<Slot> {
    upgrade_slots(w, AUSTRIA, id, &[id], atlas)
        .into_iter()
        .find(|s| s.action == SlotAction::Upgrade(def))
}

fn selection_slots(w: &sim::World, ids: &[BuildingId], atlas: &HudAtlasRes) -> Vec<Slot> {
    let mut game = Game::new();
    game.side = Some(AUSTRIA);
    game.buildings = client::logic::view_buildings(w);
    let mut sel = SelRes::default();
    sel.buildings.extend_from_slice(ids);
    build_model(
        w,
        &game,
        &sel,
        &mut PanelRes::default(),
        atlas,
        1920.0,
        false,
        false,
        &crate::resbar::IdleRes::default(),
    )
    .slots
}

/// Оба вида стен. При групповом выборе даже подходящий первый сегмент
/// не даёт кнопку (`showunitcontrol.inc:1909-1910`).
#[test]
fn austria_catalog_gate_requires_single_selection() {
    let Some((w, places)) = stand() else {
        return;
    };
    let atlas = HudAtlasRes::default();
    for sid in ["ukrwwa", "eurswa"] {
        let id = places[sid];
        let class = w.building(id).unwrap().class;
        let other = client::logic::view_buildings(&w)
            .into_iter()
            .find(|b| b.id != id && b.class == class && b.alive)
            .unwrap()
            .id;
        let has_upgrade = |ids: &[BuildingId]| {
            selection_slots(&w, ids, &atlas)
                .iter()
                .any(|s| matches!(s.action, SlotAction::Upgrade(_)))
        };
        assert!(has_upgrade(&[id]), "{sid}");
        assert!(!has_upgrade(&[other]), "{sid}");
        assert!(!has_upgrade(&[id, other]), "{sid}");
        assert!(!has_upgrade(&[other, id]), "{sid}: центр выбран последним");
    }
}

/// Достижимость по связям без вызова access/apply — не путать отсутствие
/// маршрута в UI с отсутствием ссылки на следующий уровень.
fn check_catalog_links(w: &sim::World, defs: &[u16]) {
    let sid = |i: &u16| w.upgrade_defs[*i as usize].sid.as_str();
    let all: BTreeSet<_> = defs.iter().map(sid).collect();
    assert_eq!(all.len(), CATALOG);
    let mut active: BTreeSet<_> = defs
        .iter()
        .copied()
        .filter(|&i| w.upgrade_defs[i as usize].enabled)
        .collect();
    loop {
        let before = active.len();
        for &i in defs {
            if active.contains(&i) {
                active.extend(w.upgrade_defs[i as usize].links.iter().copied());
            }
        }
        if active.len() == before {
            break;
        }
    }
    let reachable: BTreeSet<_> = active.iter().map(sid).collect();
    assert_eq!(reachable.len(), 240);
    assert!(reachable.contains(UNIT_PLACE));
    assert_eq!(
        all.difference(&reachable).copied().collect::<BTreeSet<_>>(),
        BTreeSet::from(NEVER_ENABLED)
    );
}

/// Сводный проход: 239 кнопок, 15 отключённых записей и отдельный паром.
#[test]
fn austria_catalog_sweep() {
    let Some(mut atlas) = live_atlas() else {
        return;
    };
    let Some((mut w, places)) = stand() else {
        return;
    };
    let mut images = Assets::<Image>::default();
    let mut pending: Vec<u16> = austria(&w);
    assert_eq!(pending.len(), CATALOG);
    check_catalog_links(&w, &pending);

    let mut problems: Vec<String> = Vec::new();
    let mut seen = 0usize;
    let mut repeatable = 0usize;
    loop {
        // Кнопка появляется не только по вердикту доступа: у ИНДИВИДУАЛЬНОГО
        // апгрейда ещё и `level = individual.upglevel+2` (`:1850`), то есть
        // уровни идут по одному, даже когда связь открыла сразу верхний:
        // `_country_AddUpgradeLink(country, century18, upgplace+'.4', linkind)`
        // при `bhave18century` (country.script:3860-3861), где `century18` —
        // это `csid+'cen'+'.1'` (country.script:932); в наших данных это
        // строка `L|0|auscen.1|eurgol.4` (crates/data/src/upgrades.txt:286).
        let ready: Vec<u16> = pending
            .iter()
            .copied()
            .filter(|d| sim::upgrade::access(&w, AUSTRIA, *d).is_ok())
            .filter(|d| {
                let def = &w.upgrade_defs[*d as usize];
                !def.individual
                    || places
                        .get(&def.place)
                        .and_then(|id| w.building(*id))
                        .is_some_and(|b| def.level == i32::from(b.upg_level) + 2)
            })
            .collect();
        if ready.is_empty() {
            break;
        }
        for def in ready {
            let d = w.upgrade_defs[def as usize].clone();
            let Some(&id) = places.get(&d.place) else {
                problems.push(format!("{}: панели `{}` у Австрии нет", d.sid, d.place));
                pending.retain(|x| *x != def);
                continue;
            };
            check_one(&mut w, id, &mut atlas, &mut images, def, &mut problems);
            seen += 1;
            let bi = id.index as usize;
            let selfish = d.links.contains(&def);
            sim::upgrade::apply(&mut w, Some(bi), AUSTRIA, def);
            // ПОВТОРЯЕМЫЙ апгрейд — связь на себя (`ausaca.21`, `ausaca.26`,
            // `eurpor.1`; country.script:3472, :3473, :3992, спека §12.6):
            // применение ставит `done`, а связь тут же снимает его обратно
            // (player.script:1986-2000), поэтому кнопка обязана ОСТАТЬСЯ.
            if selfish {
                repeatable += 1;
                if slot_of(&w, id, &atlas, def).is_none() {
                    problems.push(format!(
                        "{}: повторяемый апгрейд пропал из панели после применения",
                        d.sid
                    ));
                }
            }
            pending.retain(|x| *x != def);
            // Индивидуальный апгрейд стены СНОСИТ сегмент и ставит ворота
            // (player.script:1974-1982) — панель этой постройки исчезает
            // вместе с ней, что и есть ожидаемое поведение.
        }
    }

    let mut stuck: Vec<&str> = pending
        .iter()
        .map(|d| w.upgrade_defs[*d as usize].sid.as_str())
        .collect();
    stuck.sort_unstable();
    assert!(
        problems.is_empty(),
        "пройдено {seen} из {CATALOG}.\n{}",
        problems.join("\n")
    );
    let mut expect: Vec<&str> = NEVER_ENABLED.to_vec();
    expect.push(UNIT_PLACE);
    expect.sort_unstable();
    assert_eq!(stuck, expect, "непройденными вправе остаться только эти");
    assert_eq!(
        seen,
        CATALOG - expect.len(),
        "остальные записи каталога пройдены поштучно"
    );
    // Самосвязей у Австрии ровно три: `ausaca.21`, `ausaca.26`, `eurpor.1`
    // (crates/data/src/upgrades.txt:262, :263, :432).
    assert_eq!(
        repeatable, 3,
        "повторяемых апгрейдов в каталоге Австрии три"
    );
    println!(
        "N-C25: {seen} building upgrades, {} decoded materials, {} disabled, {UNIT_PLACE} tested separately",
        images.len(),
        NEVER_ENABLED.len(),
    );
}

/// Независимый порядок поиска по misc.script:975–1014. В числовом
/// проходе последний символ отбрасывается только для %nat% и %com%.
fn expected_icon(atlas: &HudAtlasRes, sid: &str) -> Option<String> {
    let tail = &sid[3..];
    let member = &sid[sid.len() - 4..];
    for (suffix, part) in [("%num%", &tail[..tail.len() - 1]), ("", tail)] {
        for key in [
            format!("icons.upg.{sid}{suffix}"),
            format!("icons.upg.%nat%{part}{suffix}"),
            format!("icons.upg.%com%{part}{suffix}"),
            format!("icons.upg.%member%{member}{suffix}"),
            format!("noname{suffix}"),
        ] {
            if atlas.size(&key).is_some_and(|(width, _)| width > 0.0) {
                return Some(key);
            }
        }
    }
    None
}

/// Клиентская сторона ОДНОЙ доступной записи.
fn check_one(
    w: &mut sim::World,
    id: BuildingId,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    def: u16,
    problems: &mut Vec<String>,
) {
    let d = w.upgrade_defs[def as usize].clone();
    let sid = d.sid.clone();
    let Some(slot) = selection_slots(w, &[id], atlas)
        .into_iter()
        .find(|s| s.action == SlotAction::Upgrade(def))
    else {
        let b = &w.buildings[id.index as usize];
        problems.push(format!(
            "{sid}: доступный апгрейд не попал в сетку панели (indiv={}, level={}, upg_level={}, alive={}, класс={})",
            d.individual, d.level, b.upg_level, b.alive,
            w.building_classes[b.class as usize].sid
        ));
        return;
    };
    // Ни одна клетка панели не занята дважды: у паков все шесть уровней стоят
    // в ОДНОЙ ячейке (`country.script:872-925`), и одновременно видимым обязан
    // быть ровно один — иначе кнопки легли бы друг на друга.
    let mut cells: Vec<(i8, u8)> = upgrade_slots(w, AUSTRIA, id, &[id], atlas)
        .iter()
        .map(|s| (s.gx, s.gy))
        .collect();
    let before = cells.len();
    cells.sort_unstable();
    cells.dedup();
    if cells.len() != before {
        problems.push(format!(
            "{sid}: в панели `{}` две кнопки в одной клетке",
            d.place
        ));
    }
    // Клетка и бейдж — прямо из записи (`:1908`, `:1916-1917`).
    if (slot.gx, slot.gy, slot.level) != (d.x as i8, d.y, d.level) {
        problems.push(format!(
            "{sid}: клетка/бейдж {:?} вместо {:?}",
            (slot.gx, slot.gy, slot.level),
            (d.x, d.y, d.level)
        ));
    }
    if d.level > 1 {
        let badge = format!("icons.num.small.{}", d.level);
        if atlas.image(&badge, images).is_none() {
            problems.push(format!("{sid}: не декодирован бейдж {badge}"));
        }
    }
    // Тот же путь нарезки BMP, что и при отрисовке, без запуска окна.
    match expected_icon(atlas, &sid) {
        Some(icon) => {
            if slot.icon.as_deref() != Some(icon.as_str()) {
                problems.push(format!("{sid}: иконка {:?} вместо {icon}", slot.icon));
            }
            if atlas.image(&icon, images).is_none() {
                problems.push(format!("{sid}: не декодирована иконка {icon}"));
            }
        }
        None => problems.push(format!("{sid}: иконки нет ни под одним именем")),
    }
    // Доступная и оплатимая — без маски и без серости (`:1919-1921`).
    if slot.blend != 1.0 || slot.dim != 1.0 {
        problems.push(format!(
            "{sid}: доступная клетка затемнена (blend {}, dim {})",
            slot.blend, slot.dim
        ));
    }
    if !slot.enabled {
        problems.push(format!("{sid}: кнопка выключена при полной казне"));
    }
    // Подсказка: имя и ценник (`:1893-1894`).
    let hint = hints::upgrade_hint(w, AUSTRIA, def, atlas);
    let tt = tooltip_type(w, def);
    let value = hint_value(&d);
    let title = atlas.upgrade_title(&sid, tt, value);
    // Порядок ключей проверяем независимо от upgrade_name, где промах
    // возвращает сам SID (country.script:4003–4041).
    let translation = if tt == 0 {
        let tail = &sid[3..];
        let keys = [sid.clone(), format!("%nat%{tail}"), format!("%com%{tail}")];
        ["upgrades", "misc"]
            .into_iter()
            .find_map(|table| keys.iter().find_map(|key| atlas.locale_value(table, key)))
    } else {
        atlas.locale_value("upgrades", &format!("tooltiptype.{tt}"))
    };
    let expected_title = translation.map(|text| {
        atlas
            .expand_includes(text)
            .replace("%value%", &value.to_string())
    });
    if title.trim().is_empty() || title.trim() == sid {
        problems.push(format!("{sid}: нет перевода в подсказке `{title}`"));
    } else if expected_title.as_deref() != Some(title.as_str()) {
        problems.push(format!(
            "{sid}: заголовок `{title}` вместо {expected_title:?}"
        ));
    } else if !hint.contains(&title) {
        problems.push(format!("{sid}: подсказка без имени `{title}`"));
    }
    if title.contains("%value%") || title.contains("%include(") {
        problems.push(format!("{sid}: в имени осталась директива: {title}"));
    }
    for (i, need) in d.price.iter().enumerate() {
        if *need != 0 && !hint.contains(&format!("{need}   ")) {
            problems.push(format!("{sid}: в ценнике нет ресурса {i} = {need}"));
        }
    }
    if d.price.iter().all(|v| *v == 0) {
        // Бесплатных СРЕДИ ДОСТИЖИМЫХ записей нет, поэтому пустой ценник
        // здесь — расхождение. В каталоге ЦЕЛИКОМ бесплатные есть:
        // `aussta.dragoon.1.4`, `.1.5`, `.1.6` стоят ноль по всем шести
        // (crates/data/src/upgrades.txt:183-185), но это ровно те записи из
        // [`NEVER_ENABLED`], до которых проход не доходит.
        problems.push(format!("{sid}: цена нулевая по всем шести ресурсам"));
    }
    let bank = w.resources(AUSTRIA);
    check_price_boundaries(w, id, atlas, def, &d);
    // После списания цены текущая кнопка доступна для отмены, даже
    // когда денег на второй такой заказ уже нет (showunitcontrol.inc:1939).
    w.set_resources(AUSTRIA, [0; sim::class::NUM_RESOURCES]);
    let poor = slot_of(w, id, atlas, def).expect("при пустой казне клетка осталась");
    assert_eq!(poor.blend, 0.2, "{sid}");
    assert!(!poor.enabled, "{sid}");
    assert!(
        hints::upgrade_hint(w, AUSTRIA, def, atlas).contains(HEX_RED),
        "{sid}"
    );
    let ticks = d.ticks() / 2;
    w.buildings[id.index as usize].upgrade = Some(sim::upgrade::UpgradeOrder { def, ticks });
    let running = slot_of(w, id, atlas, def).expect("идущая клетка осталась");
    assert!(running.enabled, "{sid}");
    assert_eq!(running.blend, 1.0, "{sid}");
    assert_eq!(
        running.queue.0,
        Some(ticks as f32 / d.ticks().max(1) as f32),
        "{sid}"
    );
    w.buildings[id.index as usize].upgrade = None;
    w.set_resources(AUSTRIA, bank);
}

// При ровной цене и при нехватке единицы каждого ресурса проверяем
// привязку суммы и цвета к метке, даже если несколько сумм совпадают.
fn check_price_boundaries(
    w: &mut sim::World,
    id: BuildingId,
    atlas: &HudAtlasRes,
    def: u16,
    d: &sim::UpgradeDef,
) {
    let sid = &d.sid;
    for short in std::iter::once(None).chain(
        d.price
            .iter()
            .enumerate()
            .filter(|(_, v)| **v > 0)
            .map(|(i, _)| Some(i)),
    ) {
        let mut stock = d.price;
        if let Some(i) = short {
            stock[i] -= 1;
        }
        w.set_resources(AUSTRIA, stock);
        let s = slot_of(w, id, atlas, def).expect("клетка при изменении цены");
        let price_hint = hints::upgrade_hint(w, AUSTRIA, def, atlas);
        assert_eq!(s.enabled, short.is_none(), "{sid} {short:?}");
        assert_eq!(
            s.blend,
            if short.is_none() { 1.0 } else { 0.2 },
            "{sid} {short:?}"
        );
        let mut price = String::new();
        for (i, amount) in d.price.iter().enumerate() {
            if *amount == 0 {
                continue;
            }
            let label = atlas.gui_text(&format!("restype.{}", i + 1), "");
            assert!(!label.is_empty(), "{sid} restype.{}", i + 1);
            let color = if short == Some(i) { "FF0000" } else { "FFAA00" };
            price.push_str(&format!(
                "%color(FFFFFF)%{label}: %color({color})%{amount}   %color(FFFFFF)%"
            ));
        }
        assert_eq!(
            price_hint.rsplit_once("%style(serif13)%").unwrap().1,
            price,
            "{sid}"
        );
    }
}

fn tooltip_type(w: &sim::World, def: u16) -> u8 {
    let d = &w.upgrade_defs[def as usize];
    w.upgrade_effects
        .get(def as usize)
        .filter(|e| e.sid == d.sid && e.cid == d.cid)
        .map_or(0, |e| e.tooltip_type)
}

/// `value` для подсказки: у `buildtimeperc` оригинал делит на 100000
/// (country.script:4038-4039).
fn hint_value(d: &sim::UpgradeDef) -> i64 {
    if d.itype == sim::nation::upg_type::BUILDTIMEPERC {
        d.value / 100_000
    } else {
        d.value
    }
}

/// Гейт до всякого прогресса (`:1842`, `:1846`): в пустом старте видны ровно
/// те записи, у которых `enabled = True`, а из них затемнены маской
/// требований ровно те, у кого требование не выполнено.
#[test]
fn austria_catalog_gates_at_start() {
    let Some(atlas) = live_atlas() else {
        return;
    };
    let Some((w, places)) = stand() else {
        return;
    };
    let mut problems: Vec<String> = Vec::new();
    let mut shown = 0usize;
    for def in austria(&w) {
        let d = &w.upgrade_defs[def as usize];
        let Some(&id) = places.get(&d.place) else {
            continue;
        };
        let access = sim::upgrade::access(&w, AUSTRIA, def);
        let slot = slot_of(&w, id, &atlas, def);
        match (d.enabled, slot) {
            (false, Some(_)) => problems.push(format!("{}: `enabled=False`, а кнопка есть", d.sid)),
            (true, None) => problems.push(format!("{}: `enabled=True`, а кнопки нет", d.sid)),
            (true, Some(s)) => {
                shown += 1;
                let masked = s.dim < 1.0;
                if masked != !access.is_ok() {
                    problems.push(format!(
                        "{}: маска требований {masked} при вердикте {access:?}",
                        d.sid
                    ));
                }
            }
            (false, None) => {}
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert!(shown > 0, "на старте видна хотя бы одна кнопка");
}

/// ЧЁРНАЯ МАСКА требований по всему каталогу (`:1978-1980`): кузницу
/// «недостраиваем» — и каждая запись, которой она нужна, гаснет маской 0.75,
/// но кнопку НЕ теряет и не выключается (отказ даёт уже гейт заказа,
/// `eventunitcontrol.inc:546`), а в подсказке появляется блок требований
/// (`:1901-1906`).
#[test]
fn austria_catalog_masks_what_the_blacksmith_gates() {
    let Some(atlas) = live_atlas() else {
        return;
    };
    let Some((mut w, places)) = stand() else {
        return;
    };
    let Some(&bla) = places.get("ausbla") else {
        panic!("кузница — панель каталога");
    };
    let bla_class = w.building(bla).expect("кузница жива").class;
    w.buildings[bla.index as usize].built = false;

    let name = atlas.unit_name("ausbla");
    let mut problems: Vec<String> = Vec::new();
    let mut masked = 0usize;
    let mut covered_by_upgrade = 0usize;
    for def in austria(&w) {
        let d = w.upgrade_defs[def as usize].clone();
        if !d.enabled || d.place == "ausbla" {
            continue;
        }
        if !d
            .requirements
            .iter()
            .any(|r| r.buildings.contains(&bla_class))
        {
            continue;
        }
        let Some(&id) = places.get(&d.place) else {
            continue;
        };
        let Some(slot) = slot_of(&w, id, &atlas, def) else {
            problems.push(format!("{}: кнопка пропала под маской", d.sid));
            continue;
        };
        masked += 1;
        if slot.dim != dim_of(true, false) {
            problems.push(format!(
                "{}: маска {} вместо {}",
                d.sid,
                slot.dim,
                dim_of(true, false)
            ));
        }
        if slot.blend != 1.0 {
            problems.push(format!("{}: иконка ещё и погашена ({})", d.sid, slot.blend));
        }
        if !slot.enabled {
            problems.push(format!(
                "{}: кнопка выключена невыполненным требованием",
                d.sid
            ));
        }
        let hint = hints::upgrade_hint(&w, AUSTRIA, def, &atlas);
        // Оригинал печатает СПИСОК ЗДАНИЙ только тогда, когда невыполненного
        // апгрейда-требования нет: блок апгрейдов ПРИСВАИВАЕТСЯ поверх блока
        // зданий (`text :=`, miscext2.script:207) — ошибка оригинала, которую
        // мы повторяем (ADR-0011). У записей вроде `ausaca.35` требований два
        // (кузница и XVIII век), и в подсказке остаётся только второе.
        let upgrade_pending = d
            .requirements
            .iter()
            .any(|r| !r.upgrades.is_empty() && !r.met(&w, AUSTRIA));
        if upgrade_pending {
            if hint.contains(&name) {
                problems.push(format!(
                    "{}: блок зданий не затёрт блоком апгрейдов (miscext2.script:207)",
                    d.sid
                ));
            }
            covered_by_upgrade += 1;
        } else if !hint.contains(&name) {
            problems.push(format!("{}: в подсказке нет требования `{name}`", d.sid));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    // Видны на старте только записи с `enabled = True` — первые ступени паков
    // и академия; их кузница гейтит несколькими десятками.
    assert!(
        masked >= 30,
        "кузница гейтит десятки записей, а не {masked}"
    );
    assert!(
        covered_by_upgrade > 0,
        "хотя бы у одной записи блок зданий затирается блоком апгрейдов"
    );
}
