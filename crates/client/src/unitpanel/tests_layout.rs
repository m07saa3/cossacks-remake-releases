//! Тесты раскладки панели: клетки сетки, ширина правого блока, полоска hp,
//! затемнение иконок и смещения строк параметров.

use super::*;

/// §9.6: иконка слота (x,y) при 1027 — `(220 + 46·x, 877 + 47·y)`;
/// корень стоит в 867, поэтому внутри него — `(220 + 46x, 10 + 47y)`.
#[test]
fn grid_cells_match_spec() {
    assert_eq!(cell_pos(0, 0), (220.0, 10.0));
    assert_eq!(cell_pos(1, 0), (266.0, 10.0));
    assert_eq!(cell_pos(2, 2), (312.0, 104.0));
    assert_eq!(cell_pos(5, 2), (450.0, 104.0));
}

/// §9.6: при шести занятых столбцах правый блок 287, панель 507,
/// правая рамка в 471 (абсолютно, корень в нуле по X).
#[test]
fn panel_width_for_six_columns() {
    let m = PanelModel {
        columns: 6,
        ..Default::default()
    };
    assert_eq!(m.control_width(), 287.0);
    assert_eq!(PARAMS_W + m.control_width() + CONTROL_TAIL, 507.0);
    assert_eq!(PARAMS_W + m.control_width() - 25.0, 471.0);
    // Пустая сетка (`controlBtnMaxX = -1`) оставляет хвост 11 px.
    assert_eq!(PanelModel::default().control_width(), CONTROL_TAIL);
}

/// Полоска hp: длина клампится в 2..46, цвет зелёный вверху и красный внизу.
#[test]
fn hp_meter_matches_script() {
    assert_eq!(hp_width(50, 50), 46.0);
    assert_eq!(hp_width(1, 1000), 2.0, "минимум 2 px");
    assert_eq!(hp_width(25, 50), 23.0);
    let full = hp_color(50, 50).to_srgba();
    assert!(full.red < 0.01 && full.green > 0.99, "полное hp — зелёный");
    let dead = hp_color(0, 50).to_srgba();
    assert!(dead.red > 0.99 && dead.green < 0.01, "нулевое hp — красный");
    let half = hp_color(25, 50).to_srgba();
    assert!(half.red > 0.99 && half.green > 0.7 && half.green < 0.9);
}

/// Затемнение по вердикту ядра (§9.7): маска 0.75 при невыполненных
/// требованиях, альфа 0.4 при нехватке ресурсов.
#[test]
fn shading_follows_core_verdict() {
    assert_eq!(slot_shade(Access::Ok, true), (1.0, 1.0));
    assert_eq!(slot_shade(Access::Ok, false), (ALPHA_NO_RES, 1.0));
    assert_eq!(slot_shade(Access::NoPrerequisite, true), (1.0, 0.25));
    assert_eq!(slot_shade(Access::ArtLimit, false), (1.0, 0.25));
}

/// Две чёрные маски перемножаются, и вместе маска требований слабее
/// (`_misc_SwitchFloat(0.75, 0.65, ...)`, `:1979`).
#[test]
fn black_masks_multiply() {
    assert_eq!(dim_of(false, false), 1.0);
    assert_eq!(dim_of(true, false), 0.25);
    assert_eq!(dim_of(false, true), 0.25);
    let both = dim_of(true, true);
    assert!(
        (both - 0.25 * 0.35).abs() < 1e-6,
        "0.75 и 0.65 подряд: {both}"
    );
}

/// Ряды параметров: оружие (81,12), щит (81,41), защита (15|81|147, 83|112)
/// — смещения, подтверждённые корреляцией с эталоном.
#[test]
fn param_offsets_match_reference() {
    let mut prot = [0; sim::class::NUM_KINDS];
    prot[sim::class::KIND_SWORD as usize] = 5;
    let rows = params_of(Some((sim::class::KIND_SWORD, 20)), &prot, false, 0, false);
    assert_eq!(rows.len(), 8, "оружие + щит + шесть защит");
    assert_eq!((rows[0].x, rows[0].y), (81.0, 12.0));
    assert_eq!(rows[0].icon, "icons.weapon.2");
    assert_eq!(rows[0].value, 20);
    assert_eq!((rows[1].x, rows[1].y), (81.0, 41.0), "щит ниже на 24+5");
    assert!(!rows[1].show_value, "нулевой щит без числа");
    assert_eq!((rows[2].x, rows[2].y), (15.0, 83.0));
    assert_eq!(rows[2].icon, "icons.defence.2");
    assert_eq!((rows[3].x, rows[3].y), (81.0, 83.0));
    assert_eq!((rows[4].x, rows[4].y), (147.0, 83.0));
    assert_eq!((rows[5].x, rows[5].y), (15.0, 112.0));
    assert_eq!(rows[5].icon, "icons.defence.5", "четвёртая строка — стрелы");
    assert_eq!(rows[6].icon, "icons.defence.7", "ядро");
    assert_eq!(rows[7].icon, "icons.defence.4", "картечь");
}

