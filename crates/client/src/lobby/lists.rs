//! Чистая часть экрана: списки комбобоксов и подписи строк — нации, уровни
//! ИИ, команды, настройки генератора и дополнительные опции.

use super::*;

/// Нации, доступные игроку, в порядке cid — как `FillComboBoxCountries`
/// (`:87-116`): перебор 0..`gc_MaxCountryCount`, в список попадают только
/// `bPlayable`. Сценарная `mis` и безлокальные `tat`/`lit` отсеиваются сами.
pub fn playable_nations(dlcs: u8) -> Vec<u8> {
    (0..data::nation::NUM_COUNTRIES as u8)
        .filter(|cid| data::nation::availability(*cid, dlcs).playable)
        .collect()
}

/// Подпись нации: `units|<sid>` (`:104`); [`RANDOM_CID`] — «Случайно» (`:96`).
pub fn nation_label(atlas: &HudAtlasRes, cid: u8) -> String {
    if cid == SPECTATOR {
        return "Наблюдатель".into();
    }
    if cid == RANDOM_CID {
        return atlas.gui_text("text.random", "Случайно");
    }
    let sid = data::nation::sid_by_cid(cid).unwrap_or("?");
    atlas
        .loc_units
        .get(sid)
        .cloned()
        .unwrap_or_else(|| sid.to_string())
}

/// Список наций: «Случайно» ПЕРВЫМ пунктом, затем играбельные по возрастанию
/// cid (`:87-116`).
pub fn nation_items(atlas: &HudAtlasRes, dlcs: u8) -> Vec<(i32, String)> {
    let mut out = vec![(i32::from(RANDOM_CID), nation_label(atlas, RANDOM_CID))];
    out.extend(
        playable_nations(dlcs)
            .into_iter()
            .map(|cid| (i32::from(cid), nation_label(atlas, cid))),
    );
    out
}

/// Список уровней ИИ: «Пусто» тегом 0, затем пять уровней тегами 1..5.
/// **`lobby-fixes` п.2** — подписи честные, пятый уровень доступен.
pub fn ai_items(atlas: &HudAtlasRes) -> Vec<(i32, String)> {
    let mut out = vec![(0, atlas.gui_text("difficulty.0", "Пусто"))];
    for (i, (key, fallback)) in AI_LEVELS.iter().enumerate() {
        let text = if key.is_empty() {
            (*fallback).to_string()
        } else {
            atlas.gui_text(key, fallback)
        };
        out.push((i as i32 + 1, text));
    }
    out
}

/// Свободная сторона встроенного хоста (M4-S3), отдельно от уровней ИИ.
pub(super) const LAN_PLAYER: i32 = -1;

pub(super) fn role_tag(slot: &Slot) -> i32 {
    if !slot.exists {
        0
    } else if slot.ai {
        i32::from(slot.ai_difficulty) + 1
    } else {
        LAN_PLAYER
    }
}

/// Список команд: «-» тегом 0, затем 1..4 (`FillComboBoxTeams`, `:117-128`).
pub fn team_items() -> Vec<(i32, String)> {
    let mut out = vec![(0, "-".to_string())];
    out.extend((1..=MAX_TEAM).map(|t| (i32::from(t), t.to_string())));
    out
}

/// Подпись команды: `team > 4` (и 0) — «сам за себя», то есть «-» (`:689-692`).
pub fn team_label(team: u8) -> String {
    if team == 0 || team > TEAM_SELF_THRESHOLD {
        "-".into()
    } else {
        team.to_string()
    }
}

/// Индекс строки «-» для команды слота (`:689-692`).
pub fn team_index(team: u8) -> usize {
    if team > TEAM_SELF_THRESHOLD {
        0
    } else {
        usize::from(team)
    }
}

