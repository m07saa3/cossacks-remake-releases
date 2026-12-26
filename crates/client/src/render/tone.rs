//! Тон-ядро оригинала экранным проходом (кирпич N-C17b-1).
//!
//! Оригинал гоняет пост-обработку по ВСЕМУ кадру: сцена рисуется в буфер,
//! из него собираются две размытых копии, и `tonecont.frag` домножает,
//! контрастирует и виньетирует то, что вышло. У нас этого прохода не было
//! вовсе — множитель и подъём чёрного сидели константами в шейдере земли
//! (`render/ground.wgsl`, кирпич N-P29), а юниты и здания не получали ни
//! того, ни другого. Здесь проход появляется на своём месте.
//!
//! Программа последнего прохода зависит от настроек старта. Варианты с DOF
//! используют глубину основной камеры, без дополнительного prepass.
//! Цветовая кривая (`ToneGamma`) — N-C17b-3.
//!
//! Тринадцать проходов на кадр, двенадцать из них на буфере 256x256:
//!
//! | # | что | вход | выход |
//! |---|---|---|---|
//! | 1 | `filter.frag` | сцена | `hdr[0]` |
//! | 2-6 | `gauss.frag` x `HDRNumPasses` | `hdr` пинг-понг | `hdr[1]` |
//! | 7 | затравка ветки `Blur` | сцена | `blur[0]` |
//! | 8-12 | `gauss.frag` x `BlurNumPasses` | `blur` пинг-понг | `blur[1]` |
//! | 13 | `tonecont.frag` | сцена + `blur[1]` + `hdr[1]` | кадр |
//!
//! Размер промежуточных буферов — [`BLUR_SIZE`]; выбор объяснён там же.

use crate::settings::{PostOptions, SettingsScreen, SettingsStore};
use bevy::asset::AssetServer;
use bevy::core_pipeline::{Core2d, Core2dSystems, FullscreenShader};
use bevy::prelude::*;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    sampler, texture_2d, texture_depth_2d, texture_depth_2d_multisampled, uniform_buffer,
};
use bevy::render::render_resource::{
    AddressMode, BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries,
    CachedRenderPipelineId, ColorTargetState, ColorWrites, Extent3d, FilterMode, FragmentState,
    Operations, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor,
    RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages,
    ShaderType, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType,
    TextureUsages, TextureView, TextureViewDescriptor, UniformBuffer,
};
use bevy::render::renderer::{
    RenderAdapterInfo, RenderContext, RenderDevice, RenderQueue, ViewQuery,
};
use bevy::render::texture::{FallbackImage, GpuImage};
use bevy::render::view::{ExtractedView, ViewDepthTexture, ViewTarget};
use bevy::render::{Extract, ExtractSchedule, RenderApp, RenderStartup};
use bevy::shader::ShaderDefVal;
use bevy::ui_render::{init_ui_pipeline, UiPipeline};

mod presets;
#[cfg(test)]
mod season_tests;
use presets::{Contrast, Presets};

#[derive(Default, Resource)]
struct ToneFog {
    mask: Option<Handle<Image>>,
    extent: Vec2,
    enabled: bool,
}

#[derive(ShaderType)]
struct FogProjection {
    world_from_clip: Mat4,
    extent: Vec2,
    fog_enabled: f32,
    focus_depth_scale: f32,
}

fn extract_fog(veil: Extract<Option<Res<crate::render::FogVeilRes>>>, mut fog: ResMut<ToneFog>) {
    if let Some(veil) = veil.as_ref() {
        fog.mask = veil.mask.clone();
        fog.extent = veil.extent;
        fog.enabled = veil.enabled;
    } else {
        *fog = ToneFog::default();
    }
}

#[derive(Default, Resource)]
struct SeasonIndex(usize);

// После pump Game уже содержит сезон текущего снимка. При выходе
// в меню (без Game) индекс снова равен нулю.
fn extract_season(game: Extract<Option<Res<crate::game::Game>>>, mut index: ResMut<SeasonIndex>) {
    index.0 = usize::from(game.as_ref().is_some_and(|g| g.winter));
}

