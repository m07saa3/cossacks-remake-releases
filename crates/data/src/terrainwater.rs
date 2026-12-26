//! Водная часть масок местности — синий канал `data/gen/terrainmasks*/<тип>/
//! <N>pl_*.tga`.
//!
//! Из синего канала генератор оригинала выводит ВСЁ, что касается воды:
//! высоту вершины `h = cWaterHeight·(fb·(1+fr·3.5))` (generatemap.inc:567-574),
//! тег коллизии 87 при `b > 0 и h < -0.25` (texturemap.inc:82-87), гладь
//! водных полей при `b > 0` (generatemap.inc:666) и пометку «занято» в
//! `gPatternMask` при `h < -0.1` (dogenerate.inc:1576-1579). Спека —
//! `docs/spec/mapgen-resources.md` §3.2-3.6.
//!
//! **Почему отдельный файл, а не поле в `startpoints.ron`.** Масок в поставке
//! 1856 штук по 320×320 пикселей: сырой канал — 190 МБ, в RON он был бы
//! неразбираемым. Здесь — bincode со сжатыми zstd плоскостями, по одной на
//! маску; распаковывается ровно та, которую выбрала партия.
//!
//! Сами `.tga` — ассет GSC: в git не идут, кладёт разобранный кэш
//! `spec-extractor --startpoints` (решение владельца 2026-08-08).
//!
//! Красного канала здесь НЕТ намеренно: в масках поставки он практически
//! пуст, и формула высоты вырождается в `h = -1.1·b/255`. Замер экстрактора
//! по ВСЕМ 3187 маскам обоих каталогов — **8 пикселей** с ненулевым красным
//! на 326 млн (это шум сглаживания у белых точек; разведка §3.2
//! `mapgen-resources.md` по выборке 34 файлов насчитала ровно ноль).
//! Если однажды попадётся маска, у которой рельеф в R настоящий, экстрактор
//! скажет об этом вслух (`red_pixels`), а не промолчит.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Одна маска: ключ (каталог/тип/файл) и сжатый синий канал.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaterMask {
    /// Папка `data/gen/<root>` — `terrainmasks.dlc5` либо `terrainmasks`.
    pub root: String,
    /// Тип местности = имя подпапки (`nowater2`, `lakes`, …).
    pub terrain: String,
    pub file: String,
    pub width: u32,
    pub height: u32,
    /// Сколько пикселей маски имеют `B > 0` — дешёвая сводка для отчётов и
    /// тестов (доля воды по типам карты, `mapgen-resources.md` §3.4).
    pub wet_pixels: u32,
    /// Сколько пикселей имеют ненулевой красный канал ПОСЛЕ зануления белых.
    /// В поставке ноль у всех; ненулевое значение означает, что маска несёт
    /// рельеф и наша формула высот его теряет.
    pub red_pixels: u32,
    /// Синий канал по строкам сверху вниз, `width*height` байт, сжатый zstd.
    /// У белых пикселей (стартовых точек) он занулён — так же, как это
    /// делает оригинал сразу после скана (generatemap.inc:438-441).
    pub blue_zstd: Vec<u8>,
}

impl WaterMask {
    /// Сжать сырой канал.
    pub fn pack(
        root: &str,
        terrain: &str,
        file: &str,
        width: u32,
        height: u32,
        blue: &[u8],
        red_pixels: u32,
    ) -> Result<Self> {
        Ok(WaterMask {
            root: root.to_string(),
            terrain: terrain.to_string(),
            file: file.to_string(),
            width,
            height,
            wet_pixels: blue.iter().filter(|b| **b > 0).count() as u32,
            red_pixels,
            blue_zstd: zstd::stream::encode_all(blue, 9).context("сжатие маски")?,
        })
    }

    /// Распакованный синий канал, `width*height` байт.
    pub fn blue(&self) -> Result<Vec<u8>> {
        let raw = zstd::stream::decode_all(&self.blue_zstd[..])
            .with_context(|| format!("распаковка маски {}", self.file))?;
        anyhow::ensure!(
            raw.len() == (self.width as usize) * (self.height as usize),
            "маска {}: {} байт вместо {}×{}",
            self.file,
            raw.len(),
            self.width,
            self.height
        );
        Ok(raw)
    }
}

