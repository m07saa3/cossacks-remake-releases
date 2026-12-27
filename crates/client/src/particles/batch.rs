//! Один пакет на материал. Положение вершин уже в мировых координатах.

use crate::GameEnt;
use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::NoFrustumCulling,
    image::{CompressedImageFormats, ImageSampler, ImageSamplerDescriptor, ImageType},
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
const OTHER_LAYERS: usize = 4;
const LAYERS: usize = OTHER_LAYERS + ShotLayer::ALL.len();

/// source.pfx:33–64,105–372. У искр последние 8 столбцов DDS не входят в кадры.
#[derive(Clone, Copy)]
pub(super) enum ShotLayer {
    Smoke,
    Flash,
    Sparks,
    UpperSmoke,
    UpperFlash,
}

impl ShotLayer {
    const ALL: [Self; 5] = [
        Self::Smoke,
        Self::Flash,
        Self::Sparks,
        Self::UpperSmoke,
        Self::UpperFlash,
    ];

    fn layout(self) -> (&'static str, UVec2, UVec2) {
        let (file, w, h, atlas_w, atlas_h) = match self {
            Self::Smoke => ("musketsmoke.dds", 256, 128, 2048, 2048),
            Self::Flash => ("musketflash.dds", 256, 128, 512, 256),
            Self::Sparks => ("musketsparks.dds", 170, 128, 2048, 512),
            Self::UpperSmoke => ("musketsmokeup.dds", 256, 256, 2048, 2048),
            Self::UpperFlash => ("musketflashup.dds", 128, 128, 256, 256),
        };
        (file, UVec2::new(w, h), UVec2::new(atlas_w, atlas_h))
    }

    fn additive(self) -> bool {
        matches!(self, Self::Flash | Self::Sparks | Self::UpperFlash)
    }

