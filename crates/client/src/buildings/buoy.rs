//! Качка буя порта. Цикл адресует трансформации, не кадры меша.
use super::*;
use std::path::Path;

pub(super) struct Motion {
    frames: Vec<Transform>,
    frame_ms: f64,
    roll: Quat,
}

impl Motion {
    pub(super) fn load(dir: &Path, model: &importer::UnitModel) -> Option<Self> {
        let sid = detail::BUOY;
        let object = importer::object_refs(dir, importer::RACE_MISC, sid).ok()?;
        // misc/bui.actor:3–7, aaf/bui.aaf:3. Нулевой кадр в idle не входит.
        let frame_ms = importer::actor::get(&object.actor_flat, "Interval")?
            .parse::<u32>()
            .ok()?;
        if frame_ms == 0 {
            return None;
        }
        let data = importer::load_transforms(dir, importer::RACE_MISC, sid).ok()?;
        let clip = model
            .cycles
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case("idle"))?;
        let cycle = data.get(clip.start as usize..=clip.end as usize)?;
        if cycle.is_empty() {
            return None;
        }
        let frames = cycle
            .iter()
            .map(|f| {
                // vat::to_bevy = (−X,Z,Y) — собственное вращение базиса (det = +1).
                // Векторная часть кватерниона переходит так же, скалярная остаётся.
                let [x, y, z, w] = f.rotation;
                Transform::from_translation(to_world(f.translation, model.scale.xyz).into())
                    .with_rotation(Quat::from_xyzw(-x, z, y, w).normalize())
            })
            .collect();
        // DefaultRollAngle (misc/bui.prop:43), мировая ориентация как у
        // объекта здания. Поворот порта компенсируем при привязке ниже.
        let angle = importer::actor::get(&object.prop, "DefaultRollAngle")?
            .parse()
            .ok()?;
        let d = sim::rotate::dir_from_roll(angle);
        let yaw = client::logic::yaw_from_dir(d.x.to_num(), d.y.to_num());
        Some(Self {
            frames,
            frame_ms: frame_ms.into(),
            roll: Quat::from_rotation_y(yaw + MESH_YAW_OFFSET),
        })
    }

    fn pose(&self, elapsed_ms: f64) -> Transform {
        // afpLinear: интерполируем смещение и нормализуем смесь поворотов.
        // Фазу начинаем на первом кадре idle при создании буя.
        let frame = (elapsed_ms.max(0.) / self.frame_ms) % self.frames.len() as f64;
        let i = frame as usize;
        let t = frame.fract() as f32;
        let a = self.frames[i];
        let b = self.frames[(i + 1) % self.frames.len()];
        Transform::from_translation(a.translation.lerp(b.translation, t))
            .with_rotation(a.rotation.lerp(b.rotation, t))
    }
}

pub(super) struct BuoyAssets {
    pub(super) body: BuildingAssets,
    pub(super) motion: Motion,
}

pub(super) struct Buoy {
    entity: Entity,
    anchor: Transform,
    started_ms: f64,
    color: u8,
    visible: bool,
}

// building.inc/ontagstates.inc:339–353 и doprogressorders.inc:96–103,202–213.
// Пока в очереди стоит заказ с нулевым
// прогрессом, место может быть занято и постройка ещё не началась.
fn visible(port: &sim::Building) -> bool {
    !(port.built && port.orders.first().is_some_and(|o| o.progress > 0))
}

