//! Переходы между материалами до наложения базового узора (N-C59).

use super::GroundBase;
use crate::render::water::TILE_GRASS;
use importer::terrain::{SmoothGroup, SmoothTile};
use std::collections::BTreeMap;

struct Transition<'a> {
    replace_second: bool,
    level: &'a [SmoothTile],
}

/// Последнее вхождение в группе задаёт и уровень, и флаг нулевого веса
/// (smoothtiles.inc:102–136). Равные расстояния разрешает порядок групп.
fn transition<'a>(groups: &'a [SmoothGroup], a: &str, b: &str) -> Option<Transition<'a>> {
    let (group, (i, wi), (j, wj)) = groups
        .iter()
        .filter_map(|group| {
            let locate = |name: &str| {
                group.iter().enumerate().rev().find_map(|(index, level)| {
                    level
                        .iter()
                        .rev()
                        .find(|t| t.name == name)
                        .map(|t| (index, t.weight))
                })
            };
            let x = locate(a)?;
            let y = locate(b)?;
            (x.0 != y.0).then_some((group, x, y))
        })
        .min_by_key(|(_, x, y)| x.0.abs_diff(y.0))?;
    if i.abs_diff(j) == 1 && (wi != 0. || wj != 0.) {
        return None;
    }
    // Для любой несовместимой пары цель на один уровень выше меньшего,
    // включая дистанцию два и соседей с двумя нулями (smoothtiles.inc:139–186).
    Some(Transition {
        replace_second: i < j,
        level: &group[i.min(j) + 1],
    })
}

/// Бросок передаётся по значению даже для пустого уровня. Граница
/// интервалов открыта справа (smoothtiles.inc:63–80).
fn pick(level: &[SmoothTile], draw: f32) -> Option<&str> {
    let target = draw * level.iter().map(|tile| tile.weight).sum::<f32>();
    let mut end = 0.;
    level.iter().find_map(|tile| {
        end += tile.weight;
        (tile.weight > 0. && end > target).then_some(tile.name.as_str())
    })
}

fn smooth<'a>(
    grid: &mut [&'a str],
    stride: usize,
    groups: &'a [SmoothGroup],
    blocks: &[String],
    mut draw: impl FnMut() -> f32,
) {
    let len = grid.len();
    let mut pairs = BTreeMap::new();
    let mut join = |first: usize, second: usize| {
        let key = (grid[first], grid[second]);
        if key.0 == key.1 {
            return;
        }
        // Кэшируем выбор уровня, но не случайный материал.
        let rule = pairs
            .entry(key)
            .or_insert_with(|| transition(groups, key.0, key.1));
        if let Some(rule) = rule {
            if let Some(name) = pick(rule.level, draw()).filter(|s| blocks.iter().any(|b| b == s)) {
                grid[if rule.replace_second { second } else { first }] = name;
            }
        }
    };
    // Порядок пар существенен: следующая пара уже видит новый материал.
    // Включаем и вспомогательные вершины (smoothtiles.inc:197–242).
    for _ in 0..3 {
        for x in 0..stride - 1 {
            for i in (x..len).step_by(stride) {
                join(i, i + 1);
            }
        }
        for i in 0..len - stride {
            join(i, i + stride);
        }
    }
}

