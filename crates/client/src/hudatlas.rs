//! Атлас интерфейса на стороне клиента: спрайт HUD по имени материала.
//!
//! Разбор `data\hud\hud.mat` живёт в [`importer::hud`] (кэш —
//! `asset-cache/hud-atlas.bin`, в git не идёт). Здесь — только мост в Bevy:
//! вырезка из BMP-атласа превращается в [`Image`] и кэшируется по имени
//! материала, чтобы один и тот же прямоугольник не резался дважды.
//!
//! Ресурс поднимается один раз на процесс (в `main`), а не на сессию: база
//! не зависит ни от матча, ни от редактора.

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use importer::hud::HudSprites;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::path::Path;

/// Куски окна подсказки в порядке шаблона `_gui_CreateWindowByTemplate`
/// (gui.script:2244-2252): фон, четыре полосы рамки, четыре угла. Полосы
/// `left`/`right`/`top`/`bottom` держат по внешнему краю 2 px чёрного канта, у
/// углов тот же кант скруглён альфой — окно подсказки обведено чёрным.
pub const TOOLTIP_PARTS: [&str; 9] = [
    "background",
    "left",
    "right",
    "top",
    "bottom",
    "corner_lt",
    "corner_rt",
    "corner_lb",
    "corner_rb",
];

/// Ключ кэша куска подсказки: вырезка правится вручную, поэтому имя материала
/// помечается, чтобы не столкнуться с обычной нарезкой.
fn tooltip_key(part: &str) -> String {
    format!("tex02.tooltip.{part}#fixed")
}

/// Сколько раз подряд раскрываются вложенные `%include%` локали
/// ([`HudAtlasRes::expand_includes`]).
///
/// Самая глубокая цепочка шиппящихся данных — ТРИ уровня: `@%com%coa.1` →
/// `%com%gol.1` → `%com%gol.template` (upgrades.txt:103, 79-80). Предел стоит
/// не ради неё, а ради петли: ссылки идут внутрь той же таблицы, и битая
/// локаль могла бы зациклить раскрытие.
const INCLUDE_DEPTH: usize = 4;

/// Атлас HUD + локаль подписей панелей.
#[derive(Resource, Default)]
pub struct HudAtlasRes {
    sprites: Option<HudSprites>,
    /// `data\locale\ru\gui.txt` — подписи кнопок и подсказки.
    pub loc_gui: BTreeMap<String, String>,
    pub loc_tooltip: BTreeMap<String, String>,
    /// Обе строки результата, включая подсказку Backspace (gui.txt:503-508).
    pub loc_endgame: BTreeMap<String, String>,
    /// `data\locale\ru\misc.txt` — счётчик населения и т. п.
    pub loc_misc: BTreeMap<String, String>,
    /// `data\locale\ru\units.txt` — имена объектов и наций для панели
    /// выделения (`_misc_GetUnitNameBySID`, misc.script:800-830).
    pub loc_units: BTreeMap<String, String>,
    /// `data\locale\ru\new.txt` — строки, которых нет в `gui`
    /// (`_misc_GetNewTextLocale`, misc.script:6307-6316): сезоны, размеры
    /// карты, типы местности 6..8, поздние наборы расстановки.
    pub loc_new: BTreeMap<String, String>,
    /// `data\locale\ru\tools.txt` — подписи настроек профиля, в лобби из неё
    /// приходит «Скорость игры» (`showcustomgame.inc:983-984`, `:1249`).
    pub loc_tools: BTreeMap<String, String>,
    /// `data\locale\ru\upgrades.txt` — имена апгрейдов (`gc_loc_upgrades`,
    /// `_country_GetUpgradeNameBySID`, country.script:4003-4040).
    pub loc_upgrades: BTreeMap<String, String>,
    /// `data\locale\ru\style.txt` — таблица кусков разметки. В ней ровно один
    /// ключ, `upgradevalue` = `%color(FFAA00)%`, и его подставляет директива
    /// `%include(style;upgradevalue)%` в именах апгрейдов (см.
    /// [`Self::expand_includes`]).
    pub loc_style: BTreeMap<String, String>,
    /// Описания объектов — МНОГОСТРОЧНЫЕ значения `units.txt`: у ключа
    /// `<sid>.ext` в файле лежит несколько строк (`%def%`/`%pos%`/`%neg%`), и
    /// движок отдаёт их все (`_misc_GetUnitDescriptionBySID`,
    /// misc.script:835-866). Однострочный разбор импортёра
    /// ([`importer::editor::parse_locale_txt`]) держит только первую, поэтому
    /// описания читаются отдельной таблицей.
    pub loc_units_multi: BTreeMap<String, String>,
    /// То же для `new.txt` — экрану настроек (N-C20d, вкладка «Горячие
    /// клавиши», подстраница «Фиксированные») нужен ЦЕЛИКОМ многострочный
    /// `hotkeys.constant` (`new.txt:738-800+`), а не только первая строка
    /// `parse_locale_txt`.
    pub loc_new_multi: BTreeMap<String, String>,
    /// `data\game\var\hotkeys.cfg` — `Action` → `Key`
    /// (`GetRegisterGUIShortcut`, showunitcontrol.inc:1239).
    pub hotkeys: BTreeMap<String, String>,
    /// Переназначения игрока поверх поставочного файла — `Action` → `Key`
    /// (кирпич N-C114). У оригинала это файл игрока
    /// `<AppSaveDirectory>\hotkeys\hotkeys.cfg`, который читается ПЕРВЫМ
    /// (`registershortcuts.inc:188-192`, пути — `dmscript.global:1353-1354`),
    /// у нас — [`client::logic::hotkeys::Overrides`] единого хранилища
    /// настроек (решение владельца `settings-global-single-store`), и слой
    /// подсказок видит их через [`Self::sync_hotkey_overrides`].
    pub hotkey_overrides: BTreeMap<String, String>,
    images: HashMap<String, Handle<Image>>,
}

