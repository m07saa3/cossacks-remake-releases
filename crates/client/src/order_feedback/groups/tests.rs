use super::*;
use client::logic::{view_squads, view_units};
use sim::formation::FormationKind;
use sim::scenario::{self, CLASS_DRUMMER, CLASS_OFFICER, CLASS_PIKEMAN};
use sim::{Map, Order, OrderRequest, World};

fn press() -> Press {
    Press {
        at: (75., 70.),
        ray: client::logic::pick::Ray::vertical((75., 70.)),
        map_size: (128., 128.),
        use_stretch_radius: false,
        attack: true,
        dir_lock: false,
        locked_front: None,
    }
}

fn selection() -> (World, Vec<UnitId>) {
    let mut world = World::new(5, Map::open(128, 128), scenario::m1_classes());
    let mut selected = Vec::new();
    for (x, kind) in [(15, FormationKind::Line), (50, FormationKind::Square)] {
        let officer = world.spawn(0, CLASS_OFFICER, Map::tile_center(x, 18));
        let drummer = world.spawn(0, CLASS_DRUMMER, Map::tile_center(x, 19));
        let soldiers: Vec<_> = (0..36)
            .map(|i| world.spawn(0, CLASS_PIKEMAN, Map::tile_center(x + i % 6, 20 + i / 6)))
            .collect();
        selected.extend([officer, drummer]);
        selected.extend_from_slice(&soldiers);
        world.step(&[Command::FormSquad {
            officer,
            drummer,
            soldiers,
            kind,
        }]);
    }
    assert_eq!(world.squads.len(), 2);
    selected.extend((0..3).map(|i| world.spawn(0, CLASS_PIKEMAN, Map::tile_center(35 + i, 45))));
    (world, selected)
}

fn ground(selected: &[UnitId]) -> Command {
    orders::release_brush(selected, press().at, true, false, true, || panic!()).unwrap()
}

#[test]
fn mixed_preview_matches_world_and_shift_appends_once_per_member() {
    let (mut world, mut selected) = selection();
    let units = view_units(&world);
    let squads = view_squads(&world);
    selected.push(selected[0]);
    selected.push(UnitId {
        index: 1,
        generation: 999,
    });
    let cursor = (80., 70.);
    let shapes = press().shapes(&selected, &units, &squads, cursor);
    assert_eq!(shapes.len(), 3);
    assert_eq!(shapes[0].prev.slots.len(), 3);
    assert_ne!(shapes[1].prev.cols, shapes[2].prev.cols);
    assert_ne!(shapes[0].prev.step, shapes[1].prev.step);
    assert!(
        shapes[0].prev.center != shapes[1].prev.center
            && shapes[0].prev.center != shapes[2].prev.center
            && shapes[1].prev.center != shapes[2].prev.center
    );
    let issue = |shift| press().commands(ground(&selected), &units, &squads, cursor, shift);
    let commands = issue(false);
    let queued = issue(true);
    assert_eq!((commands.len(), queued.len()), (3, 3));
    world.step(&commands);
    let mut seen = BTreeSet::new();
    for (i, cmd) in commands.iter().enumerate() {
        let Command::Move {
            units: members,
            goal,
            dir,
            attack: true,
        } = cmd
        else {
            panic!()
        };
        let prev = &shapes[i].prev;
        assert_eq!(prev.center, (goal.x.to_num(), goal.y.to_num()));
        assert_eq!(prev.dir, (1., 0.));
        assert_eq!(*dir, V2::new(Fx::ONE, Fx::ZERO));
        assert!(
            matches!(&queued[i], Command::Enqueue { units, order: OrderRequest::Move { goal: g, dir: d, attack: true } }
            if units == members && g == goal && d == dir)
        );
        let mut slots = prev.slots.clone();
        for &id in members {
            assert!(seen.insert(id));
            let unit = world.unit(id).unwrap();
            let Order::Move {
                goal: p,
                field,
                dir: d,
                attack: true,
                ..
            } = unit.order
            else {
                panic!()
            };
            assert_eq!((field, d), (*goal, *dir));
            let actual = Vec2::new(p.x.to_num(), p.y.to_num());
            // Номинальная клетка до индивидуального разброса N-K121.
            let max = if i == 0 {
                0.0001
            } else {
                units[id.index as usize].radius * 0.55 + 0.0001
            };
            let slot = slots
                .iter()
                .position(|&s| actual.distance(s.into()) <= max)
                .expect("цель в своей маске");
            slots.swap_remove(slot);
        }
        assert!(slots.is_empty());
    }
    assert_eq!(seen.len(), 79);
    world.step(&queued);
    for id in seen {
        assert_eq!(sim::orders::len(world.unit(id).unwrap()), 2);
    }
}