/// Список сезонов (`FillComboBoxSeasons`, `:173-204`). Зима и пустыня — по DLC,
/// «Случайно» тегом −1 всегда последняя.
pub fn season_items(atlas: &HudAtlasRes, winter: bool, desert: bool) -> Vec<(i32, String)> {
    let mut out = vec![(SEASON_SUMMER, atlas.new_text("randommap.season.0", "Лето"))];
    if winter {
        out.push((SEASON_WINTER, atlas.new_text("randommap.season.1", "Зима")));
    }
    if desert {
        out.push((
            SEASON_DESERT,
            atlas.gui_text("randommap.relieftype.5", "Пустыня"),
        ));
    }
    out.push((SEASON_RANDOM, atlas.gui_text("text.random", "Случайно")));
    out
}

/// Список типов карты (`FillComboBoxTerrainTypes`, `:141-158`): 0..5 из `gui`,
/// 6..8 из `new`, последним «Случайно» тегом 9.
pub fn terrain_items(atlas: &HudAtlasRes) -> Vec<(i32, String)> {
    let fallback = [
        "Суша",
        "Средиземное море",
        "Полуострова",
        "Острова",
        "Континенты",
        "Континент",
        "Побережье",
        "Озера",
        "Реки",
    ];
    let mut out: Vec<(i32, String)> = (0..TERRAIN_TYPES)
        .map(|i| {
            let key = format!("randommap.terraintype.{i}");
            let text = if i >= TERRAIN_TYPES_NEW_FROM {
                atlas.new_text(&key, fallback[i])
            } else {
                atlas.gui_text(&key, fallback[i])
            };
            (i as i32, text)
        })
        .collect();
    out.push((
        TERRAIN_TYPES as i32,
        atlas.gui_text("text.random", "Случайно"),
    ));
    out
}

/// Список рельефов (`FillComboBoxReliefTypes`, `:159-172`): «Пустыня» (ключ 5)
/// в список не входит, её место занимает «Случайно» тегом 5.
pub fn relief_items(atlas: &HudAtlasRes) -> Vec<(i32, String)> {
    let fallback = ["Равнина", "Холмы", "Горы", "Высокогорье", "Плато"];
    let mut out: Vec<(i32, String)> = (0..RELIEF_TYPES)
        .map(|i| {
            (
                i as i32,
                atlas.gui_text(&format!("randommap.relieftype.{i}"), fallback[i]),
            )
        })
        .collect();
    out.push((
        RELIEF_TYPES as i32,
        atlas.gui_text("text.random", "Случайно"),
    ));
    out
}

/// Список стартовых ресурсов (`FillComboBoxResources`, `:205-218`).
pub fn resource_start_items(atlas: &HudAtlasRes) -> Vec<(i32, String)> {
    let fallback = ["Обычные", "Богатые", "Тысячи", "Миллионы"];
    let mut out: Vec<(i32, String)> = (0..RESOURCE_STARTS)
        .map(|i| {
            (
                i as i32,
                atlas.gui_text(&format!("randommap.initialresources.{i}"), fallback[i]),
            )
        })
        .collect();
    out.push((
        RESOURCE_STARTS as i32,
        atlas.gui_text("text.random", "Случайно"),
    ));
    out
}

/// Список плотностей залежей (`FillComboBoxResourceMines`, `:219-232`).
pub fn resource_mines_items(atlas: &HudAtlasRes) -> Vec<(i32, String)> {
    let fallback = ["Мало", "Средне", "Много"];
    let mut out: Vec<(i32, String)> = (0..RESOURCE_MINES)
        .map(|i| {
            (
                i as i32,
                atlas.gui_text(&format!("randommap.minerals.{i}"), fallback[i]),
            )
        })
        .collect();
    out.push((
        RESOURCE_MINES as i32,
        atlas.gui_text("text.random", "Случайно"),
    ));
    out
}

/// Список размеров карты (`FillComboBoxMapSize`, `:233-249`) — теги 3, 0, 1, 2.
pub fn map_size_items(atlas: &HudAtlasRes) -> Vec<(i32, String)> {
    let fallback = ["Маленький", "Нормальный", "Большой 2x", "Огромный 4x"];
    MAP_SIZES
        .iter()
        .enumerate()
        .map(|(i, (tag, key, _))| (*tag, atlas.new_text(key, fallback[i])))
        .collect()
}

