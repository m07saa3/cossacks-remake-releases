// Масть игрока для СТАТИЧЕСКИХ мешей (здания, стены, руины, леса) —
// расширение StandardMaterial (bevy ExtendedMaterial).
//
// Оригинал красит здание тем же кодом, что и юнита: uniform custColor и одна
// строка во фрагментнике (data/shaders/obj/build.pvl.smx3.id7.frag:12-13,
// build.ppl.smx9.id7.frag:19-20):
//
//   tex0.rgb = mix(tex0.rgb, custColor.rgb*tex0.rgb, tex0.a*custColor.a);
//
// то есть ДОМНОЖЕНИЕ диффузного текселя по маске в альфе, а не подмена цвета.
// Красящиеся тексели у художников нарочно серые, поэтому умножение и даёт
// чистый цвет (docs/spec/player-color.md §5.3, §5.5).
//
// Порядок как в оригинале: масть ДО освещения и теней
// (unit.smx3.id8.frag:38 → :40 → :56; §10.3).
//
// Альфа диффузки в прозрачность НЕ ИДЁТ НИКОГДА — и у призрака постройки
// тоже. Так устроен сам шейдер зданий оригинала
// (data/shaders/obj/build.ppl.smx9.id7.frag:19-24):
//
//   tex0.rgb = mix(tex0.rgb, custColor.rgb*tex0.rgb, tex0.a*custColor.a);
//   vec4 color = tex0*(ambient+diffuse)+specular;
//   color.a = gl_FrontMaterial.diffuse.a;      // <<< КОНСТАНТА материала
//
// то есть альфа .dds служит ИСКЛЮЧИТЕЛЬНО маской масти, а прозрачность
// фрагмента — константа. Именно поэтому оригинал включает призраку
// bmTransparency и не теряет модель. У нас эта константа — uniform `ghost.x`
// (docs/spec/build-ghost.md §4.6).

#import bevy_pbr::{
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::alpha_discard,
}

#ifdef PREPASS_PIPELINE
#import bevy_pbr::{
    prepass_io::{VertexOutput, FragmentOutput},
    pbr_deferred_functions::deferred_output,
}
#else
#import bevy_pbr::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_functions::main_pass_post_lighting_processing,
    mesh_view_bindings::{view, lights},
    mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT,
    shadows,
    shadow_sampling,
}
#endif

// СВЕТ ОРИГИНАЛА (`data/shaders/obj/build.ppl.smx9.id7.frag:15-22`). Фрагментник
// id7 — тот же фиксированный конвейер GL, что у юнита id8 (разбор продуктов —
// `render/vat.wgsl`), с двумя отличиями:
//   * материал ЗДАНИЯ вместо материала юнита;
//   * контурного света НЕТ — шести edge-констант `unit.smx9.id8.frag:10-15` в
//     id7 нет ни одной, слагаемых ровно три (`:15-17`).
//
// Материал — `data/materials/ref/refbuilding.mat`: на него `refurl`-ом смотрят
// 472 из 474 секций `buildings/buildings.mat` (две оставшиеся — леса
// конструктора `detail`/`detailw`, они с `refbase.mat`), а класс шейдера
// назначен там же, где материал: `actors/ref/refbuilding.actor:2-3`
// (`ShaderID = 7`, `ShaderIDNoBones = 7`), и на этот актор `refurl`-ом смотрят
// 534 актора зданий. Используем эти параметры только при отсутствии
// материала. Довески detail и detailw наследуют refbase.mat
// (buildings.mat:537–540,1555–1558), у мостов также свой свет.
const MAT_AMBIENT: f32 = 0.15686; // refbuilding.mat:82-84
const MAT_DIFFUSE: f32 = 0.64314; // refbuilding.mat:88-90
const MAT_SPECULAR: f32 = 0.0; // refbuilding.mat:100-102 — блика у здания нет
const MAT_SHININESS: f32 = 16.0; // refbuilding.mat:105
// Эмиссия материала — ноль (`refbuilding.mat:94-96`), поэтому sceneColor это
// ровно `материал.ambient ⊙ lightModelAmbient`. Ненулевой она бывает у
// призрака — см. `ghost` ниже.
const MAT_EMISSION: f32 = 0.0; // refbuilding.mat:94-96
// Источник — статическая таблица 0 палитры (`env/colors/colors.lib`), та же,
// что у земли и у юнитов: здание, солдат у стены и трава под ними не имеют
// права разъехаться.
const LS_AMBIENT: f32 = 0.549019608; // colors.lib:27 — 140/255
const LS_DIFFUSE: f32 = 0.941176471; // colors.lib:28 — 240/255
const LS_SPECULAR: f32 = 0.501960784; // colors.lib:29 — 128/255
// `lightModelAmbient` — это `Ambient` палитры, а не GL-умолчание 0.2:
// число задаёт сам движок (`glLightModelfv`, `cossacks.exe:0x004d13e6-0x004d13f1`:
// по `0x004d13e6` — `call 0x4e9bec`, перевод цвета из поля `+0x11c`, по
// `0x004d13f1` — `push 0xb53; call 0x4afd24`, сам вызов GL), и равенство
// именно этому полю было ДОПУЩЕНИЕМ — `shaders-plan.md` §6 п.6 (там же
// предупреждение про совпадение имён в `0x004e9e70`). На здании допущение
// ЗАМЕРЕНО на тонированном кадре (после N-C17b-1, блок N-C17a-3 §7):
// сборка с 1.0 и сборка с 0.2 сняты одной сценой `editor.parity-austria`;
// отношение «стена в тени / крыша на солнце» (оно не зависит от общей
// яркости кадра) у оригинала 0.884, у нас при 1.0 — 0.889 (расхождение
// 0.6 %), при 0.2 — 0.831 (6 %); дифф тела дома 46.7 % против 50.5 %.
const LIGHT_MODEL_AMBIENT: f32 = 1.0; // colors.lib:24 — Ambient = 255

