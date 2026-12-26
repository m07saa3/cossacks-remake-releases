//! Родной растровый текстовый слой поверх Bevy UI (`client.native-fonts`).
//!
//! Заменяет системный `Text` там, где нужна пиксельная точность оригинала:
//! глиф — спрайт-вырезка из BMP-атласа шрифта ([`importer::font`]), альфа =
//! яркость палитры, фильтр — nearest, цвет — модуляция. Раскладка — из
//! `docs/spec/fonts.md` §3.6: перо стартует у левого края, ячейка кладётся в
//! `(pen − OffsX, line_top − OffsY)`, `pen += Width + HSpace`, кернинга нет.
//!
//! Разметка `%style(<шрифт>)%` / `%color(RRGGBB[AA])%` (§3.7). Тень — второй
//! проход тех же глифов со сдвигом, чёрным (обводки в оригинале нет).
//!
//! Метрики и байты-глифы приходят из импортёра; здесь — только мост в Bevy и
//! раскладка строки в дерево узлов. Логика раскладки — чистая (тесты внизу).

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use importer::font::{self, FontDef};
use std::collections::HashMap;
use std::path::Path;

/// Набор шрифтов, которые грузим из коллекции 1251 (§8: минимум под строку
/// ресурсов, панель юнита, лог/чат, плюс кегли меню и экрана итога).
pub const FONT_NAMES: &[&str] = &[
    "serif10", "serif11", "serif12", "serif13", "serif14", "serif15", "serif16", "serif17",
    "serif21", "sans12", "sans13", "sans14", "pass14",
];

/// Шрифт по умолчанию для `gc_font_none` (`gui.script:1039-1041`).
const DEFAULT_FONT: &str = "serif12";

/// Шрифты-распорки `spacer1/4/6` (`font1251.lib:107-127`): у них нет ни BMP,
/// ни глифов — только высота строки, и живут они внутри `gc_gui_breakspace*`
/// (`dmscript.global:1188-1197`), чтобы отбить блоки текста на несколько
/// пикселей.
///
/// **Шаг строки распорки — 2 px, а не объявленный `CharHeight = 1`.** В файле
/// `spacer1` наследуется от `reffont.lib` ключом `base`, а секции `base` в
/// `reffont.lib` нет (её определяет `reffontbase.lib`, который в цепочку не
/// включён) — то есть `VSpace` берётся не из данных. Замер эталона
/// `build_panel2.png` даёт шаг ровно 2: блок `CRLF + breakspace2` от serif17
/// поднимает строку цен на 31 px (27 + 2·2), блок `CRLF + breakspace3` от
/// serif13 поднимает описание на 28 px (22 + 3·2). Оба числа сняты по чернилам
/// заголовочных букв с поправкой на смещение глифа в ячейке атласа
/// (serif17 «(» +5, serif13 «Д» +3, serif12 «П» +4).
const SPACERS: [(&str, i32); 3] = [("spacer1", 1), ("spacer4", 4), ("spacer6", 6)];

/// `VSpace` распорок — не из данных, а из замера (см. [`SPACERS`]). Для
/// `spacer4`/`spacer6` замера нет: они в подсказке построек не встречаются,
/// значение взято по аналогии.
const SPACER_VSPACE: i32 = 1;

/// Один загруженный шрифт: метрики + атлас-хендл + его размеры в текселях.
struct RenderFont {
    def: FontDef,
    atlas: Handle<Image>,
    atlas_w: u32,
    atlas_h: u32,
}

/// Ресурс со всеми растровыми шрифтами. Пуст, если копии игры нет —
/// [`BitText`] тогда просто ничего не рисует.
#[derive(Resource, Default)]
pub struct BitFonts {
    fonts: HashMap<String, RenderFont>,
}

impl BitFonts {
    pub fn is_ready(&self) -> bool {
        self.fonts.contains_key(DEFAULT_FONT)
    }

    /// Шрифт по имени с фолбэком на `serif12` (как `gc_font_none`).
    fn font(&self, name: &str) -> Option<&RenderFont> {
        self.fonts
            .get(name)
            .or_else(|| self.fonts.get(DEFAULT_FONT))
    }

    /// Та же смена стиля и те же переводы строки, что при раскладке глифов.
    pub fn text_width(&self, font: &str, text: &str) -> f32 {
        self.measure(font, text).0
    }

