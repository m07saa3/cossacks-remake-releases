// Гладь воды — перенос фрагментника оригинала
// `data/shaders/water/water.dev.frag` (261 строка; из шести файлов
// `data/shaders/water/` подключены только `water.dev.*`, `water.lib:67-68`).
//
// Что сохранено дословно: все константы (§8 `docs/spec/shaders-catalog.md`),
// формула волн `water_map`, барашки `nautic`, брызги `particles`, затухание
// у берега `coastfade/coastfade2`, тон тени `sh + shadowColor.x*0.7*(1-sh)`.
//
// Чем отличаемся (и почему):
//   * `reflectionMap` — у нас нет прохода зеркального отражения сцены, вместо
//     выборки стоит постоянный цвет неба `reflection` (см. water.rs);
//   * выборки волн идут `textureSampleLevel(..., 0)`: после раннего `return`
//     управление в WGSL перестаёт быть однородным, и производные (а значит
//     мип-уровень) там запрещены;
//   * результат оригинала — сразу 8-битный кадр fixed-function GL, а у нас
//     линейный HDR под тонемаппер Bevy, поэтому на выходе стоит перевод
//     `srgb_to_linear`; масштаб этого перевода — `FRAME_GAIN` (`params.w`) и
//     подъём `TONE_LIFT`, вместе они СНИМАЮТ тон-ядро, которое экранный проход
//     `render/tone.wgsl` наложит на кадр. Причина — свободная `REFLECTION`
//     подогнана по кадру оригинала, УЖЕ прошедшему тон, то есть `rescolor`
//     у нас величина пост-тоновая (разбор и замер — `water.rs`,
//     док-комментарии `FRAME_GAIN` и `REFLECTION`).

#import bevy_pbr::{
    forward_io::VertexOutput,
    mesh_view_bindings::{view, lights, globals},
    mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT,
    shadows,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(0) var hmap_tex: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(1) var hmap_smp: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(2) var wave_tex: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(3) var wave_smp: sampler;