// Продукты «материал × свет». Выражены формулой, а не числом: подменить их, не
// тронув данные, нельзя. Свод `shaders-plan.md` §4.3 — 0.243 + 0.605·N·L, блик
// нулевой.
const BUILDING_AMBIENT: f32 = MAT_EMISSION + MAT_AMBIENT * (LIGHT_MODEL_AMBIENT + LS_AMBIENT);
const BUILDING_DIFFUSE: f32 = MAT_DIFFUSE * LS_DIFFUSE;
const BUILDING_SPECULAR: f32 = MAT_SPECULAR * LS_SPECULAR;

// Тон тени оригинала: `ShadowBlendingDiffuse` применяется тем же
// `color.xyz *= sh + shadowColor.xyz*(1-sh)` (`build.ppl.smx9.id7.frag:41`),
// что у юнита и у земли.
// Тон тени — не константа, а СВОЙСТВО МАТЧА: `ShadowBlendingDiffuse` берётся
// из статической таблицы палитры, которую выбирает сезон карты — таблица 0
// летом (`140,140,140`, `colors.lib:33`) и таблица 6 зимой (`180,180,200`,
// `colors.lib:96`; `if GetSeasonType=2 then SetCurrentColorTableIndex(6)`,
// `dogenerate.inc:2075-2077`). Значение раздаёт `render::sync_fog_veil`
// (`client::logic::season::shadow_tint`), rgb — байты палитры, w — запас.

// Солнце матча — тот же вектор, что у юнитов (`render/vat.wgsl`, там же
// разбор: light0 Position = (16629.39, 11111.41, 0), высота 33.75°) и что у
// `scene::SUN_DIR`, который печёт тени.
const SUN: vec3<f32> = vec3<f32>(0.83146961, 0.55557023, 0.0);

