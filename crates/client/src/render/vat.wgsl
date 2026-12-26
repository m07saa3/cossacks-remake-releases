// VAT-шейдер крауд-рендера (M3, ADR-0010): позиция и нормаль вершины
// читаются из текстур Rgba16Float по (столбец = номер рендер-вершины из
// UV_1.x, строка = кадр). Фазу кадра гонит CPU-аниматор
// (client::logic::anim) через storage-буфер инстансов, индексируемый
// MeshTag (mesh_functions::get_tag) — Bevy собирает всех юнитов класса в
// один multidraw автобатчингом.

#import bevy_pbr::{
    mesh_functions::{get_world_from_local, get_tag, mesh_position_local_to_world},
    view_transformations::position_world_to_clip,
    mesh_view_bindings::{view, lights},
    mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT,
    shadows,
    shadow_sampling,
}

// Тон тени оригинала: ShadowBlendingDiffuse. Шейдер юнита оригинала
// (unit.smx3.id8.frag) домножает цвет на него по покрытию тенью:
//   color.xyz *= sh + shadowColor.xyz*(1-sh)
// Тон тени — не константа, а СВОЙСТВО МАТЧА: `ShadowBlendingDiffuse` берётся
// из статической таблицы палитры, которую выбирает сезон карты — таблица 0
// летом (`140,140,140`, `colors.lib:33`) и таблица 6 зимой (`180,180,200`,
// `colors.lib:96`; `if GetSeasonType=2 then SetCurrentColorTableIndex(6)`,
// `dogenerate.inc:2075-2077`). Значение раздаёт `render::sync_fog_veil`
// (`client::logic::season::shadow_tint`), rgb — байты палитры, w — запас.

// КОНТУРНЫЙ СВЕТ (rim) — шесть констант оригинала `unit.smx9.id8.frag:10-15`,
// значения дословные. `edgeMulLight = 0` выключает вклад ambient+diffuse, то
// есть контур это ПОСТОЯННАЯ добавка 0.2, размазанная по краю силуэта
// множителем `edgescale`; `edgeMinLength = 0` не отсекает ничего никогда
// (см. `unit_rim_constants_match_the_original`).
const EDGE_WIDTH: f32 = 0.1; // unit.smx9.id8.frag:10
const EDGE_MIN_SCALE: f32 = 0.1; // :11
const EDGE_MUL_SCALE: f32 = 4.0; // :12
const EDGE_ADD_DIFF: f32 = 0.2; // :13 — vec4(0.2, 0.2, 0.2, 0.2)
const EDGE_MUL_LIGHT: f32 = 0.0; // :14
const EDGE_MIN_LENGTH: f32 = 0.0; // :15

// `float bias(float value, float b)` оригинала (`unit.smx9.id8.frag:17-20`):
// степень, подобранная так, что bias(0.5, b) = b.
fn edge_bias(value: f32, b: f32) -> f32 {
    if (b > 0.0) {
        return pow(value, log2(b) / log2(0.5));
    }
    return 0.0;
}