    fn load(self, dir: &std::path::Path) -> Option<Image> {
        let (name, _, atlas) = self.layout();
        let path = dir.join("data/pfx/textures").join(name);
        let bytes = std::fs::read(&path).ok()?;
        let mut image = Image::from_buffer(
            &bytes,
            ImageType::Extension("dds"),
            CompressedImageFormats::all(),
            true,
            ImageSampler::Descriptor(ImageSamplerDescriptor {
                // Не смешивать соседние кадры на мелком зуме.
                lod_max_clamp: 0.,
                ..ImageSamplerDescriptor::linear()
            }),
            RenderAssetUsages::RENDER_WORLD,
        )
        .ok()?;
        if image.size() != atlas {
            return None;
        }
        if !self.additive() {
            // У дыма DXT5 цветовые каналы синие. Сохраняем альфу каждого
            // блока BC3, а цвет задаём материалом светлого дыма (§6).
            if image.texture_descriptor.format != TextureFormat::Bc3RgbaUnormSrgb {
                return None;
            }
            for block in image.data.as_mut()?.chunks_exact_mut(16) {
                block[8..].fill(255);
            }
        }
        Some(image)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub layer: ShotLayer,
    pub index: u32,
    pub flip: [bool; 2],
}

impl Frame {
    fn uv(self) -> [[f32; 2]; 4] {
        let (_, cell, atlas) = self.layer.layout();
        let columns = atlas.x / cell.x;
        let origin = UVec2::new(self.index % columns, self.index / columns) * cell;
        let mut min = (origin.as_vec2() + 0.5) / atlas.as_vec2();
        let mut max = ((origin + cell).as_vec2() - 0.5) / atlas.as_vec2();
        if self.flip[0] {
            std::mem::swap(&mut min.x, &mut max.x);
        }
        if self.flip[1] {
            std::mem::swap(&mut min.y, &mut max.y);
        }
        [
            [min.x, min.y],
            [min.x, max.y],
            [max.x, max.y],
            [max.x, min.y],
        ]
    }
}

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
        self.tile(p, x, y, color, [[0., 0.], [0., 1.], [1., 1.], [1., 0.]]);
    }
    fn tile(&mut self, p: Vec3, x: Vec3, y: Vec3, color: [f32; 4], uv: [[f32; 2]; 4]) {
        let i = self.pos.len() as u32;
        self.pos
            .extend([p - x + y, p - x - y, p + x - y, p + x + y].map(|v| v.to_array()));
        self.uv.extend(uv);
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
        self.layers[1].quad(p, self.right * size, self.up * size, [3.4, 1.45, 0.46, a]);
    }

    /// Ось выброса на экране. Нулевая проекция не должна менять знак от
    /// погрешности в положении камеры. Оба вектора — половины размера.
    pub(super) fn shot_axes(&self, direction: Vec3) -> (Vec3, Vec3) {
        let projected = Vec2::new(direction.dot(self.right), direction.dot(self.up));
        let axis = if projected.length_squared() > 1e-8 {
            projected.normalize()
        } else {
            Vec2::X
        };
        (
            self.right * axis.x + self.up * axis.y,
            self.up * axis.x - self.right * axis.y,
        )
    }

    pub(super) fn shot(
        &mut self,
        frame: Frame,
        p: Vec3,
        axes: (Vec3, Vec3),
        size: Vec2,
        alpha: f32,
    ) {
        // shot_axes уже возвращает полуоси. Размер кадра передаётся целиком.
        let tint = if frame.layer.additive() {
            [1., 1., 1., alpha]
        } else {
            // material.mat:12–39,109–136. У unlit нет отдельного прохода
            // освещения, берём сумму ambient и diffuse для белого дыма.
            let light = 2. * 0.3137255;
            [light, light, light, alpha]
        };
        self.layers[OTHER_LAYERS + frame.layer as usize].tile(
            p,
            axes.0 * size.x,
            axes.1 * size.y,
            tint,
            frame.uv(),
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
    pub(super) fn shot_edges(&self, layer: ShotLayer) -> (Vec3, Vec3, f32) {
        let q = &self.layers[OTHER_LAYERS + layer as usize];
        let p = |i: usize| Vec3::from_array(q.pos[i]);
        (
            (p(0) + p(1)) * 0.5,
            (p(2) + p(3)) * 0.5,
            p(0).distance(p(1)),
        )
    }

    #[cfg(test)]
    pub(super) fn shot_uv(&self, layer: ShotLayer) -> [f32; 2] {
        self.layers[OTHER_LAYERS + layer as usize].uv[0]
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
        let [smoke, glow, ribbons, rings, main, flash, sparks, upper, lock] =
            self.layers.each_ref().map(|q| q.pos.len() / 4);
        [
            smoke + rings + main + upper,
            glow + ribbons + flash + sparks + lock,
        ]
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
    let width = N;
    let mut pixels = Vec::with_capacity((width * N * 4) as usize);
    for y in 0..N {
        for x in 0..width {
            let p = (Vec2::new((x % N) as f32, y as f32) + 0.5) * (2. / N as f32) - Vec2::ONE;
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
            width,
            height: N,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

/// Два профиля в общем аддитивном пакете. У вспышки горячее ядро и тёплая
struct Layer {
    entity: Entity,
    mesh: Handle<Mesh>,
}
#[derive(Default)]
pub(crate) struct Scene {
    layers: [Option<Layer>; LAYERS],
    shot_images: [Option<Handle<Image>>; 5],
    pub(super) primed: bool,
    pub(super) trails: super::trails::Tracks,
    #[cfg(all(test, feature = "frame-series"))]
    pub(crate) bench_quads: [usize; OTHER_LAYERS],
    #[cfg(all(test, feature = "frame-series"))]
    pub(crate) bench_ns: [u128; 3],
}

impl Scene {
    pub(super) fn load_shots(&mut self, dir: &std::path::Path, images: &mut Assets<Image>) {
        self.shot_images =
            ShotLayer::ALL.map(|layer| layer.load(dir).map(|image| images.add(image)));
    }

    /// Queue the transparent pipeline variants before the first visible shot.
    pub(super) fn prime_batch(camera: &Transform) -> Batch {
        let mut batch = Batch::new(camera);
        let p = camera.translation + *camera.forward() * 10.;
        for layer in &mut batch.layers[..OTHER_LAYERS] {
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
            let [smoke, glow, ribbons, rings, main, flash, sparks, upper, lock] =
                b.layers.each_ref().map(|q| q.pos.len() / 4);
            self.bench_quads = [
                smoke + main + upper,
                glow + flash + sparks + lock,
                ribbons,
                rings,
            ];
        }
        for (i, mut quads) in b.layers.into_iter().enumerate() {
            let slot = &mut self.layers[i];
            if quads.pos.is_empty() {
                if let Some(layer) = slot.take() {
                    commands.entity(layer.entity).despawn();
                }
                continue;
            }
            let shot = i.checked_sub(OTHER_LAYERS);
            let additive =
                i == 1 || i == RIBBONS || shot.is_some_and(|j| ShotLayer::ALL[j].additive());
            let image = shot.and_then(|j| self.shot_images[j].clone());
            if shot.is_some() && image.is_none() {
                // Запасной путь без установленной игры.
                for uv in quads.uv.chunks_exact_mut(4) {
                    uv.copy_from_slice(&[[0., 0.], [0., 1.], [1., 1.], [1., 0.]]);
                }
            }
            let mesh = quads.mesh();
            if let Some(layer) = slot {
                // Не создаём сущность на каждую частицу или на каждый кадр.
                meshes
                    .insert(layer.mesh.id(), mesh)
                    .expect("active particle mesh");
            } else {
                let base_color_texture = image.unwrap_or_else(|| {
                    if shot.is_some() {
                        images.add(texture(usize::from(additive)))
                    } else {
                        images.add(texture(i))
                    }
                });
                let base = StandardMaterial {
                    base_color_texture: Some(base_color_texture),
                    alpha_mode: if additive {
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
    for layer in &batch.layers[..OTHER_LAYERS] {
        assert_eq!(layer.pos.len(), 4);
        assert_eq!(layer.indices.len(), 6);
        assert!(layer.tint.iter().all(|color| *color == [0.; 4]));
    }
}

#[cfg(test)]
#[test]
fn spark_rows_do_not_sample_padding_or_adjacent_frames() {
    for index in 0..48 {
        for v in [false, true] {
            let uv = Frame {
                layer: ShotLayer::Sparks,
                index,
                flip: [false, v],
            }
            .uv();
            let x = (index % 12) as f32 * 170.;
            let y = (index / 12) as f32 * 128.;
            assert_eq!(uv[0][0] * 2048., x + 0.5);
            assert_eq!(uv[2][0] * 2048., x + 169.5);
            assert_eq!(uv[0][1] * 512., y + if v { 127.5 } else { 0.5 });
        }
    }
}

#[cfg(test)]
#[test]
#[ignore = "требует локальные DDS"]
fn installed_shot_atlases_preserve_alpha() {
    let dir = importer::find_game_dir(None).unwrap();
    for layer in ShotLayer::ALL {
        let (name, _, _) = layer.layout();
        let image = layer.load(&dir).expect(name);
        if !layer.additive() {
            let raw = std::fs::read(dir.join("data/pfx/textures").join(name)).unwrap();
            let data = image.data.unwrap();
            assert_eq!(data.len(), raw.len() - 128);
            for (block, original) in data.chunks_exact(16).zip(raw[128..].chunks_exact(16)) {
                assert_eq!(block[..8], original[..8]);
                assert_eq!(block[8..], [255; 8]);
            }
        }
    }
}