/// Сторона промежуточных буферов размытия.
///
/// Число проходов задано данными (`BlurNumPasses`/`HDRNumPasses` = 5), а
/// РАЗМЕР буфера в `posteffects.lib` не записан. Берём 256: `BlurOffset`
/// оригинала равен 1/255 в UV (`posteffects.lib:7`), а `1/255 = 1/(256 − 1)` —
/// это ровно ШАГ МЕЖДУ ЦЕНТРАМИ текселей текстуры со стороной 256 (крайние
/// центры стоят в 0 и 1, между ними 255 промежутков). Совпадение точное, а не
/// «примерно тексель»: сам тексель равен 1/256, и ни при какой другой стороне
/// буфера число из данных не ложится на сетку без остатка. Ширина пятна от
/// размера не зависит (смещение задано в UV), так что на картинке этот выбор
/// сказывается только гладкостью размытия. ДОЛГ: настоящий размер буфера
/// оригинала в данных не лежит, его надо доставать из корпуса `cossacks.exe`.
const BLUR_SIZE: u32 = 256;

/// `BlurNumPasses` (`posteffects.lib:8`).
const BLUR_NUM_PASSES: usize = 5;
/// `HDRNumPasses` (`posteffects.lib:9`).
const HDR_NUM_PASSES: usize = 5;

/// Метка камеры, кадр которой проходит тон-ядро.
///
/// Стоит на игровой камере (`camera::setup`). Миникарта и прочие возможные
/// виды его не получают: у оригинала пост-обработка тоже одна на сцену.
#[derive(Component, Clone, Copy, Default, ExtractComponent)]
pub struct TonePost;

pub struct TonePlugin;

impl Plugin for TonePlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "tone.wgsl");
        bevy::asset::embedded_asset!(app, "ui_gamma.wgsl");
        app.add_plugins(ExtractComponentPlugin::<TonePost>::default());
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<SeasonIndex>()
            .init_resource::<ToneFog>()
            .add_systems(ExtractSchedule, (extract_season, extract_fog, extract_post))
            .add_systems(RenderStartup, init_tone)
            .add_systems(RenderStartup, init_ui_gamma.after(init_ui_pipeline))
            // Тон-ядро оригинала — последнее, что трогает кадр сцены; UI
            // рисуется уже поверх результата и виньетке не подлежит.
            .add_systems(Core2d, tone_pass.in_set(Core2dSystems::PostProcess));
    }

    fn finish(&self, app: &mut App) {
        // SettingsStore вставляется после add_plugins, но до finish.
        let post = app
            .world()
            .get_resource::<crate::settings::SettingsStore>()
            .map(|s| s.video.post)
            .unwrap_or_default();
        // DOF определяет layout глубины камеры на весь запуск.
        app.insert_resource(post);
        let presets = Presets::load(
            app.world()
                .get_resource::<crate::GameDirRes>()
                .and_then(|d| d.0.as_deref()),
        );
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app
                .insert_resource(post)
                .insert_resource(presets)
                .insert_resource(ToneSelection::new(post));
        }
    }
}

#[derive(Resource)]
struct ToneSelection {
    requested: usize,
    ready: usize,
}

impl ToneSelection {
    fn new(post: PostOptions) -> Self {
        let index = Self::index(post);
        Self {
            requested: index,
            ready: index,
        }
    }

    fn index(post: PostOptions) -> usize {
        if post.dof {
            usize::from(post.ssao) | (usize::from(post.fxaa) << 1)
        } else {
            0
        }
    }
}

fn extract_post(
    screen: Extract<Option<Res<SettingsScreen>>>,
    store: Extract<Option<Res<SettingsStore>>>,
    startup: Res<PostOptions>,
    mut selection: ResMut<ToneSelection>,
) {
    let mut post = *startup;
    if let Some(video) = screen
        .as_ref()
        .filter(|s| s.open)
        .map(|s| s.draft.video)
        .or_else(|| store.as_ref().map(|s| s.video))
    {
        post.ssao = video.post.ssao;
        post.fxaa = video.post.fxaa;
    }
    selection.requested = ToneSelection::index(post);
}

fn tone_defs(post: PostOptions, multisampled: bool, vendor: u32) -> Vec<ShaderDefVal> {
    let mut defs = Vec::new();
    if post.contrast {
        defs.push("TONE_CONTRAST".into());
    }
    if post.dof {
        defs.push("TONE_DOF".into());
        if multisampled {
            defs.push("TONE_MSAA".into());
        }
        if post.fxaa {
            defs.push("TONE_FXAA".into());
        }
        if post.ssao {
            defs.push("TONE_SSAO".into());
            // PCI vendor AMD/ATI. Остальные адаптеры используют 1.2.
            if vendor == 0x1002 {
                defs.push("TONE_AMD".into());
            }
        }
    }
    defs
}

// Обе UI-камеры используют CompositingSpace::Srgb. Штатный blit Bevy
// декодирует уже смешанный кадр при выводе в окно.
fn init_ui_gamma(assets: Res<AssetServer>, mut pipeline: ResMut<UiPipeline>) {
    pipeline.shader = assets.load("embedded://cossacks_remake/render/ui_gamma.wgsl");
}

