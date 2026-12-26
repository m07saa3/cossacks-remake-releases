//! Подсказки панели: текст клетки построек, найма и апгрейда (`showunitcontrol.inc:
//! 1225-1366`), рамка прежней панели. Окно и наведение — [`crate::hint`].

use super::*;

// ---- подсказка клетки построек (showunitcontrol.inc:1225-1366) ----------

/// Цвета текста (`dmscript.global:1199-1206`).
pub(super) const HEX_WHITE: &str = "FFFFFF";
pub(super) const HEX_ORANGE: &str = "FFAA00";
pub(super) const HEX_RED: &str = "FF0000";
pub(super) const HEX_GREY: &str = "ACACAC";

/// `gc_gui_breakline` (`dmscript.global:1175`).
pub(super) const CRLF: &str = "\r\n";
/// `gc_gui_breakspace2` / `gc_gui_breakspace3` (`dmscript.global:1189-1190`).
pub(super) const BREAKSPACE2: &str = "%style(spacer1)%\r\n\r\n%style(normal)%";
pub(super) const BREAKSPACE3: &str = "%style(spacer1)%\r\n\r\n\r\n%style(normal)%";
/// Маркеры описания `%def%`/`%pos%`/`%neg%` — все три дают ОДНО И ТО ЖЕ:
/// `#151 + #32`, то есть длинное тире и пробел (`:1294-1299`; в cp1251 `0x97`
/// — «—»). Цветового различия у маркеров нет.
pub(super) const DESC_MARKER: &str = "— ";

/// Экранное время постройки: `round(1.06 · gc_buildtime_progressperhit ·
/// buildtime / gc_frames_to_time / gc_buildtime_modifier)` (`:1276`), где
/// `buildtime = _misc_BuildtimeToTime(arg) = arg · 0.3125` — всё вместе
/// `round(0.3809375 · arg)`.
///
/// Это ЧИСТО ЭКРАННОЕ число: множитель `1.06` живёт только здесь и в
/// советнике (`showaiassistantadvices.inc:115`), к темпу стройки симуляции
/// отношения не имеет (спека §3.2, §7 п. 1). Единица не подписана.
pub(super) fn screen_build_time(buildtime_arg: u32) -> i64 {
    (0.380_937_5_f64 * f64::from(buildtime_arg)).round() as i64
}

/// Строка цен и времени (`:1248-1288`): подпись белая, число оранжевое, а
/// если ресурса не хватает — красное; разделитель — три пробела в цвете
/// ЧИСЛА, после чего цвет возвращается на белый. Нулевые ресурсы не
/// выводятся, порядок — `gc_resource_type_*` (еда, дерево, камень, золото,
/// железо, уголь).
///
/// Условие нехватки в оригинале записано как `value > not gPlayer[pl].res[j]`:
/// `not` здесь — ПОБИТОВАЯ инверсия, потому что запас хранится инвертированным
/// (тот же приём в misc.script:766-796). Читается как «цена больше запаса»,
/// что и написано ниже.
///
/// Возвращает (текст, «хоть одного ресурса не хватает»).
pub(super) fn price_line(
    atlas: &HudAtlasRes,
    cost: &[i64; sim::class::NUM_RESOURCES],
    stock: &[i64; sim::class::NUM_RESOURCES],
    build_time: impl std::fmt::Display,
) -> (String, bool) {
    let (mut out, lack) = resource_line(atlas, cost, stock);
    // Время дописывается ТОЛЬКО к непустой строке цен (`:1274`): у бесплатной
    // постройки времени в подсказке нет вовсе. Время всегда оранжевое.
    if !out.is_empty() {
        let time = atlas.gui_text("unitpanel.hint.time", "Время");
        out.push_str(&format!(
            "%color({HEX_WHITE})%{time}: %color({HEX_ORANGE})%{build_time}   %color({HEX_WHITE})%"
        ));
    }
    (out, lack)
}

