// ЭКРАННАЯ ПОСТОБРАБОТКА (N-C17b-1, N-C17b-2).
//
// Вариант финального прохода выбирается при старте по video.post.
// Фильтр и гауссовы проходы общие для всех вариантов.
//
//   filter.frag   — что попадает в HDR-текстуру;
//   gauss.frag    — размытие восемью тапами на радиусе `offset`, среднее /8;
//   tonecont.frag — блум, псевдо-HDR `yd`, контраст и виньетка.
//
// ЦЕПОЧКА ПРОХОДОВ. У оригинала ДВЕ размытых копии кадра, и то, какая куда
// идёт, читается не из имён uniform'ов, а из DOF: `tonedof.frag:37-40`
// смешивает кадр с `color1` по глубине — значит `color1` это размытая СЦЕНА,
// а не яркий отбор (смешивать резкий кадр с блум-маской бессмысленно). Тем же
// `color1` работает `ContrastAfterBlur` (`tonecont.frag:76`) — мягкий фокус.
// Отсюда:
//
//   texUnit1 (color1) = gauss^BlurNumPasses(scene)          — `BlurOffset`,
//                       `BlurNumPasses = 5` (`posteffects.lib:7-8`);
//   texUnit2 (color2) = gauss^HDRNumPasses(filter(scene))   — фильтр берёт
//                       `HDRFilterColor/Start/End`, `HDRSmoothStart/End`
//                       (`:45-54`), проходов `HDRNumPasses = 5` (`:9`).
//
// ГАММА. Тракт оригинала целиком в гамме: fixed-function GL, 8-битные
// кадровые буферы, шейдеры объектов пишут `tex·(ambient+diffuse)` прямо в
// байт (`hf.pvl.smx9.frag:17`). Наша цель кадра — `*Srgb`, выборка из неё
// возвращает ЛИНЕЙНОЕ значение, поэтому на входе каждого прохода мы
// переводим в гамму. Выход тона и промежуточные текстуры хранят гамму
// как есть: формат `Rgba8Unorm` без sRGB, то есть ровно тот
// самый 8-битный буфер оригинала, с его клампом на каждом проходе.

#import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput

// texUnit0 прохода: сцена (у фильтра и копии) либо предыдущая ступень гаусса.
@group(0) @binding(0) var tex0: texture_2d<f32>;
// texUnit1 — размытая сцена (только у тона).
@group(0) @binding(1) var tex1: texture_2d<f32>;
// texUnit2 — HDR-отбор (только у тона).
@group(0) @binding(2) var tex2: texture_2d<f32>;
@group(0) @binding(3) var smp: sampler;

// ---- числа пресета `default` (`posteffects.lib`, `CurrentHDRIndex = 0`) ----

// `HDRFilterColor` = (1,1,1,1) (`posteffects.lib:45-50`).
const FILTER_COLOR: vec3<f32> = vec3<f32>(1.0, 1.0, 1.0);
const FILTER_START: f32 = 0.0; // HDRFilterStart, posteffects.lib:51
const FILTER_END: f32 = 1.0; // HDRFilterEnd, posteffects.lib:52
const SMOOTH_START: f32 = 0.0; // HDRSmoothStart, posteffects.lib:53
const SMOOTH_END: f32 = 1.0; // HDRSmoothEnd, posteffects.lib:54

// `BlurOffset` = 1/255 в UV (`posteffects.lib:7`) — радиус восьмитапника
// `gauss.vert:5-12`. Это ШАГ МЕЖДУ ЦЕНТРАМИ текселей буфера со стороной 256
// (крайние центры в 0 и 1, между ними 255 промежутков: 1/255 = 1/(256−1)), а
// не сам тексель — тексель равен 1/256. Равенство точное и потому указывает
// на сторону буфера: см. тест `blur_offset_is_the_texel_pitch_of_the_blur_buffer`.
const BLUR_OFFSET: f32 = 0.00392156885936856;

const TM_BLUR_OPACITY: f32 = 0.0390625; // posteffects.lib:20
const TM_HDR_INTENCITY: f32 = 1.5; // posteffects.lib:21
const TM_BRIGHT_MAX: f32 = 1.0; // posteffects.lib:28
const TM_MUL_COLOR: vec3<f32> = vec3<f32>(1.0, 1.0, 1.0); // posteffects.lib:22-27

// posteffects.lib:10–15,62–67. Группа выбирается по сезону текущей карты.
struct Contrast {
    average: vec3<f32>,
    factor: f32,
    bright: f32,
    saturation: f32,
}
@group(1) @binding(0) var<uniform> profile: Contrast;
const AFTER_BLUR: f32 = 0.0; // ContrastAfterBlur, posteffects.lib:16
const VIGNETTE_INNER: f32 = 0.9; // ContrastVignetteInner, posteffects.lib:17
const VIGNETTE_OUTER: f32 = 1.9; // ContrastVignetteOuter, posteffects.lib:18
const VIGNETTE_ADJUST: f32 = 1.0; // ContrastVignetteAdjust, posteffects.lib:19

