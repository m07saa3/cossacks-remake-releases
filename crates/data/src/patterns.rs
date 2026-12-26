//! Штампы лесов и камней — `data/pattern/pattern.lib` + `<имя>.pattern` +
//! группы из `data/game/var/generator.cfg`.
//!
//! # Зачем отдельный кэш
//!
//! Оригинал НЕ раскидывает деревья поштучно. Лес, россыпь камней и «каменный
//! лес» — это **штампы**: художник один раз расставил 11…124 объекта внутри
//! куска карты, и генератор целиком втыкает этот кусок в свободное место
//! (`docs/spec/match-map.md` §3.3, `docs/spec/wood-stone-gathering.md` §3.11).
//! Отсюда узнаваемая картина: деревья стоят с шагом 1.1…1.5 тайла, лес — пятно
//! 7×6…24×31 тайла, в россыпи камней всегда затесались 2…5 деревьев. Ровный
//! диск случайных точек, который был у нас до этого, ни одного из этих свойств
//! не даёт.
//!
//! Сами `pattern.lib` (30 МБ) и `*.pattern` — ассеты GSC: в git они не идут
//! НИКОГДА. Здесь только схема кэша; наполняет его `spec-extractor --patterns`
//! из Steam-копии (то же правило, что у `terrainwater.rs`).
//!
//! # Единицы
//!
//! Позиция объекта в файле — дробные тайлы относительно ЦЕНТРА штампа
//! (`Position.X` → ось X мира, `Position.Z` → ось Z). В ядре float запрещён,
//! поэтому здесь она хранится **тысячными тайла** ([`MILLI_TILE`]): точность
//! 0.001 тайла = 0.05 px при том, что минимальный замеренный шаг между
//! деревьями — 0.4 тайла.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Кэш штампов (`spec-extractor --patterns`).
pub const CACHE_PATH: &str = "asset-cache/patterns.bin";

/// Тот же кэш, но найденный НЕЗАВИСИМО от рабочего каталога
/// ([`crate::cache_dir`]). Читатели обязаны звать её, а не [`CACHE_PATH`]:
/// иначе запуск не из корня репозитория молча уходит на синтетические
/// штампы.
pub fn cache_path() -> std::path::PathBuf {
    crate::cache_path("patterns.bin")
}

/// Версия схемы кэша: несовпадение — кэш считается отсутствующим.
///
/// 4 — рельеф (N-K86): поле высот и печёная коллизия штампа, ключи
/// `HeightField*` из `pattern.lib` (масштабы — БИТАМИ `Fx`, а не тысячными:
/// см. [`HeightField::scale_bits`]), а также ИСПРАВЛЕННЫЙ габарит маски
/// (`(W-1)×(H-1)` тайлов вместо `W×H`, см. [`Stamp::mask`]).
///
/// 5 — пустыня (N-K133): в кэш поехали пустынные группы
/// ([`DESERT_RESOURCE_GROUPS`], [`DESERT_MINE_GROUPS`],
/// [`DESERT_RELIEF_GROUPS`]) и их штампы, а вместе с ними разъехались
/// сквозные индексы штампов внутри кэша.
/// v6: `GroupEntry::freq_milli` → [`GroupEntry::freq_micro`] (кирпич
/// N-K134): `Freq` групп `generator.cfg` — шестнадцатые (`0.5625`, `1.5625`,
/// `5.0625`), тысячные их резали.
/// v7: матрица каждого объекта штампа (N-K137, N-C127).
/// v8: центры водных полей оазисов (N-K136).
pub const CACHE_VERSION: u32 = 8;

/// Единица частоты `Freq` группы: миллионные доли. Все 36 нецелых значений
/// поставки (`data/game/var/generator.cfg`) — кратные 1/16, в миллионных они
/// точны.
pub const FREQ_MICRO: i64 = 1_000_000;

/// Сколько единиц позиции в одном тайле.
pub const MILLI_TILE: i64 = 1000;

/// Единица масштаба (`HeightFieldScale`, `TerrainScale`) в БИТАХ `Fx` —
/// умолчание движка `1.0` (`cossacks.exe` FUN_0075c388 @0x0075c388).
pub const HEIGHT_ONE_BITS: i64 = 1 << HEIGHT_FRAC_BITS;

/// Канонический тег непроходимости в печёной коллизии штампа
/// (`gc_collisiontag_terrain`, dmscript.global:87). В файлах `.pattern`
/// встречаются ещё 100, 99, 200 и мусор неинициализированной памяти
/// (`docs/spec/terrain-relief.md` §3.3); решение владельца «Рельеф-4»
/// (`docs/port/tz-2026-08-14.md:67`) — нормализовать всё непроходимое к
/// одному тегу ещё при импорте.
pub const STAMP_COLLISION_TAG: u8 = 101;

/// Полуклеток в тайле печёной коллизии (`gc_terraindata_collision = 4`,
/// dmscript.global:80). Порядок — `savemapterraindata.inc:19`:
/// `colind` → смещение `((colind div 2)·0.5, (colind mod 2)·0.5)` по (x, z);
/// тот же порядок читает движок при постановке штампа
/// (`cossacks.exe` FUN_00755f30 @0x00755f30).
pub const STAMP_COLLISION_PER_TILE: usize = 4;

/// Вид ресурсного объекта штампа. Классификация — `env/env.inc/initial.inc:47-68`
/// (`case basename of` + подстроки), см. [`super::patterns`] и экстрактор.
pub const STAMP_WOOD: u8 = 1;
pub const STAMP_STONE: u8 = 2;
/// Объект штампа, который НЕ ресурс: подорожник, ромашка, кустик, папоротник,
/// горец, трава. Классификацию `initial.inc:47-68` он не проходит, коллизии у
/// него нет (`env/plantain.prop:8-10`), добывать его нельзя — но именно из
/// него состоит 45 % содержимого штампов, и без него земля выходит голой
/// (баг владельца 15, спека `docs/spec/ground-decor.md`).
pub const STAMP_DECOR: u8 = 3;