/// Перечисление ресурсов ценника — общая часть подсказок ПОСТРОЙКИ (`:1248-
/// 1272`) и АПГРЕЙДА (`:1867-1890`): у апгрейда тот же цикл по
/// `gc_resource_type_*` с теми же цветами, но БЕЗ строки времени.
///
/// Возвращает (текст, `binsufficient`).
pub(super) fn resource_line(
    atlas: &HudAtlasRes,
    cost: &[i64; sim::class::NUM_RESOURCES],
    stock: &[i64; sim::class::NUM_RESOURCES],
) -> (String, bool) {
    const NAMES: [&str; 6] = ["Еда", "Дерево", "Камень", "Золото", "Железо", "Уголь"];
    let mut out = String::new();
    let mut lack = false;
    for (i, &value) in cost.iter().enumerate() {
        if value == 0 {
            continue;
        }
        let short = value > stock[i];
        lack |= short;
        let color = if short { HEX_RED } else { HEX_ORANGE };
        let name = atlas.gui_text(
            &format!("restype.{}", i + 1),
            NAMES.get(i).copied().unwrap_or(""),
        );
        out.push_str(&format!(
            "%color({HEX_WHITE})%{name}: %color({color})%{value}   %color({HEX_WHITE})%"
        ));
    }
    (out, lack)
}

/// Склейка маски `'%unitname%%hotkey%%unitprice%%unitdescription%'`
/// (`:1290-1303`). Пустое описание не даёт ни перевода строки, ни распорки.
pub(super) fn hint_mask(
    name: &str,
    hotkey: Option<&str>,
    price: &str,
    description: &str,
) -> String {
    let mut out = format!("%style(serif17)%%color({HEX_WHITE})%{name}");
    if let Some(k) = hotkey {
        out.push_str(&format!(" ({k})"));
    }
    out.push_str(&format!("{CRLF}{BREAKSPACE2}%style(serif13)%{price}"));
    if !description.is_empty() {
        out.push_str(&format!(
            "{CRLF}{BREAKSPACE3}%style(serif12)%%color({HEX_GREY})%{description}"
        ));
    }
    out
}

/// Маска sid для поиска горячей клавиши (`_country_GetUnitSIDMaskBySID`,
/// country.script:138-148): последние три буквы sid с префиксом `%com%` у
/// общих построек, `%mis%` у миссионных и `%nat%` у всех прочих.
pub(super) fn sid_mask(sid: &str) -> String {
    let tail = if sid.len() > 3 {
        &sid[sid.len() - 3..]
    } else {
        sid
    };
    let prefix = match tail {
        "mil" | "por" | "tow" | "wwa" | "swa" | "sto" | "mar" | "gol" | "iro" | "coa" => "%com%",
        "blg" => "%mis%",
        _ => "%nat%",
    };
    format!("{prefix}{tail}")
}

/// Блок требований (`_misc_PrepareCheckAccessControlRequirementsText`,
/// miscext2.script:51-219): красный заголовок и БЕЛЫЙ список имён.
///
/// Оригинал собирает два списка — невыполненные здания и невыполненные
/// апгрейды — и печатает сначала первый, потом второй, причём второй блок
/// ПРИСВАИВАЕТСЯ (`text :=`, miscext2.script:207), а не дописывается: если не
/// хватает и здания, и апгрейда, игрок видит только «Требуются улучшения».
/// Это ошибка оригинала, и она видна игроку — повторяем (ADR-0011).
pub(super) fn requirements_text(
    w: &sim::World,
    side: u8,
    atlas: &HudAtlasRes,
    reqs: &[sim::access::Requirement],
) -> String {
    missing_requirements_text(w, atlas, reqs.iter().filter(|r| !r.met(w, side)))
}

fn missing_requirements_text<'a>(
    w: &sim::World,
    atlas: &HudAtlasRes,
    reqs: impl Iterator<Item = &'a sim::access::Requirement>,
) -> String {
    let mut buildings: Vec<String> = Vec::new();
    let mut upgrades: Vec<String> = Vec::new();
    for r in reqs {
        if r.is_empty() {
            continue;
        }
        // У нас требование — список альтернатив (одно здание разных наций,
        // access.rs:130-138), у оригинала — один reqid. Имя берём у первой
        // альтернативы: общенациональные ключи `%nat%`/`%com%` дают всем
        // альтернативам одно и то же имя.
        if let Some(name) = r
            .buildings
            .first()
            .and_then(|c| w.building_classes.get(*c as usize))
            .map(|bc| atlas.unit_name(&bc.sid))
            .or_else(|| {
                r.units
                    .first()
                    .and_then(|c| w.classes.get(*c as usize))
                    .map(|cl| atlas.unit_name(&cl.sid))
            })
        {
            buildings.push(name);
        } else if let Some(sid) = r.upgrades.first() {
            upgrades.push(atlas.upgrade_name(sid));
        }
    }
    let mut text = String::new();
    if !buildings.is_empty() {
        text = format!(
            "%color({HEX_RED})%{}%color({HEX_WHITE})%",
            atlas.gui_text("unitpanel.hint.prerequisitbuildings", "Требуются здания")
        );
        for n in &buildings {
            text.push_str(&format!("{CRLF}{n}"));
        }
    }
    if !upgrades.is_empty() {
        // ПРИСВОЕНИЕ, а не дописывание — miscext2.script:207.
        text = format!(
            "%color({HEX_RED})%{}%color({HEX_WHITE})%",
            atlas.gui_text("unitpanel.hint.prerequisitupgrades", "Требуются улучшения")
        );
        for n in &upgrades {
            text.push_str(&format!("{CRLF}{n}"));
        }
    }
    text
}