impl Buoy {
    pub(super) fn update(
        &mut self,
        commands: &mut Commands,
        res: &mut BuildingRes,
        materials: &mut Assets<TintedMaterial>,
        port: &sim::Building,
        color: u8,
        now_ms: f64,
    ) {
        let Some(Some(a)) = res.buoy.get() else {
            return;
        };
        let mut entity = commands.entity(self.entity);
        if self.visible != visible(port) {
            self.visible = !self.visible;
            entity.insert(if self.visible {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            });
        }
        if self.visible {
            entity.insert(self.anchor * a.motion.pose(now_ms - self.started_ms));
        }
        if self.color != color {
            self.color = color;
            let mat = tinted(
                res,
                materials,
                a.body.texture.clone(),
                a.body.surface,
                color,
            );
            entity.insert(MeshMaterial3d(mat));
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn(
    commands: &mut Commands,
    res: &mut BuildingRes,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
    materials: &mut Assets<TintedMaterial>,
    dir: &GameDirRes,
    world: &sim::World,
    port: &sim::Building,
    parent: Entity,
    parent_transform: Transform,
    color: u8,
    now_ms: f64,
) -> Option<Box<Buoy>> {
    // building.inc/initial.inc:233–244, ontagstates.inc:95–110. Смена
    // точки сбора не двигает прикреплённый объект. Гладь — y = cOffsetY.
    let p = sim::naval::port_resource_point(&world.map, port.pos())?;
    let water = Vec3::new(
        p.x.to_num(),
        sim::map::water_field_y_offset().to_num(),
        p.y.to_num(),
    );
    let dir = dir.0.as_deref()?;
    let a = res
        .buoy
        .get_or_init(|| warm::build_buoy(dir, world.map_options().winter(), meshes, images))
        .as_ref()?;
    let anchor =
        GlobalTransform::from(Transform::from_translation(water).with_rotation(a.motion.roll))
            .reparented_to(&GlobalTransform::from(parent_transform));
    let pose = anchor * a.motion.pose(0.);
    let mesh = a.body.mesh.clone();
    let mat = tinted(
        res,
        materials,
        a.body.texture.clone(),
        a.body.surface,
        color,
    );
    let visible = visible(port);
    let entity = commands
        .spawn((
            GameEnt,
            ScaffoldEnt,
            Mesh3d(mesh),
            MeshMaterial3d(mat),
            pose,
            if visible {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            },
            ChildOf(parent),
        ))
        .id();
    Some(Box::new(Buoy {
        entity,
        anchor,
        started_ms: now_ms,
        color,
        visible,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port_world() -> sim::World {
        let mut map = sim::Map::open(64, 64);
        for y in 80..128 {
            for x in 0..128 {
                map.set_tag_both(x, y, sim::map::TAG_WATER);
            }
        }
        let mut port = sim::BuildingClass::simple("eurpor", 2000, sim::Footprint::rect(4, 4));
        port.usage = sim::building::USAGE_PORT;
        let mut world =
            sim::World::new(7, map, sim::scenario::m1_classes()).with_building_classes(vec![port]);
        world
            .place_building(0, 0, sim::Map::tile_center(32, 32))
            .unwrap();
        world
    }

    #[test]
    fn buoy_only_hides_after_production_starts() {
        let world = &mut port_world();
        let b = &mut world.buildings[0];
        b.built = false;
        assert!(visible(b));
        b.built = true;
        b.orders.push(sim::production::ProduceOrder {
            class: 0,
            amount: 1,
            restype: 0,
            progress: 0,
        });
        assert!(visible(b));
        b.orders[0].progress = 1;
        assert!(!visible(b));
        b.orders.clear();
        assert!(visible(b));
        assert!(sim::naval::port_resource_point(&sim::Map::open(64, 64), b.pos()).is_none());
    }

    #[test]
    fn buoy_idle_addresses_transform_list_instead_of_the_single_mesh() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let mut model = importer::load_model(&dir, importer::RACE_MISC, detail::BUOY).unwrap();
        assert_eq!(model.frame_count(), 1);
        assert_eq!(model.scale.xyz, [0.5; 3]);
        let motion = Motion::load(&dir, &model).unwrap();
        assert_eq!(motion.frame_ms, 11.);
        assert_eq!(motion.frames.len(), 280);
        // bui.tlf:3–4,561–562. В файле коэффициенты идут в порядке XYZW.
        for (time, x) in [
            (0., 0.000554795),
            (11., 0.000718049),
            (3069., 0.000554794),
            (3080., 0.000554795),
        ] {
            let pose = motion.pose(time);
            assert_eq!(pose.translation, Vec3::ZERO);
            assert!((pose.rotation.x - x).abs() < 1e-8);
            assert!(pose.rotation.is_normalized());
        }
        assert_eq!(motion.pose(0.), motion.pose(3080.));
        assert_ne!(motion.pose(0.), motion.pose(770.));
        assert_ne!(motion.pose(0.), motion.pose(5.5));
        model.cycles[0].end = 281;
        assert!(Motion::load(&dir, &model).is_none());
    }

    #[test]
    fn buoy_keeps_water_anchor_and_follows_owner_and_lifecycle() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let mut sim = port_world();
        let port = &sim.buildings[0];
        let shore = sim::naval::port_resource_point(&sim.map, port.pos()).unwrap();
        let pos = port.pos();
        let tr = Transform::from_xyz(pos.x.to_num(), 3., pos.y.to_num())
            .with_rotation(Quat::from_rotation_y(1.7));
        let mut scene = World::new();
        let parent = scene.spawn(tr).id();
        let mut res = BuildingRes::default();
        let mut materials = Assets::default();
        let mut buoy = spawn(
            &mut scene.commands(),
            &mut res,
            &mut Assets::default(),
            &mut Assets::default(),
            &mut materials,
            &GameDirRes(Some(dir)),
            &sim,
            port,
            parent,
            tr,
            1,
            300.,
        )
        .unwrap();
        scene.flush();
        let id = buoy.entity;
        let global = |scene: &World| tr * *scene.get::<Transform>(id).unwrap();
        let p = global(&scene);
        let target = Vec3::new(shore.x.to_num(), -0.5, shore.y.to_num());
        assert!(p.translation.distance(target) < 1e-5);
        let asset = res.buoy.get().unwrap().as_ref().unwrap();
        assert!(asset.body.texture.is_some());
        assert!((asset.motion.roll * Vec3::Z - Vec3::new(1., 0., -1.).normalize()).length() < 1e-5);
        let mat = scene
            .get::<MeshMaterial3d<TintedMaterial>>(buoy.entity)
            .unwrap()
            .0
            .clone();
        let b = &mut sim.buildings[0];
        b.built = true;
        b.orders.push(sim::production::ProduceOrder {
            class: 0,
            amount: 1,
            restype: 0,
            progress: 2,
        });
        buoy.update(&mut scene.commands(), &mut res, &mut materials, b, 2, 500.);
        scene.flush();
        assert_eq!(
            scene.get::<Visibility>(buoy.entity),
            Some(&Visibility::Hidden)
        );
        assert_ne!(
            scene
                .get::<MeshMaterial3d<TintedMaterial>>(buoy.entity)
                .unwrap()
                .0,
            mat
        );
        b.orders.clear();
        buoy.update(&mut scene.commands(), &mut res, &mut materials, b, 2, 1070.);
        scene.flush();
        assert_eq!(
            scene.get::<Visibility>(buoy.entity),
            Some(&Visibility::Inherited)
        );
        let after = global(&scene);
        assert!(after.translation.distance(target) < 1e-5);
        assert_ne!(after.rotation, p.rotation);
        scene.despawn(parent);
        assert!(scene.get_entity(buoy.entity).is_err());
    }

    #[test]
    #[ignore = "N-C70c: GPU и данные. Начало, качка, строительство, возврат, смена владельца"]
    fn buoy_views() {
        crate::render::vat_views::capture_views(2560, "_nc70c", |app| {
            app.add_systems(Startup, spawn_buoy_views);
        });
    }

    fn spawn_buoy_views(
        mut commands: Commands,
        mut meshes: ResMut<Assets<Mesh>>,
        mut images: ResMut<Assets<Image>>,
        mut materials: ResMut<Assets<TintedMaterial>>,
    ) {
        let dir = GameDirRes(Some(importer::find_game_dir(None).unwrap()));
        let mut res = BuildingRes::default();
        let mut sim = port_world();
        let b = &mut sim.buildings[0];
        b.built = true;
        let p = b.pos();
        let shore = sim::naval::port_resource_point(&sim.map, p).unwrap();
        let origin = Transform::from_xyz(p.x.to_num(), 0., p.y.to_num());
        let water = Vec3::new(
            shore.x.to_num(),
            sim::map::water_field_y_offset().to_num(),
            shore.y.to_num(),
        );
        for (i, time) in [0., 770., 1500., 3080., 3080.].into_iter().enumerate() {
            // Разнести копии одной сцены по горизонтали, водная плоскость на y=0.
            let offset = Vec3::X * ((i as f32 - 2.) * 2.5) - water;
            let parent = commands
                .spawn((
                    Transform::from_translation(origin.translation + offset),
                    Visibility::Inherited,
                ))
                .id();
            let mut buoy = spawn(
                &mut commands,
                &mut res,
                &mut meshes,
                &mut images,
                &mut materials,
                &dir,
                &sim,
                &sim.buildings[0],
                parent,
                origin,
                1,
                0.,
            )
            .unwrap();
            let b = &mut sim.buildings[0];
            if i == 2 {
                b.orders.push(sim::production::ProduceOrder {
                    class: 0,
                    amount: 1,
                    restype: 0,
                    progress: 1,
                });
            }
            buoy.update(
                &mut commands,
                &mut res,
                &mut materials,
                b,
                if i == 4 { 2 } else { 1 },
                time,
            );
            b.orders.clear();
        }
    }
}