#[test]
fn mesh_layers_include_all_groups_and_their_directions() {
    use super::super::{arrows, cells, fill_quads};
    use bevy::mesh::{Mesh, PrimitiveTopology};
    let (world, selected) = selection();
    let mut units = view_units(&world);
    let mut squads = view_squads(&world);
    // Сблизим отряды. При повороте на 90° разница фронтов должна сохраниться.
    for u in &mut units {
        if u.squad == Some(1) {
            u.x -= 25.;
        }
        u.facing = (0., 1.);
    }
    squads[0].dir = (0., 1.);
    squads[1].dir = (0.2, 0.98);
    let cursor = (80., 70.);
    let shapes = press().shapes(&selected, &units, &squads, cursor);
    let cfg = ofb::StretchCfg::default();
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, Default::default());
    for mark in [false, true] {
        fill_quads(&mut mesh, cells(&shapes, mark), 0.);
        assert_eq!(mesh.count_vertices(), 79 * 4);
    }
    fill_quads(&mut mesh, arrows(&shapes, &cfg), 0.);
    assert_eq!(mesh.count_vertices(), 3 * 4);
    let cmds = press().commands(ground(&selected), &units, &squads, cursor, false);
    let fronts: Vec<_> = arrows(&shapes, &cfg).map(|q| q.dir).collect();
    assert!(fronts[1].y > 0. && fronts[2].y < 0.);
    for (front, cmd) in fronts.into_iter().zip(cmds) {
        let Command::Move { dir, .. } = cmd else {
            panic!()
        };
        assert!(front.distance(Vec2::new(dir.x.to_num(), dir.y.to_num())) < 1e-6);
    }
}

#[test]
fn arrow_tip_matches_contour_for_each_group_without_flipping_marks() {
    use super::super::{arrows, cells, fill_quads};
    use bevy::mesh::{Mesh, PrimitiveTopology, VertexAttributeValues};
    let cfg = ofb::StretchCfg::default();
    let shapes = [(1., 0.), (-1., 0.), (0., 1.), (0., -1.), (0.6, 0.8)].map(|dir| Shape {
        prev: ofb::Preview {
            slots: vec![(3., 5.)],
            cols: 1,
            rows: 1,
            step: 1.,
            dir,
            center: (3., 5.),
        },
        mark: 0.25,
        attack: false,
    });
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, Default::default());
    fill_quads(&mut mesh, arrows(&shapes, &cfg), 0.);
    let VertexAttributeValues::Float32x3(pos) = mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap()
    else {
        panic!("expected 3D positions");
    };
    let VertexAttributeValues::Float32x2(uv) = mesh.attribute(Mesh::ATTRIBUTE_UV_0).unwrap() else {
        panic!("expected UV coordinates");
    };
    for (i, shape) in shapes.iter().enumerate() {
        let p = &shape.prev;
        let tip = Vec2::from(ofb::arrow_outline(&cfg, p.center, p.dir)[3]);
        let mut front = Vec2::ZERO;
        for k in 4 * i..4 * i + 4 {
            let [x, _, z] = pos[k];
            let point = Vec2::new(x, z);
            let v = uv[k][1];
            let depth = (tip - point).dot(p.dir.into());
            assert!((depth - (1. - v) * cfg.arrow_length).abs() < 1e-5);
            if v == 1. {
                front += point;
            }
        }
        assert!(tip.distance(front * 0.5) < 1e-5);
    }
    for mark in [false, true] {
        fill_quads(&mut mesh, cells(&shapes, mark), 0.);
        let VertexAttributeValues::Float32x2(uv) = mesh.attribute(Mesh::ATTRIBUTE_UV_0).unwrap()
        else {
            panic!("expected UV coordinates");
        };
        assert_eq!(uv[..4], [[0., 0.], [1., 0.], [1., 1.], [0., 1.]]);
    }
    fill_quads(&mut mesh, arrows(&[], &cfg), 0.);
    assert_eq!(mesh.count_vertices(), 3);
}