/// Подсказка клетки постройки целиком (`:1225-1366`): имя с клавишей, строка
/// цен и времени, описание и — если постройка недоступна — блок требований
/// через ДВА перевода строки.
pub(super) fn construct_hint(w: &sim::World, side: u8, class: u16, atlas: &HudAtlasRes) -> String {
    let Some(bc) = w.building_classes.get(class as usize) else {
        return String::new();
    };
    let cost = sim::construction::building_cost(w, side, class);
    let (price, _) = price_line(
        atlas,
        &cost,
        &w.resources(side),
        screen_build_time(bc.buildtime),
    );
    let mut mask = unit_hint(atlas, &bc.sid, &price, Some(bc.farm));
    if !sim::access::construct_access(w, side, class).is_ok() {
        let hint = requirements_text(w, side, atlas, &bc.requirements);
        mask.push_str(&format!("{CRLF}{CRLF}{hint}"));
    }
    mask
}

/// Общая маска фиксированного производства (showunitcontrol.inc:1228–1304).
fn unit_hint(atlas: &HudAtlasRes, sid: &str, price: &str, farm: Option<u32>) -> String {
    let mut description = atlas.unit_description(sid);
    for marker in ["%def%", "%pos%", "%neg%"] {
        description = description.replace(marker, DESC_MARKER);
    }
    if let Some(farm) = farm.filter(|_| description.contains("%farm%")) {
        description = description.replace("%farm%", &farm.to_string());
    }
    let hotkey = atlas.shortcut(&format!("build|{}", sid_mask(sid)));
    hint_mask(&atlas.unit_name(sid), hotkey, price, &description)
}

/// Цена и запас читаются при наведении. Один класс лодки может стоить
/// по-разному у двух верфей одного владельца (showunitcontrol.inc:1246–1268).
fn produce_hint(
    w: &sim::World,
    selection: &SelRes,
    class: u16,
    atlas: &HudAtlasRes,
) -> Option<String> {
    let producer = w.building(build::building_rep(w, &selection.buildings)?)?;
    let unit = w.classes.get(class as usize)?;
    let cost = sim::production::unit_cost_at(w, producer, class);
    let ticks = sim::production::hire_ticks_for(w, producer.owner, class);
    let seconds = f64::from(ticks) / f64::from(sim::TICK_RATE);
    let (price, _) = price_line(atlas, &cost, &w.resources(producer.owner), seconds);
    Some(unit_hint(atlas, &unit.sid, &price, None))
}