// `const vec3 lumcoeff` (`tonecont.frag:50`).
const LUMCOEFF: vec3<f32> = vec3<f32>(0.2125, 0.7154, 0.0721);

// Кривая sRGB (IEC 61966-2-1) — та же пара, что в `render/ground.wgsl`.
fn to_gamma(c: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
}

// `smoothstep` GLSL и WGSL совпадают: t=clamp((x-e0)/(e1-e0),0,1), t*t*(3-2t).

// ---- проход 1а: `filter.frag` целиком ----
@fragment
fn filter_pass(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    var color = to_gamma(textureSample(tex0, smp, in.uv).rgb);
    // filter.frag:12-13
    var c = dot(color, FILTER_COLOR);
    color = color * (1.0 - smoothstep(FILTER_START, FILTER_END, c));
    // filter.frag:15-16
    c = color.r + color.g + color.b;
    color = color * smoothstep(SMOOTH_START, SMOOTH_END, c);
    return vec4<f32>(color, 1.0);
}

// ---- проход 1б: затравка ветки `Blur` — та же сцена без отбора ----
@fragment
fn copy_pass(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(to_gamma(textureSample(tex0, smp, in.uv).rgb), 1.0);
}

// ---- проход 2: `gauss.frag` + смещения `gauss.vert` ----
@fragment
fn gauss_pass(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let o = BLUR_OFFSET;
    let uv = in.uv;
    var sum = textureSample(tex0, smp, uv + vec2<f32>(o, o)).rgb;
    sum = sum + textureSample(tex0, smp, uv + vec2<f32>(o, -o)).rgb;
    sum = sum + textureSample(tex0, smp, uv + vec2<f32>(-o, o)).rgb;
    sum = sum + textureSample(tex0, smp, uv + vec2<f32>(-o, -o)).rgb;
    sum = sum + textureSample(tex0, smp, uv + vec2<f32>(o, 0.0)).rgb;
    sum = sum + textureSample(tex0, smp, uv + vec2<f32>(-o, 0.0)).rgb;
    sum = sum + textureSample(tex0, smp, uv + vec2<f32>(0.0, o)).rgb;
    sum = sum + textureSample(tex0, smp, uv + vec2<f32>(0.0, -o)).rgb;
    return vec4<f32>(sum / 8.0, 1.0);
}

// `contrastSaturationBrightness` (`tonecont.frag:43-58`).
fn contrast_saturation_brightness(color: vec3<f32>, brt: f32, sat: f32, con: f32) -> vec3<f32> {
    let brtcolor = color * brt;
    let intensity = vec3<f32>(dot(brtcolor, LUMCOEFF));
    let satcolor = mix(intensity, brtcolor, vec3<f32>(sat));
    return mix(profile.average, satcolor, vec3<f32>(con));
}

// `vignette` (`tonecont.frag:35-40`).
fn vignette(pos: vec2<f32>) -> f32 {
    return VIGNETTE_ADJUST - smoothstep(VIGNETTE_INNER, VIGNETTE_OUTER, length(pos));
}

#ifdef TONE_DOF
#ifdef TONE_MSAA
@group(2) @binding(0) var z_buffer: texture_depth_multisampled_2d;
#else
@group(2) @binding(0) var z_buffer: texture_depth_2d;
#endif

// PerspectiveProjection в camera::setup: обратная бесконечная Z, near = 0.1.
// В варианте MSAA глубину для экранного эффекта берём у первого образца.
fn reverse_z(pixel: vec2<i32>) -> f32 {
    let hi = vec2<i32>(textureDimensions(z_buffer)) - vec2<i32>(1);
    return textureLoad(z_buffer, clamp(pixel, vec2<i32>(0), hi), 0);
}

// Та же маска пелены, что у материалов сцены. Обратная проекция
// глубины восстанавливает XZ поверхности, включая вершины зданий.
struct FogProjection {
    world_from_clip: mat4x4<f32>,
    extent: vec2<f32>,
    fog_enabled: f32,
    focus_depth_scale: f32,
}
@group(3) @binding(0) var fog_mask: texture_2d<f32>;
@group(3) @binding(1) var fog_sampler: sampler;
@group(3) @binding(2) var<uniform> fog: FogProjection;