/// Порода объекта окружения: `BaseName` записи штампа (`pattern.lib`), имя его
/// `.prop` в `data/objects/env` и вид ресурса.
///
/// # Зачем таблица, а не строка в узле
///
/// Оригинал ставит штампом НЕ «дерево вообще», а конкретный объект: сосну
/// `pine1`, сосенку `pinesmall1`, ель `spruce1`, ёлочку `firsmall1`, дуб
/// `oak`, сухостой `pinedry1`, россыпь `stones3`. Меш и текстура у них разные
/// — отсюда узнаваемый вид леса и каменной россыпи. Вид ресурса
/// ([`STAMP_WOOD`]/[`STAMP_STONE`]) породу НЕ определяет: он считается по
/// подстрокам имени (`initial.inc:47-68`), и одному «дереву» отвечают 47
/// разных объектов.
///
/// Порода едет в узле [`sim::economy::ResourceNode`] ИНДЕКСОМ этой таблицы, а
/// не строкой: узлов на карте тысячи, узел лежит в снапшоте и в state-hash, а
/// таблица одна на всю игру. Индекс `0` — «порода неизвестна» (карта из
/// синтетических штампов либо старый реплей): клиент тогда берёт прежний
/// фолбэк по виду ресурса.
///
/// Таблица снята с живой `pattern.lib`: 67 пород, встречающихся в ресурсных
/// группах [`RESOURCE_GROUPS`] (счётчик в комментарии — сколько раз объект
/// встречается во всех штампах этих групп). Проверяет её тест
/// `real_pattern_lib_has_no_unknown_species` экстрактора: имя из живой
/// библиотеки, которого здесь нет, обязано быть замечено.
///
/// Записи с пометкой «пустыня» (43 штуки) — породы ПУСТЫННЫХ групп
/// ([`DESERT_RESOURCE_GROUPS`], [`DESERT_MINE_GROUPS`],
/// [`DESERT_RELIEF_GROUPS`], кирпич N-K133). Они вписаны В ПОРЯДКЕ
/// СОРТИРОВКИ, а не дописаны в конец: двоичный поиск [`art_index`] иначе
/// лжёт. Индексы летних пород от этого поехали — отсюда бамп
/// `REPLAY_VERSION`. Вид ресурса — по правилу
/// `env/env.inc/initial.inc:47-68`, то есть `terrainmeshdesert1…4` здесь
/// ДЕРЕВО (`StrExists(basename,'desert')`, `:60`), а `smallstonessea*` —
/// декор (`'stones'` есть, но есть и `'sea'`, `:54`).
///
/// Имя `.prop` с `BaseName` совпадает не всегда — `pine1` лежит в `pine.prop`,
/// `burch.1` в `burch1.prop`. `RandomMeshName = True` стоит у 32 пород из 127
/// (пересчёт по `data/objects/env/*.prop` с учётом умолчания `False` в
/// `ref/refenv.prop:128`): только у них вариант меша выбирает клиент хэшем
/// координат (`crates/client/src/envnodes.rs`), а у остальных 95 меш ОДИН —
/// `DefaultMeshName`, и его закрепляет `importer::load_env`. Штампы `burch1`,
/// `fir1`, `firsmall4` — как раз из вторых.
pub const ENV_ART: [(&str, &str, u8); 187] = [
    ("", "", 0),
    ("burch", "burch", STAMP_WOOD),                // 22 шт., рельеф
    ("burch.1", "burch1", STAMP_WOOD),             // 16 шт.
    ("burchbroken.1", "burchbroken1", STAMP_WOOD), // 4 шт.
    ("burchbroken.2", "burchbroken2", STAMP_WOOD), // 5 шт.
    ("burchbroken.3", "burchbroken3", STAMP_WOOD), // 1 шт.
    ("burchbroken.6", "burchbroken6", STAMP_WOOD), // 1 шт.
    ("burchsmall", "burchsmall", STAMP_WOOD),      // 13 шт.
    ("burchsmall.6", "burchsmall6", STAMP_WOOD),   // 1 шт.
    ("burchstump.1", "burchstump1", STAMP_WOOD),   // 2 шт.
    ("burdock", "burdock", STAMP_DECOR),           // 30 шт.
    ("burdock.1", "burdock1", STAMP_DECOR),        // 20 шт.
    ("burdock.2", "burdock2", STAMP_DECOR),        // 12 шт.
    ("burdock.3", "burdock3", STAMP_DECOR),        // 11 шт.
    ("bushes", "bushes", STAMP_DECOR),             // 477 шт.
    ("bushes.1", "bushes1", STAMP_DECOR),          // 2 шт.
    ("chamomile", "chamomile", STAMP_DECOR),       // 16 шт.
    ("chamomile.1", "chamomile1", STAMP_DECOR),    // 161 шт.
    ("chamomile.2", "chamomile2", STAMP_DECOR),    // 50 шт.
    ("desert1", "desert1", STAMP_WOOD),            // 383 шт., пустыня
    ("desert2", "desert2", STAMP_WOOD),            // 54 шт., пустыня
    ("desert2.1", "desert2.1", STAMP_WOOD),        // 62 шт., пустыня
    ("desert2.3", "desert2.3", STAMP_WOOD),        // 2 шт., пустыня
    ("desert3", "desert3", STAMP_WOOD),            // 313 шт., пустыня
    ("desert3.1", "desert3.1", STAMP_WOOD),        // 2 шт., пустыня
    ("desert3.3", "desert3.3", STAMP_WOOD),        // 8 шт., пустыня
    ("desert4", "desert4", STAMP_WOOD),            // 171 шт., пустыня
    ("desert5", "desert5", STAMP_WOOD),            // 173 шт., пустыня
    ("drybushes", "drybushes", STAMP_DECOR),       // 64 шт.
    ("drybushes.1", "drybushes1", STAMP_DECOR),    // 2 шт.
    ("drytree", "drytree", STAMP_WOOD),            // 14 шт.
    ("drytree1.1", "drytree1", STAMP_WOOD),        // 3 шт.
    ("drytree2.2", "drytree2", STAMP_WOOD),        // 6 шт., рельеф
    ("drytree3.3", "drytree3", STAMP_WOOD),        // 2 шт.
    ("drytree4.4", "drytree4", STAMP_WOOD),        // 2 шт.
    ("fern", "fern", STAMP_DECOR),                 // 390 шт.
    ("fern.1", "fern1", STAMP_DECOR),              // 19 шт.
    ("fern.2", "fern2", STAMP_DECOR),              // 1 шт., рельеф
    ("fir", "fir", STAMP_WOOD),                    // 229 шт.
    ("fir1.1", "fir1", STAMP_WOOD),                // 8 шт.
    ("fir2.2", "fir2", STAMP_WOOD),                // 3 шт., рельеф
    ("fir3.3", "fir3", STAMP_WOOD),                // 2 шт., рельеф
    ("fir4.4", "fir4", STAMP_WOOD),                // 1 шт., рельеф
    ("firsmall1", "firsmall", STAMP_WOOD),         // 381 шт.
    ("firsmall1.1", "firsmall1", STAMP_WOOD),      // 5 шт.
    ("firsmall4.4", "firsmall4", STAMP_WOOD),      // 1 шт.
    ("flowers", "flowers", STAMP_DECOR),           // 32 шт.
    ("flowers.1", "flowers1", STAMP_DECOR),        // 2 шт.
    ("flowers.2", "flowers2", STAMP_DECOR),        // 2 шт.
    ("flowers.3", "flowers3", STAMP_DECOR),        // 3 шт.
    ("grass", "grass", STAMP_DECOR),               // 2 шт.
    ("grass.1", "grass1", STAMP_DECOR),            // 15 шт.
    ("grass.2", "grass2", STAMP_DECOR),            // 34 шт.
    ("grass.3", "grass3", STAMP_DECOR),            // 33 шт.
    ("grass.4", "grass4", STAMP_DECOR),            // 29 шт.
    ("grass.5", "grass5", STAMP_DECOR),            // 18 шт.
    ("grasschamomile", "grasschamomile", STAMP_DECOR), // 5 шт.
    ("grassdesert.1", "grassdesert1", STAMP_WOOD), // 9 шт., пустыня
    ("grassdesert.4", "grassdesert4", STAMP_WOOD), // 85 шт., пустыня
    ("grassdesert.5", "grassdesert5", STAMP_WOOD), // 32 шт., пустыня
    ("grassforest", "grassforest", STAMP_DECOR),   // 5 шт.
    ("grassforest.1", "grassforest1", STAMP_DECOR), // 36 шт.
    ("grassforest.2", "grassforest2", STAMP_DECOR), // 49 шт.
    ("grassforest.3", "grassforest3", STAMP_DECOR), // 130 шт.
    ("grassforest.4", "grassforest4", STAMP_DECOR), // 41 шт.
    ("grassforest.5", "grassforest5", STAMP_DECOR), // 25 шт.
    ("grassleafforest", "grassleafforest", STAMP_DECOR), // 1 шт.
    ("grassleafforest.1", "grassleafforest1", STAMP_DECOR), // 19 шт., рельеф
    ("grassleafforest.2", "grassleafforest2", STAMP_DECOR), // 2 шт.
    ("grassleafforest.3", "grassleafforest3", STAMP_DECOR), // 5 шт., рельеф
    ("horseradish", "horseradish", STAMP_DECOR),   // 96 шт.
    ("horseradish.1", "horseradish1", STAMP_DECOR), // 7 шт.
    ("horseradish.3", "horseradish3", STAMP_DECOR), // 6 шт.
    ("landstone", "landstone", STAMP_DECOR),       // 23 шт.
    ("landstone.1", "landstone1", STAMP_DECOR),    // 8 шт.
    ("landstone.2", "landstone2", STAMP_DECOR),    // 10 шт.
    ("landstone.3", "landstone3", STAMP_DECOR),    // 13 шт.
    ("landstone.4", "landstone4", STAMP_DECOR),    // 9 шт.
    ("leaftree", "leaftree", STAMP_WOOD),          // 23 шт.
    ("leaftree.1", "leaftree1", STAMP_WOOD),       // 4 шт., рельеф
    ("leaftree.2", "leaftree2", STAMP_WOOD),       // 1 шт.
    ("leaftree.3", "leaftree3", STAMP_WOOD),       // 1 шт.
    ("leaftree.4", "leaftree4", STAMP_WOOD),       // 1 шт.
    ("lil1", "lily1", STAMP_DECOR),                // 20 шт.
    ("lily", "lily", STAMP_DECOR),                 // 64 шт.
    ("lily2", "lily2", STAMP_DECOR),               // 8 шт.
    ("lily3", "lily3", STAMP_DECOR),               // 3 шт.
    ("lily4", "lily4", STAMP_DECOR),               // 19 шт.
    ("lily5", "lily5", STAMP_DECOR),               // 6 шт.
    ("oak", "oak", STAMP_WOOD),                    // 40 шт.
    ("oak.1", "oak1", STAMP_WOOD),                 // 3 шт.
    ("oak.4", "oak4", STAMP_WOOD),                 // 3 шт.
    ("palm", "palm", STAMP_WOOD),                  // 650 шт., пустыня
    ("palmsmall", "palmsmall", STAMP_DECOR),       // 321 шт., пустыня
    ("palmsmall1.1", "palmsmall1", STAMP_DECOR),   // 4 шт., пустыня
    ("palmsmall3.3", "palmsmall3", STAMP_DECOR),   // 9 шт., пустыня
    ("pine1", "pine", STAMP_WOOD),                 // 969 шт.
    ("pine1.1", "pine1", STAMP_WOOD),              // 11 шт.
    ("pine4.4", "pine4", STAMP_WOOD),              // 1 шт.
    ("pinebroken1", "pinebroken", STAMP_WOOD),     // 28 шт.
    ("pinebroken1.1", "pinebroken1", STAMP_WOOD),  // 6 шт.
    ("pinebroken2.2", "pinebroken2", STAMP_WOOD),  // 9 шт.
    ("pinebroken3.3", "pinebroken3", STAMP_WOOD),  // 9 шт.
    ("pinebroken4.4", "pinebroken4", STAMP_WOOD),  // 12 шт.
    ("pinebrokenmoss1", "pinebrokenmoss", STAMP_WOOD), // 7 шт.
    ("pinebrokenmoss1.1", "pinebrokenmoss1", STAMP_WOOD), // 7 шт.
    ("pinebrokenmoss2.2", "pinebrokenmoss2", STAMP_WOOD), // 10 шт.
    ("pinebrokenmoss3.3", "pinebrokenmoss3", STAMP_WOOD), // 20 шт.
    ("pinebrokenmoss4.4", "pinebrokenmoss4", STAMP_WOOD), // 14 шт.
    ("pinedry1", "pinedry", STAMP_WOOD),           // 93 шт.
    ("pinedryswamp1", "pinedryswamp", STAMP_WOOD), // 169 шт.
    ("pinesmall1", "pinesmall", STAMP_WOOD),       // 867 шт.
    ("pinesmall1.1", "pinesmall1", STAMP_WOOD),    // 15 шт.
    ("pinesmall2.2", "pinesmall2", STAMP_WOOD),    // 1 шт.
    ("pinesmall3.3", "pinesmall3", STAMP_WOOD),    // 1 шт.
    ("pinesmall4.4", "pinesmall4", STAMP_WOOD),    // 3 шт.
    ("pinestump", "pinestump", STAMP_WOOD),        // 2 шт.
    ("pinestump.1", "pinestump1", STAMP_WOOD),     // 9 шт.
    ("pinestump.3", "pinestump3", STAMP_WOOD),     // 2 шт., рельеф
    ("pinestump.4", "pinestump4", STAMP_WOOD),     // 1 шт.
    ("plant", "plant", STAMP_DECOR),               // 83 шт.
    ("plant.1", "plant1", STAMP_DECOR),            // 23 шт.
    ("plant.2", "plant2", STAMP_DECOR),            // 25 шт.
    ("plant.3", "plant3", STAMP_DECOR),            // 20 шт.
    ("plant.4", "plant4", STAMP_DECOR),            // 25 шт.
    ("plant.5", "plant5", STAMP_DECOR),            // 19 шт.
    ("plantain", "plantain", STAMP_DECOR),         // 513 шт.
    ("plantain.1", "plantain1", STAMP_DECOR),      // 69 шт.
    ("plantain.2", "plantain2", STAMP_DECOR),      // 37 шт.
    ("plantain.3", "plantain3", STAMP_DECOR),      // 85 шт.
    ("plantainyellow", "plantainyellow", STAMP_DECOR), // 311 шт., пустыня
    ("plantyellow", "plantyellow", STAMP_DECOR),   // 507 шт., пустыня
    ("plantyellow.1", "plantyellow1", STAMP_DECOR), // 27 шт., пустыня
    ("reed", "reed", STAMP_DECOR),                 // 2 шт.
    ("reed1", "reed1", STAMP_DECOR),               // 16 шт.
    ("reed2", "reed2", STAMP_DECOR),               // 62 шт.
    ("reed3", "reed3", STAMP_DECOR),               // 41 шт.
    ("smallstones", "smallstones", STAMP_STONE),   // 16 шт.
    ("smallstones.1", "smallstones1", STAMP_STONE), // 9 шт.
    ("smallstones.2", "smallstones2", STAMP_STONE), // 23 шт.
    ("smallstones.3", "smallstones3", STAMP_STONE), // 7 шт.
    ("smallstones.4", "smallstones4", STAMP_STONE), // 9 шт.
    ("smallstones.5", "smallstones5", STAMP_STONE), // 22 шт.
    ("smallstones.6", "smallstones6", STAMP_STONE), // 6 шт.
    ("smallstonesdesert", "smallstonesdesert", STAMP_STONE), // 4 шт., пустыня
    ("smallstonesdesert.1", "smallstonesdesert1", STAMP_STONE), // 5 шт., пустыня
    ("smallstonesdesert.2", "smallstonesdesert2", STAMP_STONE), // 24 шт., пустыня
    ("smallstonesdesert.3", "smallstonesdesert3", STAMP_STONE), // 28 шт., пустыня
    ("smallstonesdesert.4", "smallstonesdesert4", STAMP_STONE), // 12 шт., пустыня
    ("smallstonesdesert.5", "smallstonesdesert5", STAMP_STONE), // 17 шт., пустыня
    ("smallstonesdesert.6", "smallstonesdesert6", STAMP_STONE), // 12 шт., пустыня
    ("smallstonessea", "smallstonessea", STAMP_DECOR), // 77 шт., пустыня
    ("smallstonessea.2", "smallstonessea2", STAMP_DECOR), // 37 шт., пустыня
    ("smallstonessea.3", "smallstonessea3", STAMP_DECOR), // 33 шт., пустыня
    ("smallstonessea.5", "smallstonessea5", STAMP_DECOR), // 11 шт., пустыня
    ("smallstonessea.6", "smallstonessea6", STAMP_DECOR), // 8 шт., пустыня
    ("spruce1", "spruce", STAMP_WOOD),             // 454 шт.
    ("spruce1.1", "spruce1", STAMP_WOOD),          // 1 шт., рельеф
    ("spruce2.2", "spruce2", STAMP_WOOD),          // 1 шт., рельеф
    ("spruce4.4", "spruce4", STAMP_WOOD),          // 2 шт.
    ("stones", "stones", STAMP_STONE),             // 14 шт.
    ("stones1", "stones1", STAMP_STONE),           // 4 шт.
    ("stones10", "stones10", STAMP_STONE),         // 16 шт.
    ("stones2", "stones2", STAMP_STONE),           // 8 шт.
    ("stones3", "stones3", STAMP_STONE),           // 7 шт.
    ("stones4", "stones4", STAMP_STONE),           // 9 шт.
    ("stones5", "stones5", STAMP_STONE),           // 13 шт.
    ("stones6", "stones6", STAMP_STONE),           // 4 шт.
    ("stones7", "stones7", STAMP_STONE),           // 7 шт.
    ("stones8", "stones8", STAMP_STONE),           // 13 шт.
    ("stones9", "stones9", STAMP_STONE),           // 14 шт.
    ("stonesdesert1", "stonesdesert1", STAMP_STONE), // 9 шт., пустыня
    ("stonesdesert10", "stonesdesert10", STAMP_STONE), // 20 шт., пустыня
    ("stonesdesert2", "stonesdesert2", STAMP_STONE), // 3 шт., пустыня
    ("stonesdesert4", "stonesdesert4", STAMP_STONE), // 8 шт., пустыня
    ("stonesdesert5", "stonesdesert5", STAMP_STONE), // 5 шт., пустыня
    ("stonesdesert7", "stonesdesert7", STAMP_STONE), // 3 шт., пустыня
    ("stonesdesert8", "stonesdesert8", STAMP_STONE), // 5 шт., пустыня
    ("stonesdesert9", "stonesdesert9", STAMP_STONE), // 5 шт., пустыня
    ("terrainmesh1", "terrainmesh1", STAMP_DECOR), // 3 шт., рельеф
    ("terrainmesh2", "terrainmesh2", STAMP_DECOR), // 5 шт., рельеф
    ("terrainmesh3", "terrainmesh3", STAMP_DECOR), // 9 шт., рельеф
    ("terrainmesh4", "terrainmesh4", STAMP_DECOR), // 5 шт., рельеф
    ("terrainmeshdesert1", "terrainmeshdesert1", STAMP_WOOD), // 2 шт., пустыня
    ("terrainmeshdesert2", "terrainmeshdesert2", STAMP_WOOD), // 5 шт., пустыня
    ("terrainmeshdesert3", "terrainmeshdesert3", STAMP_WOOD), // 7 шт., пустыня
    ("terrainmeshdesert4", "terrainmeshdesert4", STAMP_WOOD), // 9 шт., пустыня
];