/// Формат промежуточных буферов: 8 бит БЕЗ sRGB, потому что в них лежат
/// гамма-значения — тот самый кадровый буфер оригинала вместе с его клампом.
const BLUR_FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;

/// Пайплайны и буферы прохода. Живут в рендер-мире, создаются один раз.
#[derive(Resource)]
struct ToneRes {
    layout: BindGroupLayoutDescriptor,
    contrast: [BindGroup; 2],
    depth_layout: Option<BindGroupLayoutDescriptor>,
    fog_layout: Option<BindGroupLayoutDescriptor>,
    sampler: Sampler,
    tone: Vec<CachedRenderPipelineId>,
    filter: CachedRenderPipelineId,
    copy: CachedRenderPipelineId,
    gauss: CachedRenderPipelineId,
    /// Пинг-понг ветки HDR (фильтр + гауссы).
    hdr: [TextureView; 2],
    /// Пинг-понг ветки Blur (размытая сцена без отбора).
    blur: [TextureView; 2],
}

fn init_tone(
    mut commands: Commands,
    gpu: (Res<RenderDevice>, Res<RenderQueue>, Res<RenderAdapterInfo>),
    cache: Res<PipelineCache>,
    assets: Res<AssetServer>,
    fullscreen: Res<FullscreenShader>,
    post: Res<PostOptions>,
    presets: Res<Presets>,
) {
    let (device, queue, adapter) = gpu;
    let layout = BindGroupLayoutDescriptor::new(
        "tone_bind_group_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                texture_2d(TextureSampleType::Float { filterable: true }),
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
            ),
        ),
    );
    // Билинейная выборка с зажимом по краю: восьмитапник оригинала за краем
    // кадра должен видеть край, а не повтор с другой стороны.
    let smp = device.create_sampler(&SamplerDescriptor {
        label: Some("tone_sampler"),
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        address_mode_w: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..default()
    });
    let shader: Handle<Shader> = assets.load("embedded://cossacks_remake/render/tone.wgsl");

    let make = |name: &'static str| -> TextureView {
        device
            .create_texture(&TextureDescriptor {
                label: Some(name),
                size: Extent3d {
                    width: BLUR_SIZE,
                    height: BLUR_SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: BLUR_FORMAT,
                usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&TextureViewDescriptor::default())
    };

    let vertex = fullscreen.to_vertex_state();
    let offscreen = |label: &'static str, entry: &'static str| RenderPipelineDescriptor {
        label: Some(label.into()),
        layout: vec![layout.clone()],
        vertex: vertex.clone(),
        fragment: Some(FragmentState {
            shader: shader.clone(),
            entry_point: Some(entry.into()),
            targets: vec![Some(ColorTargetState {
                format: BLUR_FORMAT,
                blend: None,
                write_mask: ColorWrites::ALL,
            })],
            ..default()
        }),
        ..default()
    };

    let multisampled = crate::perfprobe::msaa_samples() > 1;
    let depth_layout = post.dof.then(|| {
        let depth = if multisampled {
            texture_depth_2d_multisampled()
        } else {
            texture_depth_2d()
        };
        BindGroupLayoutDescriptor::new(
            "tone_depth_layout",
            &BindGroupLayoutEntries::single(ShaderStages::FRAGMENT, depth),
        )
    });
    let mut tone = offscreen("tone_final", "tone_pass");
    // Обе группы живут столько же, сколько пайплайн. При смене карты
    // шейдер остаётся тот же, параметры уже загружены на GPU.
    let profile_layout = BindGroupLayoutDescriptor::new(
        "tone_contrast",
        &BindGroupLayoutEntries::single(ShaderStages::FRAGMENT, uniform_buffer::<Contrast>(false)),
    );
    let contrast = presets.0.map(|profile| {
        let mut uniform = UniformBuffer::from(profile);
        uniform.write_buffer(&device, &queue);
        device.create_bind_group(
            "tone_contrast",
            &cache.get_bind_group_layout(&profile_layout),
            &BindGroupEntries::single(&uniform),
        )
    });
    tone.layout.push(profile_layout);
    tone.layout.extend(depth_layout.iter().cloned());
    let fog_layout = post.dof.then(|| {
        BindGroupLayoutDescriptor::new(
            "tone_fog_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::FRAGMENT,
                (
                    texture_2d(TextureSampleType::Float { filterable: true }),
                    sampler(SamplerBindingType::Filtering),
                    uniform_buffer::<FogProjection>(false),
                ),
            ),
        )
    });
    tone.layout.extend(fog_layout.iter().cloned());
    let variants = (0..if post.dof { 4 } else { 1 })
        .map(|index| {
            let mut variant = tone.clone();
            let options = PostOptions {
                ssao: index & 1 != 0,
                fxaa: index & 2 != 0,
                ..*post
            };
            variant.fragment.as_mut().unwrap().shader_defs =
                tone_defs(options, multisampled, adapter.vendor);
            cache.queue_render_pipeline(variant)
        })
        .collect();
    commands.insert_resource(ToneRes {
        contrast,
        filter: cache.queue_render_pipeline(offscreen("tone_filter", "filter_pass")),
        copy: cache.queue_render_pipeline(offscreen("tone_copy", "copy_pass")),
        gauss: cache.queue_render_pipeline(offscreen("tone_gauss", "gauss_pass")),
        hdr: [make("tone_hdr_a"), make("tone_hdr_b")],
        blur: [make("tone_blur_a"), make("tone_blur_b")],
        tone: variants,
        depth_layout,
        fog_layout,
        layout,
        sampler: smp,
    });
}