fn fully_hidden(pixel: vec2<i32>, z: f32) -> bool {
    if fog.fog_enabled < 0.5 || z <= 0.0 {
        return false;
    }
    let dims = vec2<f32>(textureDimensions(z_buffer));
    let uv = (clamp(vec2<f32>(pixel), vec2<f32>(0.0), dims - 1.0) + 0.5) / dims;
    let clip = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), z, 1.0);
    let world = fog.world_from_clip * clip;
    let xz = world.xz / world.w;
    return textureSampleLevel(fog_mask, fog_sampler, xz / max(fog.extent, vec2<f32>(1.0)), 0.0).a >= 1.0;
}

const FOCAL_LENGTH: f32 = 128.0; // posteffects.lib:30
const FOCAL_NEAR: f32 = 256.0; // posteffects.lib:31
const FOCAL_FAR: f32 = 256.0; // posteffects.lib:32

fn view_distance(z: f32) -> f32 {
    return 0.1 / max(z, 0.000001);
}

// Сохраняем расстояния в единицах вида, ограничив их диапазоном
// виртуальной конечной проекции [1, focalDFar] (shaders-catalog §6.2).
// Физический near камеры Bevy в десять раз меньше, far бесконечный.
fn focal_depth(z: f32) -> f32 {
    return clamp(view_distance(z), 1.0, FOCAL_FAR);
}

fn defocus(depth: f32) -> f32 {
    return saturate((depth - FOCAL_LENGTH) / FOCAL_NEAR);
}
#endif

#ifdef TONE_FXAA
const EDGE_DEPTH: f32 = 0.015625; // 1/64, tonedofcontssaofxaa.frag:150
// Веса яркости, ограничитель и смещения выборок — tonedofcontssaofxaa.frag:172–200.
const EDGE_LUMA: vec3<f32> = vec3<f32>(0.299, 0.587, 0.114);

// Углы пикселя лежат между центрами текселей. Интерполируем
// обратную глубину до перехода в единицы вида. Один отсчёт на MSAA.
fn depth_edge(p: vec2<i32>, z: f32, depth: f32) -> bool {
    let dx = vec2<i32>(1, 0);
    let dy = vec2<i32>(0, 1);
    let left = z + reverse_z(p - dx);
    let right = z + reverse_z(p + dx);
    let top = reverse_z(p - dy);
    let bottom = reverse_z(p + dy);
    let corners = vec4<f32>(
        focal_depth((left + top + reverse_z(p - dx - dy)) * 0.25),
        focal_depth((right + top + reverse_z(p + dx - dy)) * 0.25),
        focal_depth((left + bottom + reverse_z(p - dx + dy)) * 0.25),
        focal_depth((right + bottom + reverse_z(p + dx + dy)) * 0.25)
    );
    return depth - dot(corners, vec4<f32>(0.25)) >= EDGE_DEPTH;
}

// Усредняем вдоль касательной к яркостному краю. Linear clamp
// даёт субпиксельные отсчёты без отдельного прохода и буфера.
fn edge_color(uv: vec2<f32>) -> vec3<f32> {
    return to_gamma(textureSampleLevel(tex0, smp, uv, 0.0).rgb);
}

fn edge_luma(uv: vec2<f32>) -> f32 {
    return dot(edge_color(uv), EDGE_LUMA);
}

fn edge_filter(uv: vec2<f32>, center: vec3<f32>) -> vec3<f32> {
    let pixel = 1.0 / vec2<f32>(textureDimensions(tex0));
    let corner = 0.5 * pixel;
    let back = vec2<f32>(corner.x, -corner.y);
    let nw = edge_luma(uv - corner);
    let se = edge_luma(uv + corner);
    let ne = edge_luma(uv + back);
    let sw = edge_luma(uv - back);
    let middle = dot(center, EDGE_LUMA);
    let low = min(middle, min(min(nw, ne), min(sw, se)));
    let high = max(middle, max(max(nw, ne), max(sw, se)));
    let tangent = vec2<f32>((se - ne) + (sw - nw), (nw - ne) + (sw - se));
    let span = tangent / (min(abs(tangent.x), abs(tangent.y)) + 1.0 / 128.0);
    let offset = clamp(span, vec2<f32>(-8.0), vec2<f32>(8.0)) * pixel;
    let inner = (edge_color(uv - offset / 6.0) + edge_color(uv + offset / 6.0)) * 0.5;
    let outer = (edge_color(uv - offset * 0.5) + edge_color(uv + offset * 0.5)) * 0.5;
    let average = mix(inner, outer, 0.5);
    let y = dot(average, EDGE_LUMA);
    return select(average, inner, y < low || y > high);
}
#endif

#ifdef TONE_SSAO
// Пресет default, posteffects.lib:34–44. Собственное приближение
// окклюзии в видовых координатах вместо глубины OpenGL.
const AO_CAP: f32 = 0.75;
const AO_RANGE: f32 = 20.0;
const AO_DEPTH: f32 = 0.25;
const AO_TONE: f32 = 1.35;
#ifdef TONE_AMD
const AO_BRIGHT: f32 = 1.0;
#else
const AO_BRIGHT: f32 = 1.2;
#endif

