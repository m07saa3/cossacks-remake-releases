//! Каталог звуков оригинала: таблицы «событие → семейство файлов»
//! (`docs/spec/sounds.md` §3.5, §4; `docs/spec/music.md` §3.1, §5.1).
//!
//! Это ДАННЫЕ, а не поведение: индексы `gc_snd_ind_*`
//! (`dmscript.global:1250-1343`), состав живой библиотеки
//! (`sound.script:109-231`), привязка оружия к звуку (`weapon.script:400-425`),
//! имена интерфейсных сэмплов и список музыкальных треков
//! (`ambient.snd:1-101`). Всё, что в проигрывании (`crate::sound`,
//! `crate::music`) выглядит строкой-именем, обязано приходить отсюда, иначе
//! числа расползаются по коду и сверять их нечем.
//!
//! Планка сверки — `data`: тест [`tests::every_library_file_exists`] открывает
//! ЖИВУЮ папку игрока и проверяет, что каждое имя из таблиц действительно
//! лежит в `data/sounds/**`. Копии игры нет — тест молча пропускается (в CI
//! ассетов GSC не бывает).

/// Класс громкости скриптовой библиотеки (`sound.script:98-102`).
///
/// В оригинале это ЧИСЛО `loudness`, из которого движок берёт радиус
/// затухания `SetSndSoundRadiuses(0, loudness*1.25)` (`gui.script:2990-2991`)
/// и отсечение заявки `40 + lheight + loudness*1.25` (`gui.script:3116`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loud {
    /// 20 (`cLoudSmall`).
    Small,
    /// 40 (`cLoudMedium`).
    Medium,
    /// 60 (`cLoudLarge`).
    Large,
    /// 80 (`cLoudHuge`).
    Huge,
    /// 8000 (`cLoudFull`) — практически без затухания (2D-звуки интерфейса).
    Full,
}

impl Loud {
    /// Само число `loudness` (`sound.script:98-102`).
    pub fn loudness(self) -> f32 {
        match self {
            Loud::Small => 20.0,
            Loud::Medium => 40.0,
            Loud::Large => 60.0,
            Loud::Huge => 80.0,
            Loud::Full => 8000.0,
        }
    }

    /// Радиус слышимости, тайлы: `loudness*1.25` (`gui.script:2990-2991`).
    pub fn radius(self) -> f32 {
        self.loudness() * 1.25
    }
}

/// В какой библиотеке движка лежит семейство (`sounds.slc:1-14`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bank {
    /// `data/sounds/units` — мировые звуки, группа `svgSFX`.
    Units,
    /// `data/sounds/interface` — 2D-звуки, группы `svgInterface`/`svgSFX`.
    Interface,
    /// `data/sounds/ambient` — музыка и эмбиент-петли.
    Ambient,
}

impl Bank {
    /// Подпапка `data/sounds/<...>`.
    pub fn dir(self) -> &'static str {
        match self {
            Bank::Units => "units",
            Bank::Interface => "interface",
            Bank::Ambient => "ambient",
        }
    }
}

/// Как именуются файлы семейства.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Files {
    /// `<prefix>1.ogg` … `<prefix>N.ogg`.
    Numbered(&'static str, u8),
    /// Один файл `<name>.ogg` (в библиотеке он может стоять в нескольких
    /// слотах — `deathship` ×3, `sound.script:135-136`).
    Single(&'static str),
    /// Явный список (сборные семейства вроде `cannonballhitship`).
    List(&'static [&'static str]),
}

impl Files {
    /// Имена файлов БЕЗ расширения, по порядку слотов.
    pub fn names(self) -> Vec<String> {
        match self {
            Files::Numbered(p, n) => (1..=n).map(|i| format!("{p}{i}")).collect(),
            Files::Single(n) => vec![n.to_string()],
            Files::List(l) => l.iter().map(|s| s.to_string()).collect(),
        }
    }
}

/// Запись живой библиотеки `gSoundLibrary` (`sound.script:109-231`).
#[derive(Clone, Copy, Debug)]
pub struct Lib {
    /// `gc_snd_ind_*` (`dmscript.global:1250-1343`).
    pub index: u8,
    /// Имя константы без префикса — ключ таблиц этого модуля.
    pub name: &'static str,
    pub bank: Bank,
    pub files: Files,
    /// Слотов в библиотеке (может отличаться от числа файлов: `deathship` ×3
    /// одного файла, `shotmulticannon` — два одинаковых набора).
    pub slots: u8,
    pub loud: Loud,
    /// Делает ли игра хоть одну заявку на этот звук. `false` — мёртвый код
    /// (`sounds.md` §7.3): библиотека заполнена, но не зовётся никем.
    pub live: bool,
}