#[test]
fn short_drag_keeps_the_same_sample_in_preview_move_and_queue() {
    let (world, ids) = selection();
    let units = view_units(&world);
    let squads = view_squads(&world);
    let selected = &ids[76..];
    let p = press();
    let expected = Vec2::from_angle(27_f32.to_radians());
    let fixed = V2::new(Fx::from_num(expected.x), Fx::from_num(expected.y));
    for cursor in [(75.25, 70.13), (75.26, 70.13)] {
        let preview = p.shapes(selected, &units, &squads, cursor);
        assert_eq!(preview[0].prev.dir, expected.into());
        let issue = |shift| p.commands(ground(selected), &units, &squads, cursor, shift);
        assert!(matches!(issue(false).as_slice(), [Command::Move {dir, ..}] if *dir == fixed));
        assert!(matches!(issue(true).as_slice(),
            [Command::Enqueue {order: OrderRequest::Move {dir, ..}, ..}] if *dir == fixed));
    }
}

#[test]
fn single_drag_reaches_world_and_shift_without_changing_members() {
    for (squad, ctrl) in [(true, false), (true, true), (false, false), (false, true)] {
        let (mut world, ids) = selection();
        world.squads[0].dir = V2::new(Fx::ZERO, -Fx::ONE);
        let units = view_units(&world);
        let squads = view_squads(&world);
        let selected = if squad { &ids[..38] } else { &ids[76..] };
        let mut brush = super::super::OrderBrush::default();
        brush.start(Press {
            dir_lock: ctrl,
            locked_front: if ctrl {
                orders::current_front(selected, &units, &client::logic::squad_yaws(&world))
            } else {
                None
            },
            ..press()
        });
        let cursor = (80., 70.);
        let expected = if squad && ctrl { (0., -1.) } else { (1., 0.) };
        let shapes = brush
            .press
            .unwrap()
            .shapes(selected, &units, &squads, cursor);
        let [shape] = shapes.as_slice() else { panic!() };
        assert_eq!(shape.prev.dir, expected);
        let p = brush.finish().unwrap();
        let issue = |shift| p.commands(ground(selected), &units, &squads, cursor, shift);
        let commands = issue(false);
        let dir = V2::new(Fx::from_num(expected.0), Fx::from_num(expected.1));
        let goal = V2::new(Fx::from_num(75), Fx::from_num(70));
        assert!(matches!(commands.as_slice(),
            [Command::Move { units, goal: g, dir: d, attack: true }]
            if units == selected && *g == goal && *d == dir));
        let queued = issue(true);
        assert!(matches!(queued.as_slice(),
            [Command::Enqueue { units, order: OrderRequest::Move { goal: g, dir: d, attack: true } }]
            if units == selected && *g == goal && *d == dir));
        world.step(&commands);
        let mut slots = shape.prev.slots.clone();
        for &id in selected {
            let Order::Move {
                goal: point,
                field,
                dir: actual,
                ..
            } = world.unit(id).unwrap().order
            else {
                panic!()
            };
            assert_eq!((field, actual), (goal, dir));
            let pos = Vec2::new(point.x.to_num(), point.y.to_num());
            let tolerance = if squad {
                units[id.index as usize].radius * 0.55 + 0.0001
            } else {
                0.0001
            };
            let index = slots
                .iter()
                .position(|&slot| pos.distance(slot.into()) <= tolerance)
                .unwrap();
            slots.swap_remove(index);
        }
        assert!(slots.is_empty());
        world.step(&queued);
        assert!(selected
            .iter()
            .all(|&id| sim::orders::len(world.unit(id).unwrap()) == 2));
    }
}

#[test]
fn single_click_faces_from_center_or_cancels_even_when_locked() {
    let (world, ids) = selection();
    let mut units = view_units(&world);
    let squads = view_squads(&world);
    for u in &mut units {
        (u.x, u.y) = (20., 30.);
    }
    for selected in [&ids[..38], &ids[76..]] {
        for ctrl in [false, true] {
            let expected = if ctrl && selected.len() == 38 {
                (0., 1.)
            } else {
                (1., 0.)
            };
            for x in [20.25, 20.5] {
                let p = Press {
                    at: (x, 30.),
                    dir_lock: ctrl,
                    locked_front: (ctrl && selected.len() == 38).then_some((0., 1.)),
                    ..press()
                };
                let ground =
                    orders::release_brush(selected, p.at, false, false, false, || panic!())
                        .unwrap();
                let shapes = p.shapes(selected, &units, &squads, p.at);
                let cmds = p.commands(ground, &units, &squads, p.at, false);
                if x < 20.5 {
                    assert!(shapes.is_empty() && cmds.is_empty());
                } else {
                    assert_eq!(shapes[0].prev.dir, expected);
                    assert!(
                        matches!(cmds.as_slice(), [Command::Move{dir, attack:false, ..}]
                        if (dir.x.to_num(),dir.y.to_num()) == expected)
                    );
                }
            }
        }
    }
}