pub(super) fn field(
    w: u32,
    h: u32,
    base: &GroundBase,
    block: impl Fn(u32, u32) -> &'static str,
) -> Vec<&str> {
    // smoothtiles.inc:27–32. Внешние строка и столбец не заполняются
    // из карты. Принимаем там нулевой индекс и не возвращаем их в меш.
    let stride = (w + 1) as usize;
    let mut grid = vec![TILE_GRASS; stride * (h + 1) as usize];
    for y in 0..h {
        for x in 0..w {
            grid[y as usize * stride + x as usize] = block(x, y);
        }
    }
    // После TextureMap фаза RandomExt неизвестна. Поток локален для
    // оформления, не расходует RNG мира и воспроизводится после реджойна.
    let mut rng = sim::rng::Rng::new((u64::from(w) << 32) | u64::from(h));
    smooth(&mut grid, stride, &base.transitions, &base.blocks, || {
        (rng.next_u64() >> 40) as f32 / 16_777_216.
    });
    grid
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(name: &str, weight: f32) -> SmoothTile {
        SmoothTile {
            name: name.to_owned(),
            weight,
        }
    }

    #[test]
    fn the_last_match_and_first_shortest_group_determine_the_side() {
        let level = |name| vec![tile(name, 1.)];
        let groups = [
            vec![level("a"), level("b"), level("first"), level("a")],
            vec![level("a"), level("other"), level("b")],
            vec![level("a"), level("third"), level("farther"), level("b")],
        ];
        for (a, b, replace_second) in [("a", "b", false), ("b", "a", true)] {
            let result = transition(&groups, a, b).unwrap();
            assert_eq!(result.replace_second, replace_second);
            assert_eq!(pick(result.level, 0.), Some("first"));
        }
        assert!(transition(&groups, "a", "first").is_none());
        assert!(transition(&groups, "a", "unknown").is_none());
        assert!(transition(&[], "a", "b").is_none());
    }

    #[test]
    fn adjacent_zero_weights_consume_one_draw_per_pass_even_if_no_choice() {
        let groups = [vec![vec![tile("a", 0.)], vec![tile("b", 0.)]]];
        let mut grid = ["a", "b", "absent", "absent"];
        let mut draws = 0;
        smooth(&mut grid, 2, &groups, &[], || {
            draws += 1;
            0.
        });
        assert_eq!(draws, 3);
        assert_eq!(grid, ["a", "b", "absent", "absent"]);
        let options = [tile("a", 2.), tile("skip", 0.), tile("b", 6.)];
        assert_eq!(pick(&options, 0.25), Some("b"));
        assert_eq!(pick(&options, 1.), None);
    }

    #[test]
    fn replaces_in_place_along_x_before_y_including_the_padding() {
        let level = |name| vec![tile(name, 1.)];
        let groups = [vec![
            level("s"),
            vec![tile("l", 1.), tile("r", 1.)],
            level("m"),
            level("g"),
        ]];
        let palette = ["g", "l", "r", "m", "s"].map(String::from);
        let mut grid = ["s", "g", "g", "g", "g", "g"];
        let mut draws = [0., 0., 0.9, 0., 0.].into_iter();
        smooth(&mut grid, 3, &groups, &palette, || draws.next().unwrap());
        // В первом проходе X самоподстановка l в позиции 1 порождает m в 2.
        // Первый бросок прохода Y попадает в другую половину интервала.
        assert_eq!(grid, ["s", "l", "m", "r", "m", "g"]);
        assert_eq!(draws.next(), Some(0.));
    }

    #[test]
    fn shipped_terrain_choices_and_pattern_fill() {
        use crate::scene::{ground_base, ground_meshes, GroundAtlases};
        let dir = std::path::Path::new(r"D:\SteamLibrary\steamapps\common\Cossacks 3");
        if !dir.join("data/gen/tilesmooth_scripts.cfg").exists() {
            return;
        }
        let mut base = ground_base(dir).unwrap();
        for (a, b, low, high, x, y) in [
            ("sandsea1", "grass1", 0.69, 0.71, "sandsea5", "sandsea6"),
            ("sandsea5", "grass1", 0.39, 0.41, "sandrock1", "sandrock3"),
            ("rock1", "grass1", 0.49, 0.51, "rock8", "rock5"),
        ] {
            for (left, right, second) in [(a, b, true), (b, a, false)] {
                let t = transition(&base.transitions, left, right).unwrap();
                assert_eq!(t.replace_second, second);
                assert_eq!(pick(t.level, low), Some(x));
                assert_eq!(pick(t.level, high), Some(y));
            }
        }
        let zero = transition(&base.transitions, "sandsea5", "rock1").unwrap();
        assert_eq!(pick(zero.level, 0.), None);
        let mut strip = ["sandsea1", "grass1", "grass1"];
        smooth(&mut strip, 3, &base.transitions, &base.blocks, || 0.);
        assert_eq!(strip, ["sandsea1", "sandsea5", "sandrock1"]);

        let mut map = sim::map::Map::open(8, 8);
        for y in 0..=8 {
            map.set_height(0, y, sim::Fx::from_num(-4));
        }
        let hf = crate::render::water::HeightField::from_map(&map);
        let layers = |base: &GroundBase| {
            ground_meshes(
                &hf,
                &Default::default(),
                &[],
                Some(base),
                &GroundAtlases::default(),
            )
            .iter()
            .map(|layer| layer.block.to_owned())
            .collect::<Vec<_>>()
        };
        let names = layers(&base);
        assert!(
            names.iter().any(|name| name.starts_with("sandrock")),
            "{names:?}"
        );
        assert!(names.iter().any(|name| name == "test8"));
        assert_eq!(names, layers(&base));
        base.transitions.clear();
        let before = layers(&base);
        assert!(!before.iter().any(|name| name.starts_with("sandrock")));
        assert!(before.iter().any(|name| name == "test8"));
    }
}
