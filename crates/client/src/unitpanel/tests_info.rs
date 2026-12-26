//! Тесты веток «шахта/транспорт» и «лимиты артдепо» (кирпич N-C30):
//! `showunitcontrol.inc:855-893` и `:1787-1806`.

use super::*;

/// Локаль стенда — те же ключи, что читает панель оригинала
/// (`showunitcontrol.inc:135-136`, `:138-141`, `gc_loc_gui` + `restype.<i>`).
fn atlas() -> HudAtlasRes {
    HudAtlasRes::test_with_gui_locale(&[
        ("restype.4", "Золото"),
        ("restype.5", "Железо"),
        ("restype.6", "Уголь"),
        ("unitpanel.info.inside", "Внутри"),
        ("unitpanel.info.maxinside", "Макс. вместимость"),
        ("unitpanel.info.artlimit.cannon", "Пушки"),
        ("unitpanel.info.artlimit.howitzers", "Гаубицы"),
        ("unitpanel.info.artlimit.mortars", "Мортиры"),
        ("unitpanel.info.artlimit.multicannon", "Многостволки"),
    ])
}

/// Тип ресурса сравнивается с ТРЕМЯ базовыми именами дословно
/// (`showunitcontrol.inc:874-878` + `dmscript.global:955-957`), поэтому
/// национальная шахта (`commonsid+'gol'`, `unit.script:2311`) строки ресурса
/// не получает. Это поведение оригинала, а не наш пропуск.
#[test]
fn mine_resource_is_matched_by_the_three_base_names() {
    assert_eq!(mine_restype("eurgol"), Some(4), "gc_resource_type_gold");
    assert_eq!(mine_restype("euriro"), Some(5), "gc_resource_type_iron");
    assert_eq!(mine_restype("eurcoa"), Some(6), "gc_resource_type_coal");
    assert_eq!(mine_restype("ukrgol"), None, "case sid of — дословное");
    assert_eq!(mine_restype("eurmil"), None, "мельница не шахта");
    assert_eq!(mine_restype(""), None);
}

/// Три строки в дословном порядке (`:886-893`): тип ресурса, «внутри»,
/// «вместимость». Прибавка ПРИПИСЫВАЕТСЯ к вместимости, а не складывается с
/// ней (`:891-892`), и её нет вовсе при нуле.
#[test]
fn inside_block_keeps_the_original_order_and_the_plus() {
    let a = atlas();
    assert_eq!(
        inside_lines(&a, Some(4), 3, 12, 0),
        vec![
            "Золото".to_string(),
            "Внутри: 3".to_string(),
            "Макс. вместимость: 12".to_string()
        ]
    );
    assert_eq!(
        inside_lines(&a, Some(6), 0, 12, 2)[2],
        "Макс. вместимость: 12+2",
        "апгрейд ПРИПИСЫВАЕТСЯ, а не суммируется"
    );
    // Транспорт: типа ресурса нет, и первая строка остаётся ПУСТОЙ — текст
    // оригинала начинается с `gc_gui_breakline` (`:889`).
    let t = inside_lines(&a, None, 5, 8, 0);
    assert_eq!(t[0], "", "пустая первая строка — как в оригинале");
    assert_eq!(t[1], "Внутри: 5");
    assert_eq!(t.len(), 3, "строк ровно три");
}

/// Лимиты выводятся ТОЛЬКО по типам, которым это депо даёт слоты
/// (`TObjProp.artdepo[i] <> 0`, `:1792`), а числа берутся у игрока целиком и
/// зажимаются снизу нулём (`Max(artcount[i], 0)`, `:1802`).
#[test]
fn art_limits_list_only_the_types_this_depot_grants() {
    let a = atlas();
    // Депо даёт пушки и мортиры (индексы 0 и 2, `dmscript.global:450-453`).
    let depot = [5u32, 0, 10, 0];
    let lines = artlimit_lines(
        &a,
        &depot,
        |i| [2i64, 99, -1, 99][i],
        |i| [5i64, 0, 10, 0][i],
    );
    assert_eq!(
        lines,
        vec!["Пушки: 2/5".to_string(), "Мортиры: 0/10".to_string()],
        "гаубиц и многостволок в списке нет, а -1 зажат нулём"
    );
    // Депо без слотов не рисует ничего.
    assert!(artlimit_lines(&a, &[0, 0, 0, 0], |_| 3, |_| 7).is_empty());
    // Порядок массива — порядок оригинала, и типов ровно четыре.
    assert_eq!(
        sim::access::NUM_ARTILLERY_TYPES,
        4,
        "gc_MaxArtilleryType, dmscript.global:127"
    );
}