impl HudAtlasRes {
    /// Разбор из Steam-копии; без неё панели рисуются плейсхолдерами.
    pub fn load(game_dir: Option<&Path>) -> Self {
        let Some(dir) = game_dir else {
            return HudAtlasRes::default();
        };
        let sprites = match HudSprites::load(dir) {
            Ok(s) => Some(s),
            Err(e) => {
                warn!("HUD: атлас hud.mat не разобран ({e:#}) — панели без спрайтов");
                None
            }
        };
        let mut loc_endgame = load_locale_multiline(dir, "gui");
        loc_endgame
            .retain(|key, _| matches!(key.as_str(), "text.engame.win" | "text.endgame.lose"));
        let mut loc_new_multi = load_locale_multiline(dir, "new");
        // misc.script:6307-6316. Вторая таблица нужна только при пустом переводе.
        for key in ["text.engame.win.mp", "text.engame.lose.mp"] {
            if loc_new_multi.get(key).is_none_or(|s| s.trim().is_empty()) {
                let en = load_locale_language(dir, "en", "new");
                let value = en
                    .get(key)
                    .filter(|s| !s.trim().is_empty())
                    .cloned()
                    .unwrap_or_else(|| format!("new|{key}"));
                loc_new_multi.insert(key.into(), value);
            }
        }
        HudAtlasRes {
            sprites,
            loc_endgame,
            loc_gui: importer::editor::load_locale(dir, "gui").unwrap_or_default(),
            loc_tooltip: importer::editor::load_locale(dir, "tooltip").unwrap_or_default(),
            loc_misc: importer::editor::load_locale(dir, "misc").unwrap_or_default(),
            loc_units: importer::editor::load_locale(dir, "units").unwrap_or_default(),
            loc_new: importer::editor::load_locale(dir, "new").unwrap_or_default(),
            loc_tools: importer::editor::load_locale(dir, "tools").unwrap_or_default(),
            loc_upgrades: importer::editor::load_locale(dir, "upgrades").unwrap_or_default(),
            loc_style: importer::editor::load_locale(dir, "style").unwrap_or_default(),
            loc_units_multi: load_locale_multiline(dir, "units"),
            loc_new_multi,
            hotkeys: load_hotkeys(dir),
            hotkey_overrides: BTreeMap::new(),
            images: HashMap::new(),
        }
    }

    /// Стенд для тестов подсказок: атлас без спрайтов с подставленной таблицей
    /// `upgrades.txt`. Литералом снаружи модуля не собрать — поля картинок
    /// приватные.
    #[cfg(test)]
    pub fn test_with_upgrade_locale(entries: &[(&str, &str)]) -> Self {
        HudAtlasRes {
            loc_upgrades: entries
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
            ..Default::default()
        }
    }

    /// Стенд для тестов панели: атлас без спрайтов с подставленной таблицей
    /// `gui.txt` (`GetLocaleTableListItemByID('gui', ...)` оригинала).
    #[cfg(test)]
    pub fn test_with_gui_locale(entries: &[(&str, &str)]) -> Self {
        HudAtlasRes {
            loc_gui: entries
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
            ..Default::default()
        }
    }

    pub fn is_ready(&self) -> bool {
        self.sprites.is_some()
    }

    /// Размер материала в логических пикселях (`GetGUITextureWidth/Height`).
    pub fn size(&self, material: &str) -> Option<(f32, f32)> {
        let (w, h) = self.sprites.as_ref()?.size(material)?;
        Some((w as f32, h as f32))
    }

    /// Размер с запасным значением — разметка панели не должна разъезжаться
    /// от отсутствия копии игры.
    pub fn size_or(&self, material: &str, fallback: (f32, f32)) -> (f32, f32) {
        self.size(material).unwrap_or(fallback)
    }