/// Подсказка клетки АПГРЕЙДА (`:1860-1906`).
///
/// Маска оригинала короче, чем у постройки: `'%name%%price%'` (`:1892`), где
/// имя идёт кеглем `serif_14` белым (`:1893`), а ценник — через перевод строки
/// и распорку кеглем `serif_13` (`:1894`). Отличий от подсказки постройки
/// ровно три:
///
/// * кегль заголовка 14, а не 17 (`:1893` против `:1291`);
/// * в ценнике НЕТ строки времени — цикл `:1867-1890` перечисляет только шесть
///   ресурсов (длительность апгрейда игроку нигде не показывается);
/// * описания (`%unitdescription%`) у апгрейда нет вовсе: весь текст живёт в
///   имени, и у большинства апгрейдов это шаблон `tooltiptype` с подставленной
///   величиной эффекта ([`HudAtlasRes::upgrade_title`]).
///
/// Блок требований дописывается через ДВА перевода строки при любом вердикте,
/// кроме `ok` (`:1901-1906`) — тем же текстом, что у постройки.
pub(super) fn upgrade_hint(w: &sim::World, side: u8, def: u16, atlas: &HudAtlasRes) -> String {
    let Some(d) = w.upgrade_defs.get(def as usize) else {
        return String::new();
    };
    // `tooltiptype` живёт в параллельной таблице эффектов (ядру он не нужен);
    // мира без неё быть не должно, но подстраховка стоит одну строку.
    let tooltip_type = w
        .upgrade_effects
        .get(def as usize)
        .filter(|e| e.sid == d.sid && e.cid == d.cid)
        .map_or(0, |e| e.tooltip_type);
    // `value := value/100000` у `buildtimeperc` (country.script:4038-4039):
    // −7500000 в подсказке читается как «время постройки −75%».
    let value = if d.itype == sim::nation::upg_type::BUILDTIMEPERC {
        d.value / 100_000
    } else {
        d.value
    };
    let name = atlas.upgrade_title(&d.sid, tooltip_type, value);
    let (price, _) = resource_line(atlas, &d.price, &w.resources(side));
    let mut mask = format!(
        "%style(serif14)%%color({HEX_WHITE})%{name}{CRLF}{BREAKSPACE2}%style(serif13)%{price}"
    );
    if !sim::upgrade::access(w, side, def).is_ok() {
        // У .7 единственное требование — порт страны академии. Ядро уже
        // проверило его по cid, а обычный Requirement::met объединяет порты.
        let hint = if d.itype == sim::nation::upg_type::PRICEPERC && d.sid.ends_with("aca.7") {
            missing_requirements_text(w, atlas, d.requirements.iter())
        } else {
            requirements_text(w, side, atlas, &d.requirements)
        };
        mask.push_str(&format!("{CRLF}{CRLF}{hint}"));
    }
    mask
}

/// Подсказка кнопки ряда управления — `hint + ' (' + hotkey + ')'`
/// (`CreateControlButton`, `showunitcontrol.inc:1194-1197`).
///
/// Сам текст — константа локали (`:144-167`, ключи и таблица —
/// [`ControlButton::hint_key`]). Хвост с клавишей дописывается, ЕСЛИ
/// `GetRegisterGUIShortcut(name)` не пуст и НЕ содержит `nohotkey`: запись
/// файла без клавиши регистрируется под именем `nohotkey<i>`
/// (`registershortcuts.inc:214-215`), то есть шорткат у неё есть, а показывать
/// в подсказке нечего.
///
/// Клавиша берётся из ФАЙЛА игрока ([`HudAtlasRes::shortcut`]), а не из нашей
/// зашитой копии раскладки [`hotkeys::HOTKEYS_CFG`] (кирпич N-C111, тем же
/// путём идут [`form_hint`] и подсказка постройки): `GetRegisterGUIShortcut`
/// отдаёт то, что зарегистрировал разбор `hotkeys.cfg`, — цикл
/// `registershortcuts.inc:194-221` регистрирует ровно строки `Action`
/// разобранного файла, а сам файл читается из папки сохранений игрока и лишь
/// при её отсутствии — из поставочного (`:188-192`). Переназначил игрок
/// клавишу — в скобке обязана стоять новая.
///
/// Пустое `Key` в файле даёт голую подсказку без скобок: у `squad|disband`
/// (`hotkeys.cfg:101-102`) клавиши нет — отсюда голое «Распустить отряд».
///
/// Скобок с клавишей у оригинала НЕТ в двух местах: у пары «−/+ строй»
/// (`OfficerDecrease/IncreaseSize` не значатся в `game/var/hotkeys.cfg`, её
/// текст берёт [`size_hint`]) и у исчерпанной кнопки, которой подсказку
/// стирают совсем (`SetGUIElementHint(btnHnd, '')`, `:1508`, `:1518`,
/// `:1533`).
pub(super) fn control_hint(btn: ControlButton, atlas: &HudAtlasRes) -> String {
    let (misc, key) = btn.hint_key();
    let text = if misc {
        atlas.misc_text(key, "")
    } else {
        atlas.gui_text(key, "")
    };
    if text.is_empty() {
        return String::new();
    }
    match atlas.shortcut(btn.action_name()) {
        Some(hotkey) => format!("{text} ({hotkey})"),
        None => text,
    }
}

/// Подсказка кнопки простоя в панели ратуши: `cTextIdlePeasants` /
/// `cTextIdleMines` (`showunitcontrol.inc:124-125` — таблица `gui`, ключи
/// `control.btn.idlepeasants` и `control.btn.idlemines`) плюс `' ('+hotkey+')'`
/// по имени шортката `select|idlepeasants` / `select|idlemines`
/// (`:1754-1757`, `:1772-1775`). Хвост приписывается, только когда клавиша
/// есть и в ней нет `nohotkey` (`:1755`, `:1773`) — это и делает
/// [`HudAtlasRes::shortcut`].
pub(super) fn idle_hint(kind: IdleKind, atlas: &HudAtlasRes) -> String {
    let (key, action) = match kind {
        IdleKind::Peasants => ("control.btn.idlepeasants", "select|idlepeasants"),
        IdleKind::Mines => ("control.btn.idlemines", "select|idlemines"),
    };
    let text = atlas.gui_text(key, "");
    if text.is_empty() {
        return String::new();
    }
    match atlas.shortcut(action) {
        Some(hotkey) => format!("{text} ({hotkey})"),
        None => text,
    }
}