/// Углы обоих блоков — числа скрипта, а не подгон под картинку.
#[test]
fn text_blocks_sit_where_the_script_puts_them() {
    // `xOff := cParamMineMarginWidth` (`:861`, значение `:63`).
    assert_eq!(MINE_TEXT_X, 8.0, "showunitcontrol.inc:63");
    // `yOff := (cIconSize+cParamIconSize+cParamIconMargin*2)+cParamMineMarginHeight`
    // (`:862`) = 46 + 24 + 10 - 2.
    assert_eq!(MINE_TEXT_Y, 78.0, "showunitcontrol.inc:862");
    assert_eq!(ICON, 46.0);
    assert_eq!(PARAM_ICON, 24.0);
    assert_eq!(PARAM_ICON_MARGIN, 5.0);
    // Артдепо — голые числа (`:1804-1805`).
    assert_eq!(
        (ART_TEXT_X, ART_TEXT_Y),
        (72.0, 50.0),
        "showunitcontrol.inc:1804"
    );
}

/// `bshowinside` гасит РОВНО ряды защиты (`:828`); щит и счётчик убийств
/// живут по своим условиям (`:785-790`, `:796-800`) и остаются.
#[test]
fn show_inside_hides_protection_but_keeps_shield_and_kills() {
    let mut prot = [0i32; sim::class::NUM_KINDS];
    prot[sim::class::KIND_SWORD as usize] = 30;
    let open = params_of(None, &prot, true, 7, false);
    let inside = params_of(None, &prot, true, 7, true);
    assert!(
        open.len() > inside.len(),
        "с блоком «внутри» строк обязано стать меньше"
    );
    assert!(
        !inside.iter().any(|p| p.y >= MINE_TEXT_Y),
        "рядов защиты (их Y начинается с лестницы 78) не осталось"
    );
    // Щит на месте: он первый в списке и всегда есть.
    assert!(inside.first().is_some_and(|p| p.icon == "icons.defence.0"));
    // Счётчик убийств тоже.
    assert!(
        inside.iter().any(|p| p.kind == ParamKind::Kills),
        "счётчик убийств `bshowinside` не гейтится"
    );
}

/// Фундамент шахты не показывает НИЧЕГО: оба блока лежат внутри
/// `if (TObj(pobj).bbuilt) or (bmorethenonetype)` (`:727`, закрывается на
/// `:1808`), а их флаги требуют одного типа (`:651`, `:665`) — значит условие
/// сводится к `bbuilt`. Круг 1 этот гейт потерял, и недострой показывал
/// «Золото / Внутри: 0 / Макс. вместимость: N».
#[test]
fn an_unfinished_mine_shows_no_block_at_all() {
    let Some(mut w) = super::tests_upgrades::live_world() else {
        return;
    };
    let a = atlas();
    let class = sim::classgen::building_index_for(&w.building_classes, 0, "eurgol")
        .expect("класс золотой шахты");
    // Именно ФУНДАМЕНТ (`bbuilt = False`, player.script:1496-1499), а не
    // готовое здание: `place_building` ставит достроенное.
    let id = w
        .place_foundation(0, class, sim::Map::tile_center(20, 20))
        .expect("шахта не заложилась");
    assert!(
        w.building_classes[class as usize].peasant_absorber > 0,
        "у шахты обязана быть вместимость — иначе тест ничего не проверяет"
    );
    // Недострой: блока нет, а ряды защиты НЕ гасятся (гасит их `bshowinside`).
    let raw = building_left(&w, id, Some(0), &a, 0, 0.0).expect("левый блок");
    assert!(
        !w.buildings[id.index as usize].built,
        "стенд обязан дать НЕДОСТРОЙ, иначе тест ничего не проверяет"
    );
    assert!(raw.texts.is_empty(), "у фундамента блока «внутри» нет");
    assert!(!raw.info, "и параметров у него тоже нет");
    // Достроили — блок появился, и он из трёх строк.
    w.buildings[id.index as usize].built = true;
    let done = building_left(&w, id, Some(0), &a, 0, 0.0).expect("левый блок");
    assert_eq!(done.texts.len(), 1, "ровно один текстовый блок — шахтный");
    assert_eq!(done.texts[0].lines.len(), 3);
    assert_eq!(done.texts[0].lines[0], "Золото");
    assert_eq!(done.texts[0].lines[1], "Внутри: 0");
    assert_eq!(
        (done.texts[0].x, done.texts[0].y),
        (MINE_TEXT_X, MINE_TEXT_Y)
    );
}

