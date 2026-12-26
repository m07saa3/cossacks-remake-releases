// ОКРУЖЕНИЕ: свет классов `Default`/`None` оригинала плюс пелена тумана НА
// ОБЪЕКТЕ — расширение StandardMaterial (bevy ExtendedMaterial) для деревьев,
// камней, пашен, травы штампов.
//
// КАКОЙ ЭТО ШЕЙДЕР У ОРИГИНАЛА. Шейдер объекту окружения выбирает движок по
// `ShaderID` его актора; у шаблона окружения он равен −1
// (`ref/refobj.actor:41-43`) — «своего шейдера нет», и объект получает класс
// `Default` либо `None`. На дефолте ветка SM30 (`config.res:375`
// `ShaderType = stSM30`; `stSM20` приходит только пресетом Low —
// `config.res:66`):
//   `Default` — `shaders.lib:952-977`: `def.ppl.sm.vert` (`:953`) +
//               `def.ppl.smx9.frag` (`:954`), свет ПОПИКСЕЛЬНО;
//   `None`    — `shaders.lib:978-1003`: `pvl.vert` (`:979`) + `pvl.frag`
//               (`:980`), свет В ВЕРШИНЕ и без тени.
// Пара SM20 — блоки `shaders.lib:53-78` (`def.pvl.sm.vert:54` +
// `def.pvl.smx3.frag:55`) и `shaders.lib:79-104` (те же `pvl.vert:80` +
// `pvl.frag:81`). Здесь считается класс `Default` ветки SM30 — попиксельно,
// как здания (`team_tint.wgsl`). Отдельного кода класс `None` не требует:
// блок тени у нас и так под флагом «у солнца включены тени». Оговорка:
// «`None` = `Default` минус тень» верно ТОЛЬКО внутри SM20, где свет и там,
// и там считается в вершине (это и сверяет тест
// `render::tests::env_class_none_is_the_sm20_default_without_shadow`); на
// SM30 `None` вдобавок переносит весь свет из фрагмента в вершину
// (`pvl.vert:18-20, 31-32` против `def.ppl.smx9.frag:15-17`).
//
// ДЕРЕВЬЯ ЭТОТ ЖЕ ШЕЙДЕР КРОЕТ НАМЕРЕННО (кирпич N-C17a-6, спека
// `tree-id6-shaders.md`). Акторы растительности наследуют
// `ref/reftree.actor`, а он ставит `ShaderID = 6` (`reftree.actor:3-4`), то
// есть класс `Custom[6]`: `tree.ppl.id6.vert` + `tree.ppl.id6.frag`
// (`shaders.lib:1430-1432`, седьмая запись списка `Custom` — `:1094`).
// Классу `Default` остаются камни (`refstone.actor:1` → `refobj.actor`),
// телеги, бочки, лодки, заборы, мешки — всё, что не на `reftree.actor`;
// счёт по таблице объектов штампов — 104 против 23 (тест
// `envnodes::tests::vegetation_objects_declare_the_tree_shader_class`).
// НА НЕ-ATI ДЕФОЛТЕ id6 РАВЕН `Default`, и это диффы файлов целиком:
// `tree.ppl.id6.frag` против `def.ppl.smx9.frag` расходится только
// объявлениями `VLUMIN_FACTOR`/`postProc`, четырьмя строками `lumcont`
// ВНУТРИ `if(vertexColor==1)` (`tree.ppl.id6.frag:22-30`) при тождественно
// нулевом юниформе (см. ниже) и закомментированным отладочным блоком;
// `tree.ppl.id6.vert` против `def.ppl.sm.vert` — только блоком
// `#vendor_ifdef ATI` (`:17-20`), где `n.z` разворачивается на нокал-гранях;
// мы берём не-ATI ветку. Множитель `VCOLOR_FACTOR 2.5` классу деревьев не
// принадлежит вовсе: он и в вершиннике `Default` (`def.ppl.sm.vert:1, 26`).
//
// Пелена тумана: у оригинала туман — не оверлей на земле, а ПОВЕРХНОСТЬ,
// которая перекрывает всё, что за ней и ниже (SetFOWElevation в таблице
// импортов cossacks.exe; замер кадра fog-03-zoomout.png: кроны сосен у
// границы срезаны ровно там, где начинается чернота, а внутри неё нет ни
// пикселя дерева — docs/spec/fog-of-war.md §6.2). Поэтому в оригинале дерево
// у края НЕ мигает: чернота наезжает на него плавно, тем же скатом в
// полтайла, что и на землю (§5.1). У нас дерево пряталось целиком, как только
// его клетка в решётке видимости становилась Unknown, и на кромке круга
// обзора объекты мигали. Здесь фрагмент объекта читает ТУ ЖЕ маску, что и
// полотно пелены, по своей мировой точке XZ и гасится ровно на её альфу.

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
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
    mesh_view_bindings::{view, lights},
    mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT,
    shadows,
    shadow_sampling,
}
#endif