/// Здание: без оружия строка щита НЕ сдвигается, нулевая защита не
/// показывается вовсе (`:786-787`, `:828`).
#[test]
fn building_params_skip_zero_protection() {
    let mut prot = [0; sim::class::NUM_KINDS];
    prot[sim::class::KIND_BULLET as usize] = 3;
    let rows = params_of(None, &prot, true, 0, false);
    assert_eq!(rows.len(), 2, "щит + единственная ненулевая защита");
    assert_eq!((rows[0].x, rows[0].y), (81.0, 12.0), "щит без сдвига");
    assert_eq!(rows[1].icon, "icons.defence.3");
    assert!(!rows[1].show_value, "у здания число защиты скрыто");
}

/// Ряд убийств: иконка `icons.kills` в третьей колонке того же ряда, что
/// и щит (`:799` — `66·2 + 15 + 0 = 147`; `yOff` от `:787` не меняется),
/// число всегда видно, набрано отдельным начертанием.
#[test]
fn kills_row_sits_right_of_the_shield() {
    let prot = [0; sim::class::NUM_KINDS];
    let rows = params_of(Some((sim::class::KIND_SWORD, 20)), &prot, false, 12, false);
    let shield = &rows[1];
    let kills = &rows[2];
    assert_eq!(shield.icon, "icons.defence.0");
    assert_eq!(kills.icon, "icons.kills");
    assert_eq!((kills.x, kills.y), (147.0, shield.y), "тот же ряд, 66·2+15");
    assert_eq!(kills.value, 12);
    assert!(kills.show_value);
    assert_eq!(kills.kind, ParamKind::Kills, "serif12 и верх коробки");
    assert_eq!(shield.kind, ParamKind::Value);
    assert_eq!(rows.len(), 9, "оружие + щит + убийства + шесть защит");
}

/// Ширина иконки ряда берётся из `hud.mat`, а не из `cParamIconSize`:
/// нулевой размер `_gui_CreateImageActive` заменяется
/// `GetGUITextureWidth` (gui.script:127-136, зов из `:248`). У
/// `icons.kills` это 25 (`hud.mat:5725-5732`), у `icons.defence.0` — 23
/// (`:5524-5531`), у `icons.weapon.2` — 24 (`:5645-5652`). Значит числа
/// стоят на 179 и 111, а не на 178 и 112.
#[test]
fn param_number_x_follows_the_material_width() {
    assert_eq!(param_value_left(147.0, 25.0), 179.0, "убийства: 147+25+7");
    assert_eq!(param_value_left(81.0, 23.0), 111.0, "щит: 81+23+7");
    assert_eq!(param_value_left(81.0, 24.0), 112.0, "урон 24×24 не едет");
}

/// Гейт `sumkills > 0` (`:796`) убирает СТРОКУ целиком — ни иконки, ни
/// числа, и у здания тоже (`kill` есть и у него, `:386`).
#[test]
fn zero_kills_leave_no_row() {
    let prot = [0; sim::class::NUM_KINDS];
    for building in [false, true] {
        let rows = params_of(None, &prot, building, 0, false);
        assert!(
            !rows.iter().any(|r| r.icon == "icons.kills"),
            "нулевой счётчик не рисуется (building = {building})"
        );
    }
    let rows = params_of(None, &prot, true, 1, false);
    assert_eq!(
        rows.iter().filter(|r| r.icon == "icons.kills").count(),
        1,
        "у здания строка появляется так же"
    );
}

/// Сторож проводки кнопок «уменьшить/увеличить строй» (урок N-C30: числа
/// верны, а кирпич не работает).
///
/// Своей команды у пары нет — она правит ОДИН счётчик
/// (`eventunitcontrol.inc:453-466`), и видно его в трёх местах сразу: на числах
/// кнопок строя (`showunitcontrol.inc:1696`), в составе, который уходит в
/// `FormSquad`, и у хоткеев J/K/L — они у оригинала та же кнопка
/// (`eventunitcontrol.inc:374-381`). Порвётся любая нить — счётчик станет
/// невидимым или начнёт врать.
#[test]
fn formation_size_buttons_are_wired_everywhere() {
    let build = include_str!("build.rs");
    let sys = include_str!("systems.rs");
    let input = include_str!("../input.rs");
    assert!(
        build.contains("SlotAction::FormSize(smaller)"),
        "клетки пары не создаются"
    );
    assert!(
        build.contains("count: shown.map(|(_, units)| i64::from(units))"),
        "число показанной маски обязано попадать на клетку ПОЛОСЫ СОСТАВА (`:1696`)"
    );
    assert!(
        sys.contains("SlotAction::FormSize(smaller) =>") && sys.contains("form_size_step("),
        "клик по паре обязан двигать счётчик"
    );
    // Единственная дорога к сборке отряда — клетка полосы состава
    // (`eventunitcontrol.inc:391-418`), и она обязана нести счётчик: он и
    // есть выбор размера (`stag`, `showunitcontrol.inc:1682-1684`).
    assert!(
        sys.contains("orders::assemble_command(&p, kind, sid, res.formation_decrease)"),
        "клетка полосы состава собирает отряд мимо счётчика"
    );
    // А кнопка строя и её клавиша только ВЫБИРАЮТ строй
    // (`onshortcut.inc:418-425`) — иначе полоса состава не показалась бы
    // никогда (кирпич N-C140).
    assert!(
        sys.contains("SlotAction::Control(_) | SlotAction::Form(..) =>")
            && !sys.contains("orders::set_formation_command("),
        "у кнопки строя общий путь с клавишей, без второй отправки"
    );
    assert!(
        input.contains("panel.formation_selected = Some(kind)"),
        "клавиша строя обязана делать то же, что кнопка: это один шорткат"
    );
    assert!(
        !input.contains("assemble_command("),
        "клавиша строя отряд не собирает (`onshortcut.inc:418-425`)"
    );
}