/// Размер карты в тайлах по тегу (`donewgame.inc:42-49`, `else` → 320).
pub fn map_size_tiles(tag: i32) -> u32 {
    MAP_SIZES
        .iter()
        .find(|(t, _, _)| *t == tag)
        .map_or(320, |(_, _, tiles)| *tiles)
}

/// Подпись набора стартовой расстановки (`:1071-1097`).
pub fn start_set_label(atlas: &HudAtlasRes, set: u8) -> String {
    let i = usize::from(set).min(START_SETS.len() - 1);
    let key = format!("randommap.settings.startingunits.{}", START_SETS[i]);
    let fallback = [
        "По умолчанию",
        "Армия",
        "Большая армия",
        "Огромная армия",
        "Множество крестьян",
        "Разные нации",
        "Башни",
        "Пушки",
        "Пушки и гаубицы",
        "Казармы 18 века",
        "Казармы 17 века",
        "Деревня",
        "Блокгаузы",
        "Союз",
    ][i];
    if i >= START_SETS_NEW_FROM {
        atlas.new_text(&key, fallback)
    } else {
        atlas.gui_text(&key, fallback)
    }
}

/// Подпись мирного времени (`gui|randommap.settings.peacetime.<минуты>`,
/// код 0 — `.default`).
pub fn peacetime_label(atlas: &HudAtlasRes, code: u8) -> String {
    if code == 0 {
        return atlas.gui_text("randommap.settings.peacetime.default", "Без времени мира");
    }
    let minutes = sim::peacetime::minutes(code);
    atlas.gui_text(
        &format!("randommap.settings.peacetime.{minutes}"),
        &format!("{minutes} мин"),
    )
}

/// Подпись лимита населения (`:1210-1233`): шаблон `%value% юнитов`, тег 0 —
/// «Без ограничения».
pub fn limit_label(atlas: &HudAtlasRes, tag: u8) -> String {
    if tag == 0 {
        return atlas.gui_text("randommap.settings.limit.default", "Без ограничения");
    }
    let value = POPULATION_LIMITS[usize::from(tag - 1).min(POPULATION_LIMITS.len() - 1)];
    atlas
        .gui_text("randommap.settings.limit.custom", "%value% юнитов")
        .replace("%value%", &value.to_string())
}

/// Значения выбранной доп. опции: (тег, подпись), порядок = порядок оригинала
/// (`:1070-1273`).
pub fn add_value_items(atlas: &HudAtlasRes, option: usize, _online: bool) -> Vec<(i32, String)> {
    let simple =
        |keys: &[&str], base: &str, new_from: usize, fallback: &[&str]| -> Vec<(i32, String)> {
            keys.iter()
                .enumerate()
                .map(|(i, s)| {
                    let key = format!("{base}.{s}");
                    let fb = fallback.get(i).copied().unwrap_or(*s);
                    let text = if i >= new_from {
                        atlas.new_text(&key, fb)
                    } else {
                        atlas.gui_text(&key, fb)
                    };
                    (i as i32, text)
                })
                .collect()
        };
    match option {
        0 => (0..START_SETS.len())
            .map(|i| (i as i32, start_set_label(atlas, i as u8)))
            .collect(),
        1 => simple(
            &VAL_BALLOON,
            "randommap.settings.balloon",
            usize::MAX,
            &["По умолчанию", "Без монгольфьеров", "Монгольфьеры"],
        ),
        2 => simple(
            &VAL_CANNONS,
            "randommap.settings.cannons",
            usize::MAX,
            &["По умолчанию", "Без пушек, башен и стен", "Дорогие пушки"],
        ),
        3 => PEACETIME_ORDER
            .iter()
            .map(|c| (i32::from(*c), peacetime_label(atlas, *c)))
            .collect(),
        4 => simple(
            &VAL_CENTURY,
            "randommap.settings.century18",
            usize::MAX,
            &["По умолчанию", "Никогда", "Сразу"],
        ),
        5 => simple(
            &VAL_CAPTURE,
            "randommap.settings.capture",
            usize::MAX,
            &[
                "По умолчанию",
                "Без захвата крестьян",
                "Без захвата крестьян и центров",
                "Только пушки",
            ],
        ),
        6 => simple(
            &VAL_MARKETDIP,
            "randommap.settings.marketdip",
            VAL_MARKETDIP_NEW_FROM,
            &[
                "По умолчанию",
                "Без дип. центра",
                "Без рынка",
                "Не доступны",
                "Дорогие наемники",
            ],
        ),
        7 => simple(
            &VAL_TEAMS,
            "randommap.settings.teams",
            usize::MAX,
            &["По умолчанию", "Рядом"],
        ),
        8 => (0..=POPULATION_LIMITS.len())
            .map(|i| (i as i32, limit_label(atlas, i as u8)))
            .collect(),
        9 => {
            let fallback = ["Обычная", "Быстрая", "Очень быстрая"];
            VAL_GAMESPEED
                .iter()
                .enumerate()
                .map(|(i, (tag, suffix))| {
                    (
                        *tag,
                        atlas.tools_text(&format!("CFG.VALUE.GAMESPEED.{suffix}"), fallback[i]),
                    )
                })
                .collect()
        }
        _ => simple(
            &VAL_ADVISER,
            "randommap.settings.adviserassistant",
            usize::MAX,
            &["По умолчанию", "Без помощника"],
        ),
    }
}