/// Группы штампов ЗАЛЕЖЕЙ (`generator.cfg` → `Patterns`): золото, железо,
/// уголь. Их выбирает `SetupMines` (`dogenerate.inc:546-553`) той же рулеткой,
/// что леса и камни, и ставит ЦЕЛИКОМ — вместе с 6…14 кустами, подорожниками,
/// папоротниками и ёлочками, а не одной воронкой.
pub const MINE_GROUPS: [&str; 3] = ["mng", "mni", "mnc"];

/// Те же три группы в ПУСТЫНЕ. Оригинал не держит отдельной таблицы: он
/// приписывает префикс к уже выбранному имени —
/// `if (bDesert) then str := 'desert_'+str` (`dogenerate.inc:552-553`).
/// Порядок обязан совпадать с [`MINE_GROUPS`] и [`crate::patterns`]-потребителем
/// (`server::mapgen::MINE_KINDS`): золото, железо, уголь.
///
/// В `generator.cfg` каждое из трёх имён объявлено ДВАЖДЫ (`:156`/`:173`/`:190`
/// с тремя штампами `desert_mng_1_a…_3_a` и `:1658`/`:1683`/`:1708` с обычными
/// `mng_1…mng_5`). Побеждает ПЕРВОЕ объявление (`misc.script:3573-3580`),
/// поэтому пустынная залежь — это ровно три штампа с песчаной воронкой
/// `minegolds`/`mineirons`/`minecoals`, а не пять летних.
pub const DESERT_MINE_GROUPS: [&str; 3] = ["desert_mng", "desert_mni", "desert_mnc"];