    /// Картинка материала (нарезка кэшируется по имени).
    pub fn image(&mut self, material: &str, images: &mut Assets<Image>) -> Option<Handle<Image>> {
        if let Some(h) = self.images.get(material) {
            return Some(h.clone());
        }
        let cut = self.sprites.as_mut()?.sprite(material)?;
        let handle = images.add(Image::new(
            Extent3d {
                width: cut.width,
                height: cut.height,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            cut.rgba,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        ));
        self.images.insert(material.to_string(), handle.clone());
        Some(handle)
    }

    /// Готовая картинка из уже посчитанных пикселей (кэш по ключу).
    fn insert_rgba(
        &mut self,
        key: String,
        w: u32,
        h: u32,
        rgba: Vec<u8>,
        images: &mut Assets<Image>,
    ) -> Handle<Image> {
        let handle = images.add(Image::new(
            Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            rgba,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        ));
        self.images.insert(key, handle.clone());
        handle
    }

    /// Затемнённая копия спрайта: RGB умножены на `factor` прямо в 8-битном
    /// sRGB — ровно то, что даёт чёрный прямоугольник с `UserBlend` поверх
    /// НЕПРОЗРАЧНОЙ иконки в оригинале (`cAlphaBlackMaskReqsNotOk`).
    ///
    /// Зачем предумножение вместо честного оверлея: движок GSC смешивает в
    /// sRGB, а Bevy — в линейном пространстве. Оверлей чёрного с альфой 0.75
    /// давал на эталонной иконке яркость 43 там, где оригинал даёт 21
    /// (замер по `icons.bld.hou`): `srgb(0.25·lin(v)) ≠ 0.25·v`. Ни одна
    /// константа альфы этого не исправляет — нелинейность зависит от
    /// значения пикселя, поэтому множим сами.
    pub fn image_dimmed(
        &mut self,
        material: &str,
        factor: f32,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        let key = format!("{material}#dim{}", (factor * 1000.0) as i32);
        if let Some(h) = self.images.get(&key) {
            return Some(h.clone());
        }
        let mut cut = self.sprites.as_mut()?.sprite(material)?;
        for px in cut.rgba.chunks_exact_mut(4) {
            for c in &mut px[..3] {
                *c = (f32::from(*c) * factor).round().clamp(0.0, 255.0) as u8;
            }
        }
        Some(self.insert_rgba(key, cut.width, cut.height, cut.rgba, images))
    }

    /// Спрайт, ЗАРАНЕЕ наложенный на кусок другого материала в sRGB:
    /// `out = bg·(1 − α·blend) + icon·α·blend`, альфа результата — 255.
    ///
    /// Это `SetGUIElementUserBlend` оригинала (множитель альфы, проверено на
    /// эталоне: модель даёт среднюю разницу 0.20, «умножить цвет» — 1.8…4.8).
    /// Считаем сами по той же причине, что и [`Self::image_dimmed`]:
    /// смешение Bevy линейное, движка — sRGB. `at` — левый верхний угол
    /// куска фона В КООРДИНАТАХ МАТЕРИАЛА `bg`.
    pub fn image_blended_on(
        &mut self,
        material: &str,
        blend: f32,
        bg: &str,
        at: (u32, u32),
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        self.image_dimmed_blended_on(material, 1.0, blend, bg, at, images)
    }

    /// [`Self::image_blended_on`] плюс чёрная маска [`Self::image_dimmed`]
    /// одним спрайтом: клетка сетки панели носит и то и другое
    /// (`UserBlend` иконки и маску `cAlphaBlackMaskReqsNotOk`), и обе
    /// операции — в sRGB (кирпич N-C109). Порядок — как у оригинала: сперва
    /// иконка ложится на фон с альфой, потом поверх неё чёрный прямоугольник
    /// с альфой `1 − dim`, то есть `out = (bg·(1−α) + icon·α)·dim`, где
    /// маска затемняет и просвечивающий фон — как и в движке, где маска —
    /// брат-элемент поверх.
    pub fn image_dimmed_blended_on(
        &mut self,
        material: &str,
        dim: f32,
        blend: f32,
        bg: &str,
        at: (u32, u32),
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        let key = format!(
            "{material}#on{bg}@{},{}x{}d{}",
            at.0,
            at.1,
            (blend * 1000.0) as i32,
            (dim * 1000.0) as i32
        );
        if let Some(h) = self.images.get(&key) {
            return Some(h.clone());
        }
        let cut = self.sprites.as_mut()?.sprite(material)?;
        let back = self.sprites.as_mut()?.sprite(bg)?;
        let mut out = vec![255u8; (cut.width * cut.height * 4) as usize];
        for y in 0..cut.height {
            for x in 0..cut.width {
                let i = ((y * cut.width + x) * 4) as usize;
                let (bx, by) = (at.0 + x, at.1 + y);
                let a = f32::from(cut.rgba[i + 3]) / 255.0 * blend;
                for c in 0..3 {
                    let fg = f32::from(cut.rgba[i + c]);
                    let bgv = if bx < back.width && by < back.height {
                        f32::from(back.rgba[(((by * back.width + bx) * 4) as usize) + c])
                    } else {
                        0.0
                    };
                    out[i + c] = ((bgv * (1.0 - a) + fg * a) * dim).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
        Some(self.insert_rgba(key, cut.width, cut.height, out, images))
    }

    /// Материал состояния кнопки (`gui.script:388-435`): `<base><state>`,
    /// иначе `<base>.normal`, иначе сам `<base>`.
    pub fn button_material(&self, base: &str, state: &str) -> Option<String> {
        self.sprites.as_ref()?.atlas().button_material(base, state)
    }

    /// Картинка состояния кнопки.
    pub fn button_image(
        &mut self,
        base: &str,
        state: &str,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        let name = self.button_material(base, state)?;
        self.image(&name, images)
    }

    /// Строка локали `gui|<key>` с запасным текстом.
    pub fn gui_text(&self, key: &str, fallback: &str) -> String {
        self.loc_gui
            .get(key)
            .cloned()
            .unwrap_or_else(|| fallback.into())
    }

    /// Строка локали `misc|<key>` с запасным текстом.
    pub fn misc_text(&self, key: &str, fallback: &str) -> String {
        self.loc_misc
            .get(key)
            .cloned()
            .unwrap_or_else(|| fallback.into())
    }

    /// Строка локали `new|<key>` с запасным текстом (`_misc_GetNewTextLocale`).
    pub fn new_text(&self, key: &str, fallback: &str) -> String {
        self.loc_new
            .get(key)
            .cloned()
            .unwrap_or_else(|| fallback.into())
    }

    /// Многострочная строка `new|<key>` (значения соединены `\r\n`, см.
    /// [`Self::loc_new_multi`]) — горячие клавиши и результаты сетевых партий.
    pub fn new_text_multiline(&self, key: &str, fallback: &str) -> String {
        self.loc_new_multi
            .get(key)
            .cloned()
            .unwrap_or_else(|| fallback.into())
    }

    /// Строка локали `tools|<key>` с запасным текстом.
    pub fn tools_text(&self, key: &str, fallback: &str) -> String {
        self.loc_tools
            .get(key)
            .cloned()
            .unwrap_or_else(|| fallback.into())
    }

    /// Строка любой из известных таблиц по имени: экраны оригинала тянут
    /// подписи из `gui`, `new`, `tools` и `misc` вперемешку.
    pub fn table_text(&self, table: &str, key: &str, fallback: &str) -> String {
        match table {
            "new" => self.new_text(key, fallback),
            "tools" => self.tools_text(key, fallback),
            "misc" => self.misc_text(key, fallback),
            _ => self.gui_text(key, fallback),
        }
    }

    /// Есть ли такой живой атласный материал.
    pub fn has(&self, material: &str) -> bool {
        self.sprites
            .as_ref()
            .is_some_and(|s| s.atlas().rect(material).is_some())
    }

    /// `_misc_GetUnitIconNameByID` (misc.script:956-971) БЕЗ послаблений:
    /// у юнита только `icons.unit.<sid>`, у здания — `icons.bld.<sid>`, а если
    /// такого нет, `icons.bld.<sid без первых трёх символов>` (общая для наций
    /// картинка). Отсечения префикса у ЮНИТОВ в оригинале нет — панель обязана
    /// повторить это точно (hud.md §3.4).
    pub fn icon_material(&self, sid: &str, building: bool) -> Option<String> {
        if !building {
            let n = format!("icons.unit.{sid}");
            return self.has(&n).then_some(n);
        }
        let n = format!("icons.bld.{sid}");
        if self.has(&n) {
            return Some(n);
        }
        if sid.len() > 3 {
            let n = format!("icons.bld.{}", &sid[3..]);
            if self.has(&n) {
                return Some(n);
            }
        }
        None
    }

    /// Иконка АПГРЕЙДА (`_misc_GetUpgradeIconNameBySID`, misc.script:975-1015):
    /// первый кандидат [`upgrade_icon_candidates`], который есть в атласе.
    /// Оригинал при полном промахе оставляет `noname` — материала с таким
    /// именем в `hud.mat` нет, то есть клетка остаётся пустой; у нас это `None`.
    pub fn upgrade_icon_material(&self, sid: &str) -> Option<String> {
        upgrade_icon_candidates(sid)
            .into_iter()
            .find(|n| self.has(n))
    }

    /// `_misc_GetUnitDescriptionBySID` (misc.script:835-866): тот же перебор
    /// ключей, что у имени, но с суффиксом `.ext` и по МНОГОСТРОЧНОЙ таблице.
    /// Ничего не нашлось — описание пустое (misc.script:859), а не sid.
    ///
    /// Результат проходит через [`Self::expand_includes`]: 121 ключ `.ext`
    /// в `units.txt` — это ОДНА директива вместо текста (`@algbar.ext` =
    /// `%include(units;turbar.ext)%`, units.txt:1076-1077; так же `ruscen.ext`,
    /// `ukrsta.ext`), и без раскрытия игрок за Алжир, Россию или Украину видел
    /// бы в подсказке сырую директиву.
    pub fn unit_description(&self, sid: &str) -> String {
        let mut keys = vec![format!("{sid}.ext")];
        if sid.len() > 3 {
            let tail = &sid[3..];
            keys.push(format!("%nat%{tail}.ext"));
            keys.push(format!("%com%{tail}.ext"));
        }
        let raw = keys
            .iter()
            .find_map(|k| self.loc_units_multi.get(k))
            .or_else(|| keys.iter().find_map(|k| self.loc_misc.get(k)));
        match raw {
            Some(s) => self.expand_includes(s),
            None => String::new(),
        }
    }

    /// `_country_GetUpgradeNameBySID` (country.script:4003-4040) в основной
    /// ветке `tooltiptype = none`: `upgrades|<sid>`, затем `%nat%`/`%com%` от
    /// хвоста sid, затем то же в `misc`. Ветка именованных подсказок
    /// (`tooltiptype <> none`) и подстановка `%value%` не переносятся: в
    /// панели построек имя апгрейда нужно только блоку требований, а туда
    /// доезжает единственный апгрейд-требование `<csid>cen.1`.
    pub fn upgrade_name(&self, sid: &str) -> String {
        let mut keys = vec![sid.to_string()];
        if sid.len() > 3 {
            let tail = &sid[3..];
            keys.push(format!("%nat%{tail}"));
            keys.push(format!("%com%{tail}"));
        }
        for k in &keys {
            if let Some(s) = self.loc_upgrades.get(k) {
                return s.clone();
            }
        }
        for k in &keys {
            if let Some(s) = self.loc_misc.get(k) {
                return s.clone();
            }
        }
        sid.to_string()
    }

    /// Имя апгрейда для ПОДСКАЗКИ панели — вторая ветка
    /// `_country_GetUpgradeNameBySID` (country.script:4007, 4032-4040).
    ///
    /// При `tooltiptype <> none` (dmscript.global:766-774) строка берётся ОДНИМ
    /// ключом `upgrades|tooltiptype.<N>` (country.script:4034), без лесенки
    /// `%nat%`/`%com%`: именно так подписаны почти все апгрейды юнитских паков
    /// («Провести учения по фехтованию (сила удара +%value%)»). При
    /// `tooltiptype = none` — та же лесенка, что у [`Self::upgrade_name`].
    ///
    /// Затем в тексте заменяется `%value%` (country.script:4040). `value`
    /// приходит УЖЕ приведённым: у `gc_upg_type_buildtimeperc` оригинал делит
    /// его на 100000 (country.script:4038-4039), и это единственное
    /// преобразование — делает его вызывающий, чтобы таблица атласа не знала
    /// про типы эффектов ядра. Оригинальный `FloatToStr` здесь всегда печатает
    /// целое: у всех шиппящихся апгрейдов `value` целочисленный.
    pub fn upgrade_title(&self, sid: &str, tooltip_type: u8, value: i64) -> String {
        let raw = if tooltip_type == 0 {
            self.upgrade_name(sid)
        } else {
            self.loc_upgrades
                .get(&format!("tooltiptype.{tooltip_type}"))
                .cloned()
                .unwrap_or_default()
        };
        self.expand_includes(&raw)
            .replace("%value%", &value.to_string())
    }

    /// Директива локали `%include(<таблица>;<ключ>)%` — подстановка строки из
    /// другой таблицы. Обобщение здесь ОБЯЗАТЕЛЬНОЕ, а не «на всякий случай»:
    ///
    /// * `upgrades.txt` — 87 вхождений: 63 раза `style;upgradevalue`
    ///   (= `%color(FFAA00)%`) и 24 раза `upgrades;…` — лестницы шахт и башен
    ///   собраны из общего текста и своей прибавки
    ///   (`@%com%gol.1` = `%include(upgrades;%com%gol.template)%
    ///   %include(style;upgradevalue)%(+5)`, upgrades.txt:77-90), а железо и
    ///   уголь ссылаются уже на золото (`@%com%coa.1` =
    ///   `%include(upgrades;%com%gol.1)%`, upgrades.txt:103-114) — то есть
    ///   ТРИ уровня вложенности и ссылки ВНУТРИ своей же таблицы;
    /// * `units.txt` — 448 вхождений, из них 121 ключ `.ext` состоит из одной
    ///   директивы целиком (units.txt:1076-1077, `algbar.ext` → `turbar.ext`).
    ///
    /// Поэтому раскрытие повторяется до [`INCLUDE_DEPTH`] раз и ходит по любой
    /// таблице по имени. Неизвестная таблица или ключ — директива вырезается:
    /// пустая строка ближе к оригиналу, чем сырой `%include(...)%` на экране.
    pub fn expand_includes(&self, text: &str) -> String {
        let mut out = text.to_string();
        for _ in 0..INCLUDE_DEPTH {
            if !out.contains("%include(") {
                break;
            }
            out = self.expand_includes_once(&out);
        }
        out
    }

    fn expand_includes_once(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find("%include(") {
            out.push_str(&rest[..at]);
            let tail = &rest[at + "%include(".len()..];
            let Some(end) = tail.find(")%") else {
                out.push_str(&rest[at..]);
                return out;
            };
            let body = &tail[..end];
            if let Some((table, key)) = body.split_once(';') {
                if let Some(v) = self.locale_value(table, key) {
                    out.push_str(v);
                }
            }
            rest = &tail[end + 2..];
        }
        out.push_str(rest);
        out
    }

    /// Значение ключа таблицы локали по имени из директивы `%include%`.
    ///
    /// У `units` сначала спрашивается МНОГОСТРОЧНАЯ таблица: описания `.ext`
    /// лежат в файле несколькими строками, и однострочный разбор импортёра
    /// отдал бы только первую — `algbar.ext` раскрылся бы в одну строку из
    /// четырёх вместо всего описания турецкой казармы.
    pub(crate) fn locale_value(&self, table: &str, key: &str) -> Option<&String> {
        match table {
            "tooltip" => self.loc_tooltip.get(key),
            "style" => self.loc_style.get(key),
            "gui" => self.loc_gui.get(key),
            "misc" => self.loc_misc.get(key),
            "units" => self
                .loc_units_multi
                .get(key)
                .or_else(|| self.loc_units.get(key)),
            "upgrades" => self.loc_upgrades.get(key),
            "new" => self.loc_new.get(key),
            "tools" => self.loc_tools.get(key),
            _ => None,
        }
    }

    /// `GetRegisterGUIShortcut(action)` (hotkeys.cfg): пустая строка и
    /// `nohotkey` считаются «клавиши нет» (showunitcontrol.inc:1240).
    ///
    /// Порядок источников — как у оригинала (N-C114): переназначение игрока
    /// ([`Self::hotkey_overrides`]) → поставочный файл.
    pub fn shortcut(&self, action: &str) -> Option<&str> {
        self.hotkey_overrides
            .get(action)
            .or_else(|| self.hotkeys.get(action))
            .map(String::as_str)
            .filter(|k| !k.is_empty() && !k.contains("nohotkey"))
    }

    /// Положить переназначения игрока поверх поставочного файла (N-C114).
    /// Возвращает `true`, если слой изменился — подсказки панели тогда
    /// пересобираются.
    pub fn sync_hotkey_overrides(&mut self, overrides: &client::logic::hotkeys::Overrides) -> bool {
        let want: BTreeMap<String, String> = overrides
            .iter()
            .map(|(action, r)| (action.clone(), r.key.clone()))
            .collect();
        if want == self.hotkey_overrides {
            return false;
        }
        self.hotkey_overrides = want;
        true
    }

    /// Кусок окна подсказки (`tex02.tooltip.<part>`): фон, четыре полосы
    /// рамки и четыре угла — ровно то, что раскладывает
    /// `_gui_CreateWindowByTemplate` (gui.script:2242-2360).
    ///
    /// У `background`, `left` и `right` в данных стоит `CoordY = 1024` при
    /// `ImageH = 1024`, то есть вырезка уходит за нижний край и импортёр
    /// отдаёт пусто (gui-widgets §9 п.5). Полосы лежат в `tex02` от строки 0,
    /// поэтому у выехавшей вырезки `Y` чинится на месте — см.
    /// [`Self::tooltip_parts_pixels`]. Первый же промах по кэшу режет все
    /// девять кусков сразу: `tex02` — 4 МБ RGBA, разбирать его девять раз
    /// незачем.
    pub fn tooltip_image(
        &mut self,
        part: &str,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        let key = tooltip_key(part);
        if !self.images.contains_key(&key) {
            for (k, cut) in self.tooltip_parts_pixels() {
                self.insert_rgba(tooltip_key(&k), cut.width, cut.height, cut.rgba, images);
            }
        }
        self.images.get(&key).cloned()
    }

    /// Пиксели всех кусков окна подсказки (см. [`Self::tooltip_image`]) —
    /// отдельно от Bevy, чтобы вырезки проверялись тестом на живом `hud.mat`.
    /// Порядок — [`TOOLTIP_PARTS`]; отсутствующие куски просто пропускаются.
    fn tooltip_parts_pixels(&self) -> Vec<(String, importer::bmp::BmpImage)> {
        let mut out = Vec::with_capacity(TOOLTIP_PARTS.len());
        let Some(sprites) = self.sprites.as_ref() else {
            return out;
        };
        let mut decoded: BTreeMap<std::path::PathBuf, importer::bmp::BmpImage> = BTreeMap::new();
        for part in TOOLTIP_PARTS {
            let Some(m) = sprites
                .atlas()
                .get(&format!("tex02.tooltip.{part}"))
                .and_then(importer::hud::HudMaterial::rect)
            else {
                continue;
            };
            if !decoded.contains_key(&m.image) {
                let Some(img) = std::fs::read(&m.image)
                    .ok()
                    .and_then(|b| importer::bmp::decode_bmp(&b).ok())
                else {
                    continue;
                };
                decoded.insert(m.image.clone(), img);
            }
            let img = &decoded[&m.image];
            // Битые `CoordX`/`CoordY` (вырезка за краем картинки) — от нуля:
            // полосы шаблона начинаются от края текстуры.
            let x = if m.x + m.w > img.width { 0 } else { m.x };
            let y = if m.y + m.h > img.height { 0 } else { m.y };
            let cut = img.crop(x, y, m.w, m.h);
            if cut.width > 0 && cut.height > 0 {
                out.push((part.to_string(), cut));
            }
        }
        out
    }

    /// `_misc_GetUnitNameBySID` (misc.script:800-830): `units|<sid>`, затем
    /// общенациональные формы `%nat%`/`%com%` от хвоста sid, затем таблица
    /// `misc`, иначе сам sid.
    pub fn unit_name(&self, sid: &str) -> String {
        if let Some(s) = self.loc_units.get(sid) {
            return s.clone();
        }
        if sid.len() > 3 {
            let tail = &sid[3..];
            for key in [format!("%nat%{tail}"), format!("%com%{tail}")] {
                if let Some(s) = self.loc_units.get(&key) {
                    return s.clone();
                }
            }
        }
        self.loc_misc
            .get(sid)
            .cloned()
            .unwrap_or_else(|| sid.into())
    }
}

/// Таблица локали со СКЛЕЙКОЙ многострочных значений: строки одного ключа
/// соединяются `CRLF`, как их отдаёт движок описанию объекта
/// (`_misc_GetUnitDescriptionBySID`). Формат тот же, что у
/// [`importer::editor::parse_locale_txt`]: строка `@ключ`, дальше значения.
fn load_locale_multiline(dir: &Path, table: &str) -> BTreeMap<String, String> {
    load_locale_language(dir, "ru", table)
}

fn load_locale_language(dir: &Path, lang: &str, table: &str) -> BTreeMap<String, String> {
    let path = dir
        .join("data")
        .join("locale")
        .join(lang)
        .join(format!("{table}.txt"));
    let Ok(bytes) = std::fs::read(&path) else {
        return BTreeMap::new();
    };
    let text = importer::editor::cp1251_to_string(&bytes);
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let mut key: Option<String> = None;
    for line in text.lines() {
        let t = line.trim();
        if let Some(k) = t.strip_prefix('@') {
            key = Some(k.trim().to_string());
            out.entry(k.trim().to_string()).or_default();
        } else if let Some(k) = key.as_ref() {
            let e = out.entry(k.clone()).or_default();
            if !e.is_empty() {
                e.push_str("\r\n");
            }
            e.push_str(t);
        }
    }
    out
}

/// `data\game\var\hotkeys.cfg` → `Action` → `Key`. Файл — плоский список
/// `struct.begin { Key = X; Action = ... }`; повторный `Action` не
/// перезаписывается (первым выигрывает, как при регистрации в оригинале).
fn load_hotkeys(dir: &Path) -> BTreeMap<String, String> {
    let path = dir
        .join("data")
        .join("game")
        .join("var")
        .join("hotkeys.cfg");
    let Ok(bytes) = std::fs::read(&path) else {
        return BTreeMap::new();
    };
    let text = importer::editor::cp1251_to_string(&bytes);
    let mut out = BTreeMap::new();
    let mut key = String::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(v) = t.strip_prefix("Key") {
            key = v.trim_start_matches([' ', '=']).trim().to_string();
        } else if let Some(v) = t.strip_prefix("Action") {
            let action = v.trim_start_matches([' ', '=']).trim().to_string();
            out.entry(action).or_insert(std::mem::take(&mut key));
        }
    }
    out
}

/// Кандидаты имени материала иконки апгрейда, В ПОРЯДКЕ ПЕРЕБОРА оригинала
/// (`_misc_GetUpgradeIconNameBySID`, misc.script:975-1015).
///
/// Два прохода (`i = 0..1`, misc.script:979-985): первый ищет ЧИСЛОВЫЕ
/// материалы — у sid отрезается последний символ (`charCount = 4`) и
/// приписывается `%num%` (misc.script:1009-1010), второй берёт хвост целиком
/// (`charCount = 3`). Внутри прохода пять правил (misc.script:988-1007):
///
/// | j | правило | пример |
/// |---|---|---|
/// | 0 | `icons.upg.<sid>` | `icons.upg.eurpor.1` |
/// | 1 | `icons.upg.%nat%` + sid без первых трёх букв нации | `icons.upg.%nat%aca.4` |
/// | 2 | то же с `%com%` | `icons.upg.%com%gol.%num%` |
/// | 3 | `icons.upg.%member%` + ПОСЛЕДНИЕ ЧЕТЫРЕ символа | `icons.upg.%member%.1.3` |
/// | 4 | `noname` (в `hud.mat` такого материала нет) | |
///
/// Плейсхолдеры `%nat%`/`%com%`/`%member%`/`%num%` — не подстановка, а ЧАСТЬ
/// имени материала: в `hud.mat` они лежат буквально (`icons.upg.%nat%aca.12`,
/// `icons.upg.%com%gol.%num%`, `icons.upg.%member%.1.3`). Поэтому все уровни
/// шахты делят одну картинку, а различает их бейдж уровня.
///
/// `SubStr` оригинала — ОДНОБАЗОВЫЙ (`SubStr(sid, 4, len-3)` у зданий даёт sid
/// без первых трёх букв, misc.script:963-964), отсюда срез с третьего байта.
pub fn upgrade_icon_candidates(sid: &str) -> Vec<String> {
    const PREFIX: &str = "icons.upg.";
    let mut out = Vec::with_capacity(10);
    for bnum in [true, false] {
        // charCount (misc.script:982-985): 4 у числового прохода, 3 у обычного.
        let cut = if bnum { 4 } else { 3 };
        for j in 0..5 {
            let mut icon = match j {
                0 => format!("{PREFIX}{sid}"),
                1 | 2 => {
                    // SubStr(upgsid, 4, len-charCount): с четвёртого символа,
                    // `len-charCount` штук — у числового прохода это ещё и
                    // отбрасывает последний символ (цифру уровня).
                    let end = 3 + sid.len().saturating_sub(cut);
                    let Some(tail) = sid.get(3..end.min(sid.len())) else {
                        continue;
                    };
                    let tag = if j == 1 { "%nat%" } else { "%com%" };
                    format!("{PREFIX}{tag}{tail}")
                }
                3 => {
                    // SubStr(upgsid, len-3, 4) — последние четыре символа.
                    let Some(tail) = sid.len().checked_sub(4).and_then(|s| sid.get(s..)) else {
                        continue;
                    };
                    format!("{PREFIX}%member%{tail}")
                }
                _ => "noname".to_string(),
            };
            if bnum {
                icon.push_str("%num%");
            }
            out.push(icon);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::upgrade_icon_candidates;
    use std::collections::BTreeMap;

    /// Порядок перебора и сами имена — misc.script:975-1015. Первым идёт
    /// числовой проход (последний символ sid отброшен, приписан `%num%`).
    #[test]
    fn upgrade_icon_candidate_order() {
        assert_eq!(
            upgrade_icon_candidates("ausaca.4"),
            vec![
                "icons.upg.ausaca.4%num%",
                "icons.upg.%nat%aca.%num%",
                "icons.upg.%com%aca.%num%",
                "icons.upg.%member%ca.4%num%",
                "noname%num%",
                "icons.upg.ausaca.4",
                "icons.upg.%nat%aca.4",
                "icons.upg.%com%aca.4",
                "icons.upg.%member%ca.4",
                "noname",
            ]
        );
    }

    /// Двузначный уровень: числовой проход отрезает ровно один символ, поэтому
    /// `ausaca.12` попадает на `%nat%aca.12` второго прохода, а не на `aca.1`.
    #[test]
    fn upgrade_icon_two_digit_level() {
        let c = upgrade_icon_candidates("ausaca.12");
        assert_eq!(c[1], "icons.upg.%nat%aca.1%num%");
        assert_eq!(c[6], "icons.upg.%nat%aca.12");
    }

    /// Юнитский пак: живой материал — `%member%` + последние четыре символа
    /// (`icons.upg.%member%.1.3` в hud.mat:2933).
    #[test]
    fn upgrade_icon_member_tail() {
        let c = upgrade_icon_candidates("ausbar.pikeman.1.3");
        assert_eq!(c[8], "icons.upg.%member%.1.3");
        assert_eq!(c[1], "icons.upg.%nat%bar.pikeman.1.%num%");
    }

    /// Шахта: все шесть уровней падают на общий `icons.upg.%com%gol.%num%`
    /// (hud.mat:2801) — различает их бейдж уровня.
    #[test]
    fn upgrade_icon_mine_is_shared_numbered() {
        for n in 1..=6 {
            let c = upgrade_icon_candidates(&format!("eurgol.{n}"));
            assert_eq!(c[2], "icons.upg.%com%gol.%num%");
        }
    }

    /// N-C114: порядок источников клавиши для подсказки — переназначение
    /// игрока → поставочный `hotkeys.cfg` (`registershortcuts.inc:188-192`);
    /// и «файл игрока есть», и «файла нет» — оба случая.
    #[test]
    fn hint_shortcut_prefers_the_player_override() {
        let mut atlas = super::HudAtlasRes {
            hotkeys: BTreeMap::from([
                ("select|idlepeasants".to_string(), "M".to_string()),
                ("squad|rank".to_string(), "J".to_string()),
            ]),
            ..Default::default()
        };
        // Файла игрока нет — поставочный.
        assert_eq!(atlas.shortcut("select|idlepeasants"), Some("M"));
        let mut ov = client::logic::hotkeys::Overrides::new();
        ov.insert(
            "select|idlepeasants".to_string(),
            client::logic::hotkeys::Rebind {
                key: "Y".to_string(),
                alt: String::new(),
            },
        );
        assert!(atlas.sync_hotkey_overrides(&ov), "слой изменился");
        assert!(!atlas.sync_hotkey_overrides(&ov), "повтор — без изменений");
        assert_eq!(
            atlas.shortcut("select|idlepeasants"),
            Some("Y"),
            "переназначение первым"
        );
        assert_eq!(
            atlas.shortcut("squad|rank"),
            Some("J"),
            "остальное — из поставки"
        );
        // Снятое переназначение возвращает поставочную клавишу.
        assert!(atlas.sync_hotkey_overrides(&client::logic::hotkeys::Overrides::new()));
        assert_eq!(atlas.shortcut("select|idlepeasants"), Some("M"));
    }

    /// Имя апгрейда для подсказки: при `tooltiptype <> none` берётся ОДИН ключ
    /// `tooltiptype.<N>` (country.script:4034), `%include(style;upgradevalue)%`
    /// раскрывается в `%color(FFAA00)%` (style.txt), `%value%` — в величину
    /// эффекта (country.script:4040).
    #[test]
    fn upgrade_title_uses_tooltiptype_template() {
        let atlas = super::HudAtlasRes {
            loc_upgrades: BTreeMap::from([
                (
                    "tooltiptype.3".to_string(),
                    "Провести учебные стрельбы (сила выстрела +%value%)".to_string(),
                ),
                (
                    "tooltiptype.7".to_string(),
                    "Новые методы %include(style;upgradevalue)%(время постройки %value%%)"
                        .to_string(),
                ),
                ("ausaca.4".to_string(), "Сорта пшеницы".to_string()),
            ]),
            loc_style: BTreeMap::from([(
                "upgradevalue".to_string(),
                "%color(FFAA00)%".to_string(),
            )]),
            ..Default::default()
        };
        assert_eq!(
            atlas.upgrade_title("ausbar.pikeman.1.2", 3, 2),
            "Провести учебные стрельбы (сила выстрела +2)"
        );
        // buildtimeperc приходит УЖЕ поделённым на 100000 (country.script:4039).
        assert_eq!(
            atlas.upgrade_title("ausart.cannon.2.1", 7, -25),
            "Новые методы %color(FFAA00)%(время постройки -25%)"
        );
        // tooltiptype = none — обычная лесенка ключей.
        assert_eq!(atlas.upgrade_title("ausaca.4", 0, 200), "Сорта пшеницы");
        // Ключа шаблона нет — оригинал оставляет текст пустым (:4035).
        assert_eq!(atlas.upgrade_title("ausaca.4", 5, 0), "");
    }

    /// Директива `%include(<таблица>;<ключ>)%` раскрывается вложенно, а
    /// неизвестная — вырезается.
    #[test]
    fn includes_expand_recursively() {
        let atlas = super::HudAtlasRes {
            loc_units: BTreeMap::from([
                ("a".to_string(), "A<%include(units;b)%>".to_string()),
                ("b".to_string(), "B".to_string()),
            ]),
            ..Default::default()
        };
        assert_eq!(atlas.expand_includes("[%include(units;a)%]"), "[A<B>]");
        assert_eq!(atlas.expand_includes("x%include(nope;a)%y"), "xy");
        assert_eq!(atlas.expand_includes("x%include(units;zzz)%y"), "xy");
        // Незакрытая директива остаётся как есть — резать нечего.
        assert_eq!(
            atlas.expand_includes("x%include(units;a"),
            "x%include(units;a"
        );
        assert_eq!(atlas.expand_includes("без директив"), "без директив");
    }

    /// Живая локаль, ДВА уровня вложенности: `@%com%coa.1` — это
    /// `%include(upgrades;%com%gol.1)%` (upgrades.txt:103-104), а тот, в свою
    /// очередь, `%include(upgrades;%com%gol.template)%
    /// %include(style;upgradevalue)%(+5)` (upgrades.txt:79-80). Значит имя
    /// апгрейда угольной шахты обязано собраться из текста золотой и оранжевой
    /// прибавки — и ни одной сырой директивы на экране.
    #[test]
    fn mine_ladder_names_expand_two_levels_on_real_locale() {
        let Ok(dir) = importer::find_game_dir(None) else {
            eprintln!("SKIP: Steam-копии нет");
            return;
        };
        let atlas = super::HudAtlasRes::load(Some(&dir));
        if atlas.loc_upgrades.is_empty() {
            eprintln!("SKIP: локаль не прочитана");
            return;
        }
        let gold = atlas.upgrade_title("eurgol.1", 0, 0);
        let coal = atlas.upgrade_title("eurcoa.1", 0, 0);
        assert!(!coal.contains("%include"), "сырая директива: {coal}");
        assert_eq!(coal, gold, "уголь ссылается на золото (upgrades.txt:103)");
        assert!(
            coal.contains("%color(FFAA00)%"),
            "оранжевая прибавка: {coal}"
        );
        assert!(coal.ends_with("(+5)"), "величина уровня: {coal}");
        assert!(
            coal.len() > "%color(FFAA00)%(+5)".len() + 10,
            "общий текст шаблона на месте: {coal}"
        );
        // Башня — второй шаблон того же вида (upgrades.txt:115-118).
        let tower = atlas.upgrade_title("eurtow.1", 0, 0);
        assert!(!tower.contains("%include"), "{tower}");
        assert!(tower.ends_with("(20%)"), "{tower}");
    }

    /// Живая локаль: 121 ключ `.ext` — одна директива вместо текста. Описание
    /// алжирской казармы обязано раскрыться в текст турецкой
    /// (units.txt:1076-1077), иначе игрок видит `%include(units;turbar.ext)%`.
    #[test]
    fn building_descriptions_expand_includes_on_real_locale() {
        let Ok(dir) = importer::find_game_dir(None) else {
            eprintln!("SKIP: Steam-копии нет");
            return;
        };
        let atlas = super::HudAtlasRes::load(Some(&dir));
        if atlas.loc_units_multi.is_empty() {
            eprintln!("SKIP: локаль не прочитана");
            return;
        }
        for sid in ["algbar", "ruscen", "ukrsta"] {
            let d = atlas.unit_description(sid);
            assert!(!d.contains("%include"), "{sid}: сырая директива: {d}");
            assert!(!d.is_empty(), "{sid}: описание пустое");
        }
        assert_eq!(
            atlas.unit_description("algbar"),
            atlas.unit_description("turbar"),
            "algbar.ext — ссылка на turbar.ext (units.txt:1077)"
        );
        // Многострочность директива не теряет: описание казармы — не одна
        // строка (иначе раскрытие ушло бы в однострочную таблицу).
        assert!(
            atlas.unit_description("algbar").lines().count() > 1,
            "раскрытие взяло только первую строку"
        );
    }

    /// Короткий sid не должен паниковать на срезах.
    #[test]
    fn upgrade_icon_short_sid_survives() {
        assert!(!upgrade_icon_candidates("a").is_empty());
        assert!(!upgrade_icon_candidates("").is_empty());
    }

    /// Фон подсказки: вырезка чинится вручную (`CoordY = 1024` в данных), и
    /// полоса обязана быть 128×1024 с градиентом 56 → 0 сверху вниз — ровно
    /// тем, что снят с эталона `build_panel2.png`.
    #[test]
    fn tooltip_background_strip_is_a_gradient() {
        let Some(parts) = real_tooltip_parts() else {
            return;
        };
        let cut = &parts["background"];
        assert_eq!((cut.width, cut.height), (128, 1024));
        let px = |y: u32| cut.rgba[((y * cut.width) * 4) as usize];
        assert_eq!(px(0), 56, "верх полосы — #383838");
        assert!((26..=32).contains(&px(512)), "середина ~29: {}", px(512));
        assert!(px(1023) <= 1, "низ — чёрный: {}", px(1023));
    }

    /// Рамка окна подсказки: по внешнему краю 2 px чёрного, дальше тот же
    /// градиент, что у фона; углы скруглены АЛЬФОЙ (снаружи дуги 0 — сквозь
    /// угол видно мир, ровно как на эталоне `build_panel2.png`, где верхние
    /// строки левого столбца показывают траву).
    #[test]
    fn tooltip_border_is_a_two_pixel_black_edge() {
        let Some(parts) = real_tooltip_parts() else {
            return;
        };
        let at = |c: &importer::bmp::BmpImage, x: u32, y: u32| {
            let i = ((y * c.width + x) * 4) as usize;
            (c.rgba[i], c.rgba[i + 3])
        };
        // Боковые полосы: 8 px ширины, 1024 высоты; чёрные 2 столбца снаружи.
        let left = &parts["left"];
        let right = &parts["right"];
        assert_eq!((left.width, left.height), (8, 1024));
        assert_eq!((right.width, right.height), (8, 1024));
        for x in 0..2 {
            assert_eq!(at(left, x, 0), (0, 255), "левый кант, столбец {x}");
            assert_eq!(at(right, 7 - x, 0), (0, 255), "правый кант, столбец {x}");
        }
        assert_eq!(at(left, 2, 0).0, 56, "за кантом — верх градиента");
        assert_eq!(at(right, 5, 0).0, 56, "за кантом — верх градиента");
        // Верхняя полоса: 2 чёрные строки, дальше верх градиента; нижняя вся
        // чёрная (там градиент уже сошёл в ноль).
        let top = &parts["top"];
        let bottom = &parts["bottom"];
        assert_eq!((top.width, top.height), (128, 8));
        assert_eq!((bottom.width, bottom.height), (128, 8));
        assert_eq!(at(top, 0, 0), (0, 255));
        assert_eq!(at(top, 0, 1), (0, 255));
        assert_eq!(at(top, 0, 2).0, 56, "за кантом — верх градиента");
        for y in 0..8 {
            assert!(at(bottom, 64, y).0 <= 1, "низ рамки чёрный, строка {y}");
        }
        // Углы 8×8: снаружи дуги альфа 0, по дуге чёрный кант, внутри фон.
        for name in ["corner_lt", "corner_rt", "corner_lb", "corner_rb"] {
            let c = &parts[name];
            assert_eq!((c.width, c.height), (8, 8), "угол {name}");
        }
        let lt = &parts["corner_lt"];
        assert_eq!(at(lt, 0, 0), (0, 0), "внешний пиксель угла прозрачен");
        assert_eq!(at(lt, 7, 7), (56, 255), "внутри угла — фон окна");
        assert_eq!(at(lt, 2, 3), (0, 255), "по дуге идёт чёрный кант");
    }

    /// Куски окна подсказки с живого `hud.mat`; без Steam-копии — `None` и
    /// пропуск теста.
    fn real_tooltip_parts() -> Option<BTreeMap<String, importer::bmp::BmpImage>> {
        let Ok(dir) = importer::find_game_dir(None) else {
            eprintln!("SKIP: Steam-копии нет");
            return None;
        };
        let atlas = super::HudAtlasRes::load(Some(&dir));
        if !atlas.is_ready() {
            eprintln!("SKIP: hud.mat не разобран");
            return None;
        }
        let parts: BTreeMap<String, importer::bmp::BmpImage> =
            atlas.tooltip_parts_pixels().into_iter().collect();
        assert_eq!(
            parts.len(),
            super::TOOLTIP_PARTS.len(),
            "шаблон окна подсказки собран не целиком: {:?}",
            parts.keys().collect::<Vec<_>>()
        );
        Some(parts)
    }

    /// То же правило на ЖИВОМ `hud.mat`: без Steam-копии тест пропускается.
    /// Пары взяты из атласа (`hud.mat:2218-3032`) — все четыре ветки перебора.
    #[test]
    fn upgrade_icons_resolve_on_real_atlas() {
        let Ok(dir) = importer::find_game_dir(None) else {
            eprintln!("SKIP: Steam-копии нет");
            return;
        };
        let atlas = super::HudAtlasRes::load(Some(&dir));
        if !atlas.is_ready() {
            eprintln!("SKIP: hud.mat не разобран");
            return;
        }
        for (sid, want) in [
            ("eurpor.1", "icons.upg.eurpor.1"),       // сам sid
            ("auscen.1", "icons.upg.%nat%cen.1"),     // %nat%
            ("eurmil.2", "icons.upg.%com%mil.2"),     // %com%
            ("ausaca.4", "icons.upg.%nat%aca.4"),     //
            ("ausaca.12", "icons.upg.%nat%aca.12"),   // двузначный уровень
            ("eurgol.1", "icons.upg.%com%gol.%num%"), // %num%: одна на лестницу
            ("eurgol.6", "icons.upg.%com%gol.%num%"), //
            ("eurswa.1", "icons.upg.%com%swa.1"),     // ворота каменной стены
            ("ukrwwa.1", "icons.upg.%com%wwa.1"),     // ворота деревянной
            // Башня: до именных `icons.upg.eurtow.%num%` (hud.mat:2845)
            // перебор не доходит — раньше срабатывает общий `%com%`.
            ("eurtow.3", "icons.upg.%com%tow.%num%"),
            ("ausart.cannon.1.1", "icons.upg.%nat%art.cannon.1.%num%"),
            ("ausbar.pikeman.1.3", "icons.upg.%member%.1.3"), // %member%
            ("aussta.reiter.2.5", "icons.upg.%member%.2.5"),
        ] {
            assert_eq!(
                atlas.upgrade_icon_material(sid).as_deref(),
                Some(want),
                "иконка {sid}"
            );
        }
    }
}
