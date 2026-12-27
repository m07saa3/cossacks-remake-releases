// ЗЕМЛЯ ОРИГИНАЛА: `tex·(ambient + diffuse·max(0, n·l))`, одна карта теней,
// ни блика, ни френеля, ни кластеризованных источников (кирпич N-P29);
// свет — ПО ВЕРШИНЕ и от ТОЧЕЧНОГО источника (кирпич N-C17a-5).
//
// Порт пары шейдеров класса `HeightField` (`shaders-catalog.md` §4.1,
// деталировка — `terrain-hf-shaders.md`): `data/shaders/obj/hf.pvl.sm.vert` и
// `hf.pvl.smx9.frag` — пара берётся при `ShaderType = stSM30`
// (`config.res:375`, `shaders.lib:916-917`), а это умолчание профиля.
// Здесь ОБА: `@vertex` ниже — порт вершинника, `@fragment` — фрагментника.
// Фрагментник оригинала целиком:
//
//   color.rgb  = texture2D(texUnit0, gl_TexCoord[0].xy).rgb;   // цвет блока
//   color.a    = texture2D(texUnit1, gl_TexCoord[1].xy).a;     // маска стыка
//   color.xyz  = color.xyz*gl_TexCoord[4].xyz + gl_TexCoord[5].xyz;  // свет
//   if (shadowed == 1) { ... color.xyz *= sh + shadowColor.xyz*(1 - sh); }
//   if (fogMode > 0)   color.xyz = mix(gl_Fog.color.xyz, color.xyz, fog);
//
// Три следствия, ради которых шейдер и написан:
//
// 1. **Ни одного слагаемого сверх диффуза.** У материала тайла `Specular = 0`
//    (`reftile.mat:70-75`), так что `tex·(ambient+diffuse)` — это ВЕСЬ свет
//    земли. Прежняя земля шла штатным `StandardMaterial` Bevy: BRDF, френель,
//    карта окружения, обход кластеров источников — всё это на пикселях,
//    которыми земля кроет экран целиком (`perf-plan.md` §10.11).
// 2. **Свет считается в ГАММЕ.** Довод здесь АРХИТЕКТУРНЫЙ, а не подгоночный:
//    у оригинала fixed-function GL, 8-битный кадровый буфер и
//    `HDRType = htPseudoHDR` (`config.res:376`) — весь тракт живёт в гамме, а
//    диффузка тайла лежит в DXT1 без sRGB-флага, то есть `texture2D` отдаёт
//    сырой байт. Наша `.dds` грузится как sRGB и линеаризуется выборкой —
//    поэтому перед формулой возвращаемся в гамму, а после считаем обратно
//    (round-trip точный: кривая та же, что снимает формат). По невязке
//    подгонки эти две модели различаются СЛАБО (линейная 0.97 байта против
//    0.51 у гаммы) — выбор сделан по устройству оригинала, а не по невязке.
// 3. **Тень — тонирование**, а не снятие диффуза: `shadows.md` §3.3 п. 2.
//    Затенённая земля = освещённая × 0.549, а не «остался амбиент».

#import bevy_pbr::{
    forward_io::Vertex,
    mesh_functions,
    mesh_view_bindings::{view, lights},
    mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT,
    shadows,
    shadow_sampling,
    view_transformations::position_world_to_clip,
}

// СВЕТ ЗЕМЛИ. `gl_FrontLightProduct = материал × источник`, материал тайла —
// `Ambient = .15686`, `Diffuse = .78125` (`reftile.mat:80-91` — ЛИЦЕВЫЕ
// свойства, `FrontProperties`; на `:52-63` те же числа изнаночных, а
// `Specular = 0` — на `:98-103`), источник —
// нейтральная тройка таблицы 0 `LSAmbient = 140/255`, `LSDiffuse = 240/255`
// (`colors.lib:27-29`, они же паттерн `light0` в `light.ref:12-49`), глобальный
// амбиент модели освещения — 255 (`colors.lib:24`):
//
//   ambient = matAmbient·(LightModelAmbient + LSAmbient) = .15686·1.5490
//   diffuse = matDiffuse·LSDiffuse                      = .78125·.9412
//
// Спека — `editor-parity.md` §4.3 (её ссылка `reftile.mat:52-59` указывает на
// изнаночные свойства: числа те же, строки другие). Цветность у обоих
// слагаемых нейтральная, поэтому константы скалярные — и это проверено самим
// кадром эталона: подгонка ЦВЕТНОГО света редактора (`light.cfg`) оставляет
// систематическую невязку +2.2 байта по красному и −2.7 по синему, тогда как
// нейтрального — 0.3/0.5 (разбор — блок кирпича N-P29).
const GROUND_AMBIENT: f32 = 0.242980;
const GROUND_DIFFUSE: f32 = 0.735294;