/// «Внутри: N» правится НА МЕСТЕ, без пересборки дерева: у оригинала текст
/// переписывается каждым проходом панели (`_gui_CreateText(…, bupdate)`,
/// `:893`, `:1806`), а `bupdate` при `bGetUpdate = True` берёт существующий
/// элемент по имени (`gui.script:299-300`).
///
/// Сторож держит обе половины: ключ пересборки НЕ должен видеть строки, а
/// изменчивая система обязана их патчить по метке [`InfoTextBox`].
#[test]
fn inside_counter_changes_without_rebuilding_the_tree() {
    let a = atlas();
    let mut before = PanelModel {
        left: Some(LeftBlock {
            icon: None,
            name: "шахта".into(),
            hp: 10,
            maxhp: 10,
            count: 1,
            info: true,
            kills: 0,
            params: Vec::new(),
            texts: vec![InfoText {
                transport: false,
                x: MINE_TEXT_X,
                y: MINE_TEXT_Y,
                lines: inside_lines(&a, Some(4), 0, 5, 0),
            }],
            reload: None,
        }),
        slots: Vec::new(),
        columns: 0,
        hold: None,
    };
    let key = before.key();
    // Зашёл крестьянин — сменился только текст.
    if let Some(l) = before.left.as_mut() {
        l.texts[0].lines = inside_lines(&a, Some(4), 1, 5, 0);
    }
    assert_eq!(
        before.key(),
        key,
        "строки не имеют права попасть в ключ: иначе каждый крестьянин \
         пересобирает дерево панели"
    );
    assert_eq!(
        before.left.as_ref().map(|l| l.texts[0].lines[1].clone()),
        Some("Внутри: 1".to_string())
    );
    // Вторая половина — проводка. Метка на узле и правка по ней в изменчивой
    // системе: без любой из них счётчик замирает после первой сборки.
    let tree = include_str!("tree.rs");
    let sys = include_str!("systems.rs");
    assert!(
        tree.contains("InfoTextBox(i)"),
        "узел текста обязан получить метку"
    );
    assert!(
        sys.contains("info_text: Query<(Entity, &InfoTextBox,"),
        "изменчивая система обязана запрашивать метку"
    );
    let body = sys
        .split("let mut want_texts")
        .nth(1)
        .expect("накопитель текстов на месте");
    assert!(
        body.contains("for (e, tag, bit) in &mut info_text")
            && body.contains("bit.text = text;")
            && body.contains("want_texts.push((e, text));"),
        "строки блока обязаны обновляться для обоих видов текста"
    );
}

