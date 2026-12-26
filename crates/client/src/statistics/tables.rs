//! showendgamestatistics.inc:350–578.
use super::*;
use crate::bitfont::BitText;

// showendgamestatistics.inc:374,521,556. MouseTrack=1 меняет только
// цвет текста (gui.script:1222–1223,1250). Цвета страны и заголовка
// заданы явно в разметке ShowUnitInList и от наведения не зависят.
#[derive(Component)]
struct ListRow {
    name: Entity,
    count: Option<Entity>,
}

#[derive(SystemParam)]
pub(super) struct Hover<'w, 's> {
    rows: Query<'w, 's, (&'static ListRow, &'static Interaction), Changed<Interaction>>,
    labels: Query<'w, 's, &'static mut BitText>,
    fallback: Query<'w, 's, &'static mut TextColor>,
}

impl Hover<'_, '_> {
    pub(super) fn update(&mut self) {
        for (row, interaction) in &self.rows {
            let color = if *interaction == Interaction::None {
                widgets::COMBOBOX_TEXT
            } else {
                widgets::COMBOBOX_TEXT_HOVER
            };
            for id in std::iter::once(row.name).chain(row.count) {
                if let Ok(mut label) = self.labels.get_mut(id) {
                    if label.color != color {
                        label.color = color;
                    }
                } else if let Ok(mut label) = self.fallback.get_mut(id) {
                    label.set_if_neq(TextColor(color));
                }
            }
        }
    }
}

const ORDER: [usize; 6] = [1, 0, 2, 3, 4, 5];
const RES: [&str; 6] = ["Еда", "Дерево", "Камень", "Золото", "Железо", "Уголь"];
const GROUPS: [(&str, &str); 4] = [
    ("listunits", "Воины"),
    ("listships", "Флот"),
    ("listartillery", "Артиллерия"),
    ("listbuildings", "Здания"),
];

fn number(v: i64) -> Option<String> {
    if v <= 0 {
        return None;
    }
    let mut s = v.to_string();
    let len = s.len();
    for n in [3, 6] {
        if len > n {
            s.insert(len - n, '.');
        }
    }
    Some(s)
}

fn economy(s: &sim::Statistics) -> [(&'static str, &'static str, &[i64; 6]); 8] {
    [
        ("restotal", "Всего добыто ресурсов", &s.res_total),
        ("resupgrades", "Потрачено на улучшения", &s.res_on_upgrade),
        ("resmines", "Потрачено на улучшение шахт", &s.res_on_mines),
        (
            "rescreateunits",
            "Потрачено на производство воинов",
            &s.res_on_units,
        ),
        (
            "rescraetebuildings",
            "Потрачено на здания",
            &s.res_on_buildings,
        ),
        (
            "resmaintain",
            "Потрачено на содержание воинов",
            &s.res_on_life,
        ),
        ("resmarketbuy", "Приобретено на рынке", &s.res_buy),
        ("resmarketsell", "Продано на рынке", &s.res_sell),
    ]
}

#[derive(Debug, PartialEq, Eq)]
enum Row<'a> {
    Heading(usize),
    Item(Option<u8>, &'a str, u32),
}

// В счётчиках World только индекс класса. Национальному зданию доверяем
// напрямую. Для общего SID берём ростер стороны или единственное совпадение.
// Если подходящих наций несколько и сторона не подходит, оставляем поле пустым.
fn prototype(sid: &str, nation: u8, known: Option<u8>) -> (Option<u8>, usize) {
    let ids = catalogue().units.get(sid).map_or(&[][..], Vec::as_slice);
    let cid = known.or_else(|| {
        if ids.iter().any(|v| v.0 == nation) {
            Some(nation)
        } else if ids.len() == 1 {
            Some(ids[0].0)
        } else {
            None
        }
    });
    let id = ids
        .iter()
        .find(|v| Some(v.0) == cid)
        .map_or(usize::MAX, |v| v.1);
    (cid, id)
}