// ПОЛОЖЕНИЕ солнца, а не направление: вершинник оригинала считает
// `l = normalize(gl_LightSource[0].position.xyz - realpos.xyz)`
// (`hf.pvl.sm.vert:13`) — вычитается позиция ВЕРШИНЫ, то есть источник
// точечный. Позиция — `data/env/lights/light.ref:13-16` (`W = 1`), паттерн
// `light0`; её длина ровно 20000, а нормированная она и есть `scene::SUN_DIR`
// (тест `ground_sun_is_the_light_position_of_the_original` держит связь с
// файлом игры и с константой сцены).
//
// `LightStyle = lsParallel` (`light.ref:48`) ответа не меняет: даже если
// движок шлёт вектор с `w = 0`, ЭТОТ шейдер всё равно вычитает позицию
// вершины, а на удалении 20000 обе трактовки сходятся. Цена точечности,
// посчитанная ПО РЕАЛЬНОМУ РАЗМЕРУ КАРТЫ: `ndl` плоской земли =
// `11111.41/|P − p|`, производная по горизонтали `H·X/|P|³ = 2.31e−5` на
// тайл. На карте умолчания 320 тайлов (`crates/sim/src/scenario.rs:1459`)
// `ndl` уходит на 0.00747 — 1.3 % диффуза, 1.40 байта на белом текселе; на
// самой большой поддерживаемой, 640 (`crates/sim/src/zones.rs:882`), — на
// 0.01509, то есть 2.83 байта (тест
// `ground_point_light_is_a_sub_byte_correction`). Столько же — и не меньше —
// стоит вопрос «где карта относительно мирового нуля оригинала»: 3 байта
// худшим случаем (белый тексель на краю карты 640), а не «дешевле байта»; у
// нас нулём служит угол карты.
const SUN_POS: vec3<f32> = vec3<f32>(16629.392578125, 11111.4052734375, 0.0);

// Тон тени оригинала: `ShadowBlendingDiffuse` — тот же множитель, что в
// `vat.wgsl` (тест `render::tests::ground_and_units_share_the_shadow_tint`
// держит их вместе).
// Тон тени — не константа, а СВОЙСТВО МАТЧА: `ShadowBlendingDiffuse` берётся
// из статической таблицы палитры, которую выбирает сезон карты — таблица 0
// летом (`140,140,140`, `colors.lib:33`) и таблица 6 зимой (`180,180,200`,
// `colors.lib:96`; `if GetSeasonType=2 then SetCurrentColorTableIndex(6)`,
// `dogenerate.inc:2075-2077`). Значение раздаёт `render::sync_fog_veil`
// (`client::logic::season::shadow_tint`), rgb — байты палитры, w — запас.

// Базовый шаг PCF у ТЕРРЕЙНА фиксирован и от размера карты теней не зависит:
// `const float of = 1.0/512.0` (`hf.pvl.smx9.frag:22`; на `:23` лежит
// закомментированный `of = 1.0/(shadowSize*0.25)`). Тапов девять.
//
// Единый каскад (scene.rs, SUN_CASCADES) сохраняет один масштаб
// полутени по всей видимой земле. При смене зума меняется объём
// карты (shadow_volume), но шаг в UV остаётся тем же.
const SHADOW_STEP: f32 = 1.0 / 512.0;

