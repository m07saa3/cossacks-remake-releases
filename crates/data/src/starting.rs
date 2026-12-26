//! Наборы стартовой расстановки — `data/game/var/startingsettings.cfg`.
//!
//! Спека — `docs/spec/start-layout.md` §3.6-3.9. Файл описывает 14 наборов
//! (плюс шаблон `startid = -1`, который не выбирается никогда): ASCII-маску
//! расстановки с легендой ролей, список стран группы и прибавку к стартовым
//! ресурсам. Разбирает его `tools/spec-extractor` (`--starting`), потребляет
//! ядро (`sim::start`).
//!
//! Схема, как и у юнитов, «сырая»: поля повторяют ключи cfg. Смысловая
//! конверсия (страна → cid, роль → член нации) — забота ядра.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Ресурсов в прибавке набора: food, wood, stone, gold, iron, coal.
/// Слот 0 скриптов (`gc_resource_type_none`) в cfg не встречается, поэтому
/// здесь их шесть, в том же порядке, что у цен (`SetObjBasePrice`).
pub const NUM_RES: usize = 6;

/// `gDataVersion` живой игры (`data/scripts/lib/serial.script:27`). По нему
/// идёт отбор записи из окна `dataversionmin/dataversionmax`
/// (dogenerate.inc:250-253); в реплее вместо него `gRecordGeneratorVersion`.
pub const DATA_VERSION: i64 = 92;

/// Запись легенды: `key/role/countrysid/basename` (dogenerate.inc:293-317).
/// Пустой `countrysid` означает «нация игрока» (dogenerate.inc:351-354).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartLegend {
    pub key: String,
    /// `gc_ai_unit_*`; 0 = «роли нет, смотри basename».
    pub role: i64,
    pub countrysid: String,
    pub basename: String,
}

/// Группа стран внутри набора: своя маска, своя легенда и (мёртвая в
/// оригинале, живая у нас — `coverage/improvements.ron`
/// `start-resources-single-grant`) своя прибавка ресурсов.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartGroup {
    /// `allowedcountries[]` — sid'ы стран, которым достаётся эта маска.
    pub allowed: Vec<String>,
    /// `addresources` группы; ключа нет — нули.
    pub add_resources: [i64; NUM_RES],
    pub legends: Vec<StartLegend>,
    /// Строки маски сверху вниз; `.` и ` ` — пусто.
    pub mask: Vec<String>,
}

/// Одна запись файла — набор `startid` в своём окне версий данных.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartSetting {
    pub startid: i64,
    /// Окно версий: `0/0` — «применяется всегда» (dogenerate.inc:253).
    pub dataversionmin: i64,
    pub dataversionmax: i64,
    pub add_resources: [i64; NUM_RES],
    pub countries: Vec<StartGroup>,
}

impl StartSetting {
    /// Подходит ли запись версии данных `curver` (dogenerate.inc:253):
    /// нулевое окно применяется всегда.
    pub fn matches_version(&self, curver: i64) -> bool {
        (self.dataversionmin == 0 && self.dataversionmax == 0)
            || (curver >= self.dataversionmin && curver <= self.dataversionmax)
    }

    /// Группа для нации `csid` — ПЕРВАЯ, в чьём `allowedcountries` она есть.
    ///
    /// Оригинал прерывает только внутренний цикл по списку стран
    /// (`break(ALLOWEDCOUNTRIES)`, dogenerate.inc:385), а внешний по группам
    /// идёт дальше, поэтому страна в двух группах получила бы обе маски.
    /// В поставочных данных пересечений нет — проверяется тестом
    /// `each_country_appears_in_at_most_one_group`.
    pub fn group_for(&self, csid: &str) -> Option<&StartGroup> {
        self.countries
            .iter()
            .find(|g| g.allowed.iter().any(|c| c.eq_ignore_ascii_case(csid)))
    }