    /// Высота строки шрифта (`CharHeight`).
    #[allow(dead_code)] // публичное API текстового слоя, потребитель — виджеты
    pub fn char_height(&self, font: &str) -> f32 {
        self.font(font).map_or(0.0, |rf| rf.def.char_height as f32)
    }

    /// Шаг строки: `CharHeight + VSpace` (высота строки этим шрифтом).
    pub fn line_step(&self, font: &str) -> f32 {
        self.font(font)
            .map_or(0.0, |rf| (rf.def.char_height + rf.def.vspace) as f32)
    }

    /// Раскладка размеченной строки по строкам: `(ширина, шаг)` каждой.
    ///
    /// Шаг строки берётся у шрифта, активного В МОМЕНТ перевода строки (у
    /// последней — у активного в конце текста): именно так сходятся замеры
    /// эталона `build_panel2.png` — 31 px от заголовка до цен, 28 от цен до
    /// описания, 21 между строками описания. Правило совпадает с раскладкой
    /// [`place`], поэтому измеренное окно и нарисованный текст не разъезжаются.
    fn lines(&self, base: &str, text: &str) -> Vec<(f32, f32)> {
        let mut out = Vec::new();
        let mut cur_font = base.to_string();
        let mut pen = 0.0f32;
        let mut i = 0;
        while i < text.len() {
            let rest = &text[i..];
            if rest.starts_with('%') {
                if let Some((tag, len)) = parse_tag(rest) {
                    if let Tag::Style(name) = tag {
                        cur_font = if name == "normal" || name.is_empty() {
                            base.to_string()
                        } else {
                            name
                        };
                    }
                    i += len;
                    continue;
                }
            }
            let c = rest.chars().next().unwrap();
            i += c.len_utf8();
            if c == '\r' {
                continue;
            }
            if c == '\n' {
                out.push((pen, self.line_step(&cur_font)));
                pen = 0.0;
                continue;
            }
            if let Some(rf) = self.font(&cur_font) {
                let byte = font::char_to_cp1251(c).unwrap_or(b'?');
                pen += rf.def.advance(byte) as f32;
            }
        }
        out.push((pen, self.line_step(&cur_font)));
        out
    }

    /// Габарит размеченного текста: ширина — самая длинная строка, высота —
    /// сумма шагов (`GetGUIElementFontTextFormatRect`, `onhint.inc:42`).
    pub fn measure(&self, base: &str, text: &str) -> (f32, f32) {
        let lines = self.lines(base, text);
        let w = lines.iter().fold(0.0f32, |m, (w, _)| m.max(*w));
        let h = lines.iter().map(|(_, s)| *s).sum();
        (w, h)
    }

    /// Перенос по ширине ОДНИМ шрифтом (`GetGUIWrappedTextFormatByFont`,
    /// `onhint.inc:35`): подсказка меряет перенос `serif13` независимо от того,
    /// какими шрифтами набраны куски. Теги переносятся в вывод как есть и
    /// ширины не имеют; разрыв ставится по последнему пробелу строки, а если
    /// слово длиннее полосы — по символу.
    pub fn wrap(&self, font: &str, text: &str, max_w: f32) -> String {
        let Some(rf) = self.font(font) else {
            return text.to_string();
        };
        let mut out = String::with_capacity(text.len() + 16);
        // Ширина текущей строки и позиция последнего пробела в `out`
        // (вместе с шириной строки до него).
        let mut pen = 0.0f32;
        let mut last_space: Option<(usize, f32)> = None;
        let mut i = 0;
        while i < text.len() {
            let rest = &text[i..];
            if rest.starts_with('%') {
                if let Some((_, len)) = parse_tag(rest) {
                    out.push_str(&text[i..i + len]);
                    i += len;
                    continue;
                }
            }
            let c = rest.chars().next().unwrap();
            i += c.len_utf8();
            if c == '\r' {
                continue;
            }
            if c == '\n' {
                out.push_str("\r\n");
                pen = 0.0;
                last_space = None;
                continue;
            }
            let adv = rf.def.advance(font::char_to_cp1251(c).unwrap_or(b'?')) as f32;
            let space_adv = rf.def.advance(b' ') as f32;
            if c != ' ' && pen > 0.0 && pen + adv > max_w {
                match last_space.take() {
                    // Разрыв по пробелу: сам пробел заменяется переводом,
                    // хвост после него уезжает на новую строку.
                    Some((at, before)) => {
                        out.replace_range(at..at + 1, "\r\n");
                        pen -= before + space_adv;
                    }
                    // Слово длиннее полосы — рвём по символу.
                    None => {
                        out.push_str("\r\n");
                        pen = 0.0;
                    }
                }
            }
            let at = out.len();
            out.push(c);
            if c == ' ' {
                last_space = Some((at, pen));
            }
            pen += adv;
        }
        out
    }
}

