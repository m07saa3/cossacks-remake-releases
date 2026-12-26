//! Пост-проходы генератора карты: чистка объектов окружения после того, как
//! штампы разложены.
//!
//! # Три процедуры оригинала и что из них живо
//!
//! Спека `revision-lib-vs-sim.md` §9 называет три процедуры `misc.script`,
//! якобы вызываемые после генерации. Проверка вызовов в обе стороны (`grep`
//! по `data/scripts` плюс разбор комментариев `{}` и `//`) даёт другую
//! картину:
//!
//! 1. **`_misc_FixCollisionInertiaObjectsInOnePoint`**
//!    (`lib/misc.script:3741-3780`) — ЖИВА. Зовётся дважды и оба раза вне
//!    комментария: `common.inc/dogenerate.inc:2070` (сразу после генерации) и
//!    `common.inc/onloadfull.inc:112` (после полной загрузки). Перенесена
//!    сюда — [`dedup_objects_in_one_point`].
//! 2. **`_misc_RemoveEnvObjectsOutsideOfMap`** (`:3784-3801`) — к генерации
//!    ОТНОШЕНИЯ НЕ ИМЕЕТ. Единственный её вызов во всей `data/scripts` —
//!    `lib/serial.script:489`, и он стоит под условием
//!    `if (gSerialVersion=73) and (gScenario.bexists) and (not
//!    gScenario.bactive)` (`serial.script:487`), то есть это заплатка ЗАГРУЗКИ
//!    СТАРОГО СЕЙВА версии 73. Ни `dogenerate.inc`, ни `onloadfull.inc` её не
//!    зовут. Переносить нечего: сейвов формата 73 у нас нет, а само свойство
//!    «узел не лежит вне карты» держится у нас РАНЬШЕ — постановкой
//!    (отброс в `server::mapgen::stamp_objects`), а не уборкой после.
//! 3. **`_misc_FixEnvironmentObjectsScales`** (`:3805-3874`) — МЕРТВА.
//!    Единственное упоминание вызова — `dogenerate.inc:2055`, и оно
//!    закомментировано: `//_misc_FixEnvironmentObjectsScales(False); //
//!    optimize first`. Живой правкой масштабов занят встроенный цикл
//!    генератора (`dogenerate.inc:1984-2026`), но масштаб env-объекта —
//!    чистый вид (`SetGameObjectScaleByHandle`), и в ядре его нет по решению
//!    [`crate::decor`]: разброс размера клиент берёт чистой функцией
//!    координат (`crates/client/src/envnodes.rs`). В ядро не тащим — долг
//!    клиента, записан в блоке кирпича N-K21.
//!
//! # Кого проход трогает
//!
//! Оригинал отбирает объекты игрока-окружения фильтром
//! `GetGameObjectCollisionDetectionByHandle` (`misc.script:3756`, и второй раз
//! для найденного соседа — `:3766`). У дерева и камня коллизия наследуется
//! включённой (`data/objects/ref/refenv.prop:74` `Enabled = True`, `:77`
//! `Detection = True`), у декора выключена явно
//! (`data/objects/env/plantain.prop:8-10`, `burdock.prop:8-10`, те же три
//! строки у `bushes*.prop`). Значит проход идёт по деревьям, камням и
//! залежам — у нас это [`ResourceNode`], — а [`crate::decor::DecorObject`]
//! под него не попадает.

use crate::economy::ResourceNode;
use crate::fx::{Fx, V2};

/// `const epsilon = 0.001` (`misc.script:3749`) — радиус, внутри которого два
/// объекта окружения считаются стоящими «в одной точке». Единицы те же, что у
/// позиции объекта: в оригинале `px`/`pz` меряются в тех же единицах, что
/// `GetMapWidth`/`GetMapHeight` (`misc.script:3787-3794` сравнивает их
/// напрямую), у нас это дробные тайлы.
pub const ONE_POINT_EPS: Fx = Fx::lit("0.001");

/// Сколько проходов делает оригинал: `for [MAIN]tries:=0 to 2`
/// (`misc.script:3745`) — до трёх, с досрочным выходом `break(MAIN)`, если за
/// проход ничего не нашлось (`:3777-3778`).
pub const ONE_POINT_PASSES: u32 = 3;

/// `epsilon` в сырых битах Q32.32. Сравнение расстояний ведётся в целых:
/// `Fx` — это `i64` с фиксированной точкой, и квадрат разности, укладывающейся
/// в `epsilon`, занимает меньше 47 бит, то есть считается ТОЧНО. Возводить в
/// квадрат сам `Fx` нельзя: 1e-6 в Q32.32 — это 4295 младших бит, четыре
/// значащих десятичных знака, и у границы сравнение поехало бы.
const EPS_BITS: i64 = ONE_POINT_EPS.to_bits();