// ПОСТ-ОБРАБОТКИ У ЗЕМЛИ БОЛЬШЕ НЕТ.
//
// Множитель кадра, контраст `0.95c + 0.025` и виньетка уехали туда, где у
// оригинала и стоят, — в ЭКРАННЫЙ проход на весь кадр (`render/tone.rs`,
// `render/tone.wgsl`, кирпич N-C17b-1). Земля снова кончается там же, где
// кончается `hf.pvl.smx9.frag`: цвет блока, свет по вершине, тень.
//
// Осталась ОДНА константа — и она честно подписана как невязка СВЕТА, а не
// как тон. Тон-ядро оригинала даёт кадру множитель
// `1.5·(1 + 0.0390625·blur/scene) + color2` (`tonecont.frag:68-71`); замер по
// кадру `editor.parity-austria` даёт на траве 1.53 (потолок формулы —
// 1.5·1.039 + 0.021 = 1.58, и он недостижим: размытая копия усредняет весь
// кадр вместе с тёмной палитрой справа). Пиксельная сверка земли требует
// множителя 1.678 (`editor.palette.reference.png`, разбор — блок N-P29):
// медиана травы (85,92,37) при медиане `grass1.dds` (76,82,30) даёт общий
// множитель 1.0931 = G·(ambient + diffuse·0.5556). Разница — НЕ тон: тон-ядро
// физически не может дать 1.678.
//
// Недобирает СВЕТ земли, и обе причины, которые тут раньше назывались, для
// ОБЪЕКТОВ опровергнуты замером (блок `N-C17a-3` §7.7 и §7.6 п.2, кадр
// `editor.parity-austria` после тон-ядра):
//   - `shaders-plan.md` §6 п.6 (`LIGHT_MODEL_AMBIENT`): равенство 1.0
//     ПОДТВЕРЖДЕНО — отношение «стена в тени / крыша на солнце» у здания
//     0.8893 против 0.8844 у оригинала (мимо на 0.6 %), а гипотеза 0.2 даёт
//     0.8308 (мимо на 6 %);
//   - «солнце редактора» ОТВЕРГНУТО: сборка с вектором `light.cfg:26-31`
//     (−0.3447, 0.9387, 0), то есть 69.8° и `ndl = 0.9387`, вместо солнца
//     МАТЧА (33.75°, `ndl = 0.5556`, решение владельца 2026-08-12) ухудшает
//     дифф тела дома 46.724 → 60.448 % и делает недобор неравномерным
//     (крыша ×0.759, стена ×0.873), тогда как замеренный недобор объекта
//     равномерный.
// Невязка ЗЕМЛИ (замеренная — `ndl = 0.642`, между этими двумя солнцами) тем
// самым осталась без объяснения. ДОЛГ: ждёт своего кирпича, закрывается
// разбором света земли, а не подгонкой тона.
const GROUND_LIGHT_GAP: f32 = 1.098;