/// Кэш всех разобранных масок (`asset-cache/terrainwater.bin`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TerrainWaterDb {
    pub masks: Vec<WaterMask>,
}

/// Умолчание пути кэша — общее для экстрактора, хоста и стенда.
pub const CACHE_PATH: &str = "asset-cache/terrainwater.bin";

/// Тот же кэш, найденный независимо от рабочего каталога
/// ([`crate::cache_dir`]).
pub fn cache_path() -> std::path::PathBuf {
    crate::cache_path("terrainwater.bin")
}

/// «Тип карты» → папка масок, секция `TerrainTypesDLC5` файла
/// `data/game/var/generator.cfg:29-66` (живая игра — `gDataVersion = 92 >= 91`,
/// dogenerate.inc:1554). Индекс = тег комбобокса (showcustomgame.inc:141-158).
///
/// Тип карты меняет в алгоритме РОВНО ОДНО — папку, из которой берётся файл
/// маски; ни одна ветка кода не смотрит на `terraintype` после
/// dogenerate.inc:1560 (`docs/spec/mapgen-resources.md` §3.4).
pub const TERRAIN_TYPES: [&str; 9] = [
    "nowater2",
    "mediterranean",
    "peninsulas",
    "islands",
    "continents",
    "continent",
    "coastal",
    "lakes",
    "rivers",
];

/// Тег «Случайно» в комбобоксе типа карты — `gc_MaxTerrainTypeCount = 9`
/// (dmscript.global:236); разворачивается в `floor(RandomExt*9)`
/// (dogenerate.inc:1550-1557).
pub const TERRAIN_TYPE_RANDOM: u8 = 9;

/// Папка масок по тегу; значение вне таблицы (включая «Случайно», которое
/// вызывающий обязан разыграть раньше) даёт «Сушу».
pub fn terrain_folder(tag: u8) -> &'static str {
    TERRAIN_TYPES
        .get(usize::from(tag))
        .copied()
        .unwrap_or(TERRAIN_TYPES[0])
}

impl TerrainWaterDb {
    pub fn load(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).with_context(|| format!("чтение {}", path.display()))?;
        let (db, _len): (TerrainWaterDb, usize) =
            bincode::serde::decode_from_slice(&bytes, bincode::config::standard())
                .with_context(|| format!("разбор {}", path.display()))?;
        Ok(db)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        let bytes = bincode::serde::encode_to_vec(self, bincode::config::standard())
            .context("кодирование кэша масок")?;
        std::fs::write(path, bytes).with_context(|| format!("запись {}", path.display()))
    }

    /// Маска по ключу «каталог / тип местности / имя файла» — ровно тем,
    /// который вернул выбор [`crate::starting::StartPointsDb::pick`].
    pub fn find(&self, root: &str, terrain: &str, file: &str) -> Option<&WaterMask> {
        self.masks
            .iter()
            .find(|m| m.root == root && m.terrain == terrain && m.file == file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Упаковка и распаковка — обратимы, сводки считаются по сырым байтам.
    #[test]
    fn pack_roundtrip() {
        let blue: Vec<u8> = (0..64u32)
            .map(|i| if i % 4 == 0 { 255 } else { 0 })
            .collect();
        let m = WaterMask::pack("terrainmasks.dlc5", "lakes", "4pl_a.tga", 8, 8, &blue, 0)
            .expect("упаковка");
        assert_eq!(m.wet_pixels, 16);
        assert_eq!(m.blue().expect("распаковка"), blue);
        assert!(
            m.blue_zstd.len() < blue.len(),
            "однородная маска обязана сжиматься"
        );

        let db = TerrainWaterDb { masks: vec![m] };
        assert!(db.find("terrainmasks.dlc5", "lakes", "4pl_a.tga").is_some());
        assert!(db.find("terrainmasks", "lakes", "4pl_a.tga").is_none());
    }
}