fn visibility(pixel: vec2<i32>, depth: f32) -> f32 {
    // Три равномерные тройки. Уменьшаем вклад удалённых поверхностей
    // и не затемняем пустой пиксель неба поверх границы силуэта.
    if depth > 1200.0 {
        return 1.0;
    }
    let taps = array<vec2<i32>, 9>(
        vec2<i32>(2, 0), vec2<i32>(-1, 2), vec2<i32>(-1, -2),
        vec2<i32>(0, -4), vec2<i32>(3, 2), vec2<i32>(-3, 2),
        vec2<i32>(-8, 0), vec2<i32>(4, -7), vec2<i32>(4, 7)
    );
    var covered = 0.0;
    for (var i = 0; i < 9; i += 1) {
        let tap = pixel + taps[i];
        let z = reverse_z(tap);
        let dz = max(0.0, depth - view_distance(z));
        if dz > 0.0 && dz < AO_RANGE && !fully_hidden(tap, z) {
            covered += min(AO_CAP, dz * AO_DEPTH) * (1.0 - smoothstep(0.0, AO_RANGE, dz));
        }
    }
    return 1.0 - covered / 9.0;
}
#endif

// ---- проход 3: совмещение сцены и двух размытых буферов ----
@fragment
fn tone_pass(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    var color0 = to_gamma(textureSample(tex0, smp, in.uv).rgb);
    let color1 = textureSample(tex1, smp, in.uv).rgb;
    let color2 = textureSample(tex2, smp, in.uv).rgb;
#ifdef TONE_DOF
    let pixel = vec2<i32>(in.position.xy);
    let z = reverse_z(pixel);
    // Полная пелена не должна зависеть от глубины скрытой геометрии,
    // даже после FXAA/DOF и подъёма чёрного контрастом.
    if fully_hidden(pixel, z) {
        var black = vec3<f32>(0.0);
#ifdef TONE_CONTRAST
        black = contrast_saturation_brightness(black, profile.bright, profile.saturation, profile.factor);
        black *= vignette(2.0 * in.uv - 1.0);
#endif
        return vec4<f32>(clamp(black, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
    }
#ifdef TONE_FXAA
    let depth = focal_depth(z);
    if depth_edge(pixel, z, depth) {
        color0 = edge_filter(in.uv, color0);
    }
#endif
#ifdef TONE_SSAO
    let ao = visibility(pixel, view_distance(z));
#endif
    // Normalize only the DOF distance when the camera exceeds its stock height.
    // Apply the scale before the far clamp so distant pixels keep their range.
    let focus_depth = clamp(view_distance(z) * fog.focus_depth_scale, 1.0, FOCAL_FAR);
    color0 = mix(color0, color1, defocus(focus_depth));
#endif
    // tonecont.frag:68
    color0 = color0 + color1 * TM_BLUR_OPACITY;
    // tonecont.frag:70 — при brightMax = 1 вырождается ровно в hdrIntencity.
#ifdef TONE_SSAO
    let intensity = TM_HDR_INTENCITY * AO_TONE;
    let yd = AO_BRIGHT * intensity * (intensity / TM_BRIGHT_MAX + 1.0) / (intensity + 1.0);
#else
    let yd = TM_HDR_INTENCITY * (TM_HDR_INTENCITY / TM_BRIGHT_MAX + 1.0) / (TM_HDR_INTENCITY + 1.0);
#endif
    // tonecont.frag:71
    color0 = color0 * (vec3<f32>(yd / VIGNETTE_ADJUST) + color2 * TM_MUL_COLOR);
#ifdef TONE_SSAO
    // Входная экспозиция откалибрована для ToneCont. Компенсируем
    // усиление до контраста, иначе сдвигаем уровень чёрного даже
    // на поверхности без окклюзии (N-C17b-2).
    color0 /= AO_TONE * AO_BRIGHT;
#endif
#ifdef TONE_CONTRAST
    // tonecont.frag:75
    color0 = contrast_saturation_brightness(color0, profile.bright, profile.saturation, profile.factor);
    // tonecont.frag:76
    color0 = mix(color0, color1, vec3<f32>(AFTER_BLUR));
#endif
#ifdef TONE_SSAO
    color0 *= ao;
#endif
#ifdef TONE_CONTRAST
    // tonecont.frag:78-79
    color0 = color0 * vignette(2.0 * in.uv - 1.0);
#endif
    // Кламп — тот же, что даёт запись в 8-битный кадр оригинала.
    return vec4<f32>(clamp(color0, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
