//! Колесо над GUI — common.inc/onmousewheel.inc:109–284.
use super::*;
use bevy::ecs::system::SystemParam;
use bevy::ui::{CalculatedClip, FocusPolicy, UiStack};

#[derive(Clone, Copy)]
pub struct ScrollBar {
    pub visible: bool,
    pub tag: f32,
    pub height: f32,
    pub arrow: f32,
    pub thumb: f32,
}

#[derive(Component)]
pub struct ScrollLayer {
    pub parent: &'static str,
    pub height: f32,
    /// Видимая длина содержимого вдоль оси прокрутки.
    pub viewport: f32,
    pub vertical: Option<ScrollBar>,
    pub horizontal: Option<ScrollBar>,
}

impl ScrollLayer {
    // onmousewheel.inc:186–193. Только отсутствие VScroll допускает HScroll.
    fn bar(&self) -> Option<ScrollBar> {
        self.vertical.or_else(|| {
            if self.horizontal.is_some() {
                debug!("No VScroll on mouse wheel, but HScroll found");
            }
            self.horizontal
        })
    }

    // onmousewheel.inc:208–231. В дереве Bevy стрелки и бегунок — соседи
    // контента. Передаём число его детей без служебных _hs и _vs.
    fn step(&self, bar: ScrollBar, rows: usize, ctrl: bool) -> f32 {
        let step = if bar.tag != 0.0 {
            bar.tag
        } else {
            match self.parent {
                "name" | "news" => 22.0,
                "descr" => 16.0,
                "map_description_container" | "backsettings" => 20.0,
                _ if rows > 0 => self.height / rows as f32,
                _ => {
                    warn!(
                        "{}: нет шага прокрутки, высоты {}/{}, детей {}",
                        self.parent,
                        self.height,
                        bar.height,
                        rows + 2
                    );
                    0.0
                }
            }
        };
        if ctrl {
            step * 10.0
        } else {
            step
        }
    }

    fn range(&self, bar: ScrollBar) -> f32 {
        self.height - (bar.height + 2.0 * bar.arrow)
    }

    fn advance(&self, bar: ScrollBar, pos: f32, step: f32, delta: f32) -> f32 {
        let range = self.range(bar);
        if self.height == 0.0 || self.height == bar.height || range <= 0.0 || step == 0.0 {
            return pos;
        }
        // Сетка меняется при нажатии Ctrl. Округляется уже смещённая
        // позиция (onmousewheel.inc:117–122,235–244).
        let k = step / range;
        let next = if delta < 0.0 { pos + k } else { pos - k };
        ((next / k).round_ties_even() * k).clamp(0.0, 1.0)
    }
}

#[derive(Component)]
pub struct LayerPosition(pub f32);
#[derive(Component)]
pub struct LayerContent;
#[derive(Component)]
pub struct LayerStep(pub f32);

#[derive(SystemParam)]
pub struct WheelHit<'w, 's> {
    stack: Res<'w, UiStack>,
    #[allow(clippy::type_complexity)]
    nodes: Query<
        'w,
        's,
        (
            &'static ComputedNode,
            &'static UiGlobalTransform,
            &'static InheritedVisibility,
            Option<&'static CalculatedClip>,
            Option<&'static FocusPolicy>,
            Option<&'static ScrollLayer>,
            Has<ComboScroll>,
        ),
    >,
    parents: Query<'w, 's, &'static ChildOf>,
    children: Query<'w, 's, &'static Children>,
}

impl WheelHit<'_, '_> {
    fn inside(&self, id: Entity, cursor: Vec2) -> bool {
        let Ok((node, tf, vis, clip, ..)) = self.nodes.get(id) else {
            return false;
        };
        if !vis.get() || clip.is_some_and(|c| !c.clip.contains(cursor)) {
            return false;
        }
        rect_hit(node, tf, cursor)
    }

    fn child_layer(&self, id: Entity, cursor: Vec2) -> Option<Entity> {
        if self.nodes.get(id).is_ok_and(|(.., layer, _)| {
            layer
                .and_then(|l| l.vertical)
                .is_some_and(|bar| bar.visible)
        }) && self.inside(id, cursor)
        {
            return Some(id);
        }
        self.children
            .get(id)
            .ok()?
            .iter()
            .find_map(|child| self.child_layer(child, cursor))
    }