/// Геометрия и цвет столбика перезарядки — числа скрипта
/// (`showunitcontrol.inc:846-850`), а не подгон под картинку.
#[test]
fn reload_meter_geometry_comes_from_the_script() {
    assert_eq!(RELOAD_MAX_H, 134.0, "showunitcontrol.inc:846");
    assert_eq!(RELOAD_W, 4.0, "showunitcontrol.inc:849 — ширина");
    assert_eq!(RELOAD_X, 4.0, "showunitcontrol.inc:849 — отступ слева");
    // Якорь снизу: оригинал ставит `y = maxheight+4` и рисует ВВЕРХ
    // отрицательной высотой.
    assert_eq!(RELOAD_BOTTOM, 138.0, "showunitcontrol.inc:849");
    let c = RELOAD_COLOR.to_srgba();
    assert!((c.red - 0.9).abs() < 1e-6 && (c.green - 0.8).abs() < 1e-6);
    assert_eq!((c.blue, c.alpha), (0.0, 1.0), "showunitcontrol.inc:850");
}

/// Формула высоты (`:848`): пусто сразу после выстрела — нитка в 1 px,
/// полная готовность — 134, между ними линейно, и доля тика двигает столбик
/// между тиками симуляции.
#[test]
fn reload_height_grows_from_one_pixel_to_the_full_bar() {
    // Только что выстрелил: delay = max, прошло 0 доли тика.
    assert_eq!(
        reload_height(20, 20, 0.0),
        1.0,
        "нижний зажим — ЕДИНИЦА, а не ноль (:848)"
    );
    // Готов: delay = 0.
    assert_eq!(reload_height(0, 20, 0.0), RELOAD_MAX_H);
    // Половина: 10 тиков из 20 осталось.
    assert_eq!(reload_height(10, 20, 0.0), 67.0);
    // Доля тика двигает столбик, не дожидаясь следующего тика.
    assert!(
        reload_height(10, 20, 0.5) > reload_height(10, 20, 0.0),
        "без сглаживания столбик рос бы ступенькой"
    );
    // Верхний зажим: кулдаун больше паузы (замах, штраф за нехватку золота —
    // `sim/combat/fire.rs:127`, `:289`) не даёт отрицательной высоты.
    assert_eq!(reload_height(1000, 20, 0.0), 1.0);
    // Без `attackmaxdelay` элемента нет вовсе (`:844`).
    assert_eq!(reload_height(5, 0, 0.0), 0.0);
}

/// Гейт столбика: `bshowdelay` (`:842`). Флага в ядре НЕТ, признак берётся
/// СНАРЯДОМ (`weaponid <> 0`, [`shows_delay`]) — и этот тест держит совпадение
/// по каждому классу поставки. Разъедутся наборы (мод, правка `unit.script`,
/// новый класс) — упадёт он, а не картинка.
///
/// Без `extracted/units.ron` тест САМОПРОПУСКАЕТСЯ: файл в git не лежит, он
/// делается экстрактором из копии игры. Приём в репозитории общий, но здесь
/// это единственная защита подменённого признака — на машине без извлечённых
/// данных гейт столбика не проверяется НИКЕМ.
#[test]
fn reload_gate_matches_bshowdelay_on_shipped_data() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let Ok(db) = data::SpecDb::load(&root.join("extracted/units.ron")) else {
        return;
    };
    let classes = sim::classgen::build(&db);
    let (mut checked, mut with) = (0usize, 0usize);
    for cl in &classes {
        let Some(spec) = db.units.get(&cl.sid) else {
            continue;
        };
        let want = spec.extra.get("bshowdelay").copied().unwrap_or(0) != 0;
        assert_eq!(
            shows_delay(cl.weapon.as_ref()),
            want,
            "{}: bshowdelay={want}, а снаряд даёт {} (weaponid={:?})",
            cl.sid,
            shows_delay(cl.weapon.as_ref()),
            cl.weapon.as_ref().map(|w| w.weapon_type)
        );
        checked += 1;
        with += usize::from(want);
    }
    assert_eq!(
        checked,
        classes.len(),
        "сверить обязаны КАЖДЫЙ класс: молча выпавший из сверки — дыра в гейте"
    );
    // Сторож вырождения: если экстрактор перестанет извлекать флаг, обе
    // стороны станут «ложь» и тест пройдёт на пустом месте. Ловим числом.
    // 57 = 50 сухопутных + семь кораблей, пришедших с водными классами
    // ядра (N-K81): battleship, chaika, frigate, galley, xebec, yacht,
    // yachttur. Паром `ferry` флага не имеет и в счёт не входит.
    assert_eq!(with, 57, "классов с bshowdelay в собранном наборе — 57");
}