// texUnit0 оригинала — цвет блока по UV0.
@group(#{MATERIAL_BIND_GROUP}) @binding(0) var tile_tex: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(1) var tile_smp: sampler;
// texUnit1 оригинала — атлас масок стыка по UV1 (значима альфа).
@group(#{MATERIAL_BIND_GROUP}) @binding(2) var blend_mask: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(3) var blend_smp: sampler;

// Тон тени сезона (см. шапку): rgb — `ShadowBlendingDiffuse` палитры.
@group(#{MATERIAL_BIND_GROUP}) @binding(4) var<uniform> shadow_tint: vec4<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(5) var tile_array: texture_2d_array<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(6) var array_smp: sampler;

// Кривая sRGB (IEC 61966-2-1) — ровно та, что аппаратно снимает с текстуры
// формат `*Srgb` и накладывает обратно запись в кадр, поэтому round-trip
// точный.
fn to_gamma(c: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

// Для земли сохраняем дробное покрытие аппаратного PCF. Бинаризация
// каждого чтения даёт ступени на краю тени и разрывы на тонких ветках.
// Половина исходного радиуса сближает соседние выборки. Кривая усиливает
// полутень, сохраняя палитру в полной тени и на свету.
//
// Каскад берём один — тот, в котором лежит пиксель: у оригинала карта теней
// вообще одна (`ShadowIndex = 0`, `shadows.md` §3.1), и смешивать соседние
// каскады, как это делает `shadows::fetch_directional_shadow`, значит платить
// вторую выборку за эффект, которого в оригинале нет.
//
// Сдвигов выборки (`shadow_depth_bias`/`shadow_normal_bias`) здесь нет
// намеренно: земля тени НЕ отбрасывает (`SelfShadowingTerrain = False`,
// `config.res:383`, у нас — `NotShadowCaster` на каждом куске), а значит
// самозатенения-acne, ради которого сдвиг и существует, у неё быть не может.
fn ground_shadow(world_pos: vec3<f32>, view_z: f32) -> f32 {
    if ((lights.directional_lights[0].flags & DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) == 0u) {
        return 1.0;
    }
    let cascade = shadows::get_cascade_index(0u, view_z);
    if (cascade >= lights.directional_lights[0].num_cascades) {
        return 1.0;
    }
    let local = shadows::world_to_directional_light_local(0u, cascade, vec4<f32>(world_pos, 1.0));
    if (local.w == 0.0) {
        return 1.0;
    }
    let layer = i32(lights.directional_lights[0].depth_texture_base_index + cascade);
    var taps = array<vec2<f32>, 9>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(0.0, -1.0), vec2<f32>(1.0, -1.0),
        vec2<f32>(-1.0, 0.0), vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0),
        vec2<f32>(-1.0, 1.0), vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 1.0),
    );
    var sh = 0.0;
    for (var i = 0; i < 9; i = i + 1) {
        let uv = local.xy + taps[i] * (0.5 * SHADOW_STEP);
        let hit = shadow_sampling::sample_shadow_map_hardware(uv, local.z, layer);
        sh = sh + hit;
    }
    let visibility = sh / 9.0;
    return visibility * visibility;
}

// PVL — СВЕТ СЧИТАЕТСЯ В ВЕРШИНЕ, и это ровно то, что означает имя пары
// (`hf.PVL.sm.vert`). Вершинник оригинала кладёт готовую сумму
// `ambient + diffuse` в интерполянт `gl_TexCoord[4]` (`hf.pvl.sm.vert:38`), а
// фрагментник только домножает на неё цвет (`hf.pvl.smx9.frag:17`). На
// плоскости это неотличимо от попиксельного счёта, на склоне отличимо: Гуро
// против Фонга — внутри квада яркость меняется ЛИНЕЙНО, а не по нормированной
// интерполированной нормали. Клетка земли у нас — один квад на тайл
// (`scene::emit_cell`), так что «внутри квада» это целый тайл экрана.
//
// Своя структура вывода вместо `forward_io::VertexOutput` нужна из-за одного
// поля `light`: свободного интерполянта в штатной структуре нет, а нормаль во
// фрагменте после переноса не нужна вовсе.
#ifdef GROUND_ARRAY
struct GroundVertex {
    @builtin(instance_index) instance_index: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(7) ids: u32,
#ifdef GROUND_LAYER_1
    @location(3) uv_b: vec2<f32>,
    @location(4) uv1: vec2<f32>,
#endif
#ifdef GROUND_LAYER_2
    @location(5) uv2: vec2<f32>,
#endif
#ifdef GROUND_LAYER_3
    @location(6) uv3: vec2<f32>,
#endif
}
#endif

struct GroundVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) light: f32,
    @location(2) uv: vec2<f32>,
#ifdef GROUND_ARRAY
    @location(7) @interpolate(flat) ids: u32,
#endif
#ifdef VERTEX_UVS_B
    @location(3) uv_b: vec2<f32>,
#endif
#ifdef GROUND_LAYER_1
    @location(4) uv1: vec2<f32>,
#endif
#ifdef GROUND_LAYER_2
    @location(5) uv2: vec2<f32>,
#endif
#ifdef GROUND_LAYER_3
    @location(6) uv3: vec2<f32>,
#endif
}