/// Штампы залежей, которые генератор реально ставит: по пять на ресурс, все с
/// `Freq = 1`. «Лесные» `mng4`/`mni4`/`mnc4` в списках есть, но с `Freq = 0` —
/// рулетка их не берёт никогда (`generator.cfg`).
///
/// Индекс ЭТОЙ таблицы (1-based, `0` = штамп неизвестен) лежит у узла-залежи в
/// поле [`sim::economy::ResourceNode::art`]: у дерева и камня там порода
/// [`ENV_ART`], у залежи — поставленный штамп. Смысл поля разный, потому что
/// разное и рисуется: дерево — один объект, залежь — весь штамп.
/// Пустынные штампы (индексы 16…24) дописаны В КОНЕЦ и только в конец:
/// индекс лежит в узле снапшота, и перестановка сдвинула бы породу у всех
/// старых залежей.
pub const MINE_STAMPS: [&str; 24] = [
    "mng_1",
    "mng_2",
    "mng_3",
    "mng_4",
    "mng_5",
    "mni_1",
    "mni_2",
    "mni_3",
    "mni_4",
    "mni_5",
    "mnc_1",
    "mnc_2",
    "mnc_3",
    "mnc_4",
    "mnc_5",
    // Пустыня (`generator.cfg:156-206`), по три штампа на ресурс.
    "desert_mng_1_a",
    "desert_mng_2_a",
    "desert_mng_3_a",
    "desert_mni_1_a",
    "desert_mni_2_a",
    "desert_mni_3_a",
    "desert_mnc_1_a",
    "desert_mnc_2_a",
    "desert_mnc_3_a",
];