// x/y — карта в тайлах, z — резерв, w — FRAME_GAIN
@group(#{MATERIAL_BIND_GROUP}) @binding(4) var<uniform> params: vec4<f32>;
// xyz — подстановка reflectionMap, w — глубина над ровным дном синей маски.
@group(#{MATERIAL_BIND_GROUP}) @binding(5) var<uniform> reflection: vec4<f32>;

// Тон тени сезона: rgb — `ShadowBlendingDiffuse` палитры, вода читает `.x`.
@group(#{MATERIAL_BIND_GROUP}) @binding(6) var<uniform> shadow_tint: vec4<f32>;

// --- константы оригинала (water.dev.frag:37-47) -----------------------------
const COAST2WATER_FADEDEPTH: f32 = 0.57;
const LARGE_WAVEHEIGHT: f32 = 0.50;
const LARGE_WAVESIZE: f32 = 2.0;
const SMALL_WAVEHEIGHT: f32 = 0.5;
const SMALL_WAVESIZE: f32 = 0.5;
const SOFTLIGHT_FACT: f32 = 170.0;
const GLOSSYLIGHT_FACT: f32 = 120.0;
const PARTICLE_AMOUNT: f32 = 30.0;
const WATERCOLOR: vec3<f32> = vec3<f32>(0.1, 0.24, 0.24);
const WATERCOLOR2: vec3<f32> = vec3<f32>(0.0, 0.025, 0.05);
const WATER_SPECULARCOLOR: vec3<f32> = vec3<f32>(0.4, 0.4, 0.4);
// water.lib:32-33
const TEX_SCALE_S: f32 = 0.1;
const TEX_SCALE_T: f32 = 0.01;
const HDR_MULTIPLIER: f32 = 1.0;

// Подъём чёрного тон-ядра: `ContrastAvgLum*(1 - ContrastContrast)` =
// 0.5*(1 - 0.95) (`data/posteffects/posteffects.lib:13-15, 12`, у нас
// `render/tone.wgsl:63, 62`). Вычитается на выходе — см. `pre_tone` ниже.
const TONE_LIFT: f32 = 0.025;
// Тон тени ВОДЫ: формула `sh + shadowColor.x*0.7*(1-sh)` — water.dev.frag:140.
// Множитель 0.7 — из шейдера, а само `shadowColor` из палитры сезона:
// летом `140,140,140` (colors.lib:33) = 0.549 на канал, зимой `180,180,200`
// (colors.lib:96) = 0.7059. Вместе 0.549·0.7 = 0.384 летом и 0.494 зимой —
// у воды берётся ОДИН канал (`.x`), а не все три.
const WATER_SHADOW_GAIN: f32 = 0.7;

const M: mat2x2<f32> = mat2x2<f32>(vec2<f32>(0.72, -1.60), vec2<f32>(1.60, 0.72));

// Солнце в системе координат ЭТОГО шейдера: у оригинала вершинник кладёт
// `lightVector = vec3(pos.x/4, pos.z/2, pos.y)` (water.dev.vert:20), то есть
// мир (x, вверх, z) → (x/4, z/2, вверх). Наше солнце — scene::SUN_DIR
// (0.83147, 0.55557, 0) — даёт (0.2079, 0, 0.55557).
const LIGHT: vec3<f32> = vec3<f32>(0.207867, 0.0, 0.555570);

fn noise(p: vec2<f32>) -> f32 {
    return textureSampleLevel(wave_tex, wave_smp, p * (1.0 / 256.0), 0.0).x;
}

// Высота дна в точке карты; uv — доля карты в [-0.5, 0.5], как у оригинала.
fn height_map(uv: vec2<f32>) -> f32 {
    let t = (uv + vec2<f32>(0.5, 0.5)) * params.xy + vec2<f32>(0.5, 0.5);
    let size = params.xy + vec2<f32>(1.0, 1.0);
    return textureSampleLevel(hmap_tex, hmap_smp, t / size, 0.0).x;
}

// «Песчаное дно» самого шейдера (water.dev.frag:77-81) — им вода красит то,
// что под ней, ДО смешивания с настоящей землёй через альфу.
fn terrain_map(p: vec2<f32>) -> vec3<f32> {
    // `texture2D(waveMap, p*8.).rgb*.25` — тут выборка ПРЯМАЯ, без деления на
    // 256, которое сидит внутри noise(); текстура серая, канал один.
    let t = textureSampleLevel(wave_tex, wave_smp, p * 8.0, 0.0).x;
    return vec3<f32>(0.175, 0.1375, 0.1) + vec3<f32>(t, t, t) * 0.25;
}

fn water_map(p_in: vec2<f32>, height: f32) -> f32 {
    let t = globals.time;
    var p = p_in;
    let p2 = p * LARGE_WAVESIZE;
    let shift1 = 0.001 * vec2<f32>(t * 160.0 * 2.0, t * 120.0 * 2.0);
    let shift2 = 0.001 * vec2<f32>(t * 190.0 * 2.0, -t * 130.0 * 2.0);

    // крупная «океанская» зыбь
    var f = 0.6000 * noise(p);
    f += 0.2500 * noise(p * M);
    f += 0.1666 * noise(p * M * M);
    let wave = sin(p2.x * 0.622 + p2.y * 0.622 + shift2.x * 4.269)
        * LARGE_WAVEHEIGHT * f * height * height;

    p *= SMALL_WAVESIZE;
    f = 0.0;
    var amp = 1.0;
    var s = 0.5;
    for (var i = 0; i < 9; i += 1) {
        p = M * p * 0.947;
        f -= amp * abs(sin((noise(p + shift1 * s) - 0.5) * 2.0));
        amp = amp * 0.59;
        s *= -1.329;
    }
    return wave + f * SMALL_WAVEHEIGHT;
}

// Барашки на мелководье (water.dev.frag:106-117).
fn nautic(p_in: vec2<f32>) -> f32 {
    var p = p_in * 18.0;
    var f = 0.0;
    var amp = 1.0;
    var s = 0.5;
    for (var i = 0; i < 3; i += 1) {
        p = M * p * 1.2;
        f += amp * abs(smoothstep(0.0, 1.0, noise(p + globals.time * s)) - 0.5);
        amp = amp * 0.5;
        s *= -1.227;
    }
    return pow(1.0 - f, 5.0);
}

// Брызги у уреза (water.dev.frag:119-127).
fn particles(p_in: vec2<f32>) -> f32 {
    var p = p_in * 200.0;
    var f = 0.0;
    var amp = 1.0;
    var s = 1.5;
    for (var i = 0; i < 3; i += 1) {
        p = M * p * 1.2;
        f += amp * noise(p + globals.time * s);
        amp = amp * 0.5;
        s *= -1.227;
    }
    return pow(f * 0.35, 7.0) * PARTICLE_AMOUNT;
}

// Тень солнца на воде: три тапа у оригинала, у нас — штатный PCF Bevy;
// важен ТОН (0.384), а не число тапов.
fn test_shadow(world_pos: vec4<f32>, view_z: f32, frag_xy: vec2<f32>) -> f32 {
    if ((lights.directional_lights[0].flags & DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) == 0u) {
        return 1.0;
    }
    let sh = shadows::fetch_directional_shadow(
        0u, world_pos, vec3<f32>(0.0, 1.0, 0.0), view_z, frag_xy);
    return sh + shadow_tint.x * WATER_SHADOW_GAIN * (1.0 - sh);
}

fn calc_terrain(uv: vec2<f32>, height: f32, shade: f32) -> vec3<f32> {
    var col = terrain_map(uv);
    let h1 = height_map(uv - vec2<f32>(0.0, 0.01));
    let h2 = height_map(uv + vec2<f32>(0.0, 0.01));
    let h3 = height_map(uv - vec2<f32>(0.01, 0.0));
    let h4 = height_map(uv + vec2<f32>(0.01, 0.0));
    let norm = normalize(vec3<f32>(h3 - h4, h1 - h2, 1.0));
    let r0 = vec3<f32>(uv, height);
    let rd = normalize(LIGHT - r0);
    let grad = dot(norm, rd);
    col *= grad + pow(grad, 8.0);
    return mix(col * 0.25, col, shade);
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    // uv оригинала — доля карты, сдвинутая в [-0.5, 0.5] (water.dev.vert:15-16)
    var uv = in.world_position.xz / params.xy - vec2<f32>(0.5, 0.5);

    // Обычные поля и штампы оазисов рисуются одним мешем на разных высотах.
    let water_level = in.world_position.y;
    let deepwater_fadedepth = 0.5 + COAST2WATER_FADEDEPTH;
    let height = height_map(uv);

    // При water_level = cOffsetY = -0.5 это ровно НОЛЬ, и крупный член `wave`
    // (единственный со знакопеременным sin) умирает, умноженный на height².
    // Отсюда весь ответ про узкие реки: water_map остаётся строго ≤ 0, урез
    // стоит на 0.13 ниже плоскости воды в среднем и до 0.24 во впадинах
    // (расчёт — docs/design/m4-water.md §2 п.3).
    let waveheight = clamp(water_level * 3.0 - 1.5, 0.0, 1.0);
    let level = water_level + 0.2 * water_map(uv * 15.0 + vec2<f32>(globals.time * 0.1), waveheight);
    if (height > level) {
        // Оригинал здесь возвращает vec4(0) — гладь просто не видна над урезом.
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }

    let world_pos = in.world_position;
    let view_z = dot(
        vec4<f32>(
            view.view_from_world[0].z,
            view.view_from_world[1].z,
            view.view_from_world[2].z,
            view.view_from_world[3].z,
        ),
        world_pos,
    );
    let watershade = test_shadow(world_pos, view_z, in.position.xy);

    let dif = vec2<f32>(0.0, 0.01);
    let pos = uv * 15.0 / TEX_SCALE_S * (params.x / 128.0) + vec2<f32>(globals.time * 0.01);
    let h1 = water_map(pos - dif, waveheight);
    let h2 = water_map(pos + dif, waveheight);
    let h3 = water_map(pos - dif.yx, waveheight);
    let h4 = water_map(pos + dif.yx, waveheight);
    let normwater = normalize(vec3<f32>(h3 - h4, h1 - h2, 0.15));
    let wavejitter = normwater.xy * TEX_SCALE_T * (level - height);
    uv += wavejitter;

    var rescolor = calc_terrain(uv, height, watershade);

    let coastfade = clamp((level - height) / COAST2WATER_FADEDEPTH, 0.0, 1.0);
    let coastfade2 = clamp((level - height) / deepwater_fadedepth, 0.0, 1.0);
    let intensity = dot(rescolor, vec3<f32>(0.2126, 0.7152, 0.0722));
    var watercolor = mix(WATERCOLOR * intensity, WATERCOLOR2, smoothstep(0.0, 1.0, coastfade2));

    // reflectionMap оригинала: `refcol.xyz *= (r+g+b)*hdrMultiplier`
    let refc = reflection.rgb;
    let refcol = refc * (refc.r + refc.g + refc.b) * HDR_MULTIPLIER;
    watercolor += refcol;

    let r0 = vec3<f32>(uv, water_level);
    let rd = normalize(LIGHT - r0);
    let grad = dot(normwater, rd);
    let specular = pow(max(grad, 0.0), SOFTLIGHT_FACT);
    let specular2 = pow(max(grad, 0.0), GLOSSYLIGHT_FACT);
    let gradpos = dot(vec3<f32>(0.0, 0.0, 1.0), rd);
    let specular1 = smoothstep(0.0, 1.0, pow(max(gradpos, 0.0), 5.0));
    watercolor *= 2.2 + watershade;
    watercolor += (0.2 + 0.8 * watershade) * ((grad - 1.0) * 0.5 + specular) * 0.25;
    watercolor /= (1.0 + specular1 * 1.25);
    watercolor += watershade * specular2 * WATER_SPECULARCOLOR;
    watercolor += watershade * coastfade * (1.0 - coastfade2)
        * (vec3<f32>(0.5, 0.6, 0.7) * nautic(uv) + vec3<f32>(1.0, 1.0, 1.0) * particles(uv));

    rescolor = mix(rescolor, watercolor, coastfade);

    // Перевод «кадр оригинала → наш линейный HDR» (см. шапку файла). Обратная
    // подстановка тон-ядра: экранный проход даёт кадру `1.48066*g + 0.025`
    // (`render/tone.wgsl`), а `rescolor` у нас уже пост-тоновый, поэтому здесь
    // тон снимается — подъём `TONE_LIFT` вычитается, гейн делится
    // (`params.w` = `FRAME_GAIN` = 0.438 = `(1/1.48066)·0.6486`: в него сложены
    // и снятие тона, и остаток шкалы кадра, см. `water.rs`). Обе величины
    // живут в ГАММЕ, как и сам тон.
    let frame = clamp(rescolor, vec3<f32>(0.0), vec3<f32>(1.0));
    let pre_tone = clamp((frame - vec3<f32>(TONE_LIFT)) * params.w, vec3<f32>(0.0), vec3<f32>(1.0));

    // N-C122. На номинальной глубине 0.6 даже без волн вес глади всего
    // 0.6/1.07. Остаток открывал зелёную траву под морем. В этой доле
    // смешиваем дно с рассеянным светом. Это модель клиента, её параметры
    // проверяем по профилю берега в docs/port/bricks/N-C122.md.
    // Толщу берём от спокойной поверхности. Когда волна оставляет меньше
    // четверти столба, сводим её к нулю у уреза. Пропускание на пути
    // к дну и обратно умножаем на линейный спад освещённости дна.
    let column = min(water_level - height, 4.0 * (level - height));
    let depth = saturate(column / reflection.w);
    let through = (1.0 - depth) * (1.0 - depth) * (1.0 - 0.5 * depth);
    // Цвет мелководья держится над склоном, к плоскому дну переходит
    // в глубокий синий. Масштаб яркости из гейна глади в линейном буфере.
    let depth2 = depth * depth;
    let deep = depth2 * depth2;
    let scatter = mix(WATERCOLOR, WATERCOLOR2, deep) * (watershade * params.w * params.w);
    let volume = (1.0 - coastfade2) * (1.0 - through);
    // На глубине собственный цвет фильтрует и рассеянный свет глади.
    // Белые блики (frame.b = 1) оставляем без окраски.
    let tint = mix(vec3<f32>(1.0), WATERCOLOR2 / WATERCOLOR2.b, deep * deep * (1.0 - frame.b));
    let radiance = srgb_to_linear(pre_tone) * coastfade2 * tint + scatter * volume;
    return vec4<f32>(radiance, coastfade2 + volume);
}