/// Текущий тег выбранной доп. опции.
pub fn add_value_tag(add: &Additional, option: usize) -> i32 {
    match option {
        0 => i32::from(add.starting_units),
        1 => i32::from(add.balloon),
        2 => i32::from(add.cannons),
        3 => i32::from(add.peacetime),
        4 => i32::from(add.century18),
        5 => i32::from(add.capture),
        6 => i32::from(add.marketdip),
        7 => i32::from(add.teams),
        8 => i32::from(add.limit),
        9 => add.gamespeed,
        _ => i32::from(add.adviser),
    }
}

/// Записать тег в поле доп. опции (`eventcustomgame.inc:74-89`).
pub fn set_add_value(add: &mut Additional, option: usize, tag: i32) {
    let v = tag.clamp(0, 255) as u8;
    match option {
        0 => add.starting_units = v,
        1 => add.balloon = v,
        2 => add.cannons = v,
        3 => add.peacetime = v,
        4 => add.century18 = v,
        5 => add.capture = v,
        6 => add.marketdip = v,
        7 => add.teams = v,
        8 => add.limit = v,
        9 => add.gamespeed = tag,
        _ => add.adviser = v,
    }
}

/// Заголовок строки селектора. У «Лимита населения» оригинал несёт ХВОСТОВОЙ
/// ПРОБЕЛ в самой строке локали (`gui.txt:877-878`), из-за чего строка читается
/// «Лимит населения : 8000 юнитов»; наш разбор `.txt` строки триммит, поэтому
/// пробел возвращается здесь.
pub fn add_option_title(atlas: &HudAtlasRes, option: usize) -> String {
    let (table, key, fallback) = ADD_OPTIONS[option.min(ADD_OPTIONS.len() - 1)];
    let text = atlas.table_text(table, key, fallback);
    if option == 8 {
        format!("{text} ")
    } else {
        text
    }
}

/// Строка селектора: «‹Название›: ‹значение›» (`:982`) с обрезкой по ширине
/// (`:988-1002`).
pub fn add_option_row(
    atlas: &HudAtlasRes,
    add: &Additional,
    option: usize,
    online: bool,
) -> String {
    let tag = add_value_tag(add, option);
    let value = add_value_items(atlas, option, online)
        .into_iter()
        .find(|(t, _)| *t == tag)
        .map(|(_, s)| s)
        .unwrap_or_default();
    format!("{}: {}", add_option_title(atlas, option), value)
}

/// Обрезка длинной строки селектора (`:988-1002`): пока текст шире `width`,
/// снимаем символ с конца, затем дописываем «...».
pub fn truncate_to_width(text: &str, width: f32, measure: impl Fn(&str) -> f32) -> String {
    if measure(text) <= width {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        let s: String = chars.iter().collect();
        if measure(&s) <= width {
            return format!("{s}...");
        }
        chars.pop();
    }
    "...".into()
}