@group(#{MATERIAL_BIND_GROUP}) @binding(0) var vat_pos: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(1) var vat_nrm: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(2) var diffuse_tex: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(3) var diffuse_smp: sampler;
// инстанс: x = строка начала цикла, y = длина цикла (кадров),
//          z = фаза в кадрах [0, len), w = ЦВЕТ владельца (0..12), не сторона
@group(#{MATERIAL_BIND_GROUP}) @binding(4) var<storage, read> instances: array<vec4<f32>>;
// Продукты палитры и FrontProperties назначаются каждой части в Rust.
// Вместе с маской занимают прежний binding 5 (render::VatSurface).
struct VatSurface {
    params: vec4<f32>,
    ambient: vec4<f32>,  // w = shininess
    diffuse: vec4<f32>,  // w = альфа материала
    specular: vec4<f32>,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(5) var<uniform> surface: VatSurface;
// Маска видимости — та же текстура, что натянута на полотно пелены
// (`crate::fow`). Юнит под туманом у оригинала рисуется всегда: FOW — не
// слагаемое шейдера объекта, а ПОВЕРХНОСТЬ поверх сцены (`SetFOWElevation`,
// `docs/spec/fog-of-war.md` §6.2, §8).
@group(#{MATERIAL_BIND_GROUP}) @binding(6) var fog_mask: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(7) var fog_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(8) var<uniform> fog_params: vec4<f32>;

// Тон тени сезона (см. шапку): rgb — `ShadowBlendingDiffuse` палитры.
@group(#{MATERIAL_BIND_GROUP}) @binding(9) var<uniform> shadow_tint: vec4<f32>;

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

struct VertexIn {
    @builtin(instance_index) instance_index: u32,
    // кадр 0 — шейдер его не читает (нужен раскладке меша и авто-AABB)
    @location(0) position: vec3<f32>,
    @location(2) uv: vec2<f32>,
    // x = номер рендер-вершины: @builtin(vertex_index) ему НЕ равен из-за
    // base_vertex слаб-аллокатора мешей Bevy
    // y = число вершин (логическая ширина кадра VAT).
    @location(3) vid: vec2<f32>,
}

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_nrm: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) @interpolate(flat) color_idx: u32,
    @location(4) view_dir: vec3<f32>,
    @location(5) half_dir: vec3<f32>,
}

// light.ref:13–15. Сохраняем приближение далёкого источника постоянным
// направлением scene::SUN_DIR. В unit.sm.id8.vert:11 перед нормированием
// из позиции источника вычитается позиция вершины.
const SUN: vec3<f32> = vec3<f32>(0.83146961, 0.55557023, 0.0);

// Палитра МОДЕЛЕЙ оригинала — gKeyColor (classes.script:7990-8014):
// значения ir*koef/255, НЕ клампятся в 1.0 (у цветов 4 и 6 законно 1.2 —
// это множитель в шейдере, а не цвет в фреймбуфере).
//
// ЕДИНСТВЕННЫЙ источник таблицы — client::logic::playercolor::key_color;
// тест render::tests::wgsl_palette_matches_key_color сверяет эти литералы с
// ним построчно, поэтому таблицы не могут разъехаться молча.
// НАЧАЛО ПАЛИТРЫ (маркер теста)
fn key_color(i: u32) -> vec3<f32> {
    var palette = array<vec3<f32>, 13>(
        vec3<f32>(0.73960787, 0.00000000, 0.00000000), // 0 красный
        vec3<f32>(0.07058824, 0.40000000, 0.90352941), // 1 синий
        vec3<f32>(0.19843137, 0.81176471, 0.66745098), // 2 бирюзовый
        vec3<f32>(0.54784314, 0.21568627, 0.81960784), // 3 фиолетовый
        vec3<f32>(1.20000000, 0.42352941, 0.00000000), // 4 оранжевый
        vec3<f32>(0.00000000, 0.64313725, 0.00000000), // 5 зелёный
        vec3<f32>(0.65882353, 1.07294118, 1.20000000), // 6 голубой
        vec3<f32>(1.00000000, 0.31372549, 0.54901961), // 7 розовый
        vec3<f32>(1.00000000, 0.74509804, 0.00000000), // 8 жёлтый
        vec3<f32>(0.00000000, 0.50196078, 0.54901961), // 9 тёмно-бирюзовый
        vec3<f32>(0.54901961, 0.74509804, 0.31372549), // 10 оливковый
        vec3<f32>(0.47450980, 0.38823529, 0.15098039), // 11 хаки
        vec3<f32>(0.43568627, 0.22431373, 0.00000000), // 12 коричневый (наёмник)
    );
    // КОНЕЦ ПАЛИТРЫ (маркер теста)
    // Вне 0..12 покраски нет вовсе (misc.script:5070) — белый множитель.
    if (i >= 13u) {
        return vec3<f32>(1.0, 1.0, 1.0);
    }
    return palette[i];
}

// ПРОСТРАНСТВО МАСТИ. Оригинал держит диффузку в tfRGBA (= GL_RGBA,
// refunit.mat/refbuilding.mat), то есть БЕЗ sRGB-раскодировки: texture2D
// отдаёт сырой 8-битный ГАММА-байт, и mix масти считается прямо по нему.
// Наша DDS грузится как Bc3RgbaUnormSrgb (иначе текстура будет светлее
// оригинала везде, где масти нет), и textureSample линеаризует rgb — поэтому
// перед формулой возвращаемся в гамму, а после декодируем обратно.
//
// Разница не косметическая: у синего mix в линейном давал доли каналов
// 0.34:0.71:1.00 вместо 0.078:0.443:1.000 оригинала. Совпадал лишь красный,
// у которого два канала множатся на ноль (ноль от пространства не зависит).
//
// Значения gKeyColor линеаризовать НЕЛЬЗЯ: в скрипте это ir*koef/255, то есть
// доли тех же гамма-байтов (classes.script:8012-8014).
//
// Кривая — стандартная sRGB (IEC 61966-2-1), ровно та, что аппаратно снимает
// с текстуры формат *Srgb, поэтому round-trip точный. Клампа нет: у цветов 4
// и 6 множитель 1.2, и в оригинале он тоже уезжает выше единицы, а срезается
// уже при записи в 8-битный кадр.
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


// ТЕНЬ ОБЪЕКТА ПО-ОРИГИНАЛЬНОМУ: девять тапов фиксированной решёткой 3x3,
// тест каждого тапа БИНАРНЫЙ (`shadow2DProj(...).r < 0.999 ? 0.0 : 1.0`),
// сумма делится на 9 — покрытие квантовано на десять уровней
// (`unit.smx9.id8.frag:48-63`, `shadow-9tap.md` §3, §11.5).
//
// ШАГ — ОДИН ТЕКСЕЛЬ КАРТЫ (`float of = 1.0/shadowSize`, `:50`), и это НЕ то
// же число, что у земли: у земли жёсткий `const float of = 1.0/512.0`
// (`hf.pvl.smx9.frag:22`), а юниформ `shadowSize` её классу даже не привязан
// (`shadowSize = false`, `shaders.lib:930`) — два РАЗНЫХ механизма, сводить их
// «для единообразия» нельзя (`shadow-9tap.md` §4). Поэтому число приезжает
// шейдер-дефом из `perfprobe::shadow_map_size()`: `CR_SHADOW_MAP` меняет
// сторону карты на запуске, и шаг обязан ехать за ней.
const SHADOW_STEP: f32 = 1.0 / f32(#{CR_SHADOW_MAP_SIZE}u);

// Возвращает покрытие светом: 1 — открыт солнцу, 0 — в тени. Решётка `taps` —
// девять смещений оригинала (`unit.smx9.id8.frag:52-61`): (0,0) и восемь
// соседей. У оригинала они прибавляются к ПРОЕКТИВНОЙ координате
// `gl_TexCoord[3]` ДО деления на q, но проекция тени ортографическая
// (`glOrtho`, `shadow-9tap.md` §5), q = 1, и смещение приходит в UV как есть.
//
// Каскад берём ОДИН — тот, в котором лежит пиксель: у оригинала карта теней
// одна (`ShadowIndex = 0`, `light.ref:52`), и бленд двух каскадов
// (`shadows::fetch_directional_shadow`) — вторая выборка за эффект, которого в
// оригинале нет. Сцена и так держит `num_cascades: 1` (`scene.rs`), эта ветка
// лишь не даёт шагу разъехаться, если каскадов станет больше.
//
// СДВИГОВ ВЫБОРКИ ЗДЕСЬ НЕТ — как у оригинала: ни `shadow_normal_bias`, ни
// `shadow_depth_bias` Bevy (`bevy_pbr-0.19.0/src/render/shadows.wgsl:191-193`),
// потому что весь сдвиг оригинала лежит на КАСТЕРЕ и при ЗАПИСИ глубины —
// `glPolygonOffset(10, 2)` (`render::SHADOW_POLYGON_OFFSET`, адреса там же).
// Это не мелочь стиля: сдвиг при выборке двигает точку приёма по нормали и
// съедает тонкие детали силуэта (ноги, пика — `shadows.md` §5, §6.2), сдвиг
// при записи их не трогает. Замер обеих ветвей — блок кирпича N-C17a-9.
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

// The logical row is an animation frame; the physical row may wrap earlier.
fn vat_coord(vid: u32, row: u32, stride: u32, width: u32) -> vec2<u32> {
    if stride == width {
        return vec2<u32>(vid, row);
    }
    let index = row * stride + vid;
    return vec2<u32>(index % width, index / width);
}

@vertex
fn vertex(in: VertexIn) -> VertexOut {
    let base_row = get_tag(in.instance_index) * 2u;
    let inst = instances[base_row];
    let old = instances[base_row + 1u];
    let len = max(inst.y, 1.0);
    // фаза приходит с CPU уже внутри цикла; межкадровая интерполяция — mix
    let f0 = clamp(floor(inst.z), 0.0, len - 1.0);
    let ft = clamp(inst.z - f0, 0.0, 1.0);
    var f1 = f0 + 1.0;
    // луп замыкается конец->начало; у once-циклов CPU ставит фазу ровно
    // len-1, ft = 0 — обход безвреден
    if (f1 >= len) { f1 = 0.0; }
    let row0 = u32(inst.x + f0);
    let row1 = u32(inst.x + f1);

    let vid = u32(in.vid.x + 0.5);
    let stride = u32(in.vid.y);
    let width = textureDimensions(vat_pos).x;
    let uv0 = vat_coord(vid, row0, stride, width);
    let uv1 = vat_coord(vid, row1, stride, width);
    let p0 = textureLoad(vat_pos, uv0, 0).xyz;
    let p1 = textureLoad(vat_pos, uv1, 0).xyz;
    var pos_local = mix(p0, p1, ft);

    let n0 = textureLoad(vat_nrm, uv0, 0).xyz;
    let n1 = textureLoad(vat_nrm, uv1, 0).xyz;
    var nrm_local = mix(n0, n1, ft);

    // N-C64. Строки прежней позы уже ограничены концом окна на CPU.
    if old.z > 0.0 {
        let a = vat_coord(vid, u32(old.x), stride, width);
        let b = vat_coord(vid, u32(old.y), stride, width);
        let p = mix(textureLoad(vat_pos, a, 0).xyz, textureLoad(vat_pos, b, 0).xyz, ft);
        pos_local = mix(pos_local, p, old.z);
        let n = mix(textureLoad(vat_nrm, a, 0).xyz, textureLoad(vat_nrm, b, 0).xyz, ft);
        let mixed = mix(nrm_local, n, old.z);
        // Противоположные нормали могут взаимно погаситься в середине перехода.
        nrm_local = select(nrm_local, mixed, dot(mixed, mixed) > 1e-10);
    }

    let world_from_local = get_world_from_local(in.instance_index);
    let world_pos = mesh_position_local_to_world(world_from_local, vec4<f32>(pos_local, 1.0));

    var out: VertexOut;
    out.clip = position_world_to_clip(world_pos.xyz);
    out.world_pos = world_pos.xyz;
    // масштаб запечён в VAT, у трансформов юнитов он строго 1 — нормаль
    // можно вращать матрицей модели
    // unit.sm.id8.vert:10–13. Нормируем до интерполяции по треугольнику.
    out.world_nrm = normalize((world_from_local * vec4<f32>(nrm_local, 0.0)).xyz);
    out.view_dir = normalize(view.world_position - world_pos.xyz);
    out.half_dir = normalize(SUN + out.view_dir);
    out.uv = in.uv;
    out.color_idx = u32(inst.w);
    return out;
}

@fragment
fn fragment(in: VertexOut) -> @location(0) vec4<f32> {
    let base = textureSample(diffuse_tex, diffuse_smp, in.uv);

    // Формула масти ОРИГИНАЛА (data/shaders/obj/unit.smx9.id8.frag:38) —
    // в apply_tint, считается в ГАММЕ (см. блок выше).
    // Альфа DXT5 — маска перекраски, НЕ прозрачность (материал Opaque).
    // params.y — custColor.a оригинала: 1 у материала tfRGBA, 0 у tfDefault
    // (misc.script:5072), то есть «у этой текстуры маска есть».
    //
    // Свет оригинала считается по тому же гамма-байту, что и масть (диффузка
    // лежит в `tfRGBA` = `GL_RGBA`, sRGB-раскодировки у `texture2D` нет), а
    // общий с `team_tint.wgsl` `apply_tint` отдаёт ЛИНЕЙНЫЙ цвет — поэтому
    // возвращаемся в гамму и до самого конца фрагмента живём в ней, как это
    // делает земля (`ground.wgsl:186`).
    let tex0 = tint_encode(apply_tint(base.rgb, key_color(in.color_idx), base.a * surface.params.y));

    var n: vec3<f32>;
    if (surface.params.x > 0.5) {
        // аварийный flat-shading: нормаль грани из производных позиции
        n = normalize(cross(dpdx(in.world_pos), dpdy(in.world_pos)));
    } else {
        n = in.world_nrm;
    }
    // Знак сглаженной нормали не определяет сторону треугольника.
    // При отрицательном dot(v,n) контур максимален (unit.smx9.id8.frag:33).
    // Для всех вершин используем одно направление к солнцу (см. SUN).
    let v = in.view_dir;
    let h = in.half_dir;

    // Три слагаемых оригинала (`unit.smx9.id8.frag:29-31`), один в один.
    let ambient = surface.ambient.rgb;
    let diffuse = max(dot(SUN, n), 0.0) * surface.diffuse.rgb;
    let specular = pow(max(dot(h, n), 0.0), surface.ambient.w) * surface.specular.rgb;

    // Контур: EDGE_MUL_LIGHT = 0, поэтому при любых RGB материала
    // добавка одинакова во всех четырёх каналах.
    let edgescale = max(
        EDGE_MIN_SCALE,
        EDGE_MUL_SCALE * edge_bias(1.0 - max(dot(v, n), 0.0), EDGE_WIDTH),
    );
    var edgelight = edgescale * ((ambient.r + diffuse.r) * EDGE_MUL_LIGHT + EDGE_ADD_DIFF);
    if (2.0 * abs(edgelight) <= EDGE_MIN_LENGTH) {
        edgelight = 0.0;
    }

    // `vec4 color = tex0*(ambient+diffuse+edgelight) + specular` (`:40`):
    // блик кладётся ПОВЕРХ текстуры, а не сквозь неё.
    var lit = tex0 * (ambient + diffuse + edgelight) + specular;

    // Юнит принимает тень солнца — как в оригинале (`unit.smx9.id8.frag:48-63`
    // сэмплит texShadow и тонирует результат). Тень тонирующая, а не
    // «убрать диффуз»: солдат в тени другого темнеет, но читается. Тонируется
    // уже посчитанный цвет и в ГАММЕ — тот же порядок, что у земли.
    //
    // Выборка — девять тапов оригинала ([`object_shadow`] выше), не каскадный
    // бленд Bevy.
    let world_pos4 = vec4<f32>(in.world_pos, 1.0);
    let view_z = dot(
        vec4<f32>(
            view.view_from_world[0].z,
            view.view_from_world[1].z,
            view.view_from_world[2].z,
            view.view_from_world[3].z,
        ),
        world_pos4,
    );
    if ((lights.directional_lights[0].flags & DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {
        let sh = object_shadow(world_pos4, view_z);
        lit *= sh + shadow_tint.rgb * (1.0 - sh);
    }
    // Тумана дальности у оригинала здесь НЕТ: ветка `fogMode > 0`
    // (`unit.smx9.id8.frag:67-80`) на игровых палитрах мертва — `FogMode = 0`
    // (`colors.lib:36` и все `env/colors/*.palette`).
    //
    // Чёрная пелена ВОЙНЫ поверх, как у земли под ней: color*(1-a).
    let dark = fog_darkness(in.world_pos.xz, fog_mask, fog_sampler, fog_params);
    // `color.a = gl_FrontMaterial.diffuse.a` (`:42`) — БЕЗ альфы текстуры: та
    // у юнита не прозрачность, а маска масти.
    return vec4<f32>(tint_decode(lit) * (1.0 - dark), surface.diffuse.a);
}