impl Lib {
    /// Радиус слышимости семейства, тайлы.
    pub fn radius(&self) -> f32 {
        self.loud.radius()
    }
}

use Bank::{Interface, Units};
use Files::{List, Numbered, Single};
use Loud::{Full, Huge, Large, Medium, Small};

/// Живая часть регистрации библиотеки (`sound.script:109-231`), плюс мёртвые
/// записи с пометкой `live: false` — они нужны, чтобы «нет заявок» было видно
/// в таблице, а не забывалось (`sounds.md` §7.3).
pub const LIBRARY: [Lib; 48] = [
    // --- бой: удар и выстрел ---
    lib(44, "musket", Units, Numbered("musket", 15), 15, Large, true),
    lib(45, "sabre", Units, Numbered("sabre", 11), 11, Medium, true),
    lib(
        46,
        "pike",
        Units,
        Numbered("bayonetbloodhit", 7),
        7,
        Medium,
        true,
    ),
    lib(
        47,
        "bayonete",
        Units,
        Numbered("bayonetbloodhit", 7),
        7,
        Medium,
        false,
    ),
    lib(
        48,
        "cavsword",
        Units,
        Numbered("sabre", 11),
        11,
        Medium,
        false,
    ),
    lib(49, "arrow", Units, Numbered("arrow", 7), 7, Large, true),
    lib(
        50,
        "firearrow",
        Units,
        Numbered("firearrow", 8),
        8,
        Large,
        true,
    ),
    lib(
        51,
        "arrowimpact",
        Units,
        Numbered("arrowimpact", 8),
        8,
        Large,
        true,
    ),
    // --- смерть ---
    lib(
        52,
        "deathart",
        Units,
        Numbered("deathart", 2),
        2,
        Medium,
        true,
    ),
    lib(
        53,
        "deathbld",
        Units,
        Numbered("deathbuilding", 2),
        2,
        Medium,
        true,
    ),
    lib(
        54,
        "deathinf",
        Units,
        Numbered("deathinf", 6),
        6,
        Medium,
        true,
    ),
    lib(
        55,
        "deathcav",
        Units,
        Numbered("deathcav", 6),
        6,
        Medium,
        true,
    ),
    lib(83, "deathship", Units, Single("deathship"), 3, Medium, true),
    // --- взрывы и выстрелы орудий ---
    lib(56, "burn", Units, Numbered("burn", 7), 7, Large, false),
    lib(
        57,
        "explcannon",
        Units,
        Numbered("cannonexpl", 3),
        3,
        Large,
        true,
    ),
    lib(
        58,
        "explhowitzer",
        Units,
        Numbered("cannonexpl", 3),
        3,
        Large,
        true,
    ),
    lib(
        59,
        "shotcannon",
        Units,
        Numbered("shotcannon", 4),
        4,
        Large,
        true,
    ),
    lib(
        60,
        "shotcannoncannister",
        Units,
        Numbered("shotcannoncannister", 4),
        4,
        Large,
        true,
    ),
    lib(
        61,
        "shothowitzer",
        Units,
        Numbered("shothowitzer", 4),
        4,
        Large,
        true,
    ),
    lib(
        62,
        "shotmulticannon",
        Units,
        Numbered("shotmulticannon", 4),
        8,
        Large,
        true,
    ),
    lib(
        63,
        "shotmortar",
        Units,
        Numbered("shotmortar", 4),
        4,
        Large,
        true,
    ),
    lib(
        64,
        "shotship",
        Units,
        Numbered("shotship", 4),
        4,
        Large,
        true,
    ),
    lib(
        80,
        "cannonballhitbuilding",
        Units,
        Numbered("cannonballhitbuilding", 2),
        2,
        Large,
        true,
    ),
    lib(
        81,
        "cannonballhitship",
        Units,
        List(&[
            "cannonballhitship",
            "cannonballhitbuilding2",
            "cannonexpl1",
            "cannonexpl2",
            "cannonexpl3",
        ]),
        5,
        Large,
        true,
    ),
    lib(
        82,
        "mortarballhitground",
        Units,
        Single("mortarballhitground"),
        4,
        Large,
        false,
    ),
    lib(
        75,
        "watersplash",
        Units,
        Numbered("watersplash", 6),
        6,
        Small,
        true,
    ),
    // --- шаги (отдельный путь, §3.3) ---
    lib(65, "walkpea", Units, Numbered("walkpea", 5), 5, Small, true),
    lib(
        66,
        "walkpeastone",
        Units,
        Numbered("walkpeastone", 9),
        9,
        Small,
        true,
    ),
    lib(
        67,
        "walkinfcloth",
        Units,
        Numbered("walkinfcloth", 8),
        8,
        Small,
        true,
    ),
    lib(
        68,
        "walkinfmetal",
        Units,
        Numbered("walkinfmetal", 8),
        8,
        Small,
        true,
    ),
    lib(
        69,
        "walkcavfast",
        Units,
        Numbered("walkcavfast", 12),
        12,
        Small,
        true,
    ),
    lib(
        70,
        "walkcavslow",
        Units,
        Numbered("walkcavslow", 11),
        11,
        Small,
        true,
    ),
    lib(
        71,
        "walkartmortar",
        Units,
        Numbered("walkartmortar", 10),
        10,
        Small,
        true,
    ),
    lib(
        72,
        "walkartwheels",
        Units,
        Numbered("walkartwheels", 9),
        9,
        Small,
        true,
    ),
    lib(
        73,
        "walkboat",
        Units,
        Numbered("walkboat", 12),
        12,
        Small,
        false,
    ),
    lib(
        74,
        "walkship",
        Units,
        Numbered("walkship", 14),
        14,
        Small,
        false,
    ),
    // --- работа ---
    lib(
        76,
        "workstone",
        Units,
        Numbered("workstone", 7),
        7,
        Small,
        true,
    ),
    lib(
        77,
        "workwood",
        Units,
        Numbered("workwood", 9),
        9,
        Small,
        true,
    ),
    lib(
        78,
        "workconstruct",
        Units,
        Numbered("workconstruct", 12),
        12,
        Small,
        true,
    ),
    // --- 2D-звуки интерфейса (эмиттер = слушатель, §3.5) ---
    lib(
        26,
        "selectpeasant",
        Interface,
        Numbered("selectpeasant", 6),
        6,
        Full,
        true,
    ),
    lib(
        27,
        "selectship",
        Interface,
        Single("selectship"),
        1,
        Full,
        true,
    ),
    lib(28, "drummer", Interface, Single("drummer"), 1, Huge, true),
    lib(29, "bagpiper", Interface, Single("bagpiper"), 1, Huge, true),
    lib(
        87,
        "officer",
        Interface,
        Numbered("officer", 2),
        2,
        Huge,
        true,
    ),
    lib(
        30,
        "construct",
        Interface,
        Single("construct"),
        1,
        Full,
        true,
    ),
    lib(31, "cancel", Interface, Single("cancel"), 1, Full, true),
    lib(32, "btnclick", Interface, Single("btnclick"), 1, Full, true),
    lib(88, "alarm", Interface, Single("alarm"), 1, Full, true),
];