// custColor оригинала: xyz — gKeyColor владельца, w — «у материала есть
// маска» (textureformat = tfRGBA, misc.script:5072). Дефолт (0,0,0,0) =
// объект без владельца рисуется без масти, как у оригинала (shaders.ref:80-85).
@group(#{MATERIAL_BIND_GROUP}) @binding(100) var<uniform> cust_color: vec4<f32>;

// Призрак планируемой постройки (docs/spec/build-ghost.md §4):
//   x   — ВЫХОДНАЯ АЛЬФА фрагмента, константа материала (`color.a =
//         gl_FrontMaterial.diffuse.a`, build.frag:24). У обычного здания 1.0.
//   yzw — «свет запрета»: Emission эффекта blink (0.8,0,0)→(0.6,0,0),
//         unit.script:6793-6795. В оригинале эмиссия сидит внутри
//         gl_FrontLightModelProduct.sceneColor и потому УМНОЖАЕТСЯ на
//         текстуру (build.frag:15, 22), а не заливает меш ровным цветом.
//         У обычного здания 0 (refbuilding.mat:93-98).
@group(#{MATERIAL_BIND_GROUP}) @binding(101) var<uniform> ghost: vec4<f32>;

// Маска видимости — та же текстура, что натянута на полотно пелены
// (`crate::fow`). Здание под туманом оригинал РИСУЕТ и тень его кладёт
// всегда: в шейдерах объекта нет ни одного слагаемого FOW
// (`data/shaders/obj/build.pvl.smx3.id7.frag`), туман — ПОВЕРХНОСТЬ поверх
// сцены (`SetFOWElevation`, `docs/spec/fog-of-war.md` §6.2).
@group(#{MATERIAL_BIND_GROUP}) @binding(102) var fog_mask: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(103) var fog_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(104) var<uniform> fog_params: vec4<f32>;

// Тон тени сезона (см. шапку): rgb — `ShadowBlendingDiffuse` палитры.
@group(#{MATERIAL_BIND_GROUP}) @binding(105) var<uniform> shadow_tint: vec4<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(106) var<uniform> building_light: array<vec4<f32>, 2>;

// ПЕЛЕНА ТУМАНА НА ОБЪЕКТЕ. Затемнение точки мира той же маской, что натянута
// на полотно пелены (`crate::fow`): RGB чёрные, альфа = «насколько черно».
// Выборка идёт БЕЗУСЛОВНО (в ветвлении выборка с неявным мипом запрещена), а
// выключатель `params.z` применяется множителем: у пустого биндинга Bevy
// подставляет БЕЛУЮ текстуру, то есть альфу 1 — сплошную черноту.
//
// Текст обязан совпадать во всех трёх шейдерах, которые гасятся туманом
// (`fog_veil.wgsl` — окружение, `team_tint.wgsl` — здания, `vat.wgsl` —
// юниты); держит тест render::tests::three_shaders_share_the_fog_veil.
// НАЧАЛО ПЕЛЕНЫ (маркер теста)
fn fog_darkness(world_xz: vec2<f32>, mask: texture_2d<f32>, smp: sampler, params: vec4<f32>) -> f32 {
    let uv = vec2<f32>(world_xz.x / max(params.x, 1.0), world_xz.y / max(params.y, 1.0));
    let a = textureSample(mask, smp, uv).a;
    return a * step(0.5, params.z);
}
// КОНЕЦ ПЕЛЕНЫ (маркер теста)

// ПРОСТРАНСТВО МАСТИ — то же, что у юнитов (render/vat.wgsl, там же разбор):
// оригинал множит по СЫРОМУ гамма-байту tfRGBA, наша DDS приезжает уже
// линеаризованной, поэтому mix идёт в гамме, а результат декодируется назад.
// Текст функций обязан совпадать с vat.wgsl построчно — держит тест
// render::tests::both_shaders_tint_in_gamma_space.
// НАЧАЛО ГАММЫ (маркер теста)
fn tint_encode(c: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
}

fn tint_decode(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

// Строка оригинала (unit.smx3.id8.frag:37-38, build.pvl.smx3.id7.frag:12-13):
//   tex0.rgb = mix(tex0.rgb, custColor.rgb*tex0.rgb, tex0.a*custColor.a);
fn apply_tint(linear_rgb: vec3<f32>, cust_rgb: vec3<f32>, mask: f32) -> vec3<f32> {
    let gamma = tint_encode(linear_rgb);
    return tint_decode(mix(gamma, cust_rgb * gamma, mask));
}
// КОНЕЦ ГАММЫ (маркер теста)

#ifndef PREPASS_PIPELINE
// ТЕНЬ ЗДАНИЯ ПО-ОРИГИНАЛЬНОМУ: девять тапов решёткой 3x3, тест каждого тапа
// БИНАРНЫЙ (`shadow2DProj(...).r < 0.999 ? 0.0 : 1.0`), сумма делится на 9 —
// покрытие квантовано на десять уровней (`build.ppl.smx9.id7.frag:27-42`;
// разбор — `shadow-9tap.md` §3, §11.5). Тело один в один с юнитом: у
// оригинала эти шестнадцать строк тоже скопированы в оба фрагментника
// дословно (`unit.smx9.id8.frag:48-63`), поэтому и у нас копия, а не общий
// модуль — расхождение шага между классами было бы ошибкой переноса.
//
// ШАГ — ОДИН ТЕКСЕЛЬ КАРТЫ (`float of = 1.0/shadowSize`, `:29`), НЕ `1/512`
// земли: у земли своя жёсткая константа и непривязанный юниформ
// (`hf.pvl.smx9.frag:22`, `shaders.lib:930`) — механизмы разные
// (`shadow-9tap.md` §4). Число приезжает шейдер-дефом из
// `perfprobe::shadow_map_size()` и едет за `CR_SHADOW_MAP`.
const SHADOW_STEP: f32 = 1.0 / f32(#{CR_SHADOW_MAP_SIZE}u);

// Возвращает покрытие светом: 1 — открыт солнцу, 0 — в тени. Каскад один
// (`ShadowIndex = 0`, `light.ref:52`). Сдвигов ВЫБОРКИ нет: весь сдвиг
// оригинала лежит на кастере и при записи глубины — `glPolygonOffset(10, 2)`
// (`render::SHADOW_POLYGON_OFFSET`). Подробный разбор — `render/vat.wgsl`.
fn object_shadow(world_pos: vec4<f32>, view_z: f32) -> f32 {
    let cascade = shadows::get_cascade_index(0u, view_z);
    if (cascade >= lights.directional_lights[0].num_cascades) {
        return 1.0;
    }
    let local = shadows::world_to_directional_light_local(0u, cascade, world_pos);
    if (local.w == 0.0) {
        return 1.0;
    }
    let layer = i32(lights.directional_lights[0].depth_texture_base_index + cascade);
    var taps = array<vec2<f32>, 9>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(-1.0, 1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, -1.0),
        vec2<f32>(-1.0, 0.0),
    );
    var sh = 0.0;
    for (var i = 0; i < 9; i = i + 1) {
        let uv = local.xy + taps[i] * SHADOW_STEP;
        let hit = shadow_sampling::sample_shadow_map_hardware(uv, local.z, layer);
        sh = sh + step(0.999, hit);
    }
    return sh / 9.0;
}
#endif

@fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    // base_color.a здесь — альфа диффузки (base_color материала непрозрачен).
    let rgb = pbr_input.material.base_color.rgb;
    let mask = pbr_input.material.base_color.a * cust_color.a;
    pbr_input.material.base_color = vec4<f32>(
        apply_tint(rgb, cust_color.rgb, mask),
        pbr_input.material.base_color.a,
    );
    // Покрашенный тексель — то самое tex0 строки 22 build.frag, на которое
    // умножается свет (и «свет запрета» ниже).
    let tex = pbr_input.material.base_color.rgb;

    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);

#ifdef PREPASS_PIPELINE
    let out = deferred_output(in, pbr_input);
#else
    var out: FragmentOutput;

    // `vec4 tex0 = texture2D(texUnit0, ...)` оригинала (`build.frag:19`) — это
    // СЫРОЙ гамма-байт: диффузка лежит в GL_RGBA, sRGB-раскодировки у
    // `texture2D` нет, и весь свет ниже считается по нему. Наша приезжает
    // линейной (`Image::from_buffer(..., is_srgb = true)`,
    // `buildings/mesh.rs:117`), поэтому возвращаемся в гамму и живём в ней до
    // конца фрагмента — тот же порядок, что у юнита (`vat.wgsl`) и у земли
    // (`ground.wgsl`).
    let tex0 = tint_encode(tex);

    // `n` и `e` вершинника оригинала (`build.ppl.sm.id7.vert:10-13`). Меши GSC
    // двусторонние (`cull_mode: None`, `buildings/mesh.rs:151-152`), поэтому
    // нормаль разворачиваем к камере — как в `vat.wgsl`: обмотка граней у
    // моделей произвольная, и признака `front_facing` для них мало.
    let v = pbr_input.V;
    var n = pbr_input.N;
    if (dot(n, v) < 0.0) { n = -n; }
    // `h = normalize(l + e)` (`:12`) — полувектор Блинна.
    let h = normalize(SUN + v);

    // Три слагаемых оригинала (`build.ppl.smx9.id7.frag:15-17`), один в один.
    // «Свет запрета» призрака — не заливка поверх кадра, а материалова ЭМИССИЯ
    // внутри `gl_FrontLightModelProduct.sceneColor` (`:15`), то есть слагаемое
    // ambient, которое УМНОЖАЕТСЯ на текстуру: `tex0*(0.8,0,0 + ambient +
    // diffuse)` — здание с различимой кровлей, залитое красным СВЕТОМ
    // (`docs/spec/build-ghost.md` §4.6). У построенного здания ghost.yzw = 0 и
    // слагаемое ничего не меняет (`refbuilding.mat:94-96`).
    let has_light = building_light[0].w > 0.0;
    let material_ambient = select(vec3<f32>(BUILDING_AMBIENT), building_light[0].rgb, has_light);
    let material_diffuse = select(vec3<f32>(BUILDING_DIFFUSE), building_light[1].rgb, has_light);
    let ambient = material_ambient + ghost.yzw;
    let diffuse = max(dot(SUN, n), 0.0) * material_diffuse;
    // Блик у здания ровно нулевой (`Specular = 0`, `refbuilding.mat:100-102`),
    // но слагаемое оригинала на месте вместе со своей степенью 16: и то, и
    // другое — числа файла, а не решение рендера.
    let specular = pow(max(dot(h, n), 0.0), MAT_SHININESS) * BUILDING_SPECULAR;

    // `vec4 color = tex0*(ambient+diffuse)+specular` (`:22`): блик кладётся
    // ПОВЕРХ текстуры, а не сквозь неё. Контурного света у id7 нет.
    var lit = tex0 * (ambient + diffuse) + vec3<f32>(specular);

    // Тень солнца (`:27-42`) — тонирующая, а не «убрать диффуз»: здание в тени
    // другого темнеет, но читается. Тонируется уже посчитанный цвет и в ГАММЕ —
    // тот же порядок, что у земли и у юнитов.
    //
    // Выборка — девять тапов оригинала ([`object_shadow`] выше), не каскадный
    // бленд Bevy.
    if ((lights.directional_lights[0].flags & DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {
        let view_z = dot(
            vec4<f32>(
                view.view_from_world[0].z,
                view.view_from_world[1].z,
                view.view_from_world[2].z,
                view.view_from_world[3].z,
            ),
            pbr_input.world_position,
        );
        let sh = object_shadow(pbr_input.world_position, view_z);
        lit *= sh + shadow_tint.rgb * (1.0 - sh);
    }
    // Тумана дальности у оригинала здесь НЕТ: ветка `fogMode > 0` (`:45-58`)
    // на игровых палитрах мертва — `FogMode = 0` (`colors.lib:36`).

    out.color = vec4<f32>(tint_decode(lit), 1.0);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    // `color.a = gl_FrontMaterial.diffuse.a` (`build.frag:24`) — КОНСТАНТА
    // материала: у построенного здания 1 (`refbuilding.mat:91`), у призрака —
    // uniform `ghost.x`. Альфа диффузки в прозрачность не идёт никогда.
    //
    // Цвет УМНОЖЕН на альфу: материал призрака ходит AlphaMode::Premultiplied
    // (почему именно он — `buildings::ghost_material`), а для него Bevy
    // премультипликацию оставляет шейдеру (pbr_functions.wgsl:964-967).
    // У обычного здания ghost.x = 1, и строка ничего не меняет.
    out.color = vec4<f32>(out.color.rgb * ghost.x, ghost.x);
    // Чёрная пелена поверх — ровно то, что делает с землёй полотно тумана
    // (base_color = BLACK, AlphaMode::Blend): color*(1-a). Гасится и цвет
    // призрака: у оригинала туман поверх него такая же поверхность.
    let dark = fog_darkness(in.world_position.xz, fog_mask, fog_sampler, fog_params);
    out.color = vec4<f32>(out.color.rgb * (1.0 - dark), out.color.a);
#endif

    return out;
}