    /// Все подходящие группы — ровно то, что сделал бы оригинал.
    pub fn groups_for<'a>(&'a self, csid: &'a str) -> impl Iterator<Item = &'a StartGroup> + 'a {
        self.countries
            .iter()
            .filter(move |g| g.allowed.iter().any(|c| c.eq_ignore_ascii_case(csid)))
    }
}

/// Все записи файла в порядке объявления.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StartingDb {
    pub settings: Vec<StartSetting>,
}

impl StartingDb {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        super::load_ron(path)
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        super::save_ron(self, path)
    }

    /// Записи, которые оригинал применил бы при этой опции лобби и версии
    /// данных (dogenerate.inc:249-253). Цикл там БЕЗ `break`, поэтому
    /// формально применяются все совпавшие; в поставке совпадает ровно одна.
    pub fn matching(&self, startid: i64, curver: i64) -> impl Iterator<Item = &StartSetting> {
        self.settings
            .iter()
            .filter(move |s| s.startid == startid && s.matches_version(curver))
    }

    /// Первая подходящая запись; `None` — набора нет (в том числе `startid 0`
    /// «по умолчанию», у которого нет ни масок, ни ресурсов).
    pub fn select(&self, startid: i64, curver: i64) -> Option<&StartSetting> {
        self.matching(startid, curver).next()
    }
}

// ---- стартовые точки карты ------------------------------------------------

/// Разобранная маска местности: белые пиксели = стартовые точки
/// (`docs/spec/start-layout.md` §3.2, generatemap.inc:311-436).
///
/// **Это производное от АССЕТА**, а не от скриптов: сами `.tga` — файлы GSC,
/// поэтому база живёт в кэше ассетов `asset-cache/startpoints.ron`
/// (решение владельца 2026-08-08; в git не идёт, как и весь `asset-cache`).
/// Тип лежит здесь, рядом с наборами, чтобы потребителям (хост,
/// headless-runner) хватало одной зависимости.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaskPoints {
    /// Папка `data/gen/<root>` (`terrainmasks.dlc5` при версии генератора ≥ 91).
    pub root: String,
    /// Тип местности = имя подпапки (`nowater2`, `lakes`, …).
    pub terrain: String,
    pub file: String,
    /// Префикс `<N>pl` из имени файла.
    pub players: u8,
    pub width: u32,
    pub height: u32,
    /// Пиксельные координаты точек в порядке скана (строки сверху вниз).
    pub points: Vec<[u32; 2]>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StartPointsDb {
    pub masks: Vec<MaskPoints>,
}

impl StartPointsDb {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        super::load_ron(path)
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        super::save_ron(self, path)
    }

    /// Маски ОДНОГО корня и типа местности с ровно `players` в префиксе имени.
    ///
    /// Корень обязателен: база хранит оба каталога сразу, а игра работает
    /// ровно с одним (см. [`mask_root`]). Смешивать нельзя — каталоги
    /// расходятся составом (`mediterranean/4pl`: 98 файлов в DLC5 против 97
    /// в базовом), и выбор «случайного файла» из объединения дал бы маску,
    /// которую оригинал в этой партии выбрать не мог.
    pub fn masks_for(&self, root: &str, terrain: &str, players: u8) -> Vec<&MaskPoints> {
        self.masks
            .iter()
            .filter(|m| m.root == root && m.terrain == terrain && m.players == players)
            .collect()
    }

    /// Выбор файла внутри ОДНОГО каталога масок, как в оригинале
    /// (generatemap.inc:179-191): первый непустой список `<N>pl*.tga` при
    /// `N = plcount .. 11`, из него — элемент `index` (в игре
    /// `floor(RandomExt*count)`). `None` — масок нет вовсе.
    pub fn pick_in(
        &self,
        root: &str,
        terrain: &str,
        plcount: u8,
        index: usize,
    ) -> Option<&MaskPoints> {
        for n in plcount..12 {
            let list = self.masks_for(root, terrain, n);
            if !list.is_empty() {
                return Some(list[index % list.len()]);
            }
        }
        None
    }

    /// То же для ТЕКУЩЕЙ версии генератора (`gRecordGeneratorVersion >= 91`),
    /// то есть из каталога DLC5. Старым записям нужен [`pick_in`] с
    /// [`mask_root`] их версии.
    pub fn pick(&self, terrain: &str, plcount: u8, index: usize) -> Option<&MaskPoints> {
        self.pick_in(MASK_ROOT_DLC5, terrain, plcount, index)
    }
}