/// Индекс штампа залежи в [`MINE_STAMPS`], 1-based; `0` — не наш штамп.
pub fn mine_stamp_index(name: &str) -> u16 {
    MINE_STAMPS
        .iter()
        .position(|n| *n == name)
        .map_or(0, |i| i as u16 + 1)
}

/// Имя штампа залежи по индексу; `None` — `0` или мусор.
pub fn mine_stamp_name(art: u16) -> Option<&'static str> {
    if art == 0 {
        return None;
    }
    MINE_STAMPS.get(art as usize - 1).copied()
}

/// Индекс породы в [`ENV_ART`] по `BaseName` записи штампа; `0` — незнакомая.
///
/// Таблица отсортирована по имени, поэтому поиск двоичный.
pub fn art_index(base: &str) -> u16 {
    match ENV_ART.binary_search_by(|(n, _, _)| (*n).cmp(base)) {
        Ok(i) => i as u16,
        Err(_) => 0,
    }
}

/// `BaseName` породы по индексу; `None` — индекс `0` или мусор.
pub fn art_base(art: u16) -> Option<&'static str> {
    ENV_ART
        .get(art as usize)
        .map(|(n, _, _)| *n)
        .filter(|n| !n.is_empty())
}

/// Имя `.prop`-объекта породы по индексу; `None` — индекс `0` или мусор.
pub fn art_prop(art: u16) -> Option<&'static str> {
    ENV_ART
        .get(art as usize)
        .map(|(_, p, _)| *p)
        .filter(|p| !p.is_empty())
}

/// Вид ресурса породы ([`STAMP_WOOD`]/[`STAMP_STONE`]); `0` — индекс `0`.
pub fn art_kind(art: u16) -> u8 {
    ENV_ART.get(art as usize).map_or(0, |(_, _, k)| *k)
}

/// Три вектора объекта в исходных осях XYZ, Q32.32 (биты Fx).
/// Вектор масштаба уже умножен на ObjectsScale. Привязка к конкретной
/// записи обязательна даже у объектов одной породы (N-K137 §3.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StampMatrix {
    pub scaling: [i64; 3],
    pub direction: [i64; 3],
    pub up: [i64; 3],
}

/// Один объект штампа: лес, камень либо ДЕКОР ([`STAMP_DECOR`]) — трава и
/// кусты, которых в штампе больше, чем деревьев. Не попадают в кэш только
/// «служебные» имена, которые ставит не штамп: клетка поля и воронка залежи
/// (`tools/spec-extractor/src/patternlib.rs`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StampObject {
    /// None для синтетических штампов, неполной матрицы или IgnoreMatrix.
    pub matrix: Option<StampMatrix>,
    /// [`STAMP_WOOD`], [`STAMP_STONE`] либо [`STAMP_DECOR`].
    pub kind: u8,
    /// Порода — индекс [`ENV_ART`]; `0` = незнакомая.
    pub art: u16,
    /// Смещение от центра штампа по оси X, тысячные тайла.
    pub x: i32,
    /// То же по оси Z (в наших координатах — Y карты).
    pub z: i32,
}