fn rows(world: &sim::World, side: u8, lost: bool) -> Vec<Row<'_>> {
    let s = world.stat(side);
    let (units, buildings) = if lost {
        (&s.killed_units, &s.killed_buildings)
    } else {
        (&s.produced_units, &s.produced_buildings)
    };
    let mut items = Vec::new();
    let nation = world.player(side).nation;
    for (&i, &count) in units {
        let Some(c) = world.classes.get(i as usize).filter(|_| count > 0) else {
            continue;
        };
        let (cid, id) = prototype(&c.sid, nation, None);
        for (group, show) in [
            !c.is_water() && !c.is_artillery(),
            c.is_water(),
            c.is_artillery(),
        ]
        .into_iter()
        .enumerate()
        {
            if show {
                items.push((group, cid, id, c.sid.as_str(), count));
            }
        }
    }
    for (&i, &count) in buildings {
        let Some(c) = world.building_classes.get(i as usize).filter(|_| count > 0) else {
            continue;
        };
        let (cid, id) = prototype(&c.sid, nation, c.cid);
        items.push((3, cid, id, c.sid.as_str(), count));
    }
    items.sort_by_key(|&(group, cid, id, ..)| (group, cid.unwrap_or(u8::MAX), id));
    let mut out = Vec::new();
    let mut last = None;
    for (group, cid, _, sid, count) in items {
        if last != Some(group) {
            out.push(Row::Heading(group));
            last = Some(group);
        }
        out.push(Row::Item(cid, sid, count));
    }
    out
}