/// Имя элемента кнопки строя — оно же имя записи `hotkeys.cfg`, по которому
/// `CreateControlButton` спрашивает клавишу: `'squad|rank'`, `'squad|column'`,
/// `'squad|square'` (`showunitcontrol.inc:1605-1607`, те же имена во второй
/// ветке `:1551-1553`). Слоты масок привязаны к этим же именам
/// (`onshortcut.inc:409-433`, [`sim::formation::FormationKind::slot`]), поэтому
/// соответствие «строй → имя» однозначно и не зависит от того, в какой клетке
/// кнопка нарисована.
pub(super) fn form_action_name(kind: FormationKind) -> &'static str {
    match kind {
        FormationKind::Line => "squad|rank",
        FormationKind::Square => "squad|column",
        FormationKind::Kare => "squad|square",
    }
}

/// Подсказка кнопки строя (кирпич N-C106).
///
/// Тройку создаёт тот же `CreateControlButton`, что и ряд управления, и текст
/// приезжает третьим аргументом: `cTextSquadFormLine` (`:1605`),
/// `cTextSquadFormColumn` (`:1606`), `cTextSquadFormSquare` (`:1607`) — строки
/// таблицы `gui` с ключами `control.btn.squadform{line,column,square}`
/// (объявления `:157-159`).
///
/// Хвост с клавишей у неё ЕСТЬ — и это ровно то, чем она отличается от пары
/// «−/+ строй» ([`size_hint`], кирпич N-C97). Механизм один и тот же
/// (`:1195-1197`: дописать, если `GetRegisterGUIShortcut(name)` не пуст и не
/// содержит `nohotkey`), а результат разный, потому что регистрируются ровно
/// строки `Action` файла `game/var/hotkeys.cfg`
/// (`registershortcuts.inc:200-217`): `squad|rank` там есть (`:126`, клавиша
/// `J`), `squad|column` есть (`:130`, `K`), `squad|square` есть (`:134`, `L`),
/// а `OfficerDecreaseSize`/`IncreaseSize` нет вовсе.
///
/// Клавиша берётся из ФАЙЛА игрока ([`HudAtlasRes::shortcut`]), а не из нашей
/// зашитой копии раскладки [`hotkeys::HOTKEYS_CFG`]: `GetRegisterGUIShortcut`
/// отдаёт то, что зарегистрировал разбор `hotkeys.cfg`, — переназначил игрок
/// клавишу, и в скобке обязана стоять новая.
///
/// Стирания подсказки, как у ряда управления, у неё в оригинале нет:
/// единственное `SetGUIElementEnabled(btnHnd, False)` тройки (`:1616-1619`,
/// гейт барабанщика) идёт БЕЗ `SetGUIElementHint(btnHnd, '')` — строка рядом
/// закомментирована (`:1618`, `//SetGUIElementHint(btnHnd, 'ACHTUNG')`), а
/// «нужен барабанщик» показывает отдельная чёрная маска со своей подсказкой
/// `cTextRequireDrummer` (`:1622-1623`) — [`drummerless_hint`], кирпич N-C47.
///
/// КОННИЦА у оригинала подменяет тексты вместе с клетками и иконками
/// (`:1612-1614`, кирпич N-C47): `squad|rank` → `cTextSquadFormSquare`
/// (`control.btn.squadformsquare`, `:159`), `squad|column` →
/// `cTextCavSquadFormWedge` (`control.btn.cavsquadformwedge`, `:161`),
/// `squad|square` → `cTextCavSquadFormLine` (`control.btn.cavsquadformline`,
/// `:160`). Подмена идёт по ИМЕНИ кнопки, а не по клетке (N-R25), поэтому
/// хвост-клавиша остаётся от имени: у конницы под `squareformation` стоит
/// «Построиться в каре (J)» — `J` это `squad|rank`. Артиллерия текстов не
/// меняет (`:1605`). `cTextCavSquadFormColumn` (`:162`) скрипт объявляет, но
/// не использует нигде.
pub(super) fn form_hint(kind: FormationKind, branch: Branch, atlas: &HudAtlasRes) -> String {
    let key = match (branch, kind) {
        (Branch::Cavalry, FormationKind::Line) => "control.btn.squadformsquare",
        (Branch::Cavalry, FormationKind::Square) => "control.btn.cavsquadformwedge",
        (Branch::Cavalry, FormationKind::Kare) => "control.btn.cavsquadformline",
        (_, FormationKind::Line) => "control.btn.squadformline",
        (_, FormationKind::Square) => "control.btn.squadformcolumn",
        (_, FormationKind::Kare) => "control.btn.squadformsquare",
    };
    let text = atlas.gui_text(key, "");
    if text.is_empty() {
        return String::new();
    }
    match atlas.shortcut(form_action_name(kind)) {
        Some(hotkey) => format!("{text} ({hotkey})"),
        None => text,
    }
}