#[test]
fn object_keeps_its_command_unless_dragged() {
    let (world, selected) = selection();
    let units = view_units(&world);
    let squads = view_squads(&world);
    let cursor = (80., 70.);
    let mut pair = selected[..38].to_vec();
    pair.extend_from_slice(&selected[76..]);
    assert_eq!(press().shapes(&pair, &units, &squads, cursor).len(), 2);
    let cmd = orders::release_brush(&selected, press().at, false, true, false, || {
        Some(Command::Gather {
            units: selected.clone(),
            node: sim::NodeId::NONE,
        })
    })
    .unwrap();
    let cmds = press().commands(cmd, &units, &squads, press().at, false);
    assert!(matches!(cmds.as_slice(), [Command::Gather{units,..}] if units==&selected));
    let loose = &selected[76..];
    let cmd = orders::release_brush(
        loose,
        press().at,
        false,
        true,
        ofb::dragged(press().at, cursor),
        || panic!(),
    )
    .unwrap();
    let cmds = press().commands(cmd, &units, &squads, cursor, false);
    assert!(
        matches!(cmds.as_slice(), [Command::Move { dir, attack: false, .. }] if *dir == V2::new(Fx::ONE, Fx::ZERO))
    );
}

#[test]
fn row_threshold_chain_rotation_and_lock() {
    let (world, _) = selection();
    let squads = view_squads(&world);
    let group = |x| Group {
        squad: Some(&squads[0]),
        pos: Vec2::new(x, 0.),
        front: Vec2::Y,
        size: Vec2::new(4., 2.),
        dir: Vec2::Y,
        ..Default::default()
    };
    assert!(coherent(&[group(0.), group(19.)]));
    assert!(!coherent(&[group(0.), group(20.)]));
    assert!(coherent(&[group(0.), group(15.), group(30.)]));
    let mut pair = [group(-5.), group(5.)];
    arrange(&mut pair, Vec2::ZERO, Vec2::X, false);
    assert_eq!(pair[0].goal, Vec2::new(1., 5.));
    assert_eq!(pair[1].goal, Vec2::new(1., -5.));
    assert_eq!(pair[1].dir, Vec2::X);
    arrange(&mut pair, Vec2::ZERO, -Vec2::Y, false);
    assert_eq!(pair[1].goal, Vec2::new(5., 1.));
    assert_eq!(pair[1].dir, -Vec2::Y);
    arrange(&mut pair, Vec2::ZERO, Vec2::X, true);
    assert_eq!(pair[1].goal, Vec2::new(5., 1.));
    assert_eq!(pair[1].dir, Vec2::Y);
    arrange(&mut pair, Vec2::ZERO, -Vec2::Y, true);
    assert_eq!(pair[1].goal, Vec2::new(5., -1.));
    assert_eq!(pair[0].goal, Vec2::new(-5., -1.));
    assert_eq!(pair[1].dir, Vec2::Y);

    let mut row = [group(30.), group(0.), group(-30.)];
    arrange(&mut row, Vec2::ZERO, Vec2::Y, false);
    assert_eq!(
        row.map(|g| g.goal),
        [5. * Vec2::X, Vec2::ZERO, -5. * Vec2::X]
    );
    let mut wide = [group(-30.), group(0.), group(30.)];
    wide[0].size.x = 18.;
    wide[2].size.x = 18.;
    arrange(&mut wide, Vec2::ZERO, Vec2::Y, false);
    assert_eq!(
        wide.map(|g| g.goal),
        [-3. * Vec2::Y, Vec2::ZERO, -6. * Vec2::Y]
    );
}