/// Поле высот штампа и ключи `HeightField*` его записи в `pattern.lib`.
///
/// Раскладка и смысл — `docs/spec/terrain-relief.md` §3.3-3.4; правило укладки
/// разобрано по коду движка (`cossacks.exe` FUN_00755f30 @0x00755f30, чтение
/// ключей — FUN_0075c388 @0x0075c388), см. [`crate::patterns`] и
/// `sim::map::stamp`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeightField {
    /// `HeightFieldStand`: ставит ли штамп высоты вообще (поле `+0x39`).
    pub stand: bool,
    /// `HeightFieldReplace` (`+0x3a`) — во всех 680 записях поставки `False`.
    pub replace: bool,
    /// `HeightFieldReplaceForWater` (`+0x3b`): при `True` высота пишется
    /// АБСОЛЮТНО (`hf·Scale + Offset`), земля под штампом не учитывается.
    pub replace_for_water: bool,
    /// `HeightFieldScale` в БИТАХ `Fx` ([`HEIGHT_FRAC_BITS`]), единица —
    /// [`HEIGHT_ONE_BITS`]. Тысячных здесь мало: у `hil1` записано
    /// `HeightFieldScale = 0.649999976158142` (`pattern.lib:33094`), и
    /// усечение до `0.649` уводит вершину холма с 2.50985 на 2.50598 тайла.
    pub scale_bits: i64,
    /// `TerrainScale` в битах `Fx`: вес высоты земли под точкой постановки
    /// против высоты земли под самой вершиной. У всех рельефных записей 1.
    pub terrain_scale_bits: i64,
    /// `HeightFieldMin` в битах `Fx` — вокруг него движок масштабирует поле:
    /// `hf = (raw − Min)·Scale + Min`.
    pub min_bits: i64,
    /// `HeightFieldOffset` в битах `Fx` (в поставке везде 0).
    pub offset_bits: i64,
    /// `HeightFieldSmooth` — сглаживать ли ШОВ штампа (`+0x4c`).
    pub smooth: bool,
    /// `HeightFieldSmoothRadius` (`+0x50`).
    pub smooth_radius: i32,
    /// `HeightFieldSmoothFactor` (`+0x54`) — сколько раз повторить ядро.
    pub smooth_factor: i32,
    /// `HeightFieldSmoothOffset` (`+0x58`); радиус диска = `radius − offset`.
    pub smooth_offset: i32,
    /// Сырое поле высот, `width·height` значений по ВЕРШИНАМ, построчно
    /// (быстрая ось — X). Единица — тайл, хранение — БИТЫ `Fx`
    /// ([`HEIGHT_FRAC_BITS`]).
    pub heights: Vec<i64>,
}

/// Дробных бит в записи высоты штампа: высота лежит в БИТАХ `Fx` (`I32F32`,
/// Q32.32), потому что float в `crates/data` запрещён, а тысячных тайла мало —
/// порог уклона сравнивает разности соседних вершин. Разворачивает биты
/// обратно ядро: `Fx::from_bits(bits)`.
pub const HEIGHT_FRAC_BITS: u32 = 32;

/// Локальный центр водного поля 2×2, в битах Q32.32.
/// У оазисов все три компонента значимы (pattern.lib:1068879–1068889).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StampWater {
    pub x_bits: i64,
    pub y_bits: i64,
    pub z_bits: i64,
}

/// Штамп целиком: габарит, маска занятости, ресурсные объекты, поле высот и
/// печёная коллизия.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    pub name: String,
    /// `Width`/`Height` из `pattern.lib` — число ВЕРШИН по X и по Z; тайлов
    /// `(width−1)×(height−1)` (`docs/spec/terrain-relief.md` §3.3: формула
    /// размера `8 + 54·(W−1)·(H−1) + 4·W·H` точна на всех 711 файлах).
    pub width: u32,
    pub height: u32,
    /// Маска занятости, `(width−1)·(height−1)` байт по ТАЙЛАМ, построчно.
    /// **Клетка участвует в проверке и помечается занятой там, где байт РАВЕН
    /// НУЛЮ** — у 662 из 680 паттернов `PatternMaskStand = False`,
    /// `PatternMaskReverceStand = True` (`match-map.md` §3.3,
    /// misc.script:3492). Пусто — файла `.pattern` не было, вызывающий берёт
    /// весь габарит.
    pub mask: Vec<u8>,
    pub objects: Vec<StampObject>,
    /// `Waters[*].Position` в координатах штампа, отдельно от коллизии.
    pub waters: Vec<StampWater>,
    /// Поле высот; `None` — файла `.pattern` не было.
    pub height_field: Option<HeightField>,
    /// `CollisionStand` (`+0x82`, умолчание `True`).
    pub collision_stand: bool,
    /// Печёная коллизия: [`STAMP_COLLISION_PER_TILE`] байт на тайл в порядке
    /// `colind`, всего `4·(width−1)·(height−1)`. Значения нормализованы к
    /// `0` / [`STAMP_COLLISION_TAG`].
    pub collision: Vec<u8>,
}

impl Stamp {
    /// Тайлов по X (`width − 1`).
    pub fn tiles_x(&self) -> u32 {
        self.width.saturating_sub(1)
    }

    /// Тайлов по Z (`height − 1`).
    pub fn tiles_z(&self) -> u32 {
        self.height.saturating_sub(1)
    }

    /// Участвует ли клетка `(mx, mz)` маски в проверке места.
    pub fn mask_cell(&self, mx: u32, mz: u32) -> bool {
        let (tx, tz) = (self.tiles_x(), self.tiles_z());
        if mx >= tx || mz >= tz {
            return false;
        }
        match self.mask.get((mz * tx + mx) as usize) {
            Some(b) => *b == 0,
            // Маски нет — считаем занятым весь габарит (консервативно).
            None => self.mask.is_empty(),
        }
    }

    pub fn trees(&self) -> usize {
        self.objects.iter().filter(|o| o.kind == STAMP_WOOD).count()
    }

    pub fn stones(&self) -> usize {
        self.objects
            .iter()
            .filter(|o| o.kind == STAMP_STONE)
            .count()
    }

    /// Декоративных объектов (не ресурс) — [`STAMP_DECOR`].
    pub fn decor(&self) -> usize {
        self.objects
            .iter()
            .filter(|o| o.kind == STAMP_DECOR)
            .count()
    }
}

/// Запись списка группы: индекс штампа в [`PatternDb::stamps`] и его `Freq`
/// в [`FREQ_MICRO`] (миллионных).
///
/// Дробные `Freq` в поставке (кирпич N-K134, `data/game/var/generator.cfg`):
/// `plain_small` (:243–283) — 0.25 ×5 и 0.5625 ×5;
/// `plain_medium` (:292–384) — 1.5625 ×5, 2.25 ×13, 5.0625 ×2, 6.25 ×2;
/// `desert_stones` (:1973–2001) — 0.5 ×4.
/// В тысячных 12 весов теряли четвёртый знак (например, 0.5625 → 0.562).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupEntry {
    pub stamp: u32,
    pub freq_micro: i64,
}

/// Группа паттернов `generator.cfg` → `Patterns` → `Name` (`stones`,
/// `forests_pine_big`, …). Рулетка выбора — `_misc_GetPatternNameByParser`
/// (misc.script:3634-3653).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StampGroup {
    pub name: String,
    pub entries: Vec<GroupEntry>,
}

/// Каталог штампов ресурсных групп.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatternDb {
    /// Версия схемы — [`CACHE_VERSION`].
    pub version: u32,
    pub groups: Vec<StampGroup>,
    pub stamps: Vec<Stamp>,
}

