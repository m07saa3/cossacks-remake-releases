//! Сезон карты: зимний проход поверх уже сгенерированной летней.
//!
//! # Что делает зима и где она это делает
//!
//! Оригинал НЕ генерирует зимнюю карту отдельным алгоритмом. Карта собирается
//! одна и та же, а зима — это проход по уже расставленным объектам и тайлам.
//! Проходов в игре два, и правило у них одно и то же:
//!
//! 1. **На генерации** (живой путь партии): после того как штампы разложены,
//!    генератор обходит объекты игрока-окружения и зимой уничтожает всё, чьё
//!    `BaseName` содержит `leaftree`
//!    (`common.inc/dogenerate.inc:1971-1983`, проверка на `:1977`).
//! 2. **По команде `season`** (отладочный путь, `miscext2.script:3318-3324`):
//!    `_misc_SetSeason` делает то же самое, но по объектам ВСЕХ игроков
//!    (`lib/miscext.script:1547-1576`), плюс меняет детализацию зданий
//!    (`:1578-1599`) и тайлы `alpha0a` ↔ `alpha0b` (`:1609-1627`).
//!
//! Соседний блок генератора, который заменял ВСЕ тайлы на `grass1_winter`,
//! в игре закомментирован целиком (`dogenerate.inc:1951-1968`): зимние тайлы
//! кладёт разметка текстур, а не этот проход.
//!
//! # Что из этого делает ядро
//!
//! Только первый пункт первого прохода — **уничтожение лиственных**: оно
//! меняет [`ResourceNode`] и [`DecorObject`], то есть состояние мира, снапшот
//! и state-hash. Всё остальное в зиме — вид: детализация здания
//! (`<actor>a.mesh` + `detailw`), тайлы, зимняя палитра света
//! (`colors.lib:94-97`) и материалы `*w` из `UseSeasonMaterial`. Это клиент
//! (кирпич N-C43), ядро о них не знает (правило 5 CLAUDE.md).
//!
//! # Почему проходом, а не «сразу зимней генерацией»
//!
//! Спека `revision-props-vs-importer.md` §15 п.5 оставляла развилку открытой.
//! Скрипт снимает её сам: обе ветки оригинала работают по ГОТОВОЙ раскладке,
//! маску занятости при уничтожении никто не пересчитывает, поток случайности
//! на зиму не тратится. Значит зимняя карта = летняя минус лиственные, и один
//! сид даёт летней и зимней партии одинаковую расстановку всего остального.

use crate::decor::DecorObject;
use crate::economy::{ResourceNode, RES_COAL, RES_GOLD, RES_IRON};
use crate::start::{SEASON_DESERT, SEASON_WINTER};

/// Подстрока `BaseName`, по которой оригинал узнаёт лиственное дерево:
/// `StrExists(basename, 'leaftree')` (`dogenerate.inc:1977`,
/// `miscext.script:1570`). Именно подстрока, а не равенство: под правило
/// попадают `leaftree`, `leaftree.1`…`leaftree.4` — все пять `.prop`
/// `objects/env/leaftree*.prop`.
pub const LEAFTREE: &str = "leaftree";

/// Зимняя ли партия. `GetSeasonType = 2` (`dogenerate.inc:1975`), у нас —
/// [`crate::start::SEASON_WINTER`].
pub fn is_winter(season: i8) -> bool {
    season == SEASON_WINTER
}

/// Пустынная ли партия — `bDesert := (gMap.settings.gen.season=3)`
/// (`dogenerate.inc:4`), у нас [`crate::start::SEASON_DESERT`].
///
/// В отличие от зимы, пустыня — НЕ проход по готовой раскладке: живых мест
/// `bDesert` в генераторе двенадцать, и в девяти из них подменяются ИМЕНА
/// ГРУПП паттернов перед `_misc_SelectPatternListParser` (в одном из девяти,
/// `dogenerate.inc:1780-1785`, заодно делятся пополам частоты лесов).
/// Оставшиеся три имён групп не трогают: тайлы (`:1532`),
/// `_misc_SetDesert` (`:1589`) и палитра (`:2079`). Поэтому пустыня живёт не
/// здесь, а в `server::mapgen` (`docs/spec/mapgen-desert.md` §3.2). Общего кода у зимы и пустыни нет:
/// переменной `bWinter` в `dogenerate.inc` не существует вовсе.
pub fn is_desert(season: i8) -> bool {
    season == SEASON_DESERT
}