/// Подсказка кнопки строя у офицера БЕЗ барабанщика (кирпич N-C47).
///
/// Это подсказка не самой кнопки, а чёрной маски над ней:
/// `_gui_CreateImageActive('_btn_controlblackmask0', btnHnd, ..., '',
/// cTextRequireDrummer, ...)` (`showunitcontrol.inc:1622`) — активный
/// элемент во всю клетку, видимый при `not (bsquadexists or bdrummerexists)`
/// (`:1623`); мышь берёт он, а не выключенная кнопка под ним. Текст —
/// `control.btn.createsquad.requiredrummer` таблицы `gui` (`:133`), и хвоста
/// с клавишей у него НЕТ: строка идёт в `hint` напрямую, минуя
/// `CreateControlButton` (`:1195-1197`).
pub(super) fn drummerless_hint(atlas: &HudAtlasRes) -> String {
    atlas.gui_text("control.btn.createsquad.requiredrummer", "")
}

/// Подсказка пары «−/+ строй» (кирпич N-C97).
///
/// Пара создаётся тем же `CreateControlButton`, что и ряд управления, и
/// подсказку получает третьим аргументом: `cTextOfficerDecreaseSize` на
/// `showunitcontrol.inc:1503` и `cTextOfficerIncreaseSize` на `:1513`. Сами
/// константы — строки таблицы `gui` (`:154-155`, объявлены как
/// `cTextOfficerDecreasesize`/`Increasesize`; язык скрипта к регистру
/// нечувствителен, это одна и та же переменная): ключи
/// `control.btn.officerdecreasesize` («Сжать построение») и
/// `control.btn.officerincreasesize` («Расширить построение»).
///
/// Клавиши в скобках у пары НЕТ: `CreateControlButton` дописывает хвост
/// только при непустом `GetRegisterGUIShortcut(name)` (`:1195-1197`), а
/// регистрируются ровно строки `Action` из `game/var/hotkeys.cfg`
/// (`registershortcuts.inc:214-217`) — имён `OfficerDecreaseSize` и
/// `OfficerIncreaseSize` среди них нет.
///
/// ИСЧЕРПАННАЯ кнопка подсказку теряет: скрипт стирает её отдельной строкой
/// `SetGUIElementHint(btnHnd, '')` рядом с гашением (`:1508` и `:1518`) —
/// решает это [`hint`] по [`Slot::enabled`], как у ряда управления.
pub(super) fn size_hint(smaller: bool, atlas: &HudAtlasRes) -> String {
    let (key, action) = if smaller {
        ("control.btn.officerdecreasesize", "OfficerDecreaseSize")
    } else {
        ("control.btn.officerincreasesize", "OfficerIncreaseSize")
    };
    let text = atlas.gui_text(key, "");
    if text.is_empty() {
        return String::new();
    }
    // Тот же `GetRegisterGUIShortcut(name)` (`:1195-1197`), что у всего ряда:
    // сегодня записи `OfficerDecreaseSize` в файле нет, и хвоста нет; но
    // спрашивается файл, а не зашитое «клавиши нет» (долг N-C114).
    match atlas.shortcut(action) {
        Some(hotkey) => format!("{text} ({hotkey})"),
        None => text,
    }
}

// ---- окно подсказки (common.inc/onhint.inc) ----------------------------

/// Толщина полосы рамки окна подсказки, если `hud.mat` не прочитан
/// (`tex02.tooltip.left` — 8 px, `.top` — 8 px).
pub(super) const HINT_EDGE: f32 = 8.0;