    fn target(&self, cursor: Vec2) -> Option<Entity> {
        let hit = self.stack.uinodes.iter().rev().copied().find(|id| {
            self.nodes
                .get(*id)
                .is_ok_and(|(.., policy, _, _)| policy == Some(&FocusPolicy::Block))
                && self.inside(*id, cursor)
        })?;
        // :124–167,177–179. Включая сам hit, сперва вниз по индексам,
        // затем вверх до первого слоя или списка, без проверки полосы.
        self.child_layer(hit, cursor).or_else(|| {
            std::iter::once(hit)
                .chain(self.parents.iter_ancestors(hit))
                .find(|id| {
                    self.nodes
                        .get(*id)
                        .is_ok_and(|(.., layer, list)| layer.is_some() || list)
                })
        })
    }
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub fn scroll_widgets(
    mut wheel: MessageReader<bevy::input::mouse::MouseWheel>,
    keys: Res<ButtonInput<KeyCode>>,
    windows: Query<&Window>,
    hit: WheelHit,
    mut lists: Query<(Entity, &Children, &mut ComboScroll)>,
    mut layers: Query<(Entity, &ScrollLayer, &Children, &mut LayerPosition)>,
    arrows: Query<(&ChildOf, &ComboStep, &Interaction), Changed<Interaction>>,
    layer_arrows: Query<(&ChildOf, &LayerStep, &Interaction), Changed<Interaction>>,
    mut elements: Query<(
        &mut Node,
        Option<&ComboRow>,
        Has<ScrollThumb>,
        Has<LayerContent>,
    )>,
) {
    if layers.is_empty() && lists.is_empty() {
        wheel.clear();
        return;
    }
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    let target = if wheel.is_empty() {
        None
    } else {
        windows
            .iter()
            .next()
            .and_then(Window::physical_cursor_position)
            .and_then(|c| hit.target(c))
    };
    for (id, layer, children, mut position) in &mut layers {
        let Some(bar) = layer.bar() else { continue };
        // Сетка :235 использует полосу с двумя стрелками, но на упоре
        // содержимое доезжает до края окна. N-C92: 10/20 делений
        // сдвигают таблицу на 203/405 px, бегунок на 41/82 из 317.
        let range = layer.height - layer.viewport;
        if range <= 0.0 || layer.range(bar) <= 0.0 {
            continue;
        }
        let mut pos = position.0;
        if target == Some(id) {
            let rows = children
                .iter()
                .find(|e| elements.get(*e).is_ok_and(|(.., content)| content))
                .and_then(|e| hit.children.get(e).ok())
                .map_or(0, |c| c.len());
            let step = layer.step(bar, rows, ctrl);
            for ev in wheel.read() {
                pos = layer.advance(bar, pos, step, ev.y);
            }
        }
        for (parent, step, it) in &layer_arrows {
            if parent.parent() == id && *it == Interaction::Pressed {
                pos = (pos + step.0 / range).clamp(0.0, 1.0);
            }
        }
        if pos != position.0 {
            position.0 = pos;
        }
        if !position.is_changed() {
            continue;
        }
        // Перемещаем готовое содержимое. После layout Bevy пересчитывает
        // hover и без движения мыши, включая клип панели (:247–249).
        for child in children {
            let Ok((mut node, _, thumb, content)) = elements.get_mut(*child) else {
                continue;
            };
            let offset = if content {
                -(pos * range).round()
            } else if thumb {
                // Нижняя стрелка внутри дорожки (gui.script:791–794).
                bar.arrow + (pos * (bar.height - bar.thumb - bar.arrow).max(0.0)).round()
            } else {
                continue;
            };
            if layer.vertical.is_some() {
                node.top = Val::Px(offset);
            } else {
                node.left = Val::Px(offset);
            }
        }
    }
    for (id, children, mut list) in &mut lists {
        let mut start = list.start;
        if target == Some(id) {
            for ev in wheel.read() {
                start = list_wheel(start, list.count, ev.y > 0.0, ctrl);
            }
        }
        for (parent, step, it) in &arrows {
            if parent.parent() == id && *it == Interaction::Pressed {
                start = list_wheel(start, list.count, !step.0, false);
            }
        }
        if start == list.start {
            continue;
        }
        list.start = start;
        for child in children {
            let Ok((mut elem, row, thumb, _)) = elements.get_mut(*child) else {
                continue;
            };
            if let Some(row) = row {
                elem.display = if (start..start + list.visible).contains(&row.index) {
                    Display::Flex
                } else {
                    Display::None
                };
            } else if thumb {
                // gui.script:979–988. step = visible − 1.
                elem.top = Val::Px(
                    list.arrow_h
                        + scroller_thumb_y(
                            list.track_h,
                            list.thumb_h,
                            start,
                            list.count,
                            list.visible,
                        ),
                );
            }
        }
    }
    wheel.clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::input::mouse::{MouseScrollUnit, MouseWheel};

    const BAR: ScrollBar = ScrollBar {
        height: 158.,
        arrow: 21.,
        thumb: 29.,
        visible: true,
        tag: 0.,
    };

    fn layer() -> ScrollLayer {
        ScrollLayer {
            parent: "backsettings",
            height: 600.,
            viewport: 200.,
            vertical: Some(BAR),
            horizontal: None,
        }
    }

    #[test]
    fn wheel_layer_grid_tag_parent_and_children() {
        let mut l = layer();
        for (parent, px) in [
            ("name", 22.),
            ("news", 22.),
            ("descr", 16.),
            ("map_description_container", 20.),
            ("backsettings", 20.),
        ] {
            l.parent = parent;
            assert_eq!(l.step(BAR, 3, false), px);
            assert_eq!(l.step(BAR, 3, true), px * 10.);
            assert_eq!(l.step(ScrollBar { tag: 12., ..BAR }, 3, true), 120.);
        }
        l.parent = "other";
        assert_eq!(l.step(BAR, 4, false), 150.);
        assert_eq!(l.step(BAR, 0, true), 0.);
        assert_eq!(l.advance(BAR, 0.2, 0., -1.), 0.2);
        assert_eq!(l.advance(BAR, 0.05, 200., -1.), 0.5);
        assert_eq!(l.advance(BAR, 0., 20., 1.), 0.);
        assert_eq!(l.advance(BAR, 1., 20., -1.), 1.);
        for h in [0., BAR.height, 200.] {
            l.height = h;
            assert_eq!(l.advance(BAR, 0., 20., -1.), 0.);
        }
    }

    // Геометрия задана уже после layout. Стек снизу вверх, координаты
    // физических пикселей; настоящие сообщения и системы Bevy.
    fn rect() -> impl Bundle {
        (
            Node::default(),
            ComputedNode {
                size: Vec2::splat(100.),
                ..default()
            },
            UiGlobalTransform::from_xy(60., 60.),
            InheritedVisibility::VISIBLE,
        )
    }

    fn send(app: &mut App, xy: (f32, f32), events: &[f32]) {
        let world = app.world_mut();
        let (window, mut w) = world
            .query::<(Entity, &mut Window)>()
            .single_mut(world)
            .unwrap();
        w.set_cursor_position(Some(xy.into()));
        for &y in events {
            world.write_message(MouseWheel {
                unit: MouseScrollUnit::Pixel,
                x: 0.,
                y,
                window,
                phase: bevy::input::touch::TouchPhase::Moved,
            });
        }
        app.update();
    }

    #[test]
    fn wheel_routes_down_then_up_and_moves_only_one_widget() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .add_message::<MouseWheel>()
            .add_systems(Update, scroll_widgets);
        let world = app.world_mut();
        world.spawn(Window::default());
        let list = world
            .spawn((
                rect(),
                FocusPolicy::Block,
                ComboScroll {
                    start: 0,
                    count: 61,
                    visible: 9,
                    arrow_h: 21.,
                    track_h: 183.,
                    thumb_h: 29.,
                },
            ))
            .id();
        let panel = world
            .spawn((rect(), FocusPolicy::Block, ChildOf(list)))
            .id();
        let first = world
            .spawn((rect(), layer(), LayerPosition(0.), ChildOf(panel)))
            .id();
        let content = world
            .spawn((Node::default(), LayerContent, ChildOf(first)))
            .id();
        let thumb = world
            .spawn((Node::default(), ScrollThumb, ChildOf(first)))
            .id();
        let second = world
            .spawn((rect(), layer(), LayerPosition(0.), ChildOf(panel)))
            .id();
        world.spawn((Node::default(), LayerContent, ChildOf(second)));
        let mask = world.spawn((rect(), FocusPolicy::Block)).id();
        world.insert_resource(UiStack {
            uinodes: vec![list, panel, first, second, mask],
            ..default()
        });
        let pos = |app: &App, id| app.world().get::<LayerPosition>(id).unwrap().0;
        send(&mut app, (10., 10.), &[-1.]);
        assert_eq!(pos(&app, first), 0.);
        app.world_mut().resource_mut::<UiStack>().uinodes.pop();
        send(&mut app, (110., 50.), &[-1.]);
        send(&mut app, (50., 110.), &[-1.]);
        assert_eq!(pos(&app, first), 0.);
        // После упора событие вниз не теряется при нулевой сумме дельт.
        send(&mut app, (10., 10.), &[0.2, -0.2]);
        assert_eq!(pos(&app, first), 0.05);
        assert_eq!(pos(&app, second), 0.);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::ControlRight);
        send(&mut app, (99., 99.), &[-80.]);
        assert_eq!(
            app.world().get::<Node>(content).unwrap().top,
            Val::Px(-200.)
        );
        assert_eq!(app.world().get::<Node>(thumb).unwrap().top, Val::Px(75.));
        // При скрытых VScroll идём вверх до списка. При наведении
        // на кнопку внутри слоя без VScroll используется HScroll.
        for id in [first, second] {
            let mut l = app.world_mut().get_mut::<ScrollLayer>(id).unwrap();
            l.vertical = None;
            l.horizontal = Some(BAR);
        }
        send(&mut app, (50., 50.), &[-1.]);
        assert_eq!(app.world().get::<ComboScroll>(list).unwrap().start, 3);
        let btn = app
            .world_mut()
            .spawn((Button, rect(), ChildOf(content)))
            .id();
        app.world_mut().resource_mut::<UiStack>().uinodes.push(btn);
        send(&mut app, (50., 50.), &[-1.]);
        assert_eq!(
            app.world().get::<Node>(content).unwrap().left,
            Val::Px(-400.)
        );
        assert_eq!(app.world().get::<Node>(thumb).unwrap().left, Val::Px(129.));
        assert_eq!(app.world().get::<ComboScroll>(list).unwrap().start, 3);
    }
}
