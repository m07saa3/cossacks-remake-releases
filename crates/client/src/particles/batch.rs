//! Четыре пакета на все видимые эффекты. Рисунок создаётся на клиенте при
//! первом событии. Положение вершин уже в мировых координатах.

use crate::GameEnt;
use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::NoFrustumCulling,
    light::{NotShadowCaster, NotShadowReceiver},
    mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology},
    pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline},
    prelude::*,
    render::render_resource::{
        AsBindGroup, CompareFunction, Extent3d, RenderPipelineDescriptor,
        SpecializedMeshPipelineError, TextureDimension, TextureFormat,
    },
};

const RIBBONS: usize = 2;
const RINGS: usize = 3;
const LAYERS: usize = 4;

// source.pfx:1749,1786,2322 — ленты без ZTest, :1644,1713 — оба слоя expflash.
// Видимость по туману проверяется до построения геометрии.
#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
pub(crate) struct RibbonOverlay {}

impl MaterialExtension for RibbonOverlay {
    fn specialize(
        _: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        _: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(depth) = &mut descriptor.depth_stencil {
            depth.depth_compare = Some(CompareFunction::Always);
            depth.depth_write_enabled = Some(false);
        }
        Ok(())
    }
}

pub(crate) type RibbonMaterial = ExtendedMaterial<StandardMaterial, RibbonOverlay>;

#[derive(Default)]
struct Quads {
    pos: Vec<[f32; 3]>,
    uv: Vec<[f32; 2]>,
    tint: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl Quads {
    fn quad(&mut self, p: Vec3, x: Vec3, y: Vec3, color: [f32; 4]) {
        let i = self.pos.len() as u32;
        self.pos
            .extend([p - x + y, p - x - y, p + x - y, p + x + y].map(|v| v.to_array()));
        self.uv.extend([[0., 0.], [0., 1.], [1., 1.], [1., 0.]]);
        self.tint.extend([color; 4]);
        self.indices.extend([i, i + 1, i + 2, i, i + 2, i + 3]);
    }
    fn mesh(self) -> Mesh {
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.pos);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uv);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.tint);
        mesh.insert_indices(Indices::U32(self.indices));
        mesh
    }
}

pub(super) struct Batch {
    right: Vec3,
    up: Vec3,
    normal: Vec3,
    layers: [Quads; LAYERS],
}
impl Batch {
    pub(super) fn new(camera: &Transform) -> Self {
        let right = *camera.right() * 0.5;
        let up = *camera.up() * 0.5;
        Self {
            right,
            up,
            normal: right.cross(up),
            layers: default(),
        }
    }
    pub(super) fn glint(&mut self, p: Vec3, size: f32, a: f32) {
        self.glint_rect(p, Vec2::splat(size), a);
    }

    pub(super) fn glint_rect(&mut self, p: Vec3, size: Vec2, a: f32) {
        self.layers[1].quad(
            p,
            self.right * size.x,
            self.up * size.y,
            [3.4, 1.45, 0.46, a],
        );
    }

    pub(super) fn flare(&mut self, p: Vec3, size: f32) {
        // Аддитивное свечение без проверки глубины уже есть у лент.
        // Тёплый тон свой, альфа material.mat:411.
        self.layers[RIBBONS].quad(p, self.right * size, self.up * size, [3.4, 1.45, 0.46, 0.1]);
    }

    pub(super) fn ring(&mut self, p: Vec3, size: f32, a: f32) {
        self.layers[RINGS].quad(p, self.right * size, self.up * size, [1., 1., 1., a]);
    }
    pub(super) fn ember(&mut self, pos: Vec3, alpha: f32) {
        self.layers[1].quad(
            pos,
            self.right * 0.1024,
            self.up * (0.1024 * 1.5),
            [5.0, 1.5, 0.22, alpha],
        );
    }

    /// Лента развёрнута поперёк направления на экране. Поперечный
    /// профиль берём из центрального среза своего свечения, без повтора.
    pub(super) fn ribbon(
        &mut self,
        start: Vec3,
        end: Vec3,
        width: f32,
        color: [f32; 4],
        fade: [f32; 2],
    ) {
        let Some(axis) = self.normal.cross(end - start).try_normalize() else {
            return;
        };
        let r = axis * (width * 0.5);
        let q = &mut self.layers[RIBBONS];
        let i = q.pos.len() as u32;
        q.pos
            .extend([start - r, start + r, end + r, end - r].map(|p| p.to_array()));
        q.uv.extend([[0.5, 0.], [0.5, 1.], [0.5, 1.], [0.5, 0.]]);
        let tint = |k| [color[0], color[1], color[2], color[3] * k];
        q.tint
            .extend([tint(fade[0]), tint(fade[0]), tint(fade[1]), tint(fade[1])]);
        q.indices.extend([i, i + 1, i + 2, i, i + 2, i + 3]);
    }
    pub(super) fn puff(&mut self, p: Vec3, size: Vec2, angle: f32, tint: [f32; 3], a: f32) {
        let (s, c) = angle.sin_cos();
        self.layers[0].quad(
            p,
            (self.right * c + self.up * s) * size.x,
            (self.up * c - self.right * s) * size.y,
            [tint[0], tint[1], tint[2], a],
        );
    }
    #[cfg(test)]
    pub(super) fn flash_quad(&self) -> Option<(f32, f32)> {
        [RIBBONS, RINGS].into_iter().find_map(|index| {
            let q = &self.layers[index];
            let alpha = q.tint.first()?[3];
            Some((Vec3::from(q.pos[0]).distance(q.pos[3].into()), alpha))
        })
    }
    #[cfg(test)]
    pub(super) fn counts(&self) -> [usize; 2] {
        let [smoke, glow, ribbons, rings] = self.layers.each_ref().map(|q| q.pos.len() / 4);
        [smoke + rings, glow + ribbons]
    }
    #[cfg(test)]
    pub(super) fn ribbon_vertex(&self, i: usize) -> (Vec3, [f32; 4]) {
        (
            self.layers[RIBBONS].pos[i].into(),
            self.layers[RIBBONS].tint[i],
        )
    }
}