/// Растровый текст: узел, детьми которого [`rebuild`] раскладывает глифы.
/// Позиционируется как обычный `Node` (перо = левый край узла). Меняешь
/// `text`/`color` — система пересобирает глифы.
#[derive(Component, Clone)]
pub struct BitText {
    /// Имя шрифта по умолчанию (`serif13`, `sans12`, …).
    pub font: String,
    /// Текст с разметкой `%style()%`/`%color()%`.
    pub text: String,
    /// Цвет по умолчанию (`%color(default)%` возвращает к нему).
    pub color: Color,
    /// Смещение тени; `None` — без тени.
    pub shadow: Option<Vec2>,
    /// Цвет тени. По умолчанию непрозрачный чёрный — так его задаёт
    /// `_gui_CreateTextShadowed` (gui.script:354-369) во всех местах, кроме
    /// ленты лог-сообщений: у пульсирующего предупреждения тень
    /// полупрозрачная (α = 0.5, miscext2.script:1286-1287).
    pub shadow_color: Color,
}

impl BitText {
    pub fn new(font: &str, text: impl Into<String>, color: Color) -> Self {
        BitText {
            font: font.to_string(),
            text: text.into(),
            color,
            shadow: None,
            shadow_color: Color::BLACK,
        }
    }

    pub fn with_shadow(mut self, offset: Vec2) -> Self {
        self.shadow = Some(offset);
        self
    }
}