// Два отряда, у каждого своя позиция. Вольные стоят в стороне от их центра.
fn mixed_gesture(press: Press, cursor: Point, separation: f32) -> Vec<Shape> {
    let (mut world, ids) = selection();
    let mut units = view_units(&world);
    let mut squads = view_squads(&world);
    for s in &mut squads {
        s.dir = (0., 1.);
    }
    for unit in &mut units {
        unit.facing = (0., 1.);
        if let Some(squad) = unit.squad {
            unit.x = 40. + (squad as f32 - 0.5) * separation;
            unit.y = 30.;
        }
    }
    let mut brush = super::super::OrderBrush::default();
    brush.start(press);
    let shapes = brush.press.unwrap().shapes(&ids, &units, &squads, cursor);
    let cmd = orders::release_brush(&ids, press.at, true, false, true, || panic!()).unwrap();
    let commands = brush
        .finish()
        .unwrap()
        .commands(cmd, &units, &squads, cursor, false);
    assert_eq!(commands.len(), shapes.len());
    world.step(&commands);
    for (shape, cmd) in shapes.iter().zip(commands) {
        let Command::Move {
            goal, dir, units, ..
        } = cmd
        else {
            panic!()
        };
        assert_eq!(world.map.clamp(goal), goal);
        assert_eq!(shape.prev.center, (goal.x.to_num(), goal.y.to_num()));
        assert_eq!(shape.prev.dir, (dir.x.to_num(), dir.y.to_num()));
        // На границе карты цель жеста остаётся на передней кромке, но
        // поле движения строится от проекции центра сетки (M4-mountain-route).
        // Размеры берём из клиентского предпросмотра независимо от ядра.
        // Шаг задаётся целым числом пикселей. Восстанавливаем его до
        // перевода в Fx, чтобы не занести погрешность f32 в точную проверку.
        let pitch_px = (shape.prev.step * 160.0 / 3.0).round() as i64;
        let step = sim::formation::px(pitch_px);
        let shift = V2::new(
            dir.x * step * shape.prev.cols as i64 / 2,
            dir.y * step * shape.prev.rows as i64 / 2,
        );
        let center = world.map.nearest_free(goal - shift, 16).unwrap();
        let anchor = world.map.clamp(center + shift);
        let expected_field = world.map.nearest_free(anchor, 16).unwrap();
        for id in units {
            let Order::Move {
                field, dir: actual, ..
            } = world.unit(id).unwrap().order
            else {
                panic!()
            };
            assert_eq!((field, actual), (expected_field, dir));
        }
    }
    shapes
}

#[test]
fn mixed_ctrl_uses_drag_in_rows_but_keeps_coherent_front_and_reflects_depth() {
    let p = Press {
        dir_lock: true,
        ..press()
    };
    let rows = mixed_gesture(p, (85., 70.), 30.);
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|s| s.prev.dir == (1., 0.)));
    let forward = mixed_gesture(p, (75., 75.), 10.);
    let reverse = mixed_gesture(p, (75., 65.), 10.);
    assert_eq!((forward.len(), reverse.len()), (3, 3));
    for (a, b) in forward.iter().zip(reverse) {
        assert_eq!(b.prev.dir, (0., 1.));
        assert_eq!(b.prev.center.0, a.prev.center.0);
        assert!(b.prev.center.1 < a.prev.center.1);
    }
}

#[test]
fn mixed_short_click_faces_from_squad_center_or_cancels() {
    let p = Press {
        at: (40.5, 30.),
        ..press()
    };
    let shapes = mixed_gesture(p, p.at, 30.);
    assert_eq!(shapes.len(), 3);
    assert!(shapes.iter().all(|s| s.prev.dir == (1., 0.)));
    let p = Press {
        at: (40.25, 30.),
        ..p
    };
    assert!(mixed_gesture(p, p.at, 30.).is_empty());
    assert_eq!(mixed_gesture(p, (40.25, 31.), 30.).len(), 3);
}

#[test]
fn mixed_reaction_radius_includes_the_boundary() {
    let (world, _) = selection();
    let squads = view_squads(&world);
    let groups = [
        Group {
            squad: Some(&squads[0]),
            pos: -Vec2::X,
            ..Default::default()
        },
        Group {
            squad: Some(&squads[1]),
            pos: Vec2::X,
            ..Default::default()
        },
        Group {
            pos: Vec2::splat(50.),
            ..Default::default()
        },
    ];
    assert_eq!(gesture_direction(&groups, Vec2::ZERO, Vec2::Y * 0.1), None);
    assert_eq!(
        gesture_direction(&groups, Vec2::ZERO, Vec2::Y * 0.125),
        Some(Vec2::Y)
    );
}

#[test]
fn mixed_cursor_and_targets_stay_on_map() {
    for (at, cursor) in [((0., 0.), (1., -10.)), ((128., 128.), (127., 140.))] {
        let shapes = mixed_gesture(Press { at, ..press() }, cursor, 30.);
        assert_eq!(shapes.len(), 3);
        assert!(shapes
            .iter()
            .all(|s| s.prev.dir == ((cursor.0 - at.0).signum(), 0.)));
    }
}