@vertex
#ifdef GROUND_ARRAY
fn vertex(v: GroundVertex) -> GroundVertexOutput {
#else
fn vertex(v: Vertex) -> GroundVertexOutput {
#endif
    var out: GroundVertexOutput;
    let world_from_local = mesh_functions::get_world_from_local(v.instance_index);
    out.world_position =
        mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(v.position, 1.0));
    out.position = position_world_to_clip(out.world_position.xyz);

    // `n = normalize(gl_NormalMatrix*gl_Normal)`, `l` — на ТОЧЕЧНЫЙ источник
    // (`hf.pvl.sm.vert:13-15`). Оригинал считает и то, и другое в глазных
    // координатах, мы — в мировых: между ними жёсткое движение, а от него ни
    // одно скалярное произведение не зависит.
    let n = normalize(mesh_functions::mesh_normal_local_to_world(v.normal, v.instance_index));
    let l = normalize(SUN_POS - out.world_position.xyz);
    // `ambient + diffuse·max(N·L, 0)`; ветка `if (vertexColor == 1) diffuse *=
    // gl_Color` (`hf.pvl.sm.vert:21-22`) МЕРТВА: юниформ `vertexColor` берут
    // из поля состояния `+0x68` (`FUN_00859eb4` @ 0x00859eb4, ветка
    // `PTR_s_vertexColor_008fac3c` -> `*(param_3 + 0x68)`), а подготовка
    // состояния кладёт туда ноль (`FUN_0085ae2c` @ 0x0085ae2c:
    // `*(undefined4 *)(iVar1 + 0x68) = 0`) — разбор `terrain-hf-shaders.md`
    // §11 п. 2 и кирпич N-C17a-4.
    // Спекуляра у земли нет тождественно: `Specular = 0` в `reftile.mat:98-101`,
    // значит `gl_TexCoord[5]` — ноль, и слагаемое `+ gl_TexCoord[5].xyz`
    // (`hf.pvl.smx9.frag:17`) переносить нечего.
    out.light = GROUND_AMBIENT + GROUND_DIFFUSE * max(dot(n, l), 0.0);

    // UV0 берётся у меша, то есть перенесена только ветка `texGen == 0`
    // (`gl_TextureMatrix[0]*gl_MultiTexCoord0`, `hf.pvl.sm.vert:27`).
    // У материалов verticalfront/verticalside проекция texGen меняла бы
    // именно UV0. UV1 остаётся координатой маски (hf.pvl.sm.vert:26-34).
    // Сам уклон не основание менять развёртку: для камня TextureMap
    // назначает обычные rock* (texturemap.inc:577-608, N-C123).
    out.uv = v.uv;
#ifdef GROUND_ARRAY
    out.ids = v.ids;
#endif
#ifdef VERTEX_UVS_B
    out.uv_b = v.uv_b;
#endif
#ifdef GROUND_LAYER_1
    out.uv1 = v.uv1;
#endif
#ifdef GROUND_LAYER_2
    out.uv2 = v.uv2;
#endif
#ifdef GROUND_LAYER_3
    out.uv3 = v.uv3;
#endif
    return out;
}