/// Счётчик «уменьшить строй» обнуляется, как только панель показывает ДРУГОЙ
/// объект (`showunitcontrol.inc:1425-1429`; сам uid запоминается в конце
/// сборки, `:2024`, и для юнита, и для постройки). Круг 1 этого не делал:
/// уменьшил строй у одного офицера — другой собирался урезанным.
#[test]
fn formation_counter_resets_when_another_object_is_shown() {
    let mut res = PanelRes::default();
    res.show_object((false, 7, 0));
    res.formation_decrease = 2;
    // Тот же объект — счётчик живёт (кадров панели много, сброс не на каждом).
    res.show_object((false, 7, 0));
    assert_eq!(res.formation_decrease, 2, "тот же объект — счётчик цел");
    // Тот же слот, но ДРУГОЕ поколение: юнит умер, слот занял новый.
    res.show_object((false, 7, 1));
    assert_eq!(
        res.formation_decrease, 0,
        "переиспользованный слот — другой объект"
    );
    // Другой юнит.
    res.formation_decrease = 3;
    res.show_object((false, 8, 1));
    assert_eq!(res.formation_decrease, 0);
    // Постройка с тем же индексом — тоже другой объект (`:2024` помнит любой).
    res.formation_decrease = 1;
    res.show_object((true, 8, 1));
    assert_eq!(res.formation_decrease, 0);
    // Проводка: сброс обязан звучать в сборке модели, иначе он мёртв.
    let build = include_str!("build.rs");
    assert_eq!(
        build.matches("res.show_object(").count(),
        2,
        "показ объекта отмечается в обеих ветках — юнитов и построек"
    );
}

/// Гашение и запрет исчерпанной кнопки пары (`showunitcontrol.inc:1505-1512`,
/// `:1515-1522`): `UserBlend` 0.3 и `SetGUIElementEnabled(False)`.
///
/// Состояние ПО УМОЛЧАНИЮ — счётчик ноль, значит «увеличить» притушена с
/// самого появления пары; на потолке притушена «уменьшить».
#[test]
fn exhausted_size_button_is_dimmed_and_dead() {
    use client::logic::orders::size_button_enabled;
    // Счётчик 0: «уменьшить» живая, «увеличить» мертва.
    assert!(size_button_enabled(0, 2, true));
    assert!(
        !size_button_enabled(0, 2, false),
        "по умолчанию «+» притушена"
    );
    // На потолке — наоборот.
    assert!(!size_button_enabled(2, 2, true));
    assert!(size_button_enabled(2, 2, false));
    // Середина — живы обе.
    assert!(size_button_enabled(1, 2, true) && size_button_enabled(1, 2, false));
    // Потолок ноль — мертвы обе (`max = 0` во втором слагаемом обоих условий),
    // хотя самой пары при этом и не показывают.
    assert!(!size_button_enabled(0, 0, true) && !size_button_enabled(0, 0, false));
    // Проводка: blend по правилу и запрет нажатия по нему же.
    let build = include_str!("build.rs");
    let sys = include_str!("systems.rs");
    assert!(
        build.contains("orders::size_button_enabled(decrease, max, smaller)"),
        "клетка обязана тускнеть по правилу"
    );
    assert!(
        sys.contains("if orders::size_button_enabled(res.formation_decrease, max, smaller)"),
        "исчерпанная кнопка обязана не нажиматься"
    );
}

/// Кирпич N-C66: у клавиши строя и у кнопки панели ОДИН гейт.
///
/// У оригинала это буквально один обработчик: кнопка панели создаётся с
/// именем действия `'squad|rank'` (`showunitcontrol.inc:1551-1553`), а
/// `OnShortcut` разбирает то же имя (`onshortcut.inc:406-433`) под тем же
/// условием `gInterface.buttons.bsquadrank` (`:410-412`). Разъехались они у
/// нас: панель рисовала кнопки строя в ветке списка типов, а хоткей спрашивал
/// `hotkeys::buttons`, где строй домножался на `not bmorethenonetype` —
/// и `J`/`K`/`L` молчали всегда. Сторож держит обе нити.
#[test]
fn formation_hotkey_and_panel_button_share_the_gate() {
    let build = include_str!("build.rs");
    let input = include_str!("../input.rs");
    let hk = include_str!("../logic/hotkeys.rs");
    // Панель: тройка строя живёт в ветке ОДНОГО типа — там, где у оригинала
    // стои́т одинокий офицер (`showunitcontrol.inc:504`, `:1596`).
    assert!(
        build.contains("slots.extend(form_slots());"),
        "кнопки строя пропали из ветки одного типа"
    );
    assert!(
        !build.contains("model.slots.extend(form_slots());"),
        "у смешанного выделения тройки строя быть не должно (`not bmorethenonetype`)"
    );
    // Хоткей: тот же гейт, что у кнопок.
    assert!(
        input.contains("btns.formation_visible(kind, branch)"),
        "ветка `Action::Form` обязана спрашивать гейт кнопок строя"
    );
    // Гейт — дословная формула оригинала (кирпич N-C48 вернул множитель).
    assert!(
        hk.contains("(squad || officer) && !more"),
        "гейт строя обязан быть дословным (bsquadexists or bOfficer) and (not bmorethenonetype)"
    );
}