fn texture(layer: usize) -> Image {
    const N: u32 = 64;
    let mut pixels = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let p = (Vec2::new(x as f32, y as f32) + 0.5) * (2. / N as f32) - Vec2::ONE;
            let r = p.length();
            let edge = (1. - r).clamp(0., 1.);
            let a = if layer == RINGS {
                // Мягкий фронт волны с пустой серединой.
                (-160. * (r - 0.82).powi(2)).exp() * (edge * 10.).min(1.)
            } else if layer != 0 {
                // Маленькое горячее ядро и лучи убывают к краям квадрата.
                let ray = (-34. * p.x.abs().min(p.y.abs())).exp();
                edge * ((-5. * r * r).exp() + ray * 0.53)
            } else {
                // Широкие завихрения с мелкой рябью на границе облака.
                let swirl = (13. * p.y + 2. * (7. * p.x).sin()).cos();
                let grain = (27. * p.x + swirl * 2.).sin() * (23. * p.y).cos();
                (edge * 2.3).min(1.) * (0.74 + 0.16 * swirl + 0.1 * grain)
            };
            pixels.extend([255, 255, 255, (a * 255.) as u8]);
        }
    }
    Image::new(
        Extent3d {
            width: N,
            height: N,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

struct Layer {
    entity: Entity,
    mesh: Handle<Mesh>,
}
#[derive(Default)]
pub(crate) struct Scene {
    layers: [Option<Layer>; LAYERS],
    pub(super) primed: bool,
    pub(super) trails: super::trails::Tracks,
    #[cfg(all(test, feature = "frame-series"))]
    pub(crate) bench_quads: [usize; LAYERS],
    #[cfg(all(test, feature = "frame-series"))]
    pub(crate) bench_ns: [u128; 3],
}

impl Scene {
    /// Queue the transparent pipeline variants before the first visible shot.
    pub(super) fn prime_batch(camera: &Transform) -> Batch {
        let mut batch = Batch::new(camera);
        let p = camera.translation + *camera.forward() * 10.;
        for layer in &mut batch.layers {
            layer.quad(p, batch.right, batch.up, [0.; 4]);
        }
        batch
    }
    pub(super) fn empty(&self) -> bool {
        self.layers.iter().all(Option::is_none) && self.trails.empty()
    }
    pub(super) fn upload(
        &mut self,
        b: Batch,
        commands: &mut Commands,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        ribbons: &mut Assets<RibbonMaterial>,
        images: &mut Assets<Image>,
    ) {
        self.primed = true;
        #[cfg(all(test, feature = "frame-series"))]
        {
            self.bench_quads = b.layers.each_ref().map(|q| q.pos.len() / 4);
        }
        for (i, quads) in b.layers.into_iter().enumerate() {
            let slot = &mut self.layers[i];
            if quads.pos.is_empty() {
                if let Some(layer) = slot.take() {
                    commands.entity(layer.entity).despawn();
                }
                continue;
            }
            let mesh = quads.mesh();
            if let Some(layer) = slot {
                // Не создаём сущность на каждую частицу или на каждый кадр.
                meshes
                    .insert(layer.mesh.id(), mesh)
                    .expect("active particle mesh");
            } else {
                let base = StandardMaterial {
                    base_color_texture: Some(images.add(texture(i))),
                    alpha_mode: if i == 1 || i == RIBBONS {
                        AlphaMode::Add
                    } else {
                        AlphaMode::Blend
                    },
                    unlit: true,
                    cull_mode: None,
                    ..default()
                };
                let mesh = meshes.add(mesh);
                let mut entity = commands.spawn((
                    GameEnt,
                    Mesh3d(mesh.clone()),
                    NotShadowCaster,
                    NotShadowReceiver,
                    NoFrustumCulling,
                ));
                if i == RIBBONS || i == RINGS {
                    entity.insert(MeshMaterial3d(ribbons.add(RibbonMaterial {
                        base,
                        extension: RibbonOverlay {},
                    })));
                } else {
                    entity.insert(MeshMaterial3d(materials.add(base)));
                }
                *slot = Some(Layer {
                    entity: entity.id(),
                    mesh,
                });
            }
        }
    }
}

#[cfg(test)]
#[test]
fn priming_has_one_invisible_quad_per_pipeline() {
    let batch = Scene::prime_batch(&Transform::IDENTITY);
    for layer in batch.layers {
        assert_eq!(layer.pos.len(), 4);
        assert_eq!(layer.indices.len(), 6);
        assert!(layer.tint.iter().all(|color| *color == [0.; 4]));
    }
}