/// Стоят ли два объекта «в одной точке»: `VectorDistance(...) < epsilon`
/// (`misc.script:3766`), то есть евклидово расстояние строго меньше
/// [`ONE_POINT_EPS`]. Сравниваем квадраты — это то же самое неравенство.
pub fn in_one_point(a: V2, b: V2) -> bool {
    let dx = (a.x - b.x).to_bits();
    let dy = (a.y - b.y).to_bits();
    // Отсечение по координатам: и оно нужно по делу (`GetGameObjectsInRadius`
    // у оригинала — такой же предварительный отбор по сетке, `:3760`), и оно
    // держит квадраты в пределах точности i64.
    if dx.abs() >= EPS_BITS || dy.abs() >= EPS_BITS {
        return false;
    }
    dx * dx + dy * dy < EPS_BITS * EPS_BITS
}

/// `_misc_FixCollisionInertiaObjectsInOnePoint` (`misc.script:3741-3780`):
/// убрать узлы, стоящие в одной точке с точностью [`ONE_POINT_EPS`], оставив
/// от каждой такой кучки один. Возвращает, сколько узлов исчезло.
///
/// Зачем это оригиналу — сказано в его же комментарии `misc.script:3743`:
/// «fix issue when game may stuck on path trace». Два объекта с коллизией в
/// одной точке дают вырожденную преграду, на которой залипает трассировка
/// пути.
///
/// # Порядок и кто именно выживает
///
/// Оригинал идёт по списку объектов игрока-окружения СВЕРХУ ВНИЗ
/// (`for i:=...-1 downto 0`, `:3753`) и уничтожает ТЕКУЩИЙ объект `goHnd`
/// (`:3770`), а не найденного соседа. Уничтожение немедленное
/// (`GameObjectDestroyByHandle`, а не отложенное `...RequestToDestroy...`,
/// которым генератор рубит лиственные), поэтому к моменту разбора индекса `i`
/// все индексы меньше `i` ещё живы, а из больших живы только те, кто уже
/// признан одиночкой. Итог: **выживает объект с наименьшим индексом** в
/// каждой кучке. Мы повторяем ровно это.
///
/// # Почему проходов всё-таки три
///
/// Нам хватает одного: после спуска сверху вниз двух живых внутри `epsilon`
/// остаться не может (если бы старший `j` пережил проход, то на его шаге
/// младший `i` был жив и убил бы `j`). Цикл `0..3` сохранён как у оригинала
/// вместе с досрочным выходом — второй проход просто ничего не находит, что и
/// проверяет тест `second_pass_finds_nothing`.
///
/// # Сложность
///
/// Оригинал спрашивает движковую сетку (`GetGameObjectsInRadius`, `:3760`),
/// у нас её на этом этапе нет: узлы ещё не в мире, решётку окружения ставит
/// `World::adopt_nodes`. Заменяем порядком по `x` и двоичным поиском полосы
/// `[x - eps, x + eps]` — тот же отбор кандидатов, `O(n log n)` вместо
/// `O(n^2)` на пятидесяти тысячах узлов большой карты. `sort_by_key`
/// устойчива, ключ целый — порядок детерминирован.
pub fn dedup_objects_in_one_point(nodes: &mut Vec<ResourceNode>) -> usize {
    let mut removed = 0;
    for _ in 0..ONE_POINT_PASSES {
        let n = nodes.len();
        if n < 2 {
            break;
        }
        let mut order: Vec<u32> = (0..n as u32).collect();
        order.sort_by_key(|&i| nodes[i as usize].pos.x.to_bits());
        let mut alive = vec![true; n];
        let mut found = 0usize;
        for i in (0..n).rev() {
            let p = nodes[i].pos;
            let lo_bits = p.x.to_bits().saturating_sub(EPS_BITS);
            let from = order.partition_point(|&j| nodes[j as usize].pos.x.to_bits() < lo_bits);
            for &j in &order[from..] {
                let j = j as usize;
                if nodes[j].pos.x.to_bits() - p.x.to_bits() >= EPS_BITS {
                    break;
                }
                if j == i || !alive[j] {
                    continue;
                }
                if in_one_point(p, nodes[j].pos) {
                    alive[i] = false;
                    found += 1;
                    break;
                }
            }
        }
        if found == 0 {
            break;
        }
        let mut k = 0usize;
        nodes.retain(|_| {
            let keep = alive[k];
            k += 1;
            keep
        });
        removed += found;
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::economy::{ResourceNode, RES_STONE, RES_WOOD};

    fn node(x: &str, y: &str, art: u16) -> ResourceNode {
        ResourceNode {
            matrix: None,
            generation: 0,
            alive: true,
            kind: RES_WOOD,
            art,
            pos: V2::new(Fx::lit(x), Fx::lit(y)),
            hits: 10,
            field: None,
            grid_cell: None,
            stump: false,
        }
    }

    /// Число из оригинала, а не «примерно тысячная»: `const epsilon = 0.001`
    /// (`misc.script:3749`). В Q32.32 это 4294967 младших бит.
    #[test]
    fn epsilon_is_one_thousandth() {
        // 0.001 * 2^32 = 4294967.296, округление к ближайшему.
        assert_eq!(EPS_BITS, 4_294_967);
        assert_eq!(ONE_POINT_EPS, Fx::from_bits(4_294_967));
        assert_eq!(ONE_POINT_PASSES, 3);
    }

    /// Граница строгая: ровно `epsilon` — уже НЕ «одна точка»
    /// (`VectorDistance(...)<epsilon`, `misc.script:3766`).
    #[test]
    fn boundary_is_strict() {
        let a = V2::new(Fx::ZERO, Fx::ZERO);
        let eps = V2::new(ONE_POINT_EPS, Fx::ZERO);
        let inside = V2::new(ONE_POINT_EPS - Fx::from_bits(1), Fx::ZERO);
        assert!(in_one_point(a, a));
        assert!(in_one_point(a, inside));
        assert!(!in_one_point(a, eps));
        // Диагональ: 0.0008 по обеим осям даёт 0.00113 > eps.
        let diag = V2::new(Fx::lit("0.0008"), Fx::lit("0.0008"));
        assert!(!in_one_point(a, diag));
        // А 0.0007 по обеим — 0.00099 < eps.
        let diag_in = V2::new(Fx::lit("0.0007"), Fx::lit("0.0007"));
        assert!(in_one_point(a, diag_in));
    }

    /// Из кучки выживает узел с НАИМЕНЬШИМ индексом: оригинал идёт `downto 0`
    /// и уничтожает текущий (`misc.script:3753`, `:3770`).
    #[test]
    fn lowest_index_survives() {
        let mut nodes = vec![
            node("10", "10", 1),
            node("10.0005", "10", 2),
            node("10", "10.0002", 3),
            node("20", "20", 4),
        ];
        assert_eq!(dedup_objects_in_one_point(&mut nodes), 2);
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].art, 1);
        assert_eq!(nodes[1].art, 4);
    }

    /// Порядок уцелевших не переставляется (правило 2 CLAUDE.md), и вид узла
    /// на отбор не влияет — оригинал смотрит только на коллизию.
    #[test]
    fn order_is_kept_and_kind_does_not_matter() {
        let mut nodes = vec![
            node("1", "1", 1),
            node("5", "5", 2),
            node("9", "9", 3),
            node("5", "5", 4),
        ];
        nodes[3].kind = RES_STONE;
        assert_eq!(dedup_objects_in_one_point(&mut nodes), 1);
        assert_eq!(
            nodes.iter().map(|n| n.art).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
    }

    /// Далёкие друг от друга узлы не трогаются вовсе, даже когда их много и
    /// они выстроены в ряд по одной координате (полоса поиска по `x`).
    #[test]
    fn nothing_removed_when_all_apart() {
        let mut nodes: Vec<ResourceNode> = (0..64)
            .map(|i| {
                let mut n = node("7", "7", i as u16 + 1);
                n.pos = V2::new(Fx::lit("7"), Fx::from_num(i));
                n
            })
            .collect();
        let before = nodes.clone();
        assert_eq!(dedup_objects_in_one_point(&mut nodes), 0);
        assert_eq!(nodes.len(), before.len());
    }

    /// Второй проход оригинала у нас всегда пустой: спуск сверху вниз
    /// оставляет по одному узлу на кучку за один раз. Цикл `0..3`
    /// (`misc.script:3745`) поэтому обходится досрочным `break(MAIN)`
    /// (`:3777-3778`), а повторный вызов ничего не находит.
    #[test]
    fn second_pass_finds_nothing() {
        let mut nodes = vec![
            node("3", "3", 1),
            node("3.0001", "3", 2),
            node("3.0002", "3.0001", 3),
            node("3.0003", "3", 4),
        ];
        assert_eq!(dedup_objects_in_one_point(&mut nodes), 3);
        assert_eq!(nodes.len(), 1);
        assert_eq!(dedup_objects_in_one_point(&mut nodes), 0);
    }

    /// «Одна точка» НЕ транзитивна, и оригинал кластеры не схлопывает: он
    /// убивает того, у кого на его шаге есть живой сосед. Тройка `0`,
    /// `0.0018`, `0.0009`: последний близок к обоим, а первые двое друг от
    /// друга далеко — умирает только он, хотя расстояния «цепочкой» связывают
    /// всех троих.
    #[test]
    fn chain_is_not_collapsed_transitively() {
        let mut nodes = vec![
            node("0", "0", 1),
            node("0.0018", "0", 2),
            node("0.0009", "0", 3),
        ];
        assert_eq!(dedup_objects_in_one_point(&mut nodes), 1);
        assert_eq!(nodes.iter().map(|n| n.art).collect::<Vec<_>>(), vec![1, 2]);
    }

    /// Пустой и одиночный списки проход не роняют.
    #[test]
    fn empty_and_single_are_noop() {
        let mut empty: Vec<ResourceNode> = Vec::new();
        assert_eq!(dedup_objects_in_one_point(&mut empty), 0);
        let mut one = vec![node("1", "1", 1)];
        assert_eq!(dedup_objects_in_one_point(&mut one), 0);
        assert_eq!(one.len(), 1);
    }
}