/// Конструктор записи (в константном контексте структурные литералы шумят).
const fn lib(
    index: u8,
    name: &'static str,
    bank: Bank,
    files: Files,
    slots: u8,
    loud: Loud,
    live: bool,
) -> Lib {
    Lib {
        index,
        name,
        bank,
        files,
        slots,
        loud,
        live,
    }
}

/// Запись библиотеки по имени.
pub fn library(name: &str) -> Option<&'static Lib> {
    LIBRARY.iter().find(|l| l.name == name)
}

/// Радиус слышимости семейства по имени, тайлы. Неизвестное имя — 0 (звук
/// слышен только вплотную; молча промолчать лучше, чем паниковать в аудио).
pub fn radius_of(name: &str) -> f32 {
    library(name).map_or(0.0, Lib::radius)
}

/// Привязка «оружие (SID) → семейство звука» (`weapon.script:400-425`).
///
/// Значение `None` — оружие молчит, и молчит по ДВУМ разным причинам:
/// `PUNOEXP` привязан к `gc_snd_ind_none` явно (`weapon.script:417`), а
/// `SMALL2` (`mortarballhitground`) молчит потому, что его привязка
/// ЗАКОММЕНТИРОВАНА (`weapon.script:419`) — в таблице он оставлен нарочно,
/// чтобы «звука нет» было видно и никто не завёл его заново.
///
/// Оружия, которого в таблице нет вовсе, звука тоже не имеет: `SHOTBLOCKHOUSE`
/// не встречается ни в одной строке привязок — блокгауз стреляет молча.
pub const WEAPON_SOUNDS: [(&str, Option<&str>); 25] = [
    ("SHOTMUSKET", Some("musket")),
    ("PPOINTT", Some("shotcannon")),
    ("PPOINTTTOW", Some("shotcannon")),
    ("PPOINTTFRAME", Some("shotcannon")),
    ("PPOINTTKOR", Some("shotship")),
    ("PPOINTTFRAME5", Some("shotship")),
    ("PSMPOINTTPUS", Some("shotcannoncannister")),
    ("DIMMORT1", Some("shothowitzer")),
    ("DIMMORT2NEW", Some("shotmortar")),
    ("DIMMORT2KOR", Some("shotmortar")),
    ("PSMPOINTT", Some("shotmulticannon")),
    ("STRELA", Some("arrow")),
    ("OSTRELA", Some("firearrow")),
    ("STRELDEZPRO", Some("arrowimpact")),
    ("PUEXP", Some("explcannon")),
    ("PUEXPHOWITZER", Some("explhowitzer")),
    ("PUEXPBLD", Some("cannonballhitbuilding")),
    ("PUEXPHOWITZERBLD", Some("cannonballhitbuilding")),
    ("POINTSTONE4", Some("cannonballhitbuilding")),
    ("PUEXPONSHIP", Some("cannonballhitship")),
    ("PUEXPKORVSKOR", Some("cannonballhitship")),
    ("VODABUL", Some("watersplash")),
    ("VODABUL2", Some("watersplash")),
    ("PUNOEXP", None),
    ("SMALL2", None),
];

