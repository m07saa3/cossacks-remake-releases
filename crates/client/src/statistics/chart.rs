//! showendgamestatistics.inc:78–348. Линии строятся до сетки.
use super::*;
use crate::paperwin;
use bevy::ecs::system::SystemParam;

const WIDTH: usize = 1049;
const DIM: Color = Color::srgb(0.65, 0.65, 0.65);

#[derive(Component)]
pub(crate) struct UpgradeIcon(Entity);

#[derive(SystemParam)]
pub(crate) struct Hover<'w, 's> {
    icons: Query<
        'w,
        's,
        (
            &'static UpgradeIcon,
            &'static Interaction,
            &'static mut ImageNode,
            &'static mut ZIndex,
        ),
        Changed<Interaction>,
    >,
    hints: Query<'w, 's, &'static mut Visibility>,
}

impl Hover<'_, '_> {
    pub(super) fn update(&mut self) {
        for (icon, it, mut img, mut z) in &mut self.icons {
            let over = *it != Interaction::None;
            img.color = if over { Color::WHITE } else { DIM };
            z.0 = i32::from(over);
            if let Ok(mut hint) = self.hints.get_mut(icon.0) {
                *hint = if over {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                };
            }
        }
    }
}

fn values(stats: &sim::Statistics, scores: bool) -> &[i64] {
    if scores {
        &stats.score_points
    } else {
        &stats.population
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Dot {
    x: usize,
    y: i32,
    w: usize,
    h: i32,
}

/// Координата y от нижней грани бумаги. Смотрим вперёд по сырым значениям
/// (строки 197–205), хотя текущая точка интерполирована (165–173).
fn line(samples: &[i64], max: i64, h: i32) -> Vec<Dot> {
    let mut out: Vec<Dot> = Vec::new();
    if samples.is_empty() || h <= 0 {
        return out;
    }
    let step = samples.len() as f64 / WIDTH as f64;
    let y_at = |v: f64| -32 - (v / max as f64 * h as f64).round_ties_even() as i32;
    // Концы горизонтальных участков в исходных данных. Иначе поиск
    // вперёд на длинной последней полке повторяется для каждого пикселя.
    let raw: [i32; WIDTH - 8] =
        std::array::from_fn(|j| y_at(samples[(step * j as f64) as usize] as f64));
    let mut end = [raw.len(); WIDTH - 8];
    for j in (0..raw.len() - 1).rev() {
        end[j] = if raw[j] == raw[j + 1] {
            end[j + 1]
        } else {
            j + 1
        };
    }
    let mut prev = 0;
    let mut i = 0;
    while i < WIDTH - 6 {
        let f = i as f64 * step;
        let k = f as usize;
        let a = samples[k.saturating_sub(1)] as f64;
        let y = y_at(a + (samples[k] as f64 - a) * f.fract());
        let mut dot = Dot {
            x: 40 + i,
            y,
            w: 2,
            h: 2,
        };
        if i > 0 {
            let delta = y - prev;
            if delta > 0 || delta <= -2 {
                dot.h = delta.abs();
            }
            if delta < 0 {
                dot.y += delta.abs();
            }
        }
        prev = y;
        if dot.h == 2 && i + 1 < raw.len() {
            let j = if raw[i + 1] == y { end[i + 1] } else { i + 1 };
            if j < raw.len() {
                dot.w = (j - i).max(2);
                i = j - 1;
            }
        }
        // На последней полке look-forward никогда не находит следующего
        // отсчёта. Сливаем соседние прямоугольники того же цвета и высоты.
        if let Some(last) = out
            .last_mut()
            .filter(|v| v.y == dot.y && v.h == dot.h && v.x + v.w >= dot.x)
        {
            last.w = last.w.max(dot.x + dot.w - last.x);
        } else {
            out.push(dot);
        }
        i += 1;
    }
    out
}

fn ordered_upgrades(world: &sim::World, side: u8) -> Vec<(&sim::UpgradeDef, u64)> {
    let mut items: Vec<_> = world.upgrade_timeline(side).collect();
    // showendgamestatistics.inc:262–276 — обход cid → id до обменов по времени.
    items.sort_by_cached_key(|(d, _)| {
        let id = catalogue()
            .upgrades
            .get(d.cid as usize)
            .and_then(|ids| ids.get(&d.sid));
        (d.cid, id.copied().unwrap_or(usize::MAX))
    });
    by_time(&mut items);
    items
}

// misc.script:5677–5691. Обменами, как в скрипте, важен порядок равных времён.
fn by_time<T>(items: &mut [(T, u64)]) {
    for i in 0..items.len() {
        for j in i + 1..items.len() {
            if items[i].1 > items[j].1 {
                items.swap(i, j);
            }
        }
    }
}

fn icon_x(tick: u64, now: u64, prev: i32) -> i32 {
    (100 + (975. * tick as f64 / now as f64).round_ties_even() as i32)
        .max(prev + 2)
        .clamp(0, 1075)
}

impl View<'_> {
    pub(super) fn chart(&mut self, p: &mut ChildSpawnerCommands, players: &[u8], scores: bool) {
        let count = players.len() as i32;
        let stride = 58 - count;
        let strip = stride * count;
        let h = 528 + count - strip;
        let ph = (h + 64) as f32;
        p.spawn(rect(60., 49., 1121., ph)).with_children(|chart| {
            chart.spawn((paperwin::PaperFrame::new(), paperwin::frame_node()));
            if h > 0 {
                let max = (0..11)
                    .flat_map(|side| values(self.world.stat(side), scores))
                    .copied()
                    .max()
                    .unwrap_or(0)
                    .max(1);
                for &side in players.iter().filter(|&&s| s < 11) {
                    let key = self.key_color(side);
                    for d in line(values(self.world.stat(side), scores), max, h) {
                        chart.spawn((
                            rect(d.x as f32, ph + (d.y - d.h) as f32, d.w as f32, d.h as f32),
                            key.clone(),
                        ));
                    }
                }
                let grid = BackgroundColor(Color::srgba(0., 0., 0., 0.3));
                for i in 0..=7 {
                    let y = ph - 32. - (h / 7 * i) as f32;
                    chart.spawn((rect(40. + (149 * i) as f32, 32., 1., h as f32), grid));
                    chart.spawn((rect(40., y - 1., 1045., 1.), grid));
                    if i > 0 {
                        let v = max / 7 * i64::from(i) / if scores { 100 } else { 1 };
                        let fh = self.fonts.char_height(FONT).max(16.);
                        self.text(
                            chart,
                            rect(-2., y + 19. - fh, 40., fh),
                            v.to_string(),
                            FONT,
                            TEXT,
                            JustifyContent::End,
                        );
                    }
                }
            }
            let title = if scores {
                self.label("scores", "График очков")
            } else {
                self.label("population", "Население и улучшения")
            };
            self.text(
                chart,
                rect(0., 9., 1121., self.fonts.char_height("serif13").max(16.)),
                title,
                "serif13",
                TEXT,
                JustifyContent::Center,
            );
        });
        for (n, &side) in players.iter().enumerate() {
            let y = 653. - strip as f32 + (n as i32 * stride) as f32;
            p.spawn((
                rect(160., y - 2., 1021., 50.),
                BackgroundColor(Color::srgba(0., 0., 0., 0.7)),
            ));
            self.text(
                p,
                rect(60., y + 10., 100., self.fonts.char_height(FONT).max(16.)),
                self.name(side),
                FONT,
                TEXT,
                JustifyContent::Start,
            );
            p.spawn((rect(47., y + 17., 8., 8.), self.key_color(side)));
            self.timeline(p, side, y);
        }
    }

    fn timeline(&mut self, p: &mut ChildSpawnerCommands, side: u8, y: f32) {
        if self.world.tick == 0 {
            return;
        }
        let mut x = -100;
        for (d, tick) in ordered_upgrades(self.world, side) {
            x = icon_x(tick, self.world.tick, x);
            let Some(material) = self.atlas.upgrade_icon_material(&d.sid) else {
                continue;
            };
            let Some(img) = self.atlas.image(&material, self.images) else {
                continue;
            };
            let tt = self
                .world
                .upgrade_effects
                .iter()
                .find(|e| e.cid == d.cid && e.sid == d.sid)
                .map_or(0, |e| e.tooltip_type);
            let value = if d.itype == sim::nation::upg_type::BUILDTIMEPERC {
                d.value / 100_000
            } else {
                d.value
            };
            let title = self.atlas.upgrade_title(&d.sid, tt, value);
            let text = self.fonts.wrap("serif14", &title, widgets::TOOLTIP_WRAP);
            let (w, h) = self.fonts.measure("serif14", &text);
            let dx = 60. + x as f32;
            let hint = p
                .spawn((
                    rect(
                        (dx + 23. - w / 2.).clamp(0., (W - w - 16.).max(0.)),
                        y - h - 14.,
                        w + 16.,
                        h + 10.,
                    ),
                    BackgroundColor(Color::srgba(0., 0., 0., 0.92)),
                    Visibility::Hidden,
                    ZIndex(2),
                    FocusPolicy::Pass,
                ))
                .with_children(|t| {
                    self.text(
                        t,
                        rect(8., 5., w, h),
                        text,
                        "serif14",
                        Color::WHITE,
                        JustifyContent::Center,
                    );
                })
                .id();
            let mut icon = p.spawn((
                UpgradeIcon(hint),
                Interaction::None,
                FocusPolicy::Block,
                ZIndex(0),
                rect(dx, y, 46., 46.),
                ImageNode {
                    color: DIM,
                    ..ImageNode::new(img)
                },
            ));
            if d.level > 1 {
                let name = format!("icons.num.small.{}", d.level);
                let (w, h) = self.atlas.size_or(&name, (0., 0.));
                if let Some(image) = self.atlas.image(&name, self.images) {
                    icon.with_children(|t| {
                        t.spawn((
                            rect(43. - w, 41. - h, w, h),
                            ImageNode::new(image),
                            FocusPolicy::Pass,
                        ));
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_tail_and_shifted_interpolation() {
        assert!(line(&[], 1, 10).is_empty());
        assert!(line(&[20], 20, 0).is_empty());
        assert_eq!(
            line(&[20], 20, 10),
            [Dot {
                x: 40,
                y: -42,
                w: 1044,
                h: 2
            }]
        );
        let dots = line(&[0, 100], 100, 418);
        assert_eq!(dots[0].x, 40);
        assert!(dots[0].w >= 525);
        assert_eq!(dots.last().unwrap().x + dots.last().unwrap().w, 1084);
        assert!(dots.last().unwrap().y < -440);
    }

    #[test]
    fn simultaneous_upgrades_follow_country_indices() {
        let mut world = sim::World::new(7, sim::Map::open(64, 64), vec![])
            .with_upgrades(sim::classgen::build_upgrades(&[], &[]));
        // upgrades.txt:7,9 — 500 кадров у обоих, в таблице сима порядок обратный.
        world.tick = 313;
        for sid in ["ausaca.1", "eurmil.1"] {
            let def = sim::upgrade::def_index(&world.upgrade_defs, 0, sid).unwrap();
            let up = &world.upgrade_defs[def as usize];
            assert_eq!(up.time_frames, 500);
            assert!(!up.is_done_at(312) && up.is_done_at(313));
            sim::upgrade::apply(&mut world, None, 0, def);
        }
        let items = ordered_upgrades(&world, 0);
        assert!(items
            .iter()
            .map(|(up, tick)| (up.sid.as_str(), *tick))
            .eq([("eurmil.1", 313), ("ausaca.1", 313)]));
    }

    #[test]
    fn swap_order_and_icon_limits() {
        let mut items = [('a', 5), ('b', 5), ('c', 1)];
        by_time(&mut items);
        assert_eq!(items, [('c', 1), ('b', 5), ('a', 5)]);
        assert_eq!(icon_x(50, 100, -100), 588);
        assert_eq!(icon_x(50, 100, 588), 590);
        assert_eq!(icon_x(100, 100, 1075), 1075);
    }
}