fn tone_pass(
    view: ViewQuery<&ViewTarget>,
    scenes: Query<(&ViewTarget, &ViewDepthTexture, &ExtractedView), With<TonePost>>,
    fog_gpu: (
        Res<ToneFog>,
        Res<RenderAssets<GpuImage>>,
        Res<FallbackImage>,
        Res<RenderQueue>,
    ),
    cache: Res<PipelineCache>,
    res: Res<ToneRes>,
    options: (Res<SeasonIndex>, ResMut<ToneSelection>),
    mut ctx: RenderContext,
) {
    // В меню игровой камеры нет. В матче готовый кадр первой камеры
    // остаётся в её основной текстуре благодаря CameraOutputMode::Skip.
    let Ok((scene_target, depth, scene_view)) = scenes.single() else {
        return;
    };
    let (season, mut selection) = options;
    if cache
        .get_render_pipeline(res.tone[selection.requested])
        .is_some()
    {
        selection.ready = selection.requested;
    }
    let (Some(filter), Some(copy), Some(gauss), Some(tone)) = (
        cache.get_render_pipeline(res.filter),
        cache.get_render_pipeline(res.copy),
        cache.get_render_pipeline(res.gauss),
        cache.get_render_pipeline(res.tone[selection.ready]),
    ) else {
        // Во время компиляции видна подложка экрана загрузки.
        return;
    };

    let scene = scene_target.main_texture_view();
    let out = view.into_inner().main_texture_view();

    let device = ctx.render_device().clone();
    let layout = cache.get_bind_group_layout(&res.layout);
    let bind = |t0: &TextureView, t1: &TextureView, t2: &TextureView| -> BindGroup {
        device.create_bind_group(
            "tone_bind_group",
            &layout,
            &BindGroupEntries::sequential((t0, t1, t2, &res.sampler)),
        )
    };

    // Ветка HDR: фильтр, затем HDRNumPasses гауссов пинг-понгом.
    // Ветка Blur: копия сцены, затем BlurNumPasses гауссов.
    let mut jobs: Vec<(
        &bevy::render::render_resource::RenderPipeline,
        BindGroup,
        &TextureView,
    )> = Vec::with_capacity(2 + HDR_NUM_PASSES + BLUR_NUM_PASSES + 1);
    jobs.push((filter, bind(scene, scene, scene), &res.hdr[0]));
    let mut hdr_src = 0usize;
    for _ in 0..HDR_NUM_PASSES {
        let dst = 1 - hdr_src;
        let src = &res.hdr[hdr_src];
        jobs.push((gauss, bind(src, src, src), &res.hdr[dst]));
        hdr_src = dst;
    }
    jobs.push((copy, bind(scene, scene, scene), &res.blur[0]));
    let mut blur_src = 0usize;
    for _ in 0..BLUR_NUM_PASSES {
        let dst = 1 - blur_src;
        let src = &res.blur[blur_src];
        jobs.push((gauss, bind(src, src, src), &res.blur[dst]));
        blur_src = dst;
    }
    jobs.push((
        tone,
        bind(scene, &res.blur[blur_src], &res.hdr[hdr_src]),
        out,
    ));

    let depth_group = res.depth_layout.as_ref().map(|layout| {
        device.create_bind_group(
            "tone_depth",
            &cache.get_bind_group_layout(layout),
            &BindGroupEntries::single(depth.view()),
        )
    });
    let (fog, images, fallback, queue) = fog_gpu;
    let fog_group = res.fog_layout.as_ref().map(|layout| {
        let image = fog.mask.as_ref().and_then(|handle| images.get(handle));
        let image = image.unwrap_or(&fallback.d2);
        let world_from_clip = scene_view.clip_from_world.map_or_else(
            || scene_view.world_from_view.to_matrix() * scene_view.clip_from_view.inverse(),
            |clip| clip.inverse(),
        );
        let mut uniform = UniformBuffer::from(FogProjection {
            world_from_clip,
            extent: fog.extent,
            fog_enabled: if fog.enabled { 1.0 } else { 0.0 },
            focus_depth_scale: focus_depth_scale(scene_view.world_from_view.translation().y),
        });
        uniform.write_buffer(&device, &queue);
        device.create_bind_group(
            "tone_fog",
            &cache.get_bind_group_layout(layout),
            &BindGroupEntries::sequential((&image.texture_view, &image.sampler, &uniform)),
        )
    });
    for (index, (pipeline, group, dst)) in jobs.iter().enumerate() {
        let mut pass = ctx
            .command_encoder()
            .begin_render_pass(&RenderPassDescriptor {
                label: Some("tone_pass"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: dst,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations::default(),
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, group, &[]);
        if index + 1 == jobs.len() {
            pass.set_bind_group(1, &res.contrast[season.0], &[]);
            if let Some(group) = &depth_group {
                pass.set_bind_group(2, group, &[]);
            }
            if let Some(group) = &fog_group {
                pass.set_bind_group(3, group, &[]);
            }
        }
        pass.draw(0..3, 0..1);
    }
}

fn focus_depth_scale(camera_height: f32) -> f32 {
    let stock_height = crate::camera::HEIGHT_MAX;
    stock_height / camera_height.max(stock_height)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Значение скалярной константы `const ИМЯ: f32 = X;` из шейдера.
    fn wgsl_const(src: &str, name: &str) -> f64 {
        let head = format!("const {name}: f32 = ");
        let tail = src
            .split_once(head.as_str())
            .unwrap_or_else(|| panic!("в шейдере нет {name}"))
            .1;
        tail.split_once(';')
            .expect("точка с запятой")
            .0
            .trim()
            .parse::<f64>()
            .expect("число")
    }

    /// Значение поля `Ключ = X` из `data/posteffects/posteffects.lib`.
    ///
    /// Для общих параметров достаточно первого вхождения в `Items[0]`.
    /// Меняющиеся по сезону поля контраста извлекаются отдельно в `Presets`.
    fn posteffect(src: &str, key: &str) -> f64 {
        for line in src.lines() {
            let line = line.trim();
            let Some(rest) = line.strip_prefix(key) else {
                continue;
            };
            let Some(value) = rest.trim_start().strip_prefix('=') else {
                continue;
            };
            return value
                .trim()
                .parse::<f64>()
                .unwrap_or_else(|_| panic!("{key} в posteffects.lib не число: {value}"));
        }
        panic!("в posteffects.lib нет ключа {key}");
    }

    fn posteffects_lib() -> Option<String> {
        let dir = importer::find_game_dir(None).ok()?;
        std::fs::read_to_string(dir.join("data").join("posteffects").join("posteffects.lib")).ok()
    }

    /// `smoothstep` GLSL и WGSL — одна и та же функция; повторяем её здесь,
    /// чтобы считать ожидания теста той же арифметикой, что и шейдер.
    fn smoothstep(e0: f64, e1: f64, x: f64) -> f64 {
        let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// Ни одно число тон-ядра не подобрано: все они лежат в `posteffects.lib`
    /// пресета `default`, и тест держит связь шейдера с файлом игры.
    #[test]
    fn tone_numbers_come_from_posteffects_lib() {
        let Some(lib) = posteffects_lib() else {
            return;
        };
        let src = include_str!("tone.wgsl");
        for (constant, key) in [
            ("FILTER_START", "HDRFilterStart"),
            ("FILTER_END", "HDRFilterEnd"),
            ("SMOOTH_START", "HDRSmoothStart"),
            ("SMOOTH_END", "HDRSmoothEnd"),
            ("BLUR_OFFSET", "BlurOffset"),
            ("TM_BLUR_OPACITY", "TMBlurOpacity"),
            ("TM_HDR_INTENCITY", "TMHDRIntencity"),
            ("TM_BRIGHT_MAX", "TMBrightMax"),
            ("AFTER_BLUR", "ContrastAfterBlur"),
            ("VIGNETTE_INNER", "ContrastVignetteInner"),
            ("VIGNETTE_OUTER", "ContrastVignetteOuter"),
            ("VIGNETTE_ADJUST", "ContrastVignetteAdjust"),
            ("FOCAL_LENGTH", "FocalLength"),
            ("FOCAL_NEAR", "FocalDNear"),
            ("FOCAL_FAR", "FocalDFar"),
            ("AO_TONE", "SSAOToneHDRIntMul"),
            ("AO_DEPTH", "SSAODepthMul"),
            ("AO_CAP", "SSAOCap"),
            ("AO_RANGE", "SSAORange"),
        ] {
            let got = wgsl_const(src, constant);
            let want = posteffect(&lib, key);
            assert!(
                (got - want).abs() < 5e-9,
                "{constant} = {got}, а {key} в posteffects.lib = {want}"
            );
        }
        assert_eq!(
            BLUR_NUM_PASSES as f64,
            posteffect(&lib, "BlurNumPasses"),
            "проходов размытия сцены должно быть BlurNumPasses"
        );
        assert_eq!(
            HDR_NUM_PASSES as f64,
            posteffect(&lib, "HDRNumPasses"),
            "проходов размытия HDR должно быть HDRNumPasses"
        );
    }

    #[test]
    fn dof_has_a_finite_depth_and_an_independent_transition_width() {
        let src = include_str!("tone.wgsl");
        assert!(src.contains("clamp(view_distance(z), 1.0, FOCAL_FAR)"));
        assert!(src.contains("saturate((depth - FOCAL_LENGTH) / FOCAL_NEAR)"));
        assert!(src.contains("clamp(view_distance(z) * fog.focus_depth_scale, 1.0, FOCAL_FAR)"));
        assert!(src.contains("mix(color0, color1, defocus(focus_depth))"));
        assert_eq!(focus_depth_scale(40.0), 1.0);
        assert_eq!(focus_depth_scale(58.0), 1.0);
        assert_eq!(focus_depth_scale(116.0), 0.5);
        let focus = wgsl_const(src, "FOCAL_LENGTH");
        let far = wgsl_const(src, "FOCAL_FAR");
        let width = wgsl_const(src, "FOCAL_NEAR");
        let blur = |distance: f64, limit: f64, transition: f64| {
            ((distance.clamp(1.0, limit) - focus) / transition).clamp(0.0, 1.0)
        };
        assert_eq!(blur(1.0, far, width), 0.0);
        assert_eq!(blur(focus, far, width), 0.0);
        assert_eq!(blur(192.0, far, width), 0.25);
        assert_eq!(blur(384.0, far, width), 0.5);
        assert_eq!(blur(f64::INFINITY, far, width), 0.5);
        // На штатном пресете оба поля равны. Разводим их по одному.
        assert_eq!(blur(384.0, 192.0, width), 0.25);
        assert_eq!(blur(384.0, far, 64.0), 1.0);
        assert_eq!(blur(144.0, far, 64.0), 0.25);
    }

    #[test]
    fn fxaa_is_gated_by_signed_depth_and_includes_the_center_in_luma_bounds() {
        let src = include_str!("tone.wgsl");
        let threshold = wgsl_const(src, "EDGE_DEPTH");
        assert_eq!(threshold, 1.0 / 64.0);
        assert!(src.contains("depth - dot(corners, vec4<f32>(0.25)) >= EDGE_DEPTH"));
        assert!(src.contains("if depth_edge(pixel, z, depth)"));
        let edge = |center: f64, corners: [f64; 4]| {
            center - corners.iter().sum::<f64>() / 4.0 >= threshold
        };
        assert!(!edge(100.0, [100.0; 4]));
        assert!(!edge(99.0, [100.0; 4]));
        assert!(!edge(100.0, [100.0, 100.0, 100.0, 99.96875]));
        assert!(edge(100.0, [100.0, 100.0, 100.0, 99.9375]));
        assert!(edge(101.0, [100.0; 4]));
        assert!(src.contains("EDGE_LUMA: vec3<f32> = vec3<f32>(0.299, 0.587, 0.114)"));
        assert!(src.contains("let middle = dot(center, EDGE_LUMA)"));
        assert!(src.contains("let low = min(middle,"));
        assert!(src.contains("let high = max(middle,"));
        assert!(src.contains("let y = dot(average, EDGE_LUMA)"));
    }

    #[test]
    fn startup_selects_depth_and_edge_variants_only_for_dof() {
        for bits in 0..16 {
            let post = PostOptions {
                contrast: bits & 1 != 0,
                fxaa: bits & 2 != 0,
                ssao: bits & 4 != 0,
                dof: bits & 8 != 0,
            };
            for msaa in [false, true] {
                for vendor in [0x1002, 0x10de] {
                    let defs = tone_defs(post, msaa, vendor);
                    for (name, enabled) in [
                        ("TONE_CONTRAST", post.contrast),
                        ("TONE_DOF", post.dof),
                        ("TONE_FXAA", post.dof && post.fxaa),
                        ("TONE_SSAO", post.dof && post.ssao),
                        ("TONE_AMD", post.dof && post.ssao && vendor == 0x1002),
                        ("TONE_MSAA", post.dof && msaa),
                    ] {
                        assert_eq!(defs.contains(&name.into()), enabled, "{post:?} {name}");
                    }
                }
            }
        }
    }

    #[test]
    fn post_settings_and_camera_agree_on_readable_reverse_depth() {
        use crate::settings::SettingsStore;
        use bevy::camera::CameraProjection;
        use bevy::ecs::system::RunSystemOnce;
        for (settings, enabled) in [
            ("(video: ())", true),
            ("(video: (post: (dof: false)))", false),
        ] {
            let store: SettingsStore = ron::from_str(settings).unwrap();
            let mut app = App::new();
            app.insert_resource(store);
            TonePlugin.finish(&mut app);
            let world = app.world_mut();
            world.run_system_once(crate::camera::setup).unwrap();
            let (camera, projection) = world
                .query::<(&Camera3d, &Projection)>()
                .single(world)
                .unwrap();
            assert_eq!(
                TextureUsages::from(camera.depth_texture_usages)
                    .contains(TextureUsages::TEXTURE_BINDING),
                enabled
            );
            let Projection::Perspective(proj) = projection else {
                panic!()
            };
            let clip = proj.get_clip_from_view();
            for distance in [64.0, 128.0, 384.0] {
                let z = clip.project_point3(Vec3::new(0.0, 0.0, -distance)).z;
                assert!((0.1 / z - distance).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn ao_brightness_preserves_distinct_vendor_scales() {
        let src = include_str!("tone.wgsl");
        let intensity = wgsl_const(src, "TM_HDR_INTENCITY") * wgsl_const(src, "AO_TONE");
        let (amd, remaining) = src
            .split_once("#ifdef TONE_AMD")
            .unwrap()
            .1
            .split_once("#else")
            .unwrap();
        assert!((intensity * wgsl_const(amd, "AO_BRIGHT") - 2.025).abs() < 1e-6);
        assert!((intensity * wgsl_const(remaining, "AO_BRIGHT") - 2.43).abs() < 1e-6);
    }

    /// Псевдо-HDR оригинала `yd = I·(I/Bmax + 1)/(I + 1)` (`tonecont.frag:70`)
    /// при `TMBrightMax = 1` вырождается РОВНО в `I`, то есть в 1.5.
    /// Это вариант без SSAO. Активный SSAO выбирается через настройки
    /// движка независимо от одноимённого поля пресета.
    #[test]
    fn pseudo_hdr_multiplier_is_exactly_the_intensity() {
        let src = include_str!("tone.wgsl");
        let i = wgsl_const(src, "TM_HDR_INTENCITY");
        let bmax = wgsl_const(src, "TM_BRIGHT_MAX");
        let yd = i * (i / bmax + 1.0) / (i + 1.0);
        assert!((yd - 1.5).abs() < 1e-12, "yd = {yd}, ожидалось 1.5");
        assert!(
            src.contains(
                "TM_HDR_INTENCITY * (TM_HDR_INTENCITY / TM_BRIGHT_MAX + 1.0) / (TM_HDR_INTENCITY + 1.0)"
            ),
            "формула yd должна стоять в шейдере буквально, а не свёрнутой в 1.5"
        );
    }

    /// Контраст оригинала — `mix(avgLum, color, contrast)` при `avgLum = 0.5`
    /// (`tonecont.frag:56`, `posteffects.lib:12-15`), то есть `0.95c + 0.025`.
    /// Это и есть подъём чёрного, который до кирпича N-C17b-1 сидел в шейдере
    /// земли и не доставался ни юнитам, ни зданиям.
    #[test]
    fn contrast_lifts_the_black_by_the_original_amount() {
        let base = Presets::default().0[0];
        assert_eq!(base.average, Vec3::splat(0.5));
        assert_eq!(base.factor, 0.95);
        assert!((base.average.x * (1.0 - base.factor) - 0.025).abs() < 1e-7);
        // Земля больше не тонирует себя сама — иначе кадр умножался бы дважды.
        let ground = include_str!("ground.wgsl");
        for gone in ["TONE_GAIN", "TONE_CONTRAST", "TONE_LIFT"] {
            assert!(
                !ground.contains(gone),
                "{gone} остался в ground.wgsl: тон кадра теперь экранный"
            );
        }
    }

    /// Виньетка — самый крупный кусок тон-прохода по площади: `r > 0.9` это
    /// 36 % кадра, а в углу (`r = sqrt(2)`) кадр гаснет почти вдвое.
    /// `vignetteAdjust − smoothstep(inner, outer, |2·uv − 1|)`
    /// (`tonecont.frag:35-40, 78-79`).
    #[test]
    fn vignette_darkens_the_corners_by_the_original_curve() {
        let src = include_str!("tone.wgsl");
        let inner = wgsl_const(src, "VIGNETTE_INNER");
        let outer = wgsl_const(src, "VIGNETTE_OUTER");
        let adjust = wgsl_const(src, "VIGNETTE_ADJUST");
        let at = |r: f64| adjust - smoothstep(inner, outer, r);
        assert!((at(0.0) - 1.0).abs() < 1e-12, "в центре виньетки нет");
        assert!((at(0.9) - 1.0).abs() < 1e-12, "до inner виньетки нет");
        let corner = at(2.0_f64.sqrt());
        assert!(
            (corner - 0.479_1).abs() < 5e-4,
            "угол кадра гаснет до {corner}, ожидалось 0.4791"
        );
        // Радиус считается в UV, а не в пикселях: круг, а не эллипс.
        assert!(
            src.contains("vignette(2.0 * in.uv - 1.0)"),
            "аргумент виньетки — 2·uv − 1 (tonecont.frag:78)"
        );
    }

    /// `BlurOffset = 1/255` в UV — это ШАГ МЕЖДУ ЦЕНТРАМИ текселей текстуры
    /// со стороной 256: у неё крайние центры стоят в 0 и 1, между ними 255
    /// промежутков, то есть `1/(256 − 1)`. Довод сильнее, чем «примерно один
    /// тексель» (тексель равен 1/256 = 0.00390625, а не 1/255): равенство
    /// точное и однозначно указывает на сторону буфера.
    #[test]
    fn blur_offset_is_the_texel_pitch_of_the_blur_buffer() {
        let offset = wgsl_const(include_str!("tone.wgsl"), "BLUR_OFFSET");
        let pitch = offset * f64::from(BLUR_SIZE - 1);
        assert!(
            (pitch - 1.0).abs() < 1e-6,
            "шаг гаусса {pitch} промежутка на буфере {BLUR_SIZE}"
        );
    }

    /// Гаусс оригинала — ровно восемь тапов (крест и диагонали,
    /// `gauss.vert:5-12`) со средним по восьми (`gauss.frag:13`). Ни девятого
    /// тапа в центре, ни весов у него нет.
    #[test]
    fn gauss_keeps_the_eight_taps_of_the_original() {
        let src = include_str!("tone.wgsl");
        let body = src
            .split_once("fn gauss_pass")
            .expect("нет gauss_pass")
            .1
            .split_once("\n}")
            .expect("конец функции")
            .0;
        assert_eq!(
            body.matches("textureSample").count(),
            8,
            "тапов гаусса должно быть восемь"
        );
        assert!(body.contains("sum / 8.0"), "среднее гаусса — деление на 8");
    }

    /// В матче должны быть источник для tone_pass и отдельная цель для UI.
    /// В меню тот же шейдер UI работает без игровой сцены.
    #[test]
    fn the_game_camera_wears_the_tone_pass() {
        use bevy::camera::CameraOutputMode;
        use bevy::ecs::system::RunSystemOnce;
        use bevy::ui::IsDefaultUiCamera;

        let mut game = World::new();
        game.run_system_once(crate::camera::setup).unwrap();
        let mut sources = game.query_filtered::<&Camera, (With<Camera3d>, With<TonePost>)>();
        let mut targets = game.query_filtered::<(&Camera, &CompositingSpace), (With<Camera2d>, With<IsDefaultUiCamera>)>();
        let source = sources.single(&game).unwrap();
        let (target, space) = targets.single(&game).unwrap();
        assert!(matches!(source.output_mode, CameraOutputMode::Skip));
        assert!(matches!(target.output_mode, CameraOutputMode::Write { .. }));
        assert!(target.order > source.order);
        assert_eq!(*space, CompositingSpace::Srgb);

        let mut menu = World::new();
        menu.insert_resource(crate::menu::MenuState::new(false));
        menu.run_system_once(crate::menu::enter).unwrap();
        let mut cameras = menu.query_filtered::<&CompositingSpace, With<Camera2d>>();
        assert_eq!(*cameras.single(&menu).unwrap(), CompositingSpace::Srgb);
    }
}