/// Семейство звука оружия по его SID. Внешний `None` — привязки нет вовсе
/// (молчит), внутренний `None` — привязка есть и она «тишина».
pub fn weapon_sound(sid: &str) -> Option<Option<&'static str>> {
    WEAPON_SOUNDS
        .iter()
        .find(|(s, _)| *s == sid)
        .map(|(_, snd)| *snd)
}

/// Кто умер — тем и звучит (`u/ontagstates.inc:576-577, 601-611`,
/// `building.inc/ontagstates.inc:84-85`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeathKind {
    Infantry,
    Cavalry,
    Artillery,
    Ship,
    Building,
}

/// Семейство предсмертного звука.
pub fn death_sound(kind: DeathKind) -> &'static str {
    match kind {
        DeathKind::Infantry => "deathinf",
        DeathKind::Cavalry => "deathcav",
        DeathKind::Artillery => "deathart",
        DeathKind::Ship => "deathship",
        DeathKind::Building => "deathbld",
    }
}

/// Здания, у которых есть свой сэмпл `bld*` (`interface.snd:21-101`,
/// `dmscript.global:1251-1275`). `bldblg` объявлен константой (25), но файла в
/// игре НЕТ — блокгауз выделяется молча (`sounds.md` §6).
pub const BUILDING_SOUNDS: [&str; 24] = [
    "bldmil",
    "bldsto",
    "bldmar",
    "bldpor",
    "bldswa",
    "bldsga",
    "bldwwa",
    "bldwga",
    "bldtow",
    "bldgol",
    "bldiro",
    "bldcoa",
    "bldcen",
    "bldhou",
    "bldbla",
    "bldbar",
    "bldba2",
    "bldaca",
    "bldsta",
    "bldart",
    "blddip",
    "bldtem",
    "bldcentur",
    "bldtemtur",
];

/// Апгрейды, у которых есть свой сэмпл (`interface.snd:165-208`). У остальных
/// зданий (храм, дипцентр, склад, рынок) звука завершения апгрейда нет
/// (`sounds.md` §6).
pub const UPGRADE_SOUNDS: [&str; 11] = [
    "upgcen", "upgaca", "upgbar", "upgba2", "upgsta", "upgbla", "upgtow", "upgart", "upgmil",
    "upgpor", "upgmine",
];