/// Собрать атлас шрифта в Bevy-картинку: RGBA белый + альфа из карты,
/// фильтрация nearest (глифы не размываются при масштабе).
fn build_atlas(lf: &font::LoadedFont, images: &mut Assets<Image>) -> Handle<Image> {
    let mut rgba = vec![255u8; (lf.atlas_w * lf.atlas_h * 4) as usize];
    for (i, &a) in lf.alpha.iter().enumerate() {
        rgba[i * 4 + 3] = a;
    }
    let mut img = Image::new(
        Extent3d {
            width: lf.atlas_w,
            height: lf.atlas_h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor::nearest());
    images.add(img)
}

/// Загрузить шрифты в [`BitFonts`] при сборке App (до первого кадра, как
/// [`crate::ui::insert_font`]). Нет копии игры — ресурс пуст.
pub fn insert_fonts(app: &mut App, game_dir: Option<&Path>) {
    let mut bf = BitFonts::default();
    if let Some(dir) = game_dir {
        for &name in FONT_NAMES {
            match font::load_font(dir, name) {
                Ok(lf) => {
                    let mut images = app.world_mut().resource_mut::<Assets<Image>>();
                    let atlas = build_atlas(&lf, &mut images);
                    bf.fonts.insert(
                        name.to_string(),
                        RenderFont {
                            def: lf.def,
                            atlas,
                            atlas_w: lf.atlas_w,
                            atlas_h: lf.atlas_h,
                        },
                    );
                }
                Err(e) => warn!("шрифт {name} не загружен ({e:#})"),
            }
        }
        // Распорки живут без атласа и глифов — только шаг строки.
        for (name, h) in SPACERS {
            bf.fonts.insert(
                name.to_string(),
                RenderFont {
                    def: spacer_def(name, h),
                    atlas: Handle::default(),
                    atlas_w: 1,
                    atlas_h: 1,
                },
            );
        }
    }
    app.insert_resource(bf);
}

impl BitFonts {
    /// Только метрики, без атласов: раскладка подсказки проверяется тестами
    /// на НАСТОЯЩИХ шрифтах игры, а `Assets<Image>` для этого не нужен.
    #[cfg(test)]
    pub(crate) fn metrics_only(defs: Vec<FontDef>) -> Self {
        let mut bf = BitFonts::default();
        for def in defs {
            bf.fonts.insert(
                def.name.clone(),
                RenderFont {
                    def,
                    atlas: Handle::default(),
                    atlas_w: 1,
                    atlas_h: 1,
                },
            );
        }
        for (name, h) in SPACERS {
            bf.fonts.insert(
                name.to_string(),
                RenderFont {
                    def: spacer_def(name, h),
                    atlas: Handle::default(),
                    atlas_w: 1,
                    atlas_h: 1,
                },
            );
        }
        bf
    }
}

/// Синтетический шрифт-распорка: 256 пустых глифов, высота строки
/// `h + SPACER_VSPACE` (см. [`SPACERS`]).
fn spacer_def(name: &str, h: i32) -> FontDef {
    FontDef {
        name: name.to_string(),
        char_height: h,
        vspace: SPACER_VSPACE,
        hspace: 0,
        max_char: 256,
        font_file: None,
        glyphs: vec![font::Glyph::default(); 256],
    }
}

/// Пересборка глифов при изменении [`BitText`] (и при создании).
pub fn rebuild(
    mut commands: Commands,
    fonts: Res<BitFonts>,
    q: Query<(Entity, &BitText, Option<&Children>), Changed<BitText>>,
) {
    let _s = crate::perfprobe::span("  bitfont: rebuild");
    if !fonts.is_ready() {
        return;
    }
    for (entity, bt, children) in &q {
        if let Some(ch) = children {
            for c in ch.iter() {
                commands.entity(c).despawn();
            }
        }
        commands.entity(entity).with_children(|p| {
            if let Some(off) = bt.shadow {
                place(p, &fonts, bt, off, true);
            }
            place(p, &fonts, bt, Vec2::ZERO, false);
        });
    }
}

/// Разложить глифы `bt` в детей `p` со смещением `offset`; `shadow_pass` —
/// проход тени (цветовые теги игнорируются, всё красится `shadow_color`).
fn place(
    p: &mut ChildSpawnerCommands,
    fonts: &BitFonts,
    bt: &BitText,
    offset: Vec2,
    shadow_pass: bool,
) {
    let base_font = &bt.font;
    let mut cur_font = base_font.clone();
    let mut cur_color = bt.color;
    let mut pen = 0.0f32;
    let mut line_top = 0.0f32;

    let text = &bt.text;
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        if rest.starts_with('%') {
            if let Some((tag, len)) = parse_tag(rest) {
                match tag {
                    Tag::Style(name) => {
                        cur_font = if name == "normal" || name.is_empty() {
                            base_font.clone()
                        } else {
                            name
                        };
                    }
                    Tag::Color(arg) => match arg.as_str() {
                        "ignore" => {}
                        "default" | "restore" => cur_color = bt.color,
                        hex => {
                            if let Some(c) = parse_hex_color(hex) {
                                cur_color = c;
                            }
                        }
                    },
                }
                i += len;
                continue;
            }
        }
        let c = rest.chars().next().unwrap();
        i += c.len_utf8();
        if c == '\r' {
            continue;
        }
        if c == '\n' {
            pen = 0.0;
            let step = fonts
                .font(&cur_font)
                .map_or(0, |rf| rf.def.char_height + rf.def.vspace);
            line_top += step as f32;
            continue;
        }
        let Some(rf) = fonts.font(&cur_font) else {
            continue;
        };
        let byte = font::char_to_cp1251(c).unwrap_or(b'?');
        let g = rf.def.glyph(byte);
        let (cx, cy, cw, ch) = g.atlas_rect(rf.atlas_w, rf.atlas_h);
        if cw > 0 && ch > 0 {
            let color = if shadow_pass {
                bt.shadow_color
            } else {
                cur_color
            };
            let left = pen - g.offs_x as f32 + offset.x;
            let top = line_top - g.offs_y as f32 + offset.y;
            p.spawn((
                ImageNode {
                    image: rf.atlas.clone(),
                    color,
                    rect: Some(Rect::new(
                        cx as f32,
                        cy as f32,
                        (cx + cw) as f32,
                        (cy + ch) as f32,
                    )),
                    ..default()
                },
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(left),
                    top: Val::Px(top),
                    width: Val::Px(cw as f32),
                    height: Val::Px(ch as f32),
                    ..default()
                },
            ));
        }
        pen += (g.width + rf.def.hspace) as f32;
    }
}

/// Разметочный тег.
enum Tag {
    Style(String),
    Color(String),
}