/// Второй проход сверки — по ЗДАНИЯМ. Первый его не касается по построению
/// (ходит по `db.units`), и именно поэтому круг 1 потерял столбик у башни:
/// три из восемнадцати `bshowdelay := True` — постройки (порт
/// `unit.script:2168`, башня `:2237`, блокгауз `:2551`).
///
/// Самопропуск без `extracted/buildings.ron` — тот же, что у юнитов.
#[test]
fn reload_gate_matches_bshowdelay_for_buildings_too() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let Ok(db) = sim::classgen::BuildingDb::load(&root.join("extracted/buildings.ron")) else {
        return;
    };
    let classes = sim::classgen::build_buildings(&db);
    let (mut checked, mut with) = (0usize, 0usize);
    for bc in &classes {
        // Ключ базы — пара `(нация, sid)`: одно и то же здание описано по разу
        // на нацию. Берём все описания этого sid и требуем, чтобы флаг у них
        // СОВПАДАЛ, — иначе сверять не с чем.
        let flags: Vec<bool> = db
            .buildings
            .iter()
            .filter(|((_, sid), _)| *sid == bc.sid)
            .map(|(_, sp)| sp.extra.get("bshowdelay").copied().unwrap_or(0) != 0)
            .collect();
        let Some(&want) = flags.first() else {
            continue;
        };
        assert!(
            flags.iter().all(|f| *f == want),
            "{}: bshowdelay расходится между нациями",
            bc.sid
        );
        assert_eq!(
            shows_delay(bc.weapon.as_ref()),
            want,
            "{}: bshowdelay={want}, а снаряд даёт {} (weaponid={:?})",
            bc.sid,
            shows_delay(bc.weapon.as_ref()),
            bc.weapon.as_ref().map(|w| w.weapon_type)
        );
        checked += 1;
        with += usize::from(want);
    }
    assert_eq!(
        checked,
        classes.len(),
        "сверить обязаны КАЖДОЕ здание, иначе промах снова проскочит"
    );
    assert!(
        with > 0,
        "хоть одно стреляющее здание с флагом обязано найтись — иначе сверка          выродилась и башню опять потеряют"
    );
}

/// Сторож проводки (урок N-C30): высота меняется КАЖДЫЙ кадр — значит узел
/// обязан иметь метку и правиться на месте, а не пересобираться. В ключ
/// пересборки идёт только ЕСТЬ/НЕТ.
#[test]
fn reload_meter_is_patched_in_place_not_rebuilt() {
    let mut m = PanelModel {
        left: Some(LeftBlock {
            icon: None,
            name: "мушкетёр".into(),
            hp: 10,
            maxhp: 10,
            count: 1,
            info: true,
            kills: 0,
            params: Vec::new(),
            texts: Vec::new(),
            reload: Some(1.0),
        }),
        slots: Vec::new(),
        columns: 0,
        hold: None,
    };
    let key = m.key();
    if let Some(l) = m.left.as_mut() {
        l.reload = Some(134.0);
    }
    assert_eq!(m.key(), key, "высота столбика не имеет права быть в ключе");
    // А появление/исчезновение столбика — уже смена раскладки.
    if let Some(l) = m.left.as_mut() {
        l.reload = None;
    }
    assert_ne!(m.key(), key, "ЕСТЬ/НЕТ обязано менять ключ");

    let tree = include_str!("tree.rs");
    let sys = include_str!("systems.rs");
    assert!(tree.contains("ReloadMeter,"), "узлу нужна метка");
    assert!(
        tree.contains("l.reload.filter(|_| l.info)"),
        "столбик живёт под `bshowunitinfo` (`:731-854`)"
    );
    assert!(
        sys.contains("Query<&mut Node, With<ReloadMeter>>"),
        "изменчивая система обязана запрашивать метку"
    );
    assert!(
        sys.contains("l.reload"),
        "и брать высоту из модели каждым кадром"
    );
}