/// Узел куска рамки окна подсказки (`_gui_CreateWindowByTemplate`,
/// gui.script:2325-2360): боковые полосы тянутся между углами по вертикали,
/// верхняя и нижняя — по горизонтали, углы стоят по своим углам. `w` — ширина
/// боковой полосы, `h` — высота верхней (у углов это же их размер).
pub(super) fn hint_edge_node(part: &str, w: f32, h: f32) -> Node {
    let mut n = Node {
        position_type: PositionType::Absolute,
        ..default()
    };
    match part {
        "left" | "right" => {
            n.width = Val::Px(w);
            n.top = Val::Px(h);
            n.bottom = Val::Px(h);
            if part == "left" {
                n.left = Val::Px(0.0);
            } else {
                n.right = Val::Px(0.0);
            }
        }
        "top" | "bottom" => {
            n.height = Val::Px(h);
            n.left = Val::Px(w);
            n.right = Val::Px(w);
            if part == "top" {
                n.top = Val::Px(0.0);
            } else {
                n.bottom = Val::Px(0.0);
            }
        }
        _ => {
            n.width = Val::Px(w);
            n.height = Val::Px(h);
            if part.ends_with("lt") || part.ends_with("lb") {
                n.left = Val::Px(0.0);
            } else {
                n.right = Val::Px(0.0);
            }
            if part.ends_with("lt") || part.ends_with("rt") {
                n.top = Val::Px(0.0);
            } else {
                n.bottom = Val::Px(0.0);
            }
        }
    }
    n
}

impl GridSlot {
    /// onhint.inc:35–55. По кадрам готовой и занятой верфи у описания
    /// fishboat остаётся ещё 5 px до нижнего отступа окна. Межстрочные
    /// интервалы совпадают, поэтому добавляем высоту только после текста.
    pub(crate) fn hint_extra_height(&self, net: &NetRes) -> f32 {
        let SlotAction::Produce(class) = self.action else {
            return 0.;
        };
        match net.world().and_then(|w| w.classes.get(class as usize)) {
            Some(unit) if unit.sid == "fishboat" => 5.,
            _ => 0.,
        }
    }

    pub(crate) fn hint_cell(&self) -> (i8, u8) {
        (self.gx, self.gy)
    }

    pub(crate) fn hint(
        &self,
        game: &Game,
        net: &NetRes,
        selection: Option<&SelRes>,
        atlas: &HudAtlasRes,
    ) -> Option<String> {
        if let SlotAction::Produce(class) = self.action {
            return produce_hint(net.world()?, selection?, class, atlas);
        }
        cell_hint(
            self.action,
            self.enabled,
            net.world()?,
            game.play_side()?,
            atlas,
        )
    }
}