impl PatternDb {
    pub fn load(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).with_context(|| format!("чтение {}", path.display()))?;
        // Сначала заголовок. Декодировать объекты старой схемы как новые
        // нельзя: смещается длина следующего вектора.
        let config = bincode::config::standard();
        let (version, _): (u32, _) = bincode::serde::decode_from_slice(&bytes, config)
            .with_context(|| format!("заголовок {}", path.display()))?;
        anyhow::ensure!(
            version == CACHE_VERSION,
            "кэш штампов {} версии {version}, ожидалась {CACHE_VERSION}",
            path.display(),
        );
        let (db, _len): (PatternDb, usize) = bincode::serde::decode_from_slice(&bytes, config)
            .with_context(|| format!("разбор {}", path.display()))?;
        Ok(db)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        let bytes = bincode::serde::encode_to_vec(self, bincode::config::standard())
            .context("кодирование кэша штампов")?;
        std::fs::write(path, bytes).with_context(|| format!("запись {}", path.display()))
    }

    pub fn group(&self, name: &str) -> Option<&StampGroup> {
        self.groups.iter().find(|g| g.name == name)
    }

    pub fn stamp(&self, index: u32) -> Option<&Stamp> {
        self.stamps.get(index as usize)
    }
}

/// Группы, которые несут дерево и камень, — те, что генератор раздаёт по карте
/// (`dogenerate.inc:1838-1906`, порядок в `match-map.md` §3.7) и у стартовой
/// точки (`SetupStartingResources`, §3.5). Пустынные и рельефные группы сюда не
/// входят: рельеф — отдельный пласт (§3.8), пустыня — отдельный сезон.
pub const RESOURCE_GROUPS: [&str; 17] = [
    "stoneforests",
    "stones",
    "forests_pinefir_big",
    "forests_spruce_big",
    "forests_pine_big",
    "forests_pine_big_2",
    "forests_pinefir_medium",
    "forests_spruce_medium",
    "forests_pine_medium",
    "forests_pinefir_small",
    "forests_pine_small",
    "plain_big",
    "plain_medium",
    "plain_small",
    // Болота тоже несут дерево — в таблице `match-map.md` §3.7 их просто нет
    // (разведка их не мерила). `k_swamp_1` — 41 дерево по правилу
    // `initial.inc:57`, а всего болота дают 10-20 % леса карты.
    "swamp_big",
    "swamp_medium",
    "swamp_small",
];

/// Восемь групп РЕЛЬЕФА в порядке вызовов `_misc_SetupPatternsByType`
/// летней ветки генератора (dogenerate.inc:1757-1765). Пустынная ветка
/// (`desert_*`, :1749-1753) — отдельная таблица [`DESERT_RELIEF_GROUPS`]:
/// вызовов там пять, а не девять.
///
/// Порядок важен так же, как у ресурсных групп: каждая успешная постановка
/// занимает место в маске, и группы из конца списка встают хуже.
pub const RELIEF_GROUPS: [&str; 8] = [
    "mountains",
    "plateau_big",
    "plain_huge",
    "ravine_big",
    "plateau",
    "plateau_small",
    "hills_dark",
    "hills_light",
];

/// Пустынный двойник [`RESOURCE_GROUPS`]: группы, которые генератор раздаёт по
/// карте при `gen.season = 3` (`dogenerate.inc:1803-1832`) и у стартовой точки
/// (`:733-741`, `:772-780`, `:811-820`, `:864-867`, `:894-902`).
///
/// **Три имени из десяти в поставке БИТЫЕ и дают молчаливый no-op** — так
/// работает и оригинал, и «чинить» их нельзя (это была бы запись
/// `coverage/improvements.ron`, а её заводит только владелец):
///
/// * `desert_forests_big` (`generator.cfg:2006-2078`) — все 17 имён записаны
///   как `n_desert_frt_big1…17`, а в `pattern.lib` лежат `n_desert_frt_big_1…
///   _17` (пропущено подчёркивание). Больших пальмовых рощ в пустыне не бывает;
/// * `desert_plain_medium` — группы НЕТ вовсе: `_misc_SelectPatternListParser`
///   вернёт `0` и напишет в лог `unknown pattern group`
///   (`misc.script:3582-3583`). Внутри пустынного блока на `generator.cfg:1762`
///   стоит `plain_medium`, но он мёртв — побеждает боевой с `:288`;
/// * `desert_stoneforests` (`:1932`) — группа живая (4 штампа), но её просит
///   ТОЛЬКО ветка `gRecordGeneratorVersion < 77` (`dogenerate.inc:735`,
///   `:774`), а игра пишет `gDataVersion = 92` (`serial.script:27`). Держим в
///   списке ради кэша и теста, генератор её не зовёт.
///
/// Первые два имени тем не менее перечислены: `desert_forests_big` обязан
/// приехать в кэш ПУСТОЙ группой, и это закреплено тестом.
pub const DESERT_RESOURCE_GROUPS: [&str; 10] = [
    "desert_stones",
    "desert_forests_big",
    "desert_forests_medium",
    "desert_forests_small",
    "desert_forests_unique",
    "desert_lake",
    "desert_plain_big",
    "desert_plain_medium",
    "desert_plain_small",
    "desert_stoneforests",
];