// Маска видимости — та же текстура, что натянута на полотно пелены
// (crate::fow): RGB чёрные, альфа = «насколько черно».
@group(#{MATERIAL_BIND_GROUP}) @binding(100) var fog_mask: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(101) var fog_sampler: sampler;
// xy — размер карты в тайлах (полотно пелены лежит ровно на нём, поэтому
// uv = мировая точка / размер), z — есть ли маска вообще (0 — материал
// создан до прихода карты, тумана не применяем), w — запас.
@group(#{MATERIAL_BIND_GROUP}) @binding(102) var<uniform> fog_params: vec4<f32>;

// Продукты «материал × свет» ЭТОГО объекта — считает [`FogVeil::lit`] по
// `FrontProperties` его `.mat`. Константой шейдера их не сделать: у ели
// амбиент 0.125, у камней 0.4, у поля весь свет заменён эмиссией
// (`env.mat:7-9, 31-33, 83-91`).
//   ambient.rgb  — gl_FrontLightModelProduct.sceneColor
//                  + gl_FrontLightProduct[0].ambient (def.ppl.smx9.frag:15);
//   ambient.w    — gl_FrontMaterial.shininess (:17);
//   diffuse.rgb  — gl_FrontLightProduct[0].diffuse (:16);
//   diffuse.w    — gl_FrontMaterial.diffuse.a, множитель выходной альфы (:29);
//   specular.rgb — gl_FrontLightProduct[0].specular (:17);
//   specular.w   — выключатель: 0 = материал ещё на штатном PBR Bevy.
@group(#{MATERIAL_BIND_GROUP}) @binding(103) var<uniform> light_ambient: vec4<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104) var<uniform> light_diffuse: vec4<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(105) var<uniform> light_specular: vec4<f32>;

// Тон тени сезона (см. шапку): rgb — `ShadowBlendingDiffuse` палитры.
@group(#{MATERIAL_BIND_GROUP}) @binding(106) var<uniform> shadow_tint: vec4<f32>;

// ВЕРШИННЫХ ЦВЕТОВ ЗДЕСЬ НЕТ, И ЭТО НЕ УПРОЩЕНИЕ. У класса есть ветка
// `if(vertexColor==1){diffuse*=gl_TexCoord[7]; ambient*=gl_TexCoord[7];}`
// (`def.ppl.smx9.frag:19-23`) с `gl_TexCoord[7] = gl_Color*VCOLOR_FACTOR`,
// `#define VCOLOR_FACTOR 2.5` (`def.ppl.sm.vert:1, 26`), и у ~100 моделей
// окружения в `.osm` дописан хвост пер-вершинных цветов
// (`crates/importer/FORMAT.md:35-36`). В кадр эта ветка не попадает НИКОГДА:
// юниформ `vertexColor` (объявлен `shaders.lib:963` для `Default`, `:989`
// для `None`) привязывается единственным местом — `FUN_00859eb4`
// @ `0x00859eb4`, ветка `PTR_s_vertexColor_008fac3c`, значение из
// `*(int*)(состояние + 0x68)`; а настройка состояния на отрисовку
// `FUN_0085ae2c` @ `0x0085ae2c` обнуляет это поле на КАЖДОМ объекте
// (`0x0085aea9 mov eax,[ebx+0xc0]` — то самое состояние, `0x0085aeaf
// xor edx,edx`, `0x0085aeb1 mov [eax+0x68],edx`) прямо перед выбором шейдера
// `FUN_0085ac30` и привязкой юниформов `FUN_0085a160`. Других записей в поле
// в корпусе нет. Поэтому ни множителя 2.5, ни атрибута цвета у меша
// (`envnodes::parse_env_model`) быть не должно.

// Тон тени оригинала: `ShadowBlendingDiffuse` применяется тем же
// `color.xyz *= sh + shadowColor.xyz*(1-sh)` (`def.ppl.smx9.frag:46`), что у
// юнита, здания и земли.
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

// ПРОСТРАНСТВО СВЕТА — то же, что у юнитов (`vat.wgsl`) и зданий
// (`team_tint.wgsl`): `texture2D` оригинала отдаёт СЫРОЙ гамма-байт
// (диффузка лежит в GL_RGBA, sRGB-раскодировки у него нет), и весь свет
// считается по нему, а наша DDS приезжает линейной — поэтому возвращаемся в
// гамму и живём в ней до конца фрагмента. Текст обязан совпадать построчно с
// vat.wgsl — держит тест render::tests::both_shaders_tint_in_gamma_space.
// НАЧАЛО ГАММЫ (маркер теста)
fn tint_encode(c: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
}

fn tint_decode(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}
// КОНЕЦ ГАММЫ (маркер теста)

#ifndef PREPASS_PIPELINE
// ТЕНЬ ОБЪЕКТА ОКРУЖЕНИЯ ПО-ОРИГИНАЛЬНОМУ: девять тапов решёткой 3x3, тест
// каждого тапа БИНАРНЫЙ, сумма делится на 9. У обоих классов, которые красит
// этот шейдер, выборка тени дословно та же, что у юнита и здания: дерево —
// `tree.ppl.id6.frag:39-53` (9 вызовов `shadow2DProj`, `float of=1.0/shadowSize`
// на `:41`, `sh=sh/9.0` на `:52`), класс `Default` — `def.ppl.smx9.frag:32-46`
// (`:34`, `:45`). Разбор — `docs/spec/shadow-9tap.md` §3.
//
// ШАГ — ОДИН ТЕКСЕЛЬ КАРТЫ, а не `1/512` земли (§4): деф приезжает из
// `perfprobe::shadow_map_size()`, чтобы ехать за `CR_SHADOW_MAP`.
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
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);

#ifdef PREPASS_PIPELINE
    // В предпроходе (глубина и тени) ни свет, ни туман не при чём: тень
    // объекта в темноте ложится на такую же темноту.
    let out = deferred_output(in, pbr_input);
#else
    var out: FragmentOutput;

    // Чистый тексель диффузки: `vec4 tex0 = texture2D(texUnit0, …)`
    // (`def.ppl.smx9.frag:25`). Атрибута вершинного цвета у меша окружения
    // нет (см. шапку), поэтому base_color — ровно тексель на белом
    // `base_color` материала.
    let base = pbr_input.material.base_color;

    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u {
        // Пашня: `Ambient = Diffuse = 0`, весь цвет — эмиссия материала
        // (`env.mat:83-91`), свет и тень её не трогают (`envnodes::field_material`).
        out.color = pbr_input.material.base_color;
    } else if light_specular.w < 0.5 {
        // Материал, которому свет оригинала ещё не назначен (декаль пашни —
        // у неё свой класс `Decal`, кирпич N-C17a-8).
        out.color = apply_pbr_lighting(pbr_input);
    } else {
        // `vec4 tex0 = texture2D(texUnit0, gl_TexCoord[0].xy)` (`:25`) — сырой
        // гамма-байт.
        let tex0 = tint_encode(base.rgb);

        // `n` вершинника оригинала (`def.ppl.sm.vert:15`) — `normalize(
        // gl_NormalMatrix*gl_Normal)`, то есть нормаль меша КАК ЕСТЬ. Никакого
        // разворота к камере класс `Default` не делает; разворот `n.z` есть
        // только у класса деревьев id6 и только на ATI
        // (`tree.ppl.id6.vert:17-20`, `#vendor_ifdef ATI` — «hack dark sides
        // on nocull faces»), это кирпич N-C17a-6.
        //
        // Читать нормали из файла нечего: `.osm` — вариант MD2 БЕЗ таблицы
        // нормалей. Четвёртый `i32` записи вершины кадра тождественно равен 1
        // (`crates/importer/FORMAT.md:32-34`; пересчёт 2026-09-05 по всей
        // поставке: 3897 файлов, 23 576 730 записей вершин, других значений
        // нет — блок кирпича N-C17a-4). Значит нормали считает
        // по геометрии и оригинал, и мы (`importer::smooth_normals`,
        // `envnodes::parse_env_model`), а знак задаёт обмотка грани.
        let v = pbr_input.V;
        // РАСХОЖДЕНИЕ (поведение оставлено как есть): оригинал
        // интерполированную нормаль НЕ перенормирует —
        // `def.ppl.smx9.frag:14` берёт `vec3 n=gl_TexCoord[6].xyz;` сырой,
        // так же `l` (`:12`) и `h` (`:13`); мы нормируем.
        let n = normalize(in.world_normal);
        // `h = normalize(l + e)` (`def.ppl.sm.vert:14`) — полувектор Блинна.
        let h = normalize(SUN + v);

        // Три слагаемых оригинала (`def.ppl.smx9.frag:15-17`), один в один.
        let ambient = light_ambient.rgb;
        let diffuse = max(dot(SUN, n), 0.0) * light_diffuse.rgb;
        // Ветка `if(vertexColor==1)` (`:19-23`) пропущена: юниформ на каждом
        // объекте нулевой (см. шапку).
        let specular = pow(max(dot(h, n), 0.0), light_ambient.w) * light_specular.rgb;

        // `vec4 color = tex0*(ambient+diffuse)+specular` (`:27`): блик
        // кладётся ПОВЕРХ текстуры, а не сквозь неё.
        var lit = tex0 * (ambient + diffuse) + specular;

        // Тень солнца (`:31-47`) — тонирующая, а не «убрать диффуз»: камень в
        // тени дерева темнеет, но читается. Тонируется уже посчитанный цвет и
        // в ГАММЕ — тот же порядок, что у земли, зданий и юнитов. Выключенные
        // тени солнца дают тот же кадр, что класс `None` (`shadowed = false`,
        // `shaders.lib:988` для SM30, `:89` для SM20).
        //
        // Выборка — девять тапов оригинала (`:36-44`; [`object_shadow`]
        // выше), не каскадный бленд Bevy.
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
        // Тумана дальности здесь нет: на палитре матча `default`
        // (`colors.lib:18`) `FogMode = 0` (`colors.lib:36`), и ветка
        // `fogMode > 0` (`:50-63`) не исполняется. ДОЛГ: палитра `dark`
        // (`statictables[5]`, `colors.lib:69`) ставит `FogMode = 2`
        // (`colors.lib:85`) — экспоненциальный туман дальности не перенесён.

        // `color.a = tex0.a*gl_FrontMaterial.diffuse.a` (`:29`): альфа
        // диффузки (её же читает вырезка `bmAlphaTest50`) на константу
        // материала.
        out.color = vec4<f32>(tint_decode(lit), base.a * light_diffuse.w);
    }

    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    // Чёрная пелена поверх: ровно то, что делает с землёй полотно тумана
    // (base_color = BLACK, AlphaMode::Blend) — color*(1-a).
    let dark = fog_darkness(in.world_position.xz, fog_mask, fog_sampler, fog_params);
    out.color = vec4<f32>(out.color.rgb * (1.0 - dark), out.color.a);
#endif

    return out;
}