/// Подсказка КЛЕТКИ сетки по её действию — то, что игрок увидит в окне.
///
/// `None` — «подсказки у клетки нет вовсе» (окно не открывается); пустая
/// строка — «подсказка стёрта», окно тоже не открывается, но по другой
/// причине: у оригинала это `SetGUIElementHint(btnHnd, '')` рядом с гашением.
///
/// Вынесено из системы [`crate::hint::hover`] отдельной функцией, чтобы текст подсказки
/// проверялся тестом как НАБЛЮДАЕМОЕ, а не сверкой исходника строкой.
pub(super) fn cell_hint(
    action: SlotAction,
    enabled: bool,
    w: &sim::World,
    side: u8,
    atlas: &HudAtlasRes,
) -> Option<String> {
    Some(match action {
        SlotAction::Construct(c) | SlotAction::Wall(c) => construct_hint(w, side, c, atlas),
        // Подсказка апгрейда висит на кнопке (`:1938`) и показывается даже
        // когда кнопка выключена нехваткой ресурсов (`:1939-1940`):
        // выключение отнимает событие нажатия, а не строку подсказки —
        // именно в ней игрок и видит красным, чего не хватает.
        SlotAction::Upgrade(def) | SlotAction::UpgradeUnit(def) => {
            upgrade_hint(w, side, def, atlas)
        }
        // Ряд управления: готовая строка локали плюс клавиша в скобках.
        // ПОГАШЕННАЯ кнопка ряда подсказку теряет, но не потому, что
        // погашена: `Enabled` до подсказки не достаёт (`FUN_0057e218`,
        // cossacks.c:241768 — он правит только материал), и скрипт стирает
        // текст ОТДЕЛЬНОЙ строкой `SetGUIElementHint(btnHnd, '')` рядом с
        // гашением — `:1533` у `unit|unloadall`, `:1508` и `:1518` у пары
        // размера строя. Апгрейд в этот список НЕ входит (`:1939-1940`
        // гасит без стирания): в его подсказке красным написано, чего не
        // хватает, — она и есть ответ, почему кнопка мертва.
        SlotAction::Control(btn) if enabled => control_hint(btn, atlas),
        SlotAction::Control(_) => String::new(),
        // Пара «−/+ строй» — тот же `CreateControlButton` и то же правило
        // погашенной кнопки: текст локали у живой (`:1503`, `:1513`),
        // пусто у исчерпанной (`SetGUIElementHint(btnHnd, '')`, `:1508`,
        // `:1518`). Клавиши в скобках у неё нет — см. [`size_hint`].
        SlotAction::FormSize(smaller) if enabled => size_hint(smaller, atlas),
        SlotAction::FormSize(_) => String::new(),
        // Кнопка строя — тот же `CreateControlButton`, но С хвостом-клавишей
        // (`:1605-1607`, имена `squad|rank`/`column`/`square` живут в
        // `hotkeys.cfg:126,130,134`). Стирания подсказки при гашении
        // оригинал ей не делает — см. [`form_hint`]; выключена она ровно в
        // одном случае — офицер без барабанщика (`:1616-1619`), и тогда
        // мышь берёт чёрная маска над ней со своей подсказкой
        // (`:1622-1623`, [`drummerless_hint`]).
        SlotAction::Form(kind, branch) if enabled => form_hint(kind, branch, atlas),
        SlotAction::Form(..) => drummerless_hint(atlas),
        // Клетка полосы состава: подсказка — ИМЯ ЮНИТА этого типа
        // (`txtName` из `_misc_GetUnitNameBySID` уходит в `_gui_CreateButton`
        // параметром hint, `showunitcontrol.inc:1677-1680`). Клавиши в
        // скобках у неё нет: имя элемента `_btn_officersunits<i>` в
        // `hotkeys.cfg` не значится. Гашение недобора (`:1687-1688`) подсказку
        // НЕ стирает — `SetGUIElementHint(btnHnd, '')` рядом с ним нет, в
        // отличие от пары «−/+ строй» (`:1508`, `:1518`).
        SlotAction::FormUnit(_, sid) => atlas.unit_name(sid),
        // Клетка «внутри»: подсказка — ИМЯ ЮНИТА этого типа
        // (`_misc_GetUnitNameBySID(sid, hint)` уходит в `_gui_CreateButton`
        // параметром hint, `showunitcontrol.inc:921-924`). Клавиши в скобках
        // нет: имя элемента `_btn_unitinside<i>` в `hotkeys.cfg` не значится.
        SlotAction::GoOutside(class) => atlas.unit_name(&w.classes.get(class as usize)?.sid),
        // Список типов и клетки отрядов — та же сборка: `hint` из
        // `_misc_GetUnitNameBySID(sid, hint)` уходит в `_gui_CreateButton`
        // (`:996-998` у типов, `:957-960` у отрядов — по sid ПРЕДСТАВИТЕЛЯ).
        // Клавиши в скобках нет: `_btn_unittype<i>` в `hotkeys.cfg` не
        // значится. Кирпич N-C78.
        SlotAction::SelectType(class) => atlas.unit_name(&w.classes.get(class as usize)?.sid),
        SlotAction::SelectBuildingType((_, class)) => {
            atlas.unit_name(&w.building_classes.get(class as usize)?.sid)
        }
        SlotAction::SelectSquad(squad) => {
            let rep = build::squad_rep(w, w.squads.get(squad as usize)?)?;
            atlas.unit_name(&w.classes.get(w.unit(rep)?.class as usize)?.sid)
        }
        // Кнопки простоя ратуши: строка локали `gui` плюс клавиша в скобках
        // — та же сборка, что у ряда управления, только выписанная в скрипте
        // вручную (`showunitcontrol.inc:1753-1757`, `:1771-1775`).
        // ПОГАШЕННАЯ кнопка подсказку СОХРАНЯЕТ: `SetGUIElementHint(btnHnd,
        // '')` рядом с `SetGUIElementEnabled(btnHnd, idlecount>0)` (`:1767`,
        // `:1785`) не стои́т — в отличие от `unit|unloadall` (`:1533`) и пары
        // «−/+ строй» (`:1508`, `:1518`).
        SlotAction::Idle(kind) => idle_hint(kind, atlas),
        _ => return None,
    })
}
