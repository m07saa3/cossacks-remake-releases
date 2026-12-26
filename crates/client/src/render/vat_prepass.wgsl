// Prepass/shadow-вершинник VAT-толпы: ТА ЖЕ деформация, что в vat.wgsl
// (кадры из текстуры позиций + межкадровый mix), иначе shadow map рисовал
// бы недеформированный кадр 0 меша — тень стояла бы столбом при живой
// анимации. Фрагмента у теневого прохода нет (depth-only): цели пустые,
// материал не дискардит (prepass_fragment_shader не задан).
//
// Раскладку атрибутов задаёт prepass-пайплайн bevy_pbr, и она СВОЯ:
// position → @location(0), UV_0 → @location(1) (не читаем),
// UV_1 (наш столбец VAT) → @location(2) — не как в основном проходе.
//
// Материал-биндинги (группа 3) доступны здесь только потому, что материал
// объявлен AlphaMode::Mask: для Opaque в depth-only shadow-пайплайне Bevy
// 0.19 подменяет материал-группу пустым layout'ом (bevy_pbr::render::light,
// is_depth_only_opaque) и шейдер с этими биндингами не собрался бы.
// Подробности — в комментарии к alpha_mode() в render/mod.rs.

#import bevy_pbr::{
    mesh_functions::{get_world_from_local, get_tag, mesh_position_local_to_world},
    view_transformations::position_world_to_clip,
    prepass_io::VertexOutput,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(0) var vat_pos: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(4) var<storage, read> instances: array<vec4<f32>>;

struct VertexIn {
    @builtin(instance_index) instance_index: u32,
    // кадр 0 — не читается (нужен раскладке вершинного буфера)
    @location(0) position: vec3<f32>,
    // x = номер рендер-вершины (столбец VAT), см. vat.wgsl про base_vertex
    // y = число вершин (логическая ширина кадра VAT).
    @location(2) vid: vec2<f32>,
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
fn vertex(in: VertexIn) -> VertexOutput {
    // Выбор кадров и фаза — копия vat.wgsl: тень обязана совпадать с телом.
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

    // N-C64. Строки прежней позы уже ограничены концом окна на CPU.
    if old.z > 0.0 {
        let a = vat_coord(vid, u32(old.x), stride, width);
        let b = vat_coord(vid, u32(old.y), stride, width);
        let p = mix(textureLoad(vat_pos, a, 0).xyz, textureLoad(vat_pos, b, 0).xyz, ft);
        pos_local = mix(pos_local, p, old.z);
    }

    let world_from_local = get_world_from_local(in.instance_index);
    let world_pos = mesh_position_local_to_world(world_from_local, vec4<f32>(pos_local, 1.0));

    // Поля VertexOutput под неиспользуемыми дефами занулены самим `var`.
    var out: VertexOutput;
    out.position = position_world_to_clip(world_pos.xyz);
    out.world_position = world_pos;
#ifdef UNCLIPPED_DEPTH_ORTHO_EMULATION
    // GPU без depth_clip_control: глубину клампит дефолтный prepass-фрагмент,
    // ему нужна несклампленная копия (наш VertexOutput с ним совместим).
    out.unclipped_depth = out.position.z;
    out.position.z = min(out.position.z, 1.0);
#endif
#ifdef VERTEX_OUTPUT_INSTANCE_INDEX
    out.instance_index = in.instance_index;
#endif
    return out;
}