/// Уничтожается ли зимой объект окружения породы `art`
/// ([`data::patterns::ENV_ART`]).
///
/// `art = 0` («порода неизвестна») зиму переживает: у оригинала решение
/// принимается по имени, а безымянного объекта на карте не бывает — ноль
/// у нас появляется только на синтетических штампах и в старых реплеях.
pub fn winter_destroys_art(art: u16) -> bool {
    data::patterns::art_base(art).is_some_and(|base| base.contains(LEAFTREE))
}

/// Породу узла имеет смысл читать по [`data::patterns::ENV_ART`] только у
/// дерева, камня и поля: у залежи в том же поле лежит индекс ДРУГОЙ таблицы —
/// поставленный штамп [`data::patterns::MINE_STAMPS`].
fn art_is_species(kind: u8) -> bool {
    !matches!(kind, RES_GOLD | RES_IRON | RES_COAL)
}

/// Уничтожается ли узел зимой.
pub fn winter_destroys_node(node: &ResourceNode) -> bool {
    art_is_species(node.kind) && winter_destroys_art(node.art)
}

/// Зимний проход по свежесгенерированной карте: выкинуть лиственные из узлов
/// и из декора. Возвращает, сколько объектов исчезло (узлы + декор).
///
/// Не зима — не делается ничего, включая «пустыню» (`gen.season = 3`): её
/// генератор читает отдельной веткой `bDesert` (`dogenerate.inc:4`), деревьев
/// она не трогает.
///
/// Ветками `bDesert` и «зима вырубает лиственные» сезон у генератора НЕ
/// исчерпывается: есть ещё праздничная
/// `if (gc_halloween>0) and (GetSeasonType<>2)` (`dogenerate.inc:1848`) —
/// зимой не раздаётся группа `pump`. У нас `pump` в
/// [`data::patterns::RESOURCE_GROUPS`] нет, поэтому на поведение она не
/// влияет, но считать зимнюю вырубку «последней» веткой нельзя.
///
/// Порядок оставшихся объектов сохраняется (детерминизм, правило 2 CLAUDE.md):
/// оригинал идёт по списку объектов игрока-окружения сверху вниз
/// (`downto 0`) и лишь удаляет; у нас это `retain`.
///
/// Зовётся ОДИН раз, до того как узлы попали в мир: маска занятости
/// генератора при уничтожении не пересчитывается (в оригинале тоже —
/// `GameObjectRequestToDestroyByHandle` про маску не знает), поэтому «дыру»
/// от лиственного дерева ничем не заполняет ни оригинал, ни мы.
pub fn apply_winter(
    season: i8,
    nodes: &mut Vec<ResourceNode>,
    decor: &mut Vec<DecorObject>,
) -> usize {
    if !is_winter(season) {
        return 0;
    }
    let before = nodes.len() + decor.len();
    nodes.retain(|n| !winter_destroys_node(n));
    // Декор — те же объекты того же игрока-окружения: цикл оригинала
    // проверяет `leaftree` ДО отсева `terrainmesh`/`stones`
    // (`dogenerate.inc:1977` против `:1984`), то есть правило общее для всего
    // окружения. Ни одна декоративная порода под него сейчас не попадает —
    // это проверяет тест `winter_touches_no_decor_species`.
    decor.retain(|d| !winter_destroys_art(d.art));
    before - (nodes.len() + decor.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::economy::{RES_STONE, RES_WOOD};
    use crate::fx::{Fx, V2};
    use data::patterns::{art_index, ENV_ART, STAMP_DECOR};

    fn node(art: u16, kind: u8) -> ResourceNode {
        ResourceNode {
            matrix: None,
            generation: 0,
            alive: true,
            kind,
            art,
            pos: V2::new(Fx::ONE, Fx::ONE),
            hits: 10,
            field: None,
            grid_cell: None,
            stump: false,
        }
    }

    /// Пять `.prop` `objects/env/leaftree*.prop` дают `BaseName` `leaftree`,
    /// `leaftree.1`…`leaftree.4`; все пять встречаются в штампах (пятая,
    /// `leaftree.1`, — только в группах РЕЛЬЕФА, кирпич N-K86). Все, что есть
    /// в таблице, обязаны попасть под правило подстроки.
    #[test]
    fn winter_kills_exactly_the_leaftree_species() {
        let killed: Vec<&str> = ENV_ART
            .iter()
            .enumerate()
            .filter(|(i, _)| winter_destroys_art(*i as u16))
            .map(|(_, (base, _, _))| *base)
            .collect();
        assert_eq!(
            killed,
            [
                "leaftree",
                "leaftree.1",
                "leaftree.2",
                "leaftree.3",
                "leaftree.4"
            ]
        );
    }

    /// `grassleafforest` содержит `leafforest`, а не `leaftree`: подстрока
    /// оригинала по нему НЕ срабатывает, трава зимой остаётся.
    #[test]
    fn winter_touches_no_decor_species() {
        for (i, (base, _, kind)) in ENV_ART.iter().enumerate() {
            if *kind == STAMP_DECOR {
                assert!(!winter_destroys_art(i as u16), "декор {base} убит зимой");
            }
        }
        assert!(!winter_destroys_art(art_index("grassleafforest")));
        assert!(!winter_destroys_art(0));
    }

    /// Летом и в пустыне проход не делает ничего.
    #[test]
    fn only_winter_removes_anything() {
        let leaf = art_index("leaftree");
        for season in [
            crate::start::SEASON_SUMMER,
            crate::start::SEASON_DESERT,
            crate::start::SEASON_RANDOM,
        ] {
            let mut nodes = vec![node(leaf, RES_WOOD)];
            let mut decor = Vec::new();
            assert_eq!(apply_winter(season, &mut nodes, &mut decor), 0);
            assert_eq!(nodes.len(), 1);
        }
    }

    /// Зима убирает лиственные и не трогает ни хвою, ни камень, ни порядок
    /// остальных.
    #[test]
    fn winter_removes_leaftrees_and_keeps_the_order() {
        let pine = art_index("pine1");
        let leaf = art_index("leaftree");
        let leaf3 = art_index("leaftree.3");
        let stones = art_index("stones3");
        let mut nodes = vec![
            node(pine, RES_WOOD),
            node(leaf, RES_WOOD),
            node(stones, RES_STONE),
            node(leaf3, RES_WOOD),
            node(pine, RES_WOOD),
        ];
        let mut decor = vec![DecorObject {
            matrix: None,
            art: art_index("bushes"),
            pos: V2::new(Fx::ONE, Fx::ONE),
        }];
        let killed = apply_winter(SEASON_WINTER, &mut nodes, &mut decor);
        assert_eq!(killed, 2);
        assert_eq!(
            nodes.iter().map(|n| n.art).collect::<Vec<_>>(),
            [pine, stones, pine]
        );
        assert_eq!(decor.len(), 1);
    }

    /// У залежи в `art` лежит индекс `MINE_STAMPS`, а не породы: читать его
    /// таблицей `ENV_ART` нельзя. Индексы 1..24 обеих таблиц пересекаются, и
    /// зима не должна выкосить залежь из-за чужого номера.
    #[test]
    fn mine_stamp_index_is_not_a_species() {
        for art in 1..=data::patterns::MINE_STAMPS.len() as u16 {
            for kind in [RES_GOLD, RES_IRON, RES_COAL] {
                assert!(!winter_destroys_node(&node(art, kind)));
            }
        }
    }
}