@fragment
fn fragment(in: GroundVertexOutput) -> @location(0) vec4<f32> {
    // Цвет блока — texUnit0 по UV0; в гамму, потому что свет считается в ней.
#ifdef GROUND_ARRAY
    let tex = to_gamma(textureSample(tile_array, array_smp, in.uv, i32(in.ids & 255u)).rgb);
#else
    let tex = to_gamma(textureSample(tile_tex, tile_smp, in.uv).rgb);
#endif

    // Свет приехал ИЗ ВЕРШИНЫ линейным интерполянтом (PVL, см. выше).
    var color = tex * in.light;

    // Тень тонирует уже посчитанный цвет (`shadows.md` §3.3 п. 2).
    let view_z = dot(
        vec4<f32>(
            view.view_from_world[0].z,
            view.view_from_world[1].z,
            view.view_from_world[2].z,
            view.view_from_world[3].z,
        ),
        vec4<f32>(in.world_position.xyz, 1.0),
    );
    let sh = ground_shadow(in.world_position.xyz, view_z);
    color = color * (sh + shadow_tint.rgb * (1.0 - sh));

    // Невязка света земли (см. GROUND_LIGHT_GAP). Тон кадра — экранный
    // проход `render/tone.wgsl`, сюда он больше не заходит.
    color = color * GROUND_LIGHT_GAP;

    // ТУМАНА ДАЛЬНОСТИ у земли тоже нет, и это утверждение с якорями, а не
    // допущение. Юниформ `fogMode` у пары привязан (`shaders.lib:924`; на
    // соседней `:925` стоит `shadowed`), а палитра матча — таблица 0
    // `default` — задаёт `FogMode = 0` (`colors.lib:36`) при
    // `FogStart 390`/`FogEnd 490` (`colors.lib:34-35`).
    //
    // Как поле палитры доходит до юниформа, корпус показывает не до конца, и
    // потому вывод закрыт с ОБЕИХ сторон развилки. Движок шлёт
    // `байт(состояние+0x65) + 1` под флагом, иначе 0 (`FUN_00859eb4` @
    // 0x00859eb4), сам байт кладёт `FUN_0085ae2c` @ 0x0085ae2c из
    // `*(*(param_2+4)+300)+0x28`, тогда как разбор палитры кладёт `FogMode` в
    // `таблица+0x3c` (`FUN_00584c14` @ 0x00584c14) — равенство этих двух мест
    // не доказано. Развилка: (а) юниформ 0 — ветка `if (fogMode > 0)`
    // (`hf.pvl.smx9.frag:39`) мертва целиком; (б) юниформ 1, то есть LINEAR со
    // сдвигом +1 от `FogMode = 0`, — множитель тождественно единичный, потому
    // что `fog = clamp((end − w)·scale, 0, 1)` (`hf.pvl.smx9.frag:43-44`)
    // равен 1 для всего, что ближе `FogStart = 390`, а камера матча висит в 58
    // единицах от точки прицела (`camera.cfg:6,9` — `SphereHeight`/
    // `SphereLength = 58`), то есть вшестеро ближе порога, и видимая земля
    // укладывается в тот же порядок; `mix(цвет тумана, цвет, 1)` возвращает
    // цвет как есть. В обоих случаях земля НЕ красится, переносить нечего.
    //
    // Значит и ветка `#vendor_ifdef ATI` (`hf.pvl.sm.vert:42-46`), которая
    // считает только координату тумана, безразлична — `gl_TexCoord[0].w` не
    // нужен.
    //
    // Тумана войны у земли нет и быть не должно: пелена оригинала —
    // ПОВЕРХНОСТЬ поверх сцены (`fog-of-war.md` §6.2), у нас это полотно
    // `fow::update` над рельефом. Земля, гасящая себя ещё и сама, чернела бы
    // вдвое против юнита, стоящего на ней.
#ifdef GROUND_LAYER_1
    // Все поверхности совпадают по геометрии. Тень и свет общие, но
    // преобразование sRGB выполняется до смешивания отдельно для каждой DDS.
    let tint = sh + shadow_tint.rgb * (1.0 - sh);
    let weights = textureSample(blend_mask, blend_smp, in.uv_b);
    var result = to_linear(color) * weights.r;
    let layer1 = to_gamma(textureSample(tile_array, array_smp, in.uv1, i32((in.ids >> 8u) & 255u)).rgb);
    result += to_linear(layer1 * in.light * tint * GROUND_LIGHT_GAP) * weights.g;
#ifdef GROUND_LAYER_2
    let layer2 = to_gamma(textureSample(tile_array, array_smp, in.uv2, i32((in.ids >> 16u) & 255u)).rgb);
    result += to_linear(layer2 * in.light * tint * GROUND_LIGHT_GAP) * weights.b;
#endif
#ifdef GROUND_LAYER_3
    let layer3 = to_gamma(textureSample(tile_array, array_smp, in.uv3, i32(in.ids >> 24u)).rgb);
    result += to_linear(layer3 * in.light * tint * GROUND_LIGHT_GAP) * weights.a;
#endif
    return vec4<f32>(result, 1.0);
#else
    var alpha = 1.0;
#ifdef VERTEX_UVS_B
    // texUnit1 — маска стыка: второй набор UV указывает на клетку атласа
    // по коду углов (`scene::ground_meshes`).
    alpha = textureSample(blend_mask, blend_smp, in.uv_b).a;
#endif
    return vec4<f32>(to_linear(color), alpha);
#endif
}