/// Разбор тега в начале `s` (`s` начинается с `%`).
fn parse_tag(s: &str) -> Option<(Tag, usize)> {
    if let Some(rest) = s.strip_prefix("%style(") {
        let end = rest.find(")%")?;
        return Some((
            Tag::Style(rest[..end].to_string()),
            "%style(".len() + end + 2,
        ));
    }
    if let Some(rest) = s.strip_prefix("%color(") {
        let end = rest.find(")%")?;
        return Some((
            Tag::Color(rest[..end].to_string()),
            "%color(".len() + end + 2,
        ));
    }
    None
}

/// `RRGGBB` или `RRGGBBAA` → цвет (иначе `None`).
fn parse_hex_color(hex: &str) -> Option<Color> {
    let b = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    match hex.len() {
        6 => Some(Color::srgb_u8(b(0)?, b(2)?, b(4)?)),
        8 => Some(Color::srgba_u8(b(0)?, b(2)?, b(4)?, b(6)?)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use importer::font::Glyph;

    /// Синтетический serif13-подобный шрифт: '0' и '1' шириной 8, OffsX 2,
    /// ячейка 32×32 в атласе 512×512, чернила с колонки 2 (как у оригинала).
    fn synth() -> FontDef {
        let mut glyphs = vec![Glyph::default(); 256];
        // '0' (48): col 3 row 0 → x=[96,128); '1' (49): col 3 row 1 → y=[32,64)
        glyphs[48] = Glyph {
            width: 8,
            offs_x: 2,
            offs_y: 0,
            pixel_w: 32,
            pixel_h: 32,
            rect: [0.1875, 1.0, 0.25, 0.9375],
        };
        glyphs[49] = Glyph {
            width: 8,
            offs_x: 2,
            offs_y: 0,
            pixel_w: 32,
            pixel_h: 32,
            rect: [0.1875, 0.9375, 0.25, 0.875],
        };
        glyphs[32] = Glyph {
            width: 4,
            ..Default::default()
        };
        FontDef {
            name: "serif13".into(),
            char_height: 21,
            vspace: 1,
            hspace: 0,
            max_char: 256,
            font_file: None,
            glyphs,
        }
    }

    #[test]
    fn width_and_step() {
        let f = synth();
        // «1000000» = 7 глифов по 8 = 56 (HSpace = 0).
        assert_eq!(f.text_width(&font::encode_cp1251("1000000")), 56);
        assert_eq!(f.advance(b'0'), 8);
    }

    #[test]
    fn width_follows_styles_and_resets() {
        let mut narrow = synth();
        narrow.name = "narrow".into();
        narrow.glyphs[48].width = 3;
        let fonts = BitFonts::metrics_only(vec![synth(), narrow]);
        let text = "0%color(707070)%0\r\n%style(spacer1)%\r\n%style(narrow)%0%style(normal)%00";
        assert_eq!(fonts.text_width("serif13", text), 19.0);
        assert_eq!(fonts.measure("serif13", text), (19.0, 46.0));
    }

    #[test]
    fn native_fonts_from_installation() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        for name in ["serif13", "serif15", "sans14", "pass14"] {
            assert!(FONT_NAMES.contains(&name));
            let font = font::load_font(&dir, name).unwrap();
            if name == "serif13" {
                assert_eq!(
                    [32, 48, 65, 124, 192, 216, 255].map(|c| font.def.advance(c)),
                    [4, 8, 12, 0, 12, 16, 8]
                );
            }
            if name == "pass14" {
                assert_eq!(font.def.advance(65), 6);
                assert_eq!(font.def.advance(124), 0);
            }
        }
    }

    #[test]
    fn hex_colors() {
        assert_eq!(parse_hex_color("FF0000"), Some(Color::srgb_u8(255, 0, 0)));
        assert_eq!(
            parse_hex_color("DDBB9480"),
            Some(Color::srgba_u8(221, 187, 148, 128))
        );
        assert_eq!(parse_hex_color("nope"), None);
    }

    /// Шрифты игры (метрики без атласов); нет копии — тест пропускается.
    fn game_fonts() -> Option<BitFonts> {
        let dir = importer::find_game_dir(None).ok()?;
        let mut defs = Vec::new();
        for name in ["serif12", "serif13", "serif17"] {
            defs.push(font::load_font(&dir, name).ok()?.def);
        }
        Some(BitFonts::metrics_only(defs))
    }

    /// Распорка `spacer1` даёт шаг 2 px, а не объявленный `CharHeight = 1`
    /// (см. [`SPACERS`]): без этого блоки подсказки съезжают на 3-4 px.
    #[test]
    fn spacer_line_step() {
        let f = BitFonts::metrics_only(vec![synth()]);
        assert_eq!(f.line_step("spacer1"), 2.0);
        assert_eq!(f.line_step("spacer4"), 5.0);
        assert_eq!(f.line_step("serif13"), 22.0, "CharHeight 21 + VSpace 1");
    }

    /// Раскладка подсказки построек на настоящих шрифтах против эталона
    /// `build_panel2.png` (Казарма 17в., требуется кузница).
    ///
    /// Замер эталона (чернила заголовочных букв минус смещение глифа в ячейке
    /// атласа — serif17 «(» +5, serif13 «Д» +3, serif12 «П»/«Т»/«К» +4):
    /// верх заголовка 3, цен 34, описания 62 и 83, «Требуются здания» 125,
    /// «Кузница» 146 — то есть от заголовка 0/31/59/80/122/143. Высота текста
    /// 164 при окне эталона 175 = 163 + 12 (кроп владельца на 1 px уже).
    #[test]
    fn build_panel_hint_layout_matches_reference() {
        let Some(fonts) = game_fonts() else {
            eprintln!("SKIP: Steam-копии нет");
            return;
        };
        const BS2: &str = "%style(spacer1)%\r\n\r\n%style(normal)%";
        const BS3: &str = "%style(spacer1)%\r\n\r\n\r\n%style(normal)%";
        let text = format!(
            "%style(serif17)%%color(FFFFFF)%Казарма 17в. (B)\r\n{BS2}%style(serif13)%\
             %color(FFFFFF)%Дерево: 500   Камень: 300   Время: 114   %color(FFFFFF)%\r\n{BS3}\
             %style(serif12)%%color(ACACAC)%\
             — Предназначена для производства пехоты, офицеров и барабанщиков 17 века.\r\n\
             — Предоставляет дополнительных 55 жилых мест.\r\n\r\n\
             %color(FF0000)%Требуются здания%color(FFFFFF)%\r\nКузница"
        );
        let lines = fonts.lines("serif13", &text);
        assert_eq!(lines.len(), 12, "12 строк вместе с распорками");
        // Верх каждой строки — сумма шагов предыдущих.
        let mut tops = Vec::new();
        let mut y = 0.0;
        for (_, step) in &lines {
            tops.push(y);
            y += step;
        }
        assert_eq!(
            [tops[0], tops[3], tops[7], tops[8], tops[10], tops[11]],
            [0.0, 31.0, 59.0, 80.0, 122.0, 143.0],
            "верхи строк: заголовок, цены, описание, требования"
        );
        let (w, h) = fonts.measure("serif13", &text);
        assert_eq!(h, 164.0, "высота текста (эталон 163±1)");
        // Самая длинная строка — первая строка описания: в эталоне её чернила
        // кончаются на x = 559 при левом поле 9, то есть ширина текста ~551.
        assert!(
            (545.0..=560.0).contains(&w),
            "ширина текста {w} против ~551 у эталона"
        );
        // Окно эталона — 567×175 (кроп владельца), у нас 568×176.
        let (ww, wh) = (w + 17.0, h + 12.0);
        assert!((566.0..=570.0).contains(&ww) && wh == 176.0, "{ww}×{wh}");
    }

    /// Перенос по полосе `serif13` (`GetGUIWrappedTextFormatByFont`): длинная
    /// строка рвётся по пробелу, теги ширины не имеют.
    #[test]
    fn wrap_breaks_on_spaces() {
        let f = BitFonts::metrics_only(vec![synth()]);
        // Глифы синтетического шрифта: '0'/'1' по 8, пробел 4 — «1000» = 32.
        let got = f.wrap("serif13", "%color(FF0000)%1000 0000 1111", 40.0);
        assert_eq!(got, "%color(FF0000)%1000\r\n0000\r\n1111");
        // Слово длиннее полосы рвётся по символу.
        assert_eq!(f.wrap("serif13", "0000", 20.0), "00\r\n00");
    }

    #[test]
    fn atlas_rect_of_zero() {
        // Ячейка '0' в атласе 512 — x=[96,128), y=[0,32).
        assert_eq!(synth().glyph(48).atlas_rect(512, 512), (96, 0, 32, 32));
    }
}