/// Имя звука завершения апгрейда: `upg<последние 3 буквы SID>`, но у ЛЮБОЙ
/// шахты — жёстко `upgmine` (`player.script:1677-1685`). `None` — файла нет,
/// апгрейд завершается молча.
pub fn upgrade_sound_name(building_sid: &str, mine: bool) -> Option<&'static str> {
    let want = if mine {
        "upgmine".to_string()
    } else {
        let tail = &building_sid[building_sid.len().saturating_sub(3)..];
        format!("upg{tail}")
    };
    UPGRADE_SOUNDS.iter().copied().find(|n| *n == want)
}

/// SID барабанщиков — `TObjProp.bdrummer` (`unit.script:1114`, плюс
/// `misflagman` из миссионерской ветки: `:2067-2070`).
pub const DRUMMER_SIDS: [&str; 6] = [
    "drummer",
    "drummerrus",
    "drummertur",
    "bagpiper",
    "drummer18",
    "misflagman",
];

/// SID офицеров — `TObjProp.bofficer` (`unit.script:1062, 1100`).
///
/// `misgeneral` (`:2077`) офицером НЕ считается: присвоение `bofficer` у него
/// закомментировано (`:2088`), то есть строй он не озвучивает.
pub const OFFICER_SIDS: [&str; 5] = [
    "officer",
    "officerrus",
    "officertur",
    "officersco",
    "officer18",
];

/// Звуки протяжки строя (`onmousedown.inc:625-631`, флаги считаются в
/// `onselection.inc:100-133`). Играются ВСЕ подошедшие сразу: у английского
/// отряда с волынщиком и офицером звучат `bagpiper` и `officer` вместе.
///
/// Вход — пары «SID юнита выделения, состоит ли он в ОТРЯДЕ»: правила ниже
/// различают отряд и одиночек.
///
/// Три правила оригинала, которые надо повторить как есть (`music.md` §4.2):
/// - `bagpiper` вместо `drummer` — только у юнита с SID `bagpiper` (он есть
///   лишь у Шотландии XVII в. и Англии XVIII в., поэтому проверку нации можно
///   не дублировать: другого носителя этого SID в игре нет);
/// - у ОТРЯДА флаг офицера взводится по наличию БАРАБАНЩИКА, а не офицера
///   (`onselection.inc:100-117`, `_squad_GetDrummer`) — это баг оригинала, но
///   игрок его слышит;
/// - у ОДИНОЧНОГО юнита такого правила нет: он даёт `officer` только через
///   собственный `bofficer` (`onselection.inc:132-133`, `control.script:757`),
///   поэтому одинокий барабанщик звучит барабаном и молчит офицером.
pub fn formation_sounds<'a>(units: impl IntoIterator<Item = (&'a str, bool)>) -> Vec<&'static str> {
    let (mut drummer, mut bagpiper, mut officer) = (false, false, false);
    for (sid, in_squad) in units {
        let is_drummer = DRUMMER_SIDS.contains(&sid);
        if sid == "bagpiper" {
            bagpiper = true;
        } else if is_drummer {
            drummer = true;
        }
        if OFFICER_SIDS.contains(&sid) || (is_drummer && in_squad) {
            officer = true;
        }
    }
    let mut out = Vec::new();
    if drummer {
        out.push("drummer");
    }
    if bagpiper {
        out.push("bagpiper");
    }
    if officer {
        out.push("officer");
    }
    out
}

/// Музыкальные треки: 21 национальный + `bat1` (`ambient.snd:1-101`,
/// `music.md` §3.1). Имя трека = SID нации (`country.script:7-41`).
pub const MUSIC_TRACKS: [&str; 21] = [
    "alg", "aus", "eng", "fra", "pol", "pru", "rus", "spa", "swe", "tur", "ukr", "ven", "den",
    "net", "bav", "sax", "sco", "hun", "por", "swi", "pie",
];

/// Трек главного меню и боя (`doambientsound.inc:146-148`).
pub const BATTLE_TRACK: &str = "bat1";

/// Трек нации по её SID. `None` — трека нет: `mis` (12), `tat` (22), `lit`
/// (23) не проходят `_country_IsCountryAvailable`, `spe` служебная
/// (`music.md` §3.1, §7).
pub fn music_track(nation_sid: &str) -> Option<&'static str> {
    MUSIC_TRACKS.iter().copied().find(|t| *t == nation_sid)
}