/// Стенд панели офицера: запись строя и счётчики свободных рядовых рядом
/// (`arrOfficerUnitsCount[j]`, `showunitcontrol.inc:1454-1469`).
///
/// Класс рядового панели не нужен — он нужен команде, — поэтому в стенде он
/// `None`: клетки, их яркость и числа считаются по счётчикам.
fn stand(
    officer: &'static str,
    drummer: &'static str,
    types: &[&'static str],
    counts: &[u32],
) -> orders::OfficerPanel {
    let entry = data::formation::entry(officer, drummer).expect("запись офицера");
    orders::OfficerPanel {
        officer: UnitId {
            index: 0,
            generation: 0,
        },
        entry,
        drummer: true,
        types: types.to_vec(),
        classes: vec![None; types.len()],
        counts: counts.to_vec(),
    }
}

/// Кирпич N-C140: ПОЛОСА СОСТАВА офицера — столбцы `7+enum`
/// (`showunitcontrol.inc:1626-1701`).
///
/// Проверяется наблюдаемое: полосы нет, пока строй не выбран (`bVisible :=
/// (i = gint_gui_officer_selectedformation) and bdrummerexists`, `:1634`);
/// клеток столько, сколько типов рядовых у записи ЭТОЙ нации
/// (`country.script:2384-2402`); ряд — тот же, что у нажатой кнопки строя
/// (`y := i`, `:1648`); число на клетке — размер показанной маски
/// (`:1694-1697`), а недобранная клетка приглушена `UserBlend 0.25` и не
/// нажимается (`:1671`, `:1687-1688`).
#[test]
fn officer_roster_strip_opens_on_the_selected_formation() {
    let atlas = HudAtlasRes::default();
    let entry = data::formation::entry("officer", "drummer").expect("запись пехотного офицера");
    let cid = sim::nation::cid_by_sid("aus").expect("Австрия в списке наций");
    let nation = sim::nation::build(cid);
    let types = orders::officer_unit_types(entry, &nation);
    assert!(!types.is_empty(), "у австрийского офицера есть рядовые");
    assert!(
        types.len() < entry.units.len(),
        "строка таблицы перечисляет ВСЕ нации, а полоса — только ростер нации          (`_country_IsCountryMember`, country.script:2384)"
    );
    assert!(types.iter().all(|sid| nation.is_member(sid)));
    assert!(types.len() <= data::formation::MAX_UNITS_PER_OFFICER);

    // Стенд: сорок свободных рядовых ПЕРВОГО типа рядом с офицером
    // (`arrOfficerUnitsCount[0] = 40`), остальные типы — ноль.
    let mut counts = vec![0u32; types.len()];
    counts[0] = 40;
    let panel = stand("officer", "drummer", &types, &counts);
    let strip = |selected: Option<FormationKind>, branch: Branch, view: f32| -> Vec<Slot> {
        roster_slots(
            &panel,
            branch,
            selected,
            0,
            &atlas,
            view,
            max_control_btn_count(view),
        )
    };

    // Строй не выбран — полосы нет вовсе.
    assert!(
        strip(None, Branch::Infantry, 1280.0).is_empty(),
        "`selectedformation = -1` (`:1634`)"
    );

    let row = strip(Some(FormationKind::Line), Branch::Infantry, 1280.0);
    assert_eq!(row.len(), types.len(), "клетка на каждый тип рядовых");
    let cols: Vec<i8> = row.iter().map(|s| s.gx).collect();
    assert_eq!(
        cols,
        (0..types.len() as i8)
            .map(|e| ROSTER_COLUMN + e)
            .collect::<Vec<_>>(),
        "столбцы `7+enum` (`:1645`)"
    );
    assert!(
        row.iter().all(|s| s.gy == 0),
        "ряд шеренги — нулевой (`:1648`)"
    );
    assert!(
        row.iter().all(|s| s.dim == 1.0),
        "чёрная маска полосы закомментирована целиком (`:1690-1692`)"
    );
    // Клетка НАБРАННОГО типа: 40 рядовых пехоты садятся в маску LINE36.
    let full = &row[0];
    assert!(
        matches!(full.action, SlotAction::FormUnit(FormationKind::Line, sid) if sid == types[0])
    );
    assert!(full.enabled && full.blend == 1.0);
    assert_eq!(
        slot_count_text(full.count, full.queue.1, full.queue.2, false),
        "36",
        "число клетки — `count[formmaskshowind]` (`:1696`)"
    );
    // Остальные типы не набраны ни на одну маску: `binsufficient` (`:1670`).
    for s in &row[1..] {
        assert!(
            !s.enabled,
            "недобранная клетка не нажимается (`:1687-1688`)"
        );
        assert_eq!(
            s.blend, ALPHA_ROSTER_SHORT,
            "приглушение подложки (`:1671`)"
        );
        assert_eq!(
            slot_count_text(s.count, s.queue.1, s.queue.2, false),
            "",
            "`scount` пуста при formmaskshowind < 0 (`:1693-1695`)"
        );
    }
    // Счётчик «уменьшить строй» сдвигает число полосы вниз по лестнице
    // (`formmaskshowind := formmaskind - decrease`, `:1665-1667`).
    let smaller = roster_slots(
        &panel,
        Branch::Infantry,
        Some(FormationKind::Line),
        1,
        &atlas,
        1280.0,
        max_control_btn_count(1280.0),
    );
    assert_eq!(
        slot_count_text(smaller[0].count, 0, 0, false),
        "15",
        "шаг вниз даёт предыдущую маску (`:1666`)"
    );

    // Ряд едет за кнопкой строя: у конницы `y := 2-i` (`:1646`), то есть тот
    // же ряд, что вернул [`form_look`] нажатой клетке.
    let cav = strip(Some(FormationKind::Line), Branch::Cavalry, 1280.0);
    assert!(
        cav.iter()
            .all(|s| s.gy == form_look(FormationKind::Line, Branch::Cavalry).0),
        "полоса стоит в ряду СВОЕЙ кнопки строя"
    );
    // Артиллерии полоса есть только у шеренги: клетки `column`/`square` не
    // создаются вовсе, а полоса лежит внутри того же `if` (`:1600`).
    assert!(strip(Some(FormationKind::Square), Branch::Artillery, 1280.0).is_empty());
    assert!(!strip(Some(FormationKind::Line), Branch::Artillery, 1280.0).is_empty());

    // Узкий экран: ряд 0 и столбцы `7-enum-2` справа налево (`:1637-1642`).
    let narrow = strip(Some(FormationKind::Kare), Branch::Infantry, 1024.0);
    assert!(
        narrow.iter().all(|s| s.gy == 0),
        "узкому экрану положен ряд 0"
    );
    assert_eq!(
        narrow.iter().map(|s| s.gx).collect::<Vec<_>>(),
        (0..narrow.len() as i8)
            .map(|e| ROSTER_COLUMN - 2 - e)
            .collect::<Vec<_>>()
    );
    // Кирпич N-C144: отсечения `x < 0` в оригинале НЕТ — обрыв стоит только
    // сверху (`if (x>cMaxControlBtnCount) then break`, `:1651`). Значит клетка
    // положена КАЖДОМУ типу, сколько бы их ни было.
    assert_eq!(
        narrow.len(),
        types.len(),
        "узкая полоса не теряет типов: снизу оригинал не отсекает"
    );
    // Восемь типов — хвост уходит левее нулевого столбца, и клетки на месте.
    // В поставке столько не набирается (см. соседний тест), но раскладка
    // обязана повторять формулу скрипта, а не наш прежний обрыв.
    let mut wide_roster: Vec<&'static str> = types.clone();
    for extra in ["musketeerpol", "musketeernet", "gauduk"] {
        if wide_roster.len() < 8 {
            wide_roster.push(extra);
        }
    }
    assert_eq!(wide_roster.len(), 8);
    let wide = stand(
        "officer",
        "drummer",
        &wide_roster,
        &vec![0u32; wide_roster.len()],
    );
    let long = roster_slots(
        &wide,
        Branch::Infantry,
        Some(FormationKind::Kare),
        0,
        &atlas,
        1024.0,
        max_control_btn_count(1024.0),
    );
    assert_eq!(
        long.iter().map(|s| s.gx).collect::<Vec<_>>(),
        vec![5, 4, 3, 2, 1, 0, -1, -2],
        "`x := 7-enum-2` уходит в минус и клетку не теряет (`:1640`, `:1651`)"
    );
}

/// Число планки `data` к кирпичу N-C144: в ПОСТАВКЕ отрицательный столбец
/// узкой раскладки не набирается ни у одной нации.
///
/// Список рядовых записи офицера режется ростером нации
/// (`_country_IsCountryMember`, `country.script:2384-2402`), и самый длинный
/// из получившихся — шесть типов у турецкого офицера в Турции. При `x :=
/// 7-enum-2` это столбцы 5..0, то есть минус недостижим. Тест держит это
/// число: вырастет ростер — раскладку придётся смотреть глазами.
#[test]
fn the_shipped_officer_roster_never_reaches_the_negative_column() {
    let mut best = (0usize, "", 0u8);
    for e in data::formation::OFFICERS.iter() {
        for cid in 0..data::nation::NUM_COUNTRIES as u8 {
            let nation = sim::nation::build(cid);
            let n = orders::officer_unit_types(e, &nation).len();
            if n > best.0 {
                best = (n, e.officer, cid);
            }
        }
    }
    assert_eq!(
        best.0, 6,
        "самый длинный ростер записи офицера — {} у `{}` (нация {})",
        best.0, best.1, best.2
    );
    // `x := 7-enum-2` при enum = 5 даёт 0: до минуса не хватает седьмого типа.
    assert_eq!(ROSTER_COLUMN - (best.0 as i8 - 1) - 2, 0);
}

/// Кирпич N-C96: НЕДОБОР рядовых кнопку строя не трогает вовсе.
///
/// Раньше при недоборе кнопка уходила под чёрную маску «требования не
/// выполнены». В оригинале маски там нет ни при каком составе:
/// `binsufficient` (`showunitcontrol.inc:1670`) живёт у клетки ПОЛОСЫ
/// СОСТАВА и приглушает её подложку `UserBlend 0.25` (`:1671`), а чёрная
/// маска состава закомментирована целиком (`:1690-1692`). Единственная маска
/// самой кнопки строя — по барабанщику (`cTextRequireDrummer`, `:1622-1623`),
/// и она невидима, пока барабанщик есть, — а без него у нас и кнопок нет
/// (барабанщика ищет радиусом [`orders::officer_panel`]).
///
/// Сторож смотрит на ВИДИМОЕ: яркость клетки и число на ней.
#[test]
fn insufficient_formation_button_is_not_masked() {
    let atlas = HudAtlasRes::default();
    let forms = |n: u32| -> Vec<Slot> {
        let panel = stand("officer", "drummer", &["pikeman"], &[n]);
        formation_slots(&panel, Branch::Infantry, &atlas, 0, None)
            .into_iter()
            .filter(|s| matches!(s.action, SlotAction::Form(..)))
            .collect()
    };
    // Трое рядовых: на самую малую маску пехоты (15) не хватает.
    let few = forms(3);
    assert_eq!(few.len(), 3, "кнопок строя три при любом составе");
    for s in &few {
        assert_eq!(
            s.dim, 1.0,
            "чёрной маски недобора у кнопки строя нет (`:1690-1692`)"
        );
        assert_eq!(s.blend, 1.0, "и приглушения тоже: 0.25 — у полосы состава");
        assert!(s.enabled, "кнопка щёлкает вхолостую (`:1616-1619`)");
    }
    // Кирпич N-C140: с набранным составом кнопка выглядит ТАК ЖЕ. Числа на
    // ней нет ни при каком составе — `_gui_CreateText` ветки офицера один и
    // висит на клетке полосы состава (`:1697`), а `CreateControlButton`
    // (`:1605-1607`) текста не кладёт вовсе (`:1198-1202`).
    let many = forms(60);
    for s in few.iter().chain(many.iter()) {
        assert_eq!(s.dim, 1.0);
        assert_eq!(
            slot_count_text(s.count, s.queue.1, s.queue.2, false),
            "",
            "числа у кнопки строя нет: оно на полосе состава (`:1694-1697`)"
        );
    }
}

/// Кирпич N-C105: пара «−/+ строй» рисуется НОРМАЛЬНЫМ цветом.
///
/// Поле `dim` — множитель яркости спрайта ([`HudAtlasRes::image_dimmed`]), и
/// стоявший у пары `dim: 0.0` обнулял RGB: иконка выходила чёрным силуэтом.
/// В оригинале у пары чёрной маски нет вовсе — `CreateControlButton`
/// (`showunitcontrol.inc:1503`, `:1513`) кладёт в клетку картинку иконки,
/// прозрачную кнопку и невидимую рамку (`:1198-1202`), а единственное
/// гашение — `SetGUIElementUserBlend(elmHnd, 0.3)` на родителя (`:1507`,
/// `:1517`), то есть наше поле `blend`.
///
/// Сторож смотрит на ВИДИМОЕ дважды: на множитель яркости у обеих кнопок во
/// всех состояниях счётчика и на сами пиксели — что множитель 0.0 и правда
/// красит иконку в чёрный, а 1.0 оставляет её цветной.
#[test]
fn the_size_pair_is_not_painted_black() {
    let atlas = HudAtlasRes::default();
    // 51 рядовой рядом — состав сцены `client.formation-size-pair`: маски 15
    // и 36 достижимы обе, значит потолок больше нуля и пара показана.
    let panel = stand("officer", "drummer", &["pikeman"], &[51]);
    let max = size_decrease_max(&panel, Branch::Infantry);
    assert!(max > 0, "стенд обязан показывать пару");
    for decrease in 0..=max {
        let pair: Vec<Slot> = formation_slots(
            &panel,
            Branch::Infantry,
            &atlas,
            decrease,
            Some(FormationKind::Line),
        )
        .into_iter()
        .filter(|s| matches!(s.action, SlotAction::FormSize(_)))
        .collect();
        assert_eq!(pair.len(), 2, "пара — ровно две клетки");
        for s in &pair {
            assert_eq!(
                s.dim, 1.0,
                "{:?} при decrease={decrease}: чёрной маски у пары нет",
                s.action
            );
            // И это не «все поля одинаковы»: приглушение исчерпанной кнопки
            // (`:1507`, `:1517`) на месте и живёт в `blend`.
            let live = s.enabled;
            assert_eq!(s.blend, if live { 1.0 } else { 0.3 }, "{:?}", s.action);
        }
        assert!(
            pair.iter().any(|s| !s.enabled) == (decrease == 0 || decrease == max),
            "на краях лестницы одна из пары исчерпана (`:1505`, `:1515`)"
        );
    }

    // Пиксели: `dim` действительно красит спрайт. Без копии игры проверять
    // нечего — тест молча выходит, как соседние живые.
    let Ok(dir) = importer::find_game_dir(None) else {
        return;
    };
    let mut atlas = HudAtlasRes::load(Some(&dir));
    let mut images = bevy::asset::Assets::<bevy::image::Image>::default();
    let icon = "icons.control.decreaseformationsize";
    let luma = |atlas: &mut HudAtlasRes,
                images: &mut bevy::asset::Assets<bevy::image::Image>,
                f: f32|
     -> Option<f32> {
        let h = atlas.image_dimmed(icon, f, images)?;
        let img = images.get(&h)?;
        let px = img.data.as_ref()?;
        let sum: f64 = px
            .chunks_exact(4)
            .map(|p| f64::from(p[0]) + f64::from(p[1]) + f64::from(p[2]))
            .sum();
        Some((sum / (px.len() / 4) as f64 / 3.0) as f32)
    };
    let Some(black) = luma(&mut atlas, &mut images, 0.0) else {
        return;
    };
    let bright = luma(&mut atlas, &mut images, 1.0).expect("иконка пары есть в атласе");
    assert_eq!(black, 0.0, "`dim: 0.0` — это ровно чёрный силуэт");
    assert!(
        bright > 10.0,
        "клетка пары обязана быть цветной, средняя яркость {bright} (эталон 44.4)"
    );
}

/// Кирпич N-C47: у КОННИЦЫ тройка строя перевёрнута и с чужими иконками
/// (`showunitcontrol.inc:1612-1614`): `squad|rank` (слот 0, у нас `Line`) —
/// ряд 2 с `squareformation`, `squad|column` (`Square`) — ряд 1 с
/// `columnformation`, `squad|square` (`Kare`) — ряд 0 с `lineformation`.
/// Действие при этом ПРИВЯЗАНО К КНОПКЕ, а не к ряду (клик идёт по имени,
/// eventunitcontrol.inc:378-381): в ряду 2 у конницы лежит `Line`.
///
/// Сторож смотрит на видимое — ряд и материал иконки — и на действие клетки,
/// чтобы перестановка не утащила за собой слот (кирпич N-C66).
#[test]
fn cavalry_formation_buttons_are_flipped_with_swapped_icons() {
    // Пустой атлас материалов не знает, и `icon` клетки пуст — материал
    // берём у [`form_look`], откуда клетка его и получает.
    let atlas = HudAtlasRes::default();
    let panel = stand("reiter", "reiter", &["reiter"], &[40]);
    tests_control::assert_cavalry_shortcuts(&formation_slots(
        &panel,
        Branch::Cavalry,
        &atlas,
        0,
        None,
    ));
    let rows = |branch: Branch| -> Vec<(u8, FormationKind, &'static str)> {
        let mut v: Vec<_> = formation_slots(&panel, branch, &atlas, 0, None)
            .into_iter()
            .filter_map(|s| match s.action {
                SlotAction::Form(kind, b) => {
                    assert_eq!(b, branch, "род войск едет с действием");
                    let (gy, icon) = form_look(kind, branch);
                    assert_eq!(s.gy, gy, "ряд клетки — из `form_look`");
                    Some((s.gy, kind, icon))
                }
                _ => None,
            })
            .collect();
        v.sort_by_key(|(gy, _, _)| *gy);
        v
    };
    let cav = rows(Branch::Cavalry);
    assert_eq!(
        cav,
        vec![
            (0, FormationKind::Kare, "icons.control.lineformation"),
            (1, FormationKind::Square, "icons.control.columnformation"),
            (2, FormationKind::Line, "icons.control.squareformation"),
        ],
        "конница: `:1612-1614` — rank в ряд 2 с каре, square в ряд 0 с шеренгой"
    );
    // И это не «всегда так»: пехота держит ряд = слот с родными иконками
    // (`:1605-1607`).
    let inf = rows(Branch::Infantry);
    assert_eq!(
        inf,
        vec![
            (0, FormationKind::Line, "icons.control.lineformation"),
            (1, FormationKind::Square, "icons.control.columnformation"),
            (2, FormationKind::Kare, "icons.control.squareformation"),
        ]
    );
    // Столбец у всех тот же шестой (`:1612-1614` — первый аргумент 6).
    for s in formation_slots(&panel, Branch::Cavalry, &atlas, 0, None) {
        if matches!(s.action, SlotAction::Form(..)) {
            assert_eq!(s.gx, FORMATION_COLUMN);
            assert!(s.enabled && s.dim == 1.0, "с барабанщиком кнопка живая");
        }
    }
}

/// Кирпич N-C47: артиллерии положена ОДНА шеренга — в ветке офицера
/// клетки `column`/`square` не создаются (`if (i=0) or (not
/// TObjProp(pobjprop).bartillery)`, `showunitcontrol.inc:1600`), в ветке
/// отряда они невидимы (`bsquadcolumn`/`bsquadsquare` с `not bartillery`,
/// `:1548-1549`).
#[test]
fn artillery_gets_only_the_rank_button() {
    let atlas = HudAtlasRes::default();
    let panel = stand("cannon", "cannon", &["cannon"], &[6]);
    let forms: Vec<(u8, FormationKind)> =
        formation_slots(&panel, Branch::Artillery, &atlas, 0, None)
            .into_iter()
            .filter_map(|s| match s.action {
                SlotAction::Form(kind, _) => Some((s.gy, kind)),
                _ => None,
            })
            .collect();
    assert_eq!(
        forms,
        vec![(0, FormationKind::Line)],
        "у артиллерии одна кнопка — `squad|rank` в ряду 0 (`:1600`, `:1605`)"
    );
    // Без барабанщика — та же одна клетка, но выключенная.
    let lone: Vec<(u8, FormationKind, bool)> = drummerless_slots(Branch::Artillery, &atlas)
        .into_iter()
        .filter_map(|s| match s.action {
            SlotAction::Form(kind, _) => Some((s.gy, kind, s.enabled)),
            _ => None,
        })
        .collect();
    assert_eq!(lone, vec![(0, FormationKind::Line, false)]);
}

/// Кирпич N-C47: офицер БЕЗ барабанщика — тройка есть, но выключена
/// (`SetGUIElementEnabled(btnHnd, False)`, `showunitcontrol.inc:1619`),
/// притушена `UserBlend 0.5` (`:1620`) и накрыта чёрной маской
/// `_btn_controlblackmask0` (`:1622-1623`): `icon · (1 − 0.5)`. Ни числа
/// (полоса состава невидима без барабанщика, `:1634`), ни пары «−/+ строй»
/// (`bShowAvailableSquads` требует `bdrummerexists`, `:1424`).
#[test]
fn drummerless_officer_shows_masked_dead_buttons() {
    let atlas = HudAtlasRes::default();
    let got = drummerless_slots(Branch::Infantry, &atlas);
    assert_eq!(got.len(), 3, "три кнопки строя, пары размера нет");
    let mut rows: Vec<u8> = got.iter().map(|s| s.gy).collect();
    rows.sort_unstable();
    assert_eq!(rows, vec![0, 1, 2]);
    for s in &got {
        assert!(matches!(s.action, SlotAction::Form(_, Branch::Infantry)));
        assert_eq!(s.gx, FORMATION_COLUMN);
        assert!(!s.enabled, "`:1619` — кнопка не щёлкает");
        assert_eq!(
            s.dim, 0.5,
            "`:1620` + чёрная маска `:1622` — половина яркости"
        );
        assert_eq!(s.blend, 1.0, "картинка иконки (родитель кнопки) не гасится");
        assert_eq!(s.count, 0, "числа без барабанщика нет");
    }
    // У конницы перестановка рядов действует и на выключенную тройку —
    // ветка одна (`:1612-1614` идёт ДО гейта `:1616`).
    let cav = drummerless_slots(Branch::Cavalry, &atlas);
    let line = cav
        .iter()
        .find(|s| matches!(s.action, SlotAction::Form(FormationKind::Line, _)))
        .expect("кнопка rank");
    assert_eq!(line.gy, 2);
}

/// Кирпич N-C47: род войск для вида кнопок — по классу офицера, как у
/// оригинала (`showunitcontrol.inc:1596-1600`): конница — usage
/// `fasthorse`/`hardhorse`/`horseshooter` (dmscript.global:315, 329, 331),
/// артиллерия — `bartillery` (`artind >= 0`), остальное — пехота.
#[test]
fn form_branch_follows_usage_and_artillery_flag() {
    let mut class = sim::scenario::m1_classes()[0].clone();
    class.usage = 0;
    class.artind = sim::access::ARTIND_NONE;
    assert_eq!(form_branch(&class), Branch::Infantry);
    for usage in [8, 22, 24] {
        class.usage = usage;
        assert_eq!(form_branch(&class), Branch::Cavalry, "usage {usage}");
    }
    class.usage = 0;
    class.artind = 0;
    assert_eq!(form_branch(&class), Branch::Artillery);
}

#[test]
fn panel_rebuild_keeps_bottom_anchor_in_same_frame() {
    let mut world = bevy::ecs::world::World::new();
    let root = world.spawn(node(0.0, 0.0, PARAMS_W, PANEL_H)).id();
    let mut atlas = HudAtlasRes::default();
    let mut images = Assets::<Image>::default();
    let font = TextFont::default();
    for columns in [1, 6, 2] {
        let model = PanelModel {
            columns,
            ..default()
        };
        rebuild(
            &mut world.commands(),
            root,
            &model,
            &mut atlas,
            &mut images,
            &font,
            &font,
            &font,
            None,
        );
        world.flush();
        let node = world.get::<Node>(root).unwrap();
        assert_eq!(node.top, Val::Auto);
        assert_eq!(node.bottom, Val::Px(PANEL_BOTTOM));
        assert_eq!(
            node.width,
            Val::Px(PARAMS_W + model.control_width() + CONTROL_TAIL)
        );
    }
}