/// Каталог масок DLC5 — рабочий при `gRecordGeneratorVersion >= 91`
/// (dogenerate.inc:1554, секция `TerrainTypesDLC5` в `generator.cfg`).
pub const MASK_ROOT_DLC5: &str = "terrainmasks.dlc5";

/// Базовый каталог — для записей версии < 91 (dogenerate.inc:1549, секция
/// `TerrainTypes`).
pub const MASK_ROOT_LEGACY: &str = "terrainmasks";

/// Каталог масок по версии генератора. Слияния двух каталогов в оригинале
/// НЕТ: `if (gRecordGeneratorVersion<91) then TerrainTypes else
/// TerrainTypesDLC5` (dogenerate.inc:1547-1558) — выбирается ровно одна
/// секция `generator.cfg`, и путь берётся из неё.
pub fn mask_root(generator_version: i64) -> &'static str {
    if generator_version < 91 {
        MASK_ROOT_LEGACY
    } else {
        MASK_ROOT_DLC5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mask(root: &str, terrain: &str, players: u8, file: &str) -> MaskPoints {
        MaskPoints {
            root: root.into(),
            terrain: terrain.into(),
            file: file.into(),
            players,
            width: 320,
            height: 320,
            points: vec![[10, 10]; players as usize],
        }
    }

    /// Выбор маски не смешивает каталоги: при версии генератора ≥ 91 в
    /// выборку попадает только DLC5, при < 91 — только базовый.
    #[test]
    fn pick_never_mixes_mask_roots() {
        let db = StartPointsDb {
            masks: vec![
                mask(MASK_ROOT_LEGACY, "nowater2", 4, "4pl_legacy_a.tga"),
                mask(MASK_ROOT_LEGACY, "nowater2", 4, "4pl_legacy_b.tga"),
                mask(MASK_ROOT_DLC5, "nowater2", 4, "4pl_dlc5_a.tga"),
            ],
        };
        for index in 0..16 {
            let m = db.pick("nowater2", 4, index).expect("маска есть");
            assert_eq!(
                m.root, MASK_ROOT_DLC5,
                "pick взял чужой каталог: {}",
                m.file
            );
            assert_eq!(m.file, "4pl_dlc5_a.tga");
        }
        let old = db
            .pick_in(mask_root(90), "nowater2", 4, 1)
            .expect("старый каталог");
        assert_eq!(old.root, MASK_ROOT_LEGACY);
        assert_eq!(old.file, "4pl_legacy_b.tga");
        assert_eq!(mask_root(91), MASK_ROOT_DLC5);
        assert_eq!(mask_root(92), MASK_ROOT_DLC5);
    }

    /// Списка на `plcount` нет — берётся ближайший больший, но всё ещё
    /// внутри своего каталога (generatemap.inc:179-187).
    #[test]
    fn pick_falls_through_to_bigger_lists_within_the_root() {
        let db = StartPointsDb {
            masks: vec![
                mask(MASK_ROOT_LEGACY, "nowater2", 3, "3pl_legacy.tga"),
                mask(MASK_ROOT_DLC5, "nowater2", 6, "6pl_dlc5.tga"),
            ],
        };
        let m = db.pick("nowater2", 2, 0).expect("маска есть");
        assert_eq!(
            m.file, "6pl_dlc5.tga",
            "тройка из чужого каталога не годится"
        );
        assert!(db.pick("lakes", 2, 0).is_none(), "типа местности нет");
    }
}