/// Пустынный двойник [`RELIEF_GROUPS`]: пять вызовов
/// `_misc_SetupPatternsByType` вместо летних девяти
/// (`dogenerate.inc:1747-1753`). Порядок — оригинала.
///
/// Летних `ravine_big`, `hills_dark` и `hills_light` в пустыне НЕТ вовсе:
/// переменная `hil` в пустынной ветке не читается ни разу. Все три
/// `desert_plateau*` (`generator.cfg:1808-1866`) битые — их 11 имён записаны
/// как `desert_plt1…plt11` против `desert_plt_1…_11` в библиотеке, — значит
/// плато в пустыне не бывает, а живого рельефа остаётся два: горы
/// (`:1867`, 13 записей из 15 — `desert_mnt_14/15` тоже нет) и `desert_plain_big`
/// (`:1795`, 2 штампа).
pub const DESERT_RELIEF_GROUPS: [&str; 5] = [
    "desert_mountains",
    "desert_plateau_big",
    "desert_plain_big",
    "desert_plateau",
    "desert_plateau_small",
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Таблица пород: отсортирована (иначе двоичный поиск лжёт), нулевой
    /// индекс пуст, имена уникальны, вид ресурса проставлен у всех.
    #[test]
    fn env_art_table_is_sorted_and_consistent() {
        assert_eq!(ENV_ART[0], ("", "", 0));
        for w in ENV_ART.windows(2) {
            assert!(w[0].0 < w[1].0, "не отсортировано: {:?} и {:?}", w[0], w[1]);
        }
        for (i, (name, prop, kind)) in ENV_ART.iter().enumerate().skip(1) {
            assert!(!prop.is_empty(), "{name}: нет .prop");
            assert!(
                matches!(*kind, STAMP_WOOD | STAMP_STONE | STAMP_DECOR),
                "{name}: вид {kind}"
            );
            assert_eq!(art_index(name), i as u16, "{name} ищется не туда");
            assert_eq!(art_base(i as u16), Some(*name));
            assert_eq!(art_prop(i as u16), Some(*prop));
            assert_eq!(art_kind(i as u16), *kind);
        }
        // Незнакомое имя и мусорный индекс — «породы нет».
        assert_eq!(art_index("такого-объекта-нет"), 0);
        assert_eq!(art_index(""), 0);
        // `landstone`, которым мы рисовали ВЕСЬ камень карты, в штампах игры
        // есть — но ДЕКОРОМ: классификацию `initial.inc:47-68` он не проходит
        // (подстрока там `stones`, а не `stone`), добывать его нельзя.
        assert_eq!(art_kind(art_index("landstone")), STAMP_DECOR);
        assert_eq!(art_base(0), None);
        assert_eq!(art_prop(u16::MAX), None);
        assert_eq!(art_kind(u16::MAX), 0);
        // Породы, которыми у оригинала набран лес и камень, на месте.
        for n in [
            "pine1",
            "pinesmall1",
            "spruce1",
            "firsmall1",
            "fir",
            "oak",
            "leaftree",
            "pinedry1",
            "pinedryswamp1",
            "stones",
            "stones3",
            "smallstones",
            // Декор: без него земля голая (баг 15).
            "plantain.3",
            "chamomile.1",
            "bushes",
            "fern",
            "horseradish",
            "plant",
        ] {
            assert_ne!(art_index(n), 0, "{n} потерялась");
        }
        // Видов ровно три, и декора в таблице больше половины.
        let decor = ENV_ART.iter().filter(|(_, _, k)| *k == STAMP_DECOR).count();
        assert!(decor >= 50, "декора в таблице {decor}");
    }

    /// Таблица штампов залежей: 1-based, круговая, `mng4` с `Freq = 0` в неё
    /// не входит.
    #[test]
    fn mine_stamp_table_round_trips() {
        assert_eq!(mine_stamp_index("mng_1"), 1);
        assert_eq!(mine_stamp_name(1), Some("mng_1"));
        assert_eq!(mine_stamp_index("mnc_5"), 15);
        assert_eq!(mine_stamp_name(15), Some("mnc_5"));
        assert_eq!(mine_stamp_index("mng4"), 0, "Freq = 0, рулетка не берёт");
        assert_eq!(mine_stamp_index("pine1"), 0);
        assert_eq!(mine_stamp_name(0), None);
        assert_eq!(mine_stamp_name(25), None);
        // Пустынные штампы дописаны В КОНЕЦ (N-K133): индексы 1…15 остались
        // за летними, старый снапшот читается без сдвига пород.
        assert_eq!(mine_stamp_index("desert_mng_1_a"), 16);
        assert_eq!(mine_stamp_index("desert_mnc_3_a"), 24);
        for (i, n) in MINE_STAMPS.iter().enumerate() {
            assert_eq!(mine_stamp_index(n), i as u16 + 1);
            let summer = MINE_GROUPS.iter().any(|g| n.starts_with(g));
            let desert = DESERT_MINE_GROUPS.iter().any(|g| n.starts_with(g));
            assert!(summer || desert, "{n}");
            assert_eq!(desert, i >= MINE_GROUPS.len() * 5, "{n}: не в конце");
        }
    }

    /// Маска — по ТАЙЛАМ, шаг строки `width-1` (§3.3): у штампа 3x3 вершин
    /// ровно 2x2 клетки маски.
    #[test]
    fn mask_zero_means_the_cell_participates() {
        let s = Stamp {
            name: "t".into(),
            width: 3,
            height: 3,
            mask: vec![0, 1, 1, 0],
            ..Stamp::default()
        };
        assert!(s.mask_cell(0, 0));
        assert!(!s.mask_cell(1, 0));
        assert!(!s.mask_cell(0, 1));
        assert!(s.mask_cell(1, 1));
        // Вне габарита клетки нет: клеток 2x2, а не 3x3.
        assert!(!s.mask_cell(2, 0));
    }

    /// Без маски штамп занимает весь габарит — иначе он не занял бы ничего и
    /// леса вставали бы друг в друга.
    #[test]
    fn empty_mask_occupies_the_whole_box() {
        let s = Stamp {
            name: "t".into(),
            width: 4,
            height: 4,
            mask: vec![],
            ..Stamp::default()
        };
        assert!(s.mask_cell(0, 0) && s.mask_cell(2, 2));
    }

    #[test]
    fn roundtrip_through_the_cache_file() {
        let db = PatternDb {
            version: CACHE_VERSION,
            groups: vec![StampGroup {
                name: "stones".into(),
                entries: vec![GroupEntry {
                    stamp: 0,
                    freq_micro: FREQ_MICRO,
                }],
            }],
            stamps: vec![Stamp {
                name: "d_stn_1".into(),
                width: 3,
                height: 3,
                mask: vec![0, 0, 0, 0],
                objects: vec![StampObject {
                    matrix: Some(StampMatrix {
                        scaling: [HEIGHT_ONE_BITS; 3],
                        direction: [0, HEIGHT_ONE_BITS, 0],
                        up: [HEIGHT_ONE_BITS, 0, 0],
                    }),
                    kind: STAMP_STONE,
                    art: art_index("stones3"),
                    x: -1500,
                    z: 250,
                }],
                waters: vec![StampWater {
                    x_bits: -HEIGHT_ONE_BITS,
                    y_bits: -HEIGHT_ONE_BITS / 2,
                    z_bits: HEIGHT_ONE_BITS,
                }],
                height_field: Some(HeightField {
                    stand: true,
                    scale_bits: HEIGHT_ONE_BITS,
                    terrain_scale_bits: HEIGHT_ONE_BITS,
                    smooth_radius: 2,
                    smooth_factor: 4,
                    heights: vec![0; 9],
                    ..HeightField::default()
                }),
                collision_stand: true,
                collision: vec![0; 16],
            }],
        };
        let dir = std::env::temp_dir().join("cossacks-patterns-test");
        let path = dir.join("patterns.bin");
        db.save(&path).expect("запись кэша");
        let back = PatternDb::load(&path).expect("чтение кэша");
        assert_eq!(back, db);
        assert_eq!(back.group("stones").map(|g| g.entries.len()), Some(1));
        assert_eq!(back.stamp(0).map(|s| s.stones()), Some(1));
        let old = CACHE_VERSION - 1;
        let header = bincode::serde::encode_to_vec(old, bincode::config::standard()).unwrap();
        std::fs::write(&path, header).unwrap();
        let err = PatternDb::load(&path).unwrap_err();
        assert!(err.to_string().contains(&format!("версии {old}")));
        std::fs::remove_file(&path).ok();
    }
}
