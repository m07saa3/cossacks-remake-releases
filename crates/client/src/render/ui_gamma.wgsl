// Bevy 0.19: CompositingSpace::Srgb задаёт формат и вывод, но ui_node
// возвращает линейный RGB. Кодируем его перед аппаратным смешением.
// Сохраняем исходные маски, обрезку и альфу, включая UserBlend (N-C141).
#import bevy_ui::ui_node as ui
#import bevy_render::color_operations::linear_to_srgb

@vertex
fn vertex(
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) flags: u32,
    @location(4) radius: vec4<f32>,
    @location(5) border: vec4<f32>,
    @location(6) size: vec2<f32>,
    @location(7) point: vec2<f32>,
) -> ui::VertexOutput {
    return ui::vertex(position, uv, color, flags, radius, border, size, point);
}

@fragment
fn fragment(in: ui::VertexOutput) -> @location(0) vec4<f32> {
    let c = ui::fragment(in);
    return vec4(linear_to_srgb(c.rgb), c.a);
}