/// Трек нации по её `cid` (индекс в `data::nation::COUNTRY_SIDS`).
pub fn music_track_by_cid(cid: u8) -> Option<&'static str> {
    music_track(data::nation::COUNTRY_SIDS.get(cid as usize)?)
}

/// Длительность Ogg Vorbis в секундах по последней granule position и частоте
/// дискретизации из заголовка идентификации (`music.md` §3.1: так меряла
/// разведка). `None` — это не Ogg или файл оборван.
///
/// Нужна не ради статистики: 2D-звук интерфейса в оригинале существует в
/// ОДНОМ экземпляре на пару (вариант, эмиттер) (`sound.script:503-516`), то
/// есть повторный клик по кнопке, пока сэмпл играет, звука не даёт. Чтобы
/// повторить это правило, нужно знать, когда сэмпл кончится.
pub fn ogg_duration(bytes: &[u8]) -> Option<f32> {
    // Частота — поле `audio_sample_rate` заголовка идентификации Vorbis: он
    // лежит в первом пакете первой страницы, сигнатура `\x01vorbis`.
    let head = bytes.windows(7).position(|w| w == b"\x01vorbis")?;
    let rate_at = head + 12;
    let rate = u32::from_le_bytes(bytes.get(rate_at..rate_at + 4)?.try_into().ok()?);
    if rate == 0 {
        return None;
    }
    // Granule последней страницы — число сэмплов от начала потока.
    let mut granule: u64 = 0;
    let mut i = 0usize;
    while let Some(pos) = bytes
        .get(i..)
        .and_then(|b| b.windows(4).position(|w| w == b"OggS").map(|p| i + p))
    {
        if let Some(g) = bytes.get(pos + 6..pos + 14) {
            granule = u64::from_le_bytes(g.try_into().ok()?);
        }
        i = pos + 4;
    }
    Some(granule as f32 / rate as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Папка звуков живой копии игры; `None` — копии нет (CI), тест
    /// пропускается.
    fn sounds_dir() -> Option<std::path::PathBuf> {
        let dir = importer::find_game_dir(None).ok()?;
        let snd = dir.join("data").join("sounds");
        snd.is_dir().then_some(snd)
    }

    /// Индексы библиотеки — ровно `gc_snd_ind_*` (`dmscript.global:1250-1343`),
    /// без дублей имён и индексов.
    #[test]
    fn library_indices_are_unique_and_known() {
        for l in LIBRARY {
            assert!(l.index >= 26 && l.index <= 88, "{}: {}", l.name, l.index);
            assert_eq!(
                LIBRARY.iter().filter(|o| o.name == l.name).count(),
                1,
                "имя {} дублируется",
                l.name
            );
            assert_eq!(
                LIBRARY.iter().filter(|o| o.index == l.index).count(),
                1,
                "индекс {} дублируется",
                l.index
            );
        }
        // Точечная сверка с dmscript.global.
        assert_eq!(library("musket").unwrap().index, 44);
        assert_eq!(library("deathcav").unwrap().index, 55);
        assert_eq!(library("btnclick").unwrap().index, 32);
        assert_eq!(library("alarm").unwrap().index, 88);
        assert_eq!(library("deathship").unwrap().index, 83);
    }

    /// Радиусы = `loudness*1.25` (`sounds.md` §4): Small 25, Medium 50,
    /// Large 75, Huge 100.
    #[test]
    fn loudness_classes_give_spec_radii() {
        assert_eq!(Loud::Small.radius(), 25.0);
        assert_eq!(Loud::Medium.radius(), 50.0);
        assert_eq!(Loud::Large.radius(), 75.0);
        assert_eq!(Loud::Huge.radius(), 100.0);
        assert_eq!(radius_of("musket"), 75.0);
        assert_eq!(radius_of("sabre"), 50.0);
        assert_eq!(radius_of("workwood"), 25.0);
        assert_eq!(radius_of("нет такого"), 0.0);
    }

    /// §3.5: привязка оружия к звуку. `PUNOEXP` — тишина по привязке,
    /// блокгауз (`SHOTBLOCKHOUSE`) — вообще без привязки.
    #[test]
    fn weapon_sound_table_matches_weapon_script() {
        assert_eq!(weapon_sound("SHOTMUSKET"), Some(Some("musket")));
        assert_eq!(weapon_sound("PPOINTTKOR"), Some(Some("shotship")));
        assert_eq!(weapon_sound("PSMPOINTT"), Some(Some("shotmulticannon")));
        assert_eq!(weapon_sound("DIMMORT2KOR"), Some(Some("shotmortar")));
        assert_eq!(weapon_sound("OSTRELA"), Some(Some("firearrow")));
        assert_eq!(weapon_sound("PUNOEXP"), Some(None), "привязка = тишина");
        assert_eq!(weapon_sound("SMALL2"), Some(None), "закомментирована");
        assert_eq!(weapon_sound("SHOTBLOCKHOUSE"), None, "блокгауз молчит");
        // Каждое имя из таблицы обязано быть библиотекой.
        for (sid, snd) in WEAPON_SOUNDS {
            if let Some(name) = snd {
                assert!(library(name).is_some(), "{sid} → неизвестное {name}");
            }
        }
    }

    /// §3.5: смерть по классу. Конница отличается от пехоты (`deathcav`).
    #[test]
    fn death_sounds_by_kind() {
        assert_eq!(death_sound(DeathKind::Infantry), "deathinf");
        assert_eq!(death_sound(DeathKind::Cavalry), "deathcav");
        assert_eq!(death_sound(DeathKind::Artillery), "deathart");
        assert_eq!(death_sound(DeathKind::Ship), "deathship");
        assert_eq!(death_sound(DeathKind::Building), "deathbld");
    }

    /// §5.1: `upg<последние 3>`, у шахты — всегда `upgmine`; у зданий без
    /// файла — тишина.
    #[test]
    fn upgrade_sound_names() {
        assert_eq!(upgrade_sound_name("eurcen", false), Some("upgcen"));
        assert_eq!(upgrade_sound_name("eurbar", false), Some("upgbar"));
        assert_eq!(upgrade_sound_name("eurgol", true), Some("upgmine"));
        assert_eq!(upgrade_sound_name("euriro", true), Some("upgmine"));
        assert_eq!(upgrade_sound_name("eurtem", false), None, "храм молчит");
        assert_eq!(upgrade_sound_name("eurdip", false), None, "дипцентр молчит");
    }

    /// §4.2: барабан против волынки, офицерский флаг «по барабанщику» — и
    /// только у ОТРЯДА.
    #[test]
    fn formation_sounds_follow_selection() {
        let squad = |sids: &[&'static str]| {
            formation_sounds(sids.iter().map(|s| (*s, true)).collect::<Vec<_>>())
        };
        let alone = |sids: &[&'static str]| {
            formation_sounds(sids.iter().map(|s| (*s, false)).collect::<Vec<_>>())
        };
        assert_eq!(squad(&["pikeman", "archer"]), Vec::<&str>::new());
        assert_eq!(
            squad(&["pikeman", "drummerrus"]),
            vec!["drummer", "officer"],
            "у ОТРЯДА с барабанщиком офицерский флаг взводится сам (баг оригинала)"
        );
        assert_eq!(
            alone(&["drummerrus"]),
            vec!["drummer"],
            "одиночный барабанщик офицера НЕ даёт (onselection.inc:132-133)"
        );
        assert_eq!(
            squad(&["archersco", "bagpiper"]),
            vec!["bagpiper", "officer"],
            "волынщик вместо барабана"
        );
        assert_eq!(alone(&["bagpiper"]), vec!["bagpiper"]);
        assert_eq!(alone(&["officer18", "pikeman18"]), vec!["officer"]);
        assert_eq!(
            squad(&["officer", "drummer", "bagpiper"]),
            vec!["drummer", "bagpiper", "officer"],
            "звучат все трое разом"
        );
        // Миссионерская ветка: флагоносец — барабанщик (`unit.script:2070`),
        // генерал офицером НЕ считается (`:2088` закомментирована).
        assert_eq!(alone(&["misflagman"]), vec!["drummer"]);
        assert_eq!(squad(&["misflagman"]), vec!["drummer", "officer"]);
        assert_eq!(alone(&["misgeneral"]), Vec::<&str>::new());
        assert_eq!(squad(&["misgeneral"]), Vec::<&str>::new());
        // Каждое имя обязано быть в библиотеке.
        for name in squad(&["officer", "drummer", "bagpiper"]) {
            assert!(library(name).is_some(), "{name} вне каталога");
        }
    }

    /// `music.md` §3.1, §7: 21 национальный трек; у `mis`/`tat`/`lit` трека
    /// нет — это `None`, а не паника.
    #[test]
    fn music_tracks_cover_playable_nations_only() {
        assert_eq!(MUSIC_TRACKS.len(), 21);
        for sid in data::nation::COUNTRY_SIDS {
            let expect = !matches!(sid, "mis" | "tat" | "lit");
            assert_eq!(
                music_track(sid).is_some(),
                expect,
                "нация {sid}: трек ожидался {expect}"
            );
        }
        assert_eq!(music_track_by_cid(0), Some("aus"));
        assert_eq!(music_track_by_cid(12), None, "mis — только редактор");
        assert_eq!(music_track_by_cid(200), None, "нет такой нации");
        assert!(!MUSIC_TRACKS.contains(&BATTLE_TRACK), "bat1 — отдельно");
    }

    /// Планка data: КАЖДОЕ имя из таблиц лежит в живой папке игры. Ловит и
    /// опечатку в префиксе, и выдуманное семейство (например «залповые»
    /// `musketgroup*`, которых в игре нет вовсе, §7.2).
    #[test]
    fn every_library_file_exists() {
        let Some(root) = sounds_dir() else {
            eprintln!("копии игры нет — проверка файлов пропущена");
            return;
        };
        for l in LIBRARY {
            let dir = root.join(l.bank.dir());
            for name in l.files.names() {
                let path = dir.join(format!("{name}.ogg"));
                assert!(path.is_file(), "нет файла {}", path.display());
            }
        }
        for name in BUILDING_SOUNDS.iter().chain(UPGRADE_SOUNDS.iter()) {
            let path = root.join("interface").join(format!("{name}.ogg"));
            assert!(path.is_file(), "нет файла {}", path.display());
        }
        for name in MUSIC_TRACKS.iter().chain([BATTLE_TRACK].iter()) {
            let path = root.join("ambient").join(format!("{name}.ogg"));
            assert!(path.is_file(), "нет трека {}", path.display());
        }
        // Якорь §7.2: залповых сэмплов в игре НЕТ — если файл вдруг найдётся,
        // значит разведка ошиблась и каталог надо пересматривать.
        assert!(
            !root.join("units").join("musketgroupsmall1.ogg").is_file(),
            "нашёлся залповый сэмпл — §7.2 пора перепроверить"
        );
    }

    /// Имена из каталога обязаны быть объявлены в `.snd` игры — иначе движок
    /// их не найдёт, даже если файл лежит рядом.
    #[test]
    fn every_name_is_declared_in_snd() {
        let Some(root) = sounds_dir() else {
            return;
        };
        for (bank, file) in [
            (Bank::Units, "units.snd"),
            (Bank::Interface, "interface.snd"),
        ] {
            let dir = root.join(bank.dir());
            let entries = importer::snd::load_snd(&dir.join(file)).expect("библиотека читается");
            assert!(!entries.is_empty(), "{file} пуст");
            for l in LIBRARY.iter().filter(|l| l.bank == bank) {
                for name in l.files.names() {
                    assert!(
                        entries.iter().any(|e| e.name == name),
                        "{name} не объявлен в {file}"
                    );
                }
            }
        }
    }

    /// Длительности из `music.md` §4.5, снятые по granule position: наш
    /// счётчик обязан давать те же числа (допуск 0.01 с).
    #[test]
    fn ogg_duration_matches_spec_numbers() {
        let Some(root) = sounds_dir() else {
            return;
        };
        for (name, want) in [("btnclick", 0.27), ("alarm", 2.01), ("selectship", 1.90)] {
            let bytes = std::fs::read(root.join("interface").join(format!("{name}.ogg")))
                .expect("файл интерфейса читается");
            let got = ogg_duration(&bytes).expect("это Ogg");
            assert!(
                (got - want).abs() < 0.01,
                "{name}: {got:.2} с против {want:.2} с из спеки"
            );
        }
        let bat = std::fs::read(root.join("ambient").join("bat1.ogg")).expect("bat1 читается");
        let got = ogg_duration(&bat).expect("это Ogg");
        assert!((got - 221.25).abs() < 0.05, "bat1: {got:.2} с");
        assert_eq!(ogg_duration(b"not an ogg at all"), None);
    }
}