impl View<'_> {
    // gui.script:1907–1908. Здесь ширина шапки превышает ширину
    // skin.header.l, поэтому одного обрезанного прямоугольника мало.
    fn heading(&mut self, p: &mut ChildSpawnerCommands, y: f32) {
        let (tw, h) = self.atlas.size_or(widgets::SKIN_HEADER_L, (942., 32.));
        let Some(img) = self.atlas.image(widgets::SKIN_HEADER_L, self.images) else {
            widgets::spawn_skin_head(p, self.atlas, self.images, (60., y), 1121., 1.);
            return;
        };
        for tile in widgets::tile_layout(1121., tw) {
            let w = tw * tile.scale;
            p.spawn((
                rect(60. + tile.offset, y, w, h),
                ImageNode {
                    rect: Some(Rect::new(0., 0., w, h)),
                    ..ImageNode::new(img.clone())
                },
            ));
        }
        if let Some(end) = self.atlas.image(widgets::SKIN_HEADER_R, self.images) {
            let (w, h) = self.atlas.size_or(widgets::SKIN_HEADER_R, (19., 32.));
            p.spawn((rect(1181. - w, y, w, h), ImageNode::new(end)));
        }
    }

    pub(super) fn tables(&mut self, p: &mut ChildSpawnerCommands, players: &[u8], slot: usize) {
        use JustifyContent::{Center, Start};
        let selected = players
            .iter()
            .copied()
            .find(|&s| s as usize == slot)
            .or_else(|| players.first().copied());
        widgets::spawn_skin_window(p, self.atlas, self.images, (60., 96.), (220., 228.), 1.);
        for y in [64., 324.] {
            self.heading(p, y);
        }
        self.text(
            p,
            rect(71., 65., 210., 32.),
            self.label("players", "Игроки"),
            FONT,
            TEXT,
            Start,
        );
        for (n, &s) in players.iter().enumerate() {
            let y = 106. + 25. * n as f32;
            let selected = selected == Some(s);
            let mut player = p.spawn((
                Button,
                StatsAction::Player(s as usize),
                rect(62., y, 237., 25.),
            ));
            if selected {
                player.insert(BackgroundColor(Color::srgba(1., 0.8, 0.5, 0.22)));
            }
            player.with_children(|t| {
                t.spawn((rect(10., 9., 8., 8.), self.key_color(s)));
                let name = self.text(
                    t,
                    rect(26., 0., 200., 25.),
                    self.name(s),
                    FONT,
                    widgets::COMBOBOX_TEXT,
                    Start,
                );
                let row = t.target_entity();
                t.commands()
                    .entity(row)
                    .insert(ListRow { name, count: None });
            });
        }
        let empty = sim::Statistics::default();
        let stat = selected.map_or(&empty, |s| self.world.stat(s));
        let column = |i: usize| 637. + 87. * i as f32;
        for (i, j) in ORDER.into_iter().enumerate() {
            self.text(
                p,
                rect(column(i), 65., 87., 31.),
                self.atlas.gui_text(&format!("restype.{}", j + 1), RES[j]),
                FONT,
                TEXT,
                Center,
            );
        }
        let h = self.fonts.char_height(FONT).max(16.) + 4.;
        for (k, (key, title, amounts)) in economy(stat).into_iter().enumerate() {
            let y = 108. + k as f32 * h;
            self.text(
                p,
                rect(297., y, 674., h),
                self.label(key, title),
                FONT,
                TEXT,
                Start,
            );
            for (i, j) in ORDER.into_iter().enumerate() {
                if let Some(value) = number(amounts[j]) {
                    self.text(p, rect(column(i), y, 87., h), value, FONT, TEXT, Center);
                }
            }
        }
        for (lost, key, title) in [
            (false, "listunitscreated", "Список произведенных воинов"),
            (true, "listunitslost", "Список потерянных воинов"),
        ] {
            self.text(
                p,
                rect(if lost { 602. } else { 60. }, 325., 542., 32.),
                self.label(key, title),
                FONT,
                TEXT,
                Center,
            );
            if let Some(s) = selected {
                self.list(p, lost, &rows(self.world, s, lost));
            }
        }
    }

    fn list(&mut self, p: &mut ChildSpawnerCommands, lost: bool, items: &[Row]) {
        const STEP: f32 = 25.;
        let viewport = 11. * STEP;
        let height = items.len() as f32 * STEP;
        let x = if lost { 629. } else { 56. };
        let mut bounds = rect(x, 358., 550., viewport);
        bounds.overflow = Overflow::clip();
        let mut list = p.spawn((bounds, FocusPolicy::Block));
        let arrow = self
            .atlas
            .size_or(widgets::SCROLLER_BTN_UP, widgets::SCROLLER_ARROW_SIZE)
            .1;
        let thumb = self
            .atlas
            .size_or(widgets::SCROLLER_BTN, widgets::SCROLLER_THUMB_SIZE)
            .1;
        if height > viewport {
            list.insert((
                widgets::ScrollLayer {
                    parent: if lost { "killed" } else { "created" },
                    height,
                    viewport,
                    horizontal: None,
                    vertical: Some(widgets::ScrollBar {
                        visible: true,
                        tag: STEP,
                        height: viewport - 2. * arrow,
                        arrow,
                        thumb,
                    }),
                },
                widgets::LayerPosition(0.),
            ));
        }
        list.with_children(|layer| {
            layer
                .spawn((widgets::LayerContent, rect(0., 0., 524., height)))
                .with_children(|t| {
                    for (n, row) in items.iter().enumerate() {
                        let y = n as f32 * STEP;
                        let mut field = |x, w, text, color| {
                            self.text(
                                t,
                                rect(x, y, w, STEP),
                                text,
                                FONT,
                                color,
                                JustifyContent::Start,
                            )
                        };
                        match *row {
                            Row::Heading(group) => {
                                let (key, title) = GROUPS[group];
                                field(
                                    12.,
                                    500.,
                                    format!("              {}", self.label(key, title)),
                                    Color::WHITE,
                                );
                            }
                            Row::Item(cid, sid, count) => {
                                if let Some(c) = cid {
                                    field(
                                        12.,
                                        150.,
                                        crate::lobby::nation_label(self.atlas, c),
                                        Color::srgb_u8(120, 96, 64),
                                    );
                                }
                                let name = field(
                                    162.,
                                    330.,
                                    self.atlas.unit_name(sid),
                                    widgets::COMBOBOX_TEXT,
                                );
                                let count =
                                    field(492., 32., format!(" {count}"), widgets::COMBOBOX_TEXT);
                                t.spawn((
                                    rect(0., y, 524., STEP),
                                    Interaction::None,
                                    FocusPolicy::Pass,
                                    ListRow {
                                        name,
                                        count: Some(count),
                                    },
                                ));
                            }
                        }
                    }
                });
            if height > viewport {
                widgets::spawn_scroller(
                    layer,
                    self.atlas,
                    self.images,
                    (550. - widgets::SCROLLER_WIDTH, arrow),
                    viewport - arrow,
                    0.,
                    widgets::LayerStep(-STEP),
                    widgets::LayerStep(STEP),
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn losses_group_own_classes_by_prototype() {
        let mut c = sim::scenario::m1_classes().remove(0);
        c.sid = "peaaus".into();
        let mut w = sim::World::new(5, sim::Map::open(32, 32), vec![c]);
        w.set_nation(3, 0);
        let a = w.spawn(3, 0, sim::Map::tile_center(2, 3));
        w.spawn(3, 0, sim::Map::tile_center(2, 4));
        w.kill(a);
        assert_eq!(
            rows(&w, 3, true),
            [Row::Heading(0), Row::Item(Some(0), "peaaus", 1)]
        );
        assert_eq!(
            rows(&w, 3, false),
            [Row::Heading(0), Row::Item(Some(0), "peaaus", 2)]
        );
        assert!(rows(&w, 0, true).is_empty());
    }
    #[test]
    fn resource_columns_and_digits() {
        let s = sim::Statistics {
            res_total: [2, 1, 3, 4, 5, 6],
            ..default()
        };
        let values = economy(&s)[0].2;
        assert_eq!(ORDER.map(|i| values[i]), [1, 2, 3, 4, 5, 6]);
        assert_eq!(number(-1), None);
        assert_eq!(number(0), None);
        assert_eq!(number(999), Some("999".into()));
        assert_eq!(number(1000), Some("1.000".into()));
        assert_eq!(number(1234567), Some("1.234.567".into()));
    }
}
