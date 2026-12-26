//! Редактор (M3.5): сессия-песочница с UI 1:1 по редактору Cossacks 3.
//!
//! Источник разметки — GUI-скрипты оригинала:
//! - правая палитра юнитов: `data\gui\menu.inc\showeditorcontrol.inc`
//!   (панель 301 px у правого края, комбобокс нации, категории Пехота /
//!   Кавалерия / Наёмники / Артиллерия / Флот / Здания / Прочее, сетка
//!   иконок 46×46 по 6 в ряд, приоритеты по убыванию, кнопка сворачивания);
//! - поведение выбора/расстановки: `eventeditorcontrol.inc` +
//!   `onmousemove.inc` (клик по иконке — выбор, повторный — сброс; ЛКМ по
//!   карте — спавн, протяжка «сеет» с шагом 3 радиуса коллизии, здания
//!   прилипают к полутайловой сетке);
//!
//! Верхняя полоса ресурсов — общая для матча и редактора, живёт в
//! [`crate::resbar`] (`showresourcepanel.inc`).
//!
//! Иконки и элементы — вырезки из BMP-атласов Steam-копии
//! ([`crate::hudatlas::HudAtlasRes`] поверх `importer::hud`); без копии игры
//! редактор работает с плейсхолдерами вместо иконок.

use crate::game::{Game, NetRes};
use crate::hudatlas::HudAtlasRes;
use crate::resbar::BAR_H;
use crate::ui::{self, UiFont};
use crate::{menu::PendingSession, GameDirRes, GameEnt};
use bevy::prelude::*;
use importer::editor::EditorDb;
use sim::{Command, Fx, V2};
use std::collections::HashMap;

// ---- константы разметки оригинала (showeditorcontrol.inc) ----
/// `cParentSizeX = 259+42` (:16).
const PANEL_W: f32 = 259.0 + 42.0;
/// `cParentSizeY` (:17) — стартовое значение `maxHeight` (:114).
const PANEL_MIN_H: f32 = 100.0;
/// `parentY = GetGUIElementHeight('resourcepanel') − 16` (:14): полоса ресурсов
/// высотой 58, значит палитра начинается на 42 px от верха окна. Прежние
/// `BAR_H − 16 − 7` брали ещё и `cResourceOffY` фона полосы, который к палитре
/// отношения не имеет (`showresourcepanel.inc:25`).
const PARENT_Y: f32 = BAR_H - 16.0;
/// `cCountrySizeY` (:18) — строка выбора нации; на неё же сдвинут `selunit`.
const COUNTRY_ROW_H: f32 = 32.0;
/// `cIconSize` (:19).
const ICON: f32 = 46.0;
/// `cIconMargin` (:20).
const ICON_MARGIN: f32 = 1.0;
/// `cFirstOffsetY` (:21).
const FIRST_OFFSET_Y: f32 = 14.0;
/// `cBtnCloseOffsetY` (:22) — обе кнопки роллапа в одной точке.
const BTN_CLOSE_OFFSET_Y: f32 = 6.0;
/// `cCategoryOffsetY` (:23) — шаг заголовка категории.
const CATEGORY_OFFSET_Y: f32 = 24.0;
/// `cBackgroundMargin` (:24).
const BG_MARGIN: f32 = 12.0;
/// `cRowCount` (:25).
const ROW_COUNT: usize = 6;
/// Ширина комбобокса наций (:76).
const COMBO_W: f32 = 236.0;

/// Порог протяжки: `gc_collision_radius_default*3 = 0.16·3 = 0.48` тайла
/// (`onmousemove.inc:74`, `dmscript.global:972`). Прежние 0.5625 брали
/// `gc_obj_radius_default/gc_pixels_to_tile` — не тот радиус, ошибка 17 %
/// (спека `docs/spec/editor-parity.md` §6.3).
const SEED_STEP: f32 = 3.0 * 0.16;

/// Шаг сетки иконок: `x*cIconSize + x*cIconMargin` (:207) — колонки и строки
/// через 47, а сама подложка 48 px, то есть соседи перекрываются на 1 px.
const CELL_STEP: f32 = ICON + ICON_MARGIN;
/// Размер подложки-ключа под иконкой: `cIconSize+2` (:207).
const CELL_BACK: f32 = ICON + 2.0;

/// Индекс категории «Здания» (gc_country_editorplace_category_buildings).
pub const CATEGORY_BUILDINGS: usize = 5;

const PANEL_BG: Color = Color::srgb_u8(48, 48, 48); // замер эталона, непрозрачный
const SELECT_ORANGE: Color = Color::srgba(0.78, 0.40, 0.08, 0.55); // misc.color.orange 50%
/// Тень текста как в оригинале: чёрная, 1 px вправо-вниз.
fn shadow() -> TextShadow {
    TextShadow {
        offset: Vec2::splat(1.0),
        color: Color::srgba(0.0, 0.0, 0.0, 0.9),
    }
}

/// Раскладка развёрнутой палитры — ровно по формулам оригинала
/// (`showeditorcontrol.inc:138-147, 165, 207-210, 228`), а не подгонкой
/// отступов. Считается по числу объектов в каждой категории.
struct PaletteLayout {
    /// Y начала категории внутри `selunit`; None — категория пуста и в
    /// раскладке не участвует (:153), хотя её нулевые ряды в накопитель
    /// `categorymaxy` всё равно входят.
    category_y: Vec<Option<f32>>,
    /// `maxHeight` (:209) — нижний край самой нижней иконки.
    max_height: f32,
    /// `maxWidth` (:210) — при 6 иконках в ряду всегда 301.
    max_width: f32,
}

impl PaletteLayout {
    /// Прямоугольник фона относительно корня палитры (:228):
    /// `(−12, 0, maxWidth+24, maxHeight+12+32)`.
    fn background(&self) -> (f32, f32, f32, f32) {
        (
            -BG_MARGIN,
            0.0,
            self.max_width + BG_MARGIN * 2.0,
            self.max_height + BG_MARGIN + COUNTRY_ROW_H,
        )
    }
}

/// Разметка по числу объектов в категориях.
///
/// ```text
/// R[i]            = ceil(count[i] / 6)                                (:140-142)
/// categorymaxy[i] = сумма R[0..i-1]                                   (:144-147)
/// Y(i)            = 14 + 24 + 24*ci + categorymaxy[i]*(1+46+1)        (:165)
/// иконка          = (47x, 47y), подложка 48                          (:207)
/// maxHeight       = max(100, Y(i) + 47*y + 48)                        (:209)
/// ```
/// `ci` — порядковый номер НЕПУСТОЙ категории (`countryindex`, :225).
fn palette_layout(counts: &[usize]) -> PaletteLayout {
    let mut category_y = Vec::with_capacity(counts.len());
    let mut max_height = PANEL_MIN_H;
    let mut max_width = PANEL_W;
    let mut cum_rows = 0usize; // categorymaxy[i]
    let mut ci = 0usize; // countryindex
    for &n in counts {
        if n == 0 {
            category_y.push(None);
            continue;
        }
        // `categorymaxy[i] + categorymaxy[i]*(cIconSize+cIconMargin)` = 48 на ряд.
        let y = FIRST_OFFSET_Y
            + CATEGORY_OFFSET_Y * (ci as f32 + 1.0)
            + cum_rows as f32 * (1.0 + ICON + ICON_MARGIN);
        let rows = n.div_ceil(ROW_COUNT);
        let cols = n.min(ROW_COUNT);
        max_height = max_height.max(y + CELL_STEP * (rows as f32 - 1.0) + CELL_BACK);
        max_width = max_width.max(CELL_STEP * (cols as f32 - 1.0) + CELL_BACK);
        category_y.push(Some(y));
        cum_rows += rows;
        ci += 1;
    }
    PaletteLayout {
        category_y,
        max_height,
        max_width,
    }
}

/// Выбранный в палитре юнит.
#[derive(Clone, PartialEq, Eq)]
pub struct SelectedUnit {
    pub sid: String,
    pub category: usize,
}

/// Состояние редактора (есть только в сессии-песочнице).
#[derive(Resource)]
pub struct EditorRes {
    pub db: Option<EditorDb>,
    pub nation: usize,
    pub selected: Option<SelectedUnit>,
    pub maximized: bool,
    pub dropdown: bool,
    /// Панель построена для (нация, развёрнутость, дропдаун, число классов
    /// мира); None — перестроить. Число классов в ключе: мир приходит позже
    /// первой сборки, а от классов зависит затемнение недоступных иконок.
    built: Option<(usize, bool, bool, usize)>,
    /// Подсветка построена для этого выбора.
    built_selected: Option<SelectedUnit>,
    /// Курсор над UI редактора — мировые клики глушатся.
    pub ui_hover: bool,
    /// ПКМ съеден сбросом выбора в этом кадре — приказы не раздаём.
    pub rmb_consumed: bool,
    /// Точка последнего спавна протяжки.
    last_spawn: Option<(f32, f32)>,
}

impl EditorRes {
    /// Мировое выделение/приказы выключены (выбран юнит палитры или курсор
    /// над панелями редактора).
    pub fn blocks_selection(&self) -> bool {
        self.selected.is_some() || self.ui_hover
    }

    /// `cid` нации, выбранной комбобоксом палитры
    /// (`showeditorcontrol.inc:85-97`).
    ///
    /// [`EditorRes::nation`] — номер СТРОКИ списка, а не `cid`. Оригинал
    /// хранит `cid` в ДАННЫХ пункта комбобокса (`GUIListBoxAddItem(…, i)`,
    /// `showeditorcontrol.inc:94`), а видимый номер строки — отдельный
    /// счётчик `enum` (`:93,:95`); клик кладёт tag = cid в
    /// `gint_editor_selectedcountryid` (`eventeditorcontrol.inc:18-22`).
    /// Сегодня строка == cid (выкинуты ровно два последних, 22 и 23 —
    /// `importer::editor::editor_visible`), но копируем оригинал, а не
    /// совпадение. Без базы — Австрия (0), умолчание комбобокса оригинала.
    pub fn palette_cid(&self) -> u8 {
        self.db
            .as_ref()
            .and_then(|db| db.nations.get(self.nation))
            .map_or(0, |n| n.cid)
    }
}

// ---- маркеры UI ----

/// Любая панель редактора (Interaction для детекта курсора).
#[derive(Component)]
pub struct EditorUi;

/// Корень палитры (пересобирается целиком).
#[derive(Component)]
pub struct PaletteRoot;

#[derive(Component)]
pub struct NationBtn;

#[derive(Component)]
pub struct NationOption(pub usize);

#[derive(Component, Clone)]
pub struct UnitBtn(pub SelectedUnit);

/// Оверлей подсветки выбранной иконки.
#[derive(Component)]
pub struct UnitSelOverlay(pub SelectedUnit);

/// true — свернуть (rollup), false — развернуть (rolldown).
#[derive(Component)]
pub struct RollBtn(pub bool);

/// Плавающий тултип (имя юнита при наведении на иконку палитры).
#[derive(Component)]
pub struct TooltipNode;

#[derive(Component)]
pub struct TooltipText;

/// Спеки юнитов и зданий для хоста: извлечь недостающие файлы из своей
/// Steam-копии и обновить старый кэш точек строителей стен.
pub fn ensure_specs(game_dir: &Option<std::path::PathBuf>) {
    ensure_specs_at(game_dir.as_deref(), std::path::Path::new("extracted"), true);
}

/// На входе в игру таблицы нужны также гостю и зрителю реплея: обзор и
/// темп анимации читаются локально, независимо от файлов хоста.
pub(crate) fn ensure_client_specs(game_dir: Option<&std::path::Path>) {
    ensure_specs_at(game_dir, std::path::Path::new("extracted"), false);
}

fn ensure_specs_at(
    game_dir: Option<&std::path::Path>,
    extracted: &std::path::Path,
    refresh_buildings: bool,
) {
    let Some(dir) = game_dir else {
        return;
    };
    let units = extracted.join("units.ron");
    if !units.is_file() {
        match spec_extractor::extract_game(dir).and_then(|db| {
            std::fs::create_dir_all(extracted)?;
            db.save(&units)
        }) {
            Ok(()) => info!("спеки: units.ron извлечён из {}", dir.display()),
            Err(e) => warn!("спеки: не удалось извлечь units.ron ({e:#})"),
        }
    }
    let buildings = extracted.join("buildings.ron");
    if !buildings.is_file() {
        match spec_extractor::extract_buildings(dir).and_then(|db| {
            std::fs::create_dir_all(extracted)?;
            db.save(&buildings)
        }) {
            Ok(()) => info!("спеки: buildings.ron извлечён из {}", dir.display()),
            Err(e) => warn!("спеки: не удалось извлечь buildings.ron ({e:#})"),
        }
    } else if refresh_buildings {
        if let Err(e) = spec_extractor::wallcustom::refresh_cache(dir, &buildings) {
            warn!("спеки: точки строителя стен не обновились ({e:#})");
        }
    }
}

/// Вход в матч: если сессия — редактор, поднимаем состояние и UI.
pub fn setup(
    mut commands: Commands,
    pending: Res<PendingSession>,
    game_dir: Res<GameDirRes>,
    ui_font: Res<UiFont>,
    ui_serif: Res<ui::UiSerif>,
) {
    if !pending.editor {
        return;
    }
    let db = match &game_dir.0 {
        Some(dir) => match importer::editor::load_editor_db(dir) {
            Ok(db) => Some(db),
            Err(e) => {
                warn!("редактор: база палитры не собралась: {e:#}");
                None
            }
        },
        None => None,
    };
    let ed = EditorRes {
        db,
        nation: 0, // 'aus' — дефолт оригинала
        selected: None,
        // Стартовое состояние — СВЁРНУТА: `gbool_editor_placeunitsmaximized`
        // инициализируется False в трёх местах (`dmscript.source:10`,
        // `gui.script:2670` при каждом возврате в главное меню,
        // `docreate.inc:281`) и нигде не выставляется True; ветка входа в
        // редактор флага не трогает (`docreate.inc:283-293`). Спека §3.
        maximized: false,
        dropdown: false,
        built: None,
        built_selected: None,
        ui_hover: false,
        rmb_consumed: false,
        last_spawn: None,
    };
    // Корень палитры = `elmParent`: правый край окна минус 301 (`gc_halRightWidth`,
    // :60), верх — `parentY` = 42. Фон вылезает из корня на 12 px влево и на
    // 12 вправо (:228), правые 12 уходят за экран — так в оригинале и есть (§11 п. 6).
    //
    // Слоя тут нет НАМЕРЕННО: конфликт с миникартой оригинал разводит не
    // z-порядком, а взаимоисключением (`showeditorcontrol.inc:102-105` —
    // развёрнутая палитра миникарту ГАСИТ), потому что геометрически панели
    // пересекаются: низ палитры 818 против верха тела миникарты 779 и верха
    // рамки 748 при 1920×1027 (спека §6.5). Прежний комментарий «у оригинала
    // пересечения нет вовсе, его панель кончается на 769» разведкой опровергнут:
    // 769 из скриптов не выводится, 818 выводится. По порядку детей `top` рамка
    // миникарты как раз ВЫШЕ палитры (`doinitialize.inc:87` против `:206`).
    commands.spawn((
        GameEnt,
        EditorUi,
        PaletteRoot,
        Node {
            position_type: PositionType::Absolute,
            right: Val::Px(0.0),
            top: Val::Px(PARENT_Y),
            width: Val::Px(PANEL_W),
            ..default()
        },
    ));
    // Тултип имени юнита (hint оригинала: serif 17, белым на тёмном).
    commands
        .spawn((
            GameEnt,
            TooltipNode,
            GlobalZIndex(20),
            Node {
                position_type: PositionType::Absolute,
                padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.05, 0.05, 0.05, 0.92)),
            Visibility::Hidden,
        ))
        .with_children(|p| {
            p.spawn((
                TooltipText,
                Text::new(""),
                ui::serif(&ui_font, &ui_serif, 17.0),
                TextColor(Color::WHITE),
                shadow(),
            ));
        });
    commands.insert_resource(ed);
}

// Собственной полосы ресурсов у редактора больше нет: полоса одна на
// клиент — crate::resbar (пакет К1а). Прежние прикидочные координаты
// заменены разметкой showresourcepanel.inc, общей для матча и редактора.

/// Миникарта = НЕ развёрнута палитра (`showeditorcontrol.inc:102-105`).
///
/// Зовётся на КАЖДОМ событии палитры, как и строка оригинала: у него
/// `ShowEditorControl` перезапускается целиком по клику по иконке, смене нации
/// и роллапу (`eventeditorcontrol.inc` → `doprogress.inc:193`).
///
/// Условие сравнения (`GetGUIMiniMapVisible = maximized`) делает переключение
/// ОДНОКРАТНЫМ, а не удержанием: выключенная вручную (Alt+M) миникарта при
/// свёрнутой палитре вернётся следующим событием палитры, а не в тот же кадр
/// (спека §5 п. 3).
fn sync_minimap(maximized: bool, minimap: &mut crate::minimap::MinimapRes) {
    if minimap.visible == maximized {
        minimap.visible = !maximized;
    }
}

/// Пересборка палитры при смене нации/развёрнутости/выбора.
#[allow(clippy::too_many_arguments)] // сборке панели нужны все ресурсы UI
pub fn palette_sync(
    mut commands: Commands,
    ed: Option<ResMut<EditorRes>>,
    mut atlas: ResMut<HudAtlasRes>,
    ui_font: Res<UiFont>,
    fonts: Res<crate::bitfont::BitFonts>,
    mut images: ResMut<Assets<Image>>,
    game: Res<Game>,
    mut minimap: ResMut<crate::minimap::MinimapRes>,
    root_q: Query<Entity, With<PaletteRoot>>,
    mut overlays: Query<(&UnitSelOverlay, &mut Visibility)>,
    mut combo_rng: Local<Option<sim::rng::Rng>>,
) {
    let Some(mut ed) = ed else {
        return;
    };
    let Ok(root) = root_q.single() else {
        return;
    };
    let key = (
        ed.nation,
        ed.maximized,
        ed.dropdown,
        game.class_sids.len() + game.building_sids.len(),
    );
    if ed.built == Some(key) {
        // Панель стоит — обновляем только подсветку выбора.
        if ed.built_selected != ed.selected {
            for (ov, mut vis) in &mut overlays {
                *vis = if Some(&ov.0) == ed.selected.as_ref() {
                    Visibility::Visible
                } else {
                    Visibility::Hidden
                };
            }
            ed.built_selected = ed.selected.clone();
            // Клик по иконке у оригинала — тоже событие палитры
            // (`eventeditorcontrol.inc:20,49` → `doprogress.inc:193`), то есть
            // `ShowEditorControl` перезапускается целиком и синхронизация
            // миникарты отрабатывает вместе с ним. У нас выбор перерисовкой
            // панели не считается (меняется одна подсветка), поэтому строку
            // синхронизации зовём отдельно — иначе погашенная вручную (Alt+M)
            // миникарта не вернулась бы по клику по иконке.
            sync_minimap(ed.maximized, &mut minimap);
        }
        return;
    }
    ed.built = Some(key);
    ed.built_selected = ed.selected.clone();
    sync_minimap(ed.maximized, &mut minimap);
    commands.entity(root).despawn_related::<Children>();
    let ed = &mut *ed;
    if ed.db.is_none() {
        // Без Steam-копии: палитры нет, подсказка вместо неё.
        commands.entity(root).with_children(|p| {
            p.spawn((
                Text::new("Палитра редактора требует папку Cossacks 3"),
                ui::font(&ui_font, 14.0),
                TextColor(ui::TEXT_DIM),
            ));
        });
        return;
    }

    // Клоны данных нации — дальше строим UI, не занимая ed в замыканиях.
    let (nation_name, palette_cid, categories, category_names, nation_names) = {
        let db = ed.db.as_ref().expect("проверено выше");
        let n = &db.nations[ed.nation.min(db.nations.len() - 1)];
        (
            n.name.clone(),
            n.cid,
            n.categories.clone(),
            db.category_names.clone(),
            db.nations
                .iter()
                .map(|n| n.name.clone())
                .collect::<Vec<_>>(),
        )
    };
    let rollup = atlas.image("btn.rectangle.rollup.normal", &mut images);
    let roll_size = atlas.size("btn.rectangle.rollup.normal");
    let rolldown = atlas.image("btn.rectangle.rolldown.normal", &mut images);
    let keycolor = atlas.image("icons.keycolor.1", &mut images);

    // Иконки юнитов нации — заранее, чтобы не занимать ed в замыкании.
    // Имя материала даёт EditorDb (правило _misc_GetUnitIconNameByID),
    // пиксели — общий атлас HUD.
    let mut icons: HashMap<String, Handle<Image>> = HashMap::new();
    for cat in &categories {
        for e in cat {
            let Some(name) = ed.db.as_ref().and_then(|db| db.icon_material_key(&e.sid)) else {
                continue;
            };
            if let Some(h) = atlas.image(&name, &mut images) {
                icons.insert(e.sid.clone(), h);
            }
        }
    }

    let maximized = ed.maximized;
    let dropdown = ed.dropdown;
    let selected = ed.selected.clone();
    let font14 = ui::font(&ui_font, 14.0);
    // Раскладка по формуле оригинала: габарит фона и Y каждой категории.
    let layout = palette_layout(&categories.iter().map(Vec::len).collect::<Vec<_>>());
    let (bg_x, bg_y, bg_w, bg_h) = layout.background();

    commands.entity(root).with_children(|p| {
        if maximized {
            // Фон (`background`, grey37) — прямоугольник :228 относительно
            // корня: слева и справа он на 12 px шире панели, правые 12 уходят
            // за край экрана (§11 п. 6). EditorUi — чтобы мировые клики под
            // панелью глушились её геометрией, а не геометрией корня.
            p.spawn((
                EditorUi,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(bg_x),
                    top: Val::Px(bg_y),
                    width: Val::Px(bg_w),
                    height: Val::Px(bg_h),
                    ..default()
                },
                BackgroundColor(PANEL_BG),
            ));
            // Комбобокс наций: (0, 4), ширина 236 (:76).
            // В редакторе нет SetRandomKey(260). Поток только для интерфейса,
            // один вариант на сборку поля (gui.script:1044).
            let rng =
                combo_rng.get_or_insert_with(|| sim::rng::Rng::new(crate::menu::random_seed()));
            p.spawn(Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(4.0),
                ..default()
            })
            .with_children(|c| {
                crate::widgets::spawn_combobox(
                    c,
                    &mut atlas,
                    &mut images,
                    &fonts,
                    &crate::widgets::ComboBox {
                        width: COMBO_W,
                        text: &nation_name,
                        items: if dropdown { &nation_names } else { &[] },
                        selected: ed.nation,
                        background: 1 + rng.range(6) as u8,
                        text_dx: 8.0,
                        list_z: 10,
                        ..default()
                    },
                    NationBtn,
                    |i| (NationOption(i), EditorUi),
                );
            });
            // `selunit` — контейнер категорий, сдвинутый на 32 вниз (:69).
            p.spawn(Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(COUNTRY_ROW_H),
                width: Val::Px(PANEL_W),
                ..default()
            })
            .with_children(|su| {
                for (ci, cat) in categories.iter().enumerate() {
                    let Some(cat_y) = layout.category_y.get(ci).copied().flatten() else {
                        continue; // пустая категория не создаёт ничего (:153)
                    };
                    // Родитель категории создаётся размером 0×0 (:165) — он
                    // только точка отсчёта для заголовка и сетки иконок.
                    su.spawn(Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(0.0),
                        top: Val::Px(cat_y),
                        width: Val::Px(0.0),
                        height: Val::Px(0.0),
                        ..default()
                    })
                    .with_children(|c| {
                        // Заголовок: (2, 0) от НИЗА нулевого родителя
                        // (`gc_valParentBottomHeight`, :168) — то есть строка
                        // стоит НАД первым рядом иконок, в зазоре 24 px.
                        c.spawn((
                            crate::bitfont::BitText::new(
                                "serif15",
                                &category_names[ci],
                                Color::WHITE,
                            ),
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Px(2.0),
                                bottom: Val::Px(0.0),
                                width: Val::Px(fonts.text_width("serif15", &category_names[ci])),
                                height: Val::Px(fonts.char_height("serif15")),
                                ..default()
                            },
                        ));
                        for (index, e) in cat.iter().enumerate() {
                            let sel = SelectedUnit {
                                sid: e.sid.clone(),
                                category: ci,
                            };
                            let spawnable = class_index(&game, &sel, palette_cid).is_some();
                            let x = (index % ROW_COUNT) as f32;
                            let y = (index / ROW_COUNT) as f32;
                            // Подложка-ключ 48×48 в (47x, 47y) (:207): соседи
                            // перекрываются на 1 px, как в оригинале.
                            let mut back = c.spawn(Node {
                                position_type: PositionType::Absolute,
                                left: Val::Px(CELL_STEP * x),
                                top: Val::Px(CELL_STEP * y),
                                width: Val::Px(CELL_BACK),
                                height: Val::Px(CELL_BACK),
                                ..default()
                            });
                            match &keycolor {
                                Some(h) => {
                                    back.insert(ImageNode::new(h.clone()));
                                }
                                None => {
                                    back.insert(BackgroundColor(Color::srgb_u8(206, 8, 7)));
                                }
                            }
                            // Иконка 46×46 в (1,1) от подложки (:212).
                            back.with_children(|cell| {
                                let mut btn = cell.spawn((
                                    UnitBtn(sel.clone()),
                                    Button,
                                    Interaction::default(),
                                    Node {
                                        position_type: PositionType::Absolute,
                                        left: Val::Px(1.0),
                                        top: Val::Px(1.0),
                                        width: Val::Px(ICON),
                                        height: Val::Px(ICON),
                                        ..default()
                                    },
                                ));
                                match icons.get(&e.sid) {
                                    Some(h) => {
                                        btn.insert(ImageNode {
                                            // Недоступные симу — затемнены.
                                            color: if spawnable {
                                                Color::WHITE
                                            } else {
                                                Color::srgb(0.35, 0.35, 0.35)
                                            },
                                            ..ImageNode::new(h.clone())
                                        });
                                    }
                                    None => {
                                        btn.insert(BackgroundColor(Color::srgb(0.13, 0.11, 0.09)));
                                    }
                                }
                                btn.with_children(|b| {
                                    b.spawn((
                                        UnitSelOverlay(sel.clone()),
                                        Node {
                                            position_type: PositionType::Absolute,
                                            left: Val::Px(0.0),
                                            top: Val::Px(0.0),
                                            width: Val::Px(ICON),
                                            height: Val::Px(ICON),
                                            ..default()
                                        },
                                        BackgroundColor(SELECT_ORANGE),
                                        if Some(&sel) == selected.as_ref() {
                                            Visibility::Visible
                                        } else {
                                            Visibility::Hidden
                                        },
                                    ));
                                });
                            });
                        }
                    });
                }
            });
        }
        // Кнопки роллапа и роллдауна созданы в ОДНОЙ точке
        // (`gc_halParentRightWidth`, −13, 6 — :72-73), видима ровно одна
        // (:111-112). В свёрнутом состоянии это единственное, что на экране.
        let (img, fallback) = if maximized {
            (rollup, "^")
        } else {
            (rolldown, "v")
        };
        spawn_roll_btn(p, img, roll_size, maximized, fallback, &font14);
    });
}

/// Кнопка сворачивания/развёртывания: `halParentRightWidth` со смещением
/// `(−cBackgroundMargin−1, cBtnCloseOffsetY)` = (−13, 6) от правого края
/// корня, размер из материала `btn.rectangle.roll*` (34×27, hud.mat:3565-3664).
fn spawn_roll_btn(
    p: &mut ChildSpawnerCommands,
    img: Option<Handle<Image>>,
    size: Option<(f32, f32)>,
    up: bool,
    fallback: &str,
    font: &TextFont,
) {
    let (w, h) = size.unwrap_or((34.0, 27.0));
    let mut btn = p.spawn((
        RollBtn(up),
        // Кнопка — тоже панель редактора: клик по ней не должен уходить в мир.
        EditorUi,
        Button,
        Interaction::default(),
        Node {
            position_type: PositionType::Absolute,
            right: Val::Px(BG_MARGIN + 1.0),
            top: Val::Px(BTN_CLOSE_OFFSET_Y),
            width: Val::Px(w),
            height: Val::Px(h),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
    ));
    match img {
        Some(h) => {
            btn.insert(ImageNode::new(h));
        }
        None => {
            btn.insert(BackgroundColor(Color::srgba(0.2, 0.2, 0.2, 0.9)));
            btn.with_children(|b| {
                b.spawn((Text::new(fallback), font.clone(), TextColor(ui::TEXT_MAIN)));
            });
        }
    }
}

/// Курсор над UI редактора? Проверка ГЕОМЕТРИЧЕСКАЯ — прямоугольники узлов
/// под курсором, как `GetGUIElementUnderMouse` оригинала (onmousemove.inc).
///
/// `Interaction` для этого не годится: Bevy оставляет нажатой кнопке
/// `Interaction::Pressed` на всё время удержания ЛКМ, даже когда курсор давно
/// ушёл с неё (bevy_ui focus.rs: «don't reset pressed nodes»). С прежней
/// проверкой по `Interaction` жест «нажал иконку в палитре → протащил на
/// поле» держал `ui_hover=true` до отпускания, и сев юнитов не работал вовсе.
pub fn hover_system(ed: Option<ResMut<EditorRes>>, hover: Res<crate::resbar::UiHover>) {
    let _s = crate::perfprobe::span("  editor");
    let Some(mut ed) = ed else {
        return;
    };
    ed.rmb_consumed = false;
    // Геометрию считает общая система resbar::hover (панели редактора и
    // полоса ресурсов у неё в одном запросе), и она же поднимает флаг при
    // открытом модальном меню — его маска перекрывает и палитру, и поле.
    ed.ui_hover = hover.over;
}

/// Кнопки палитры: нация, юнит, сворачивание (семантика
/// eventeditorcontrol.inc: повторный клик снимает выбор, смена нации
/// сбрасывает выбор). «Меню игры» — общая кнопка полосы ресурсов
/// ([`crate::resbar::menu_button`]).
pub fn palette_buttons(
    ed: Option<ResMut<EditorRes>>,
    hover: Res<crate::resbar::UiHover>,
    nation_btn: Query<&Interaction, (Changed<Interaction>, With<NationBtn>)>,
    options: Query<(&Interaction, &NationOption), Changed<Interaction>>,
    units: Query<(&Interaction, &UnitBtn), Changed<Interaction>>,
    rolls: Query<(&Interaction, &RollBtn), Changed<Interaction>>,
) {
    let _s = crate::perfprobe::span("  editor");
    let Some(mut ed) = ed else {
        return;
    };
    // Interaction рассчитан ещё до переключения меню. Общий захват
    // включает оба кадра перехода и удержание мыши до отпускания.
    if hover.modal || hover.modal_mouse {
        return;
    }
    if nation_btn.iter().any(|it| *it == Interaction::Pressed) {
        ed.dropdown = !ed.dropdown;
    }
    for (it, opt) in &options {
        if *it == Interaction::Pressed {
            if ed.nation != opt.0 {
                ed.nation = opt.0;
                ed.selected = None; // смена нации сбрасывает выбор (оригинал)
            }
            ed.dropdown = false;
        }
    }
    for (it, btn) in &units {
        if *it == Interaction::Pressed {
            if ed.selected.as_ref() == Some(&btn.0) {
                ed.selected = None; // повторный клик — сброс
            } else {
                ed.selected = Some(btn.0.clone());
            }
            ed.last_spawn = None;
        }
    }
    for (it, roll) in &rolls {
        if *it == Interaction::Pressed {
            ed.maximized = !roll.0;
            ed.dropdown = false;
        }
    }
}

/// `P` — свернуть/развернуть палитру (`onshortcut.inc:856-864`). Клавиша живёт
/// только в редакторе или при чите расстановки (:857) и дополнительно
/// СБРАСЫВАЕТ выбранный объект (`selectedunitsid := ''`, `selectedunitid := 0`).
///
/// Сама клавиша — зашитый шорткат `registershortcuts.inc:182` с фильтром
/// `'Shift+Ctrl+Alt'`, и разбирает её машинка сличения
/// (`hotkeys::BUILTINS`): `Shift+P`/`Ctrl+P`/`Alt+P` палитру не трогают —
/// `Ctrl+P` у оригинала занят `select|idlepeasants`, `Ctrl+Shift+P` —
/// паузой (`:48`).
///
/// Развёрнутость меняет и видимость миникарты — это делает [`palette_sync`] при
/// ближайшей перестройке панели, как и в оригинале.
pub fn palette_hotkey(
    fired: Res<crate::input::FiredShortcuts>,
    hover: Res<crate::resbar::UiHover>,
    ed: Option<ResMut<EditorRes>>,
) {
    let _s = crate::perfprobe::span("  editor");
    let Some(mut ed) = ed else {
        return;
    };
    // Встроенные шорткаты съедает видимый модальный экран с `PressState`
    // (`onshortcut.inc:157-191`): при открытом меню `P` не работает.
    let pressed = fired
        .iter()
        .any(|a| a == client::logic::hotkeys::Action::PlaceUnitsMaximize);
    if hover.modal || !pressed {
        return;
    }
    ed.maximized = !ed.maximized;
    ed.selected = None;
}

/// Расстановка ровно по семантике оригинала (`onmousemove.inc`, ветка
/// `IsGUIShortcutPressed('LButton')`): пока ЛКМ ЗАЖАТА и курсор не над GUI,
/// юнит сеется в точку курсора, если она дальше [`SEED_STEP`] от предыдущей
/// (`dst > gc_collision_radius_default*3`) либо предыдущей ещё нет. «Предыдущая
/// точка» обнуляется на отпускании ЛКМ (`onmousedown.inc`, 'LButtonUp').
/// Важно: нажатие НЕ обязано начинаться на поле — жест «нажал иконку в
/// палитре и протащил на поле» сеет так же, как в оригинале.
/// Здания — к полутайловой сетке. ПКМ при выбранном юните — сброс выбора
/// (приказы в этом кадре глушатся).
#[allow(clippy::too_many_arguments)] // системе расстановки нужен весь ввод
pub fn place_system(
    ed: Option<ResMut<EditorRes>>,
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    cam: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    game: Res<Game>,
    net: Res<NetRes>,
) {
    let _s = crate::perfprobe::span("  editor");
    let Some(mut ed) = ed else {
        return;
    };
    let Some(sel) = ed.selected.clone() else {
        return;
    };
    // Отпускание ЛКМ обнуляет `prevmouseworldcoord` (`onmousedown.inc`,
    // 'LButtonUp') — это обработчик КНОПКИ, а не сева, поэтому он стоит выше
    // гейта: иначе жест, отпущенный над панелью, оставил бы прошлую точку и
    // следующая протяжка потеряла бы первый юнит (шаг SEED_STEP).
    if !buttons.pressed(MouseButton::Left) {
        ed.last_spawn = None;
    }
    // ЕДИНСТВЕННЫЙ гейт интерфейса, и он стоит ВЫШЕ обеих кнопок мыши.
    // `ui_hover` — это наш `GetGUIElementUnderMouse<>0` (маска открытого меню в
    // него входит, см. `resbar::UiHover`), а у оригинала ЛКМ и ПКМ
    // зарегистрированы одинаково (`registershortcuts.inc:20-21`) и обе проходят
    // через одну и ту же проверку (`onmousemove.inc:71`): либо под панелью
    // мертвы обе, либо ни одна. Пока гейт стоял ниже, ПКМ сбрасывал выбор
    // палитры прямо сквозь открытое меню (вердикт судьи П27/П28, круг 1).
    if ed.ui_hover {
        return;
    }
    // ПКМ при выбранном юните — сброс выбора (приказы в этом кадре глушатся).
    if buttons.just_pressed(MouseButton::Right) {
        ed.selected = None;
        ed.rmb_consumed = true;
        return;
    }
    if !buttons.pressed(MouseButton::Left) {
        return;
    }
    let Some(side) = game.play_side() else {
        return;
    };
    let Some(class) = class_index(&game, &sel, ed.palette_cid()) else {
        return; // объект ещё не поддержан симом — иконка затемнена
    };
    let Some(c) = windows.single().ok().and_then(|w| w.cursor_position()) else {
        return;
    };
    let Ok((camera, cam_tf)) = cam.single() else {
        return;
    };
    let building = sel.category == CATEGORY_BUILDINGS;
    let Some((x, y)) = place_pos(camera, cam_tf, c, &game, building) else {
        return;
    };
    // Протяжка: не чаще шага SEED_STEP; первая точка удержания — сразу
    // (в оригинале это условие «prev = (0,0,0)»).
    if let Some((px, py)) = ed.last_spawn {
        let d2 = (x - px) * (x - px) + (y - py) * (y - py);
        if d2 < SEED_STEP * SEED_STEP {
            return;
        }
    }
    ed.last_spawn = Some((x, y));
    let pos = V2 {
        x: Fx::from_num(x),
        y: Fx::from_num(y),
    };
    // Здание ставится своей командой: у ядра свой снап и валидация места
    // (sim::building::check_place), при отказе команда игнорируется целиком.
    let cmd = if building {
        Command::PlaceBuilding {
            owner: side,
            class,
            pos,
        }
    } else {
        Command::Spawn {
            owner: side,
            class,
            pos,
        }
    };
    net.send_commands(vec![cmd]);
}

/// Точка постановки под курсором: луч в землю, клэмп в границы карты и —
/// для зданий — прилипание к полутайловой сетке (`floor(px*2)/2+0.25`,
/// `gui/menu.inc/onmousedown.inc:244-247`; ядро снапит так же,
/// `sim::building::half_cell_of`).
///
/// Общая и для команды, и для превью НАМЕРЕННО: разъехавшись на полклетки,
/// призрак врал бы про место, куда уйдёт команда.
pub fn place_pos(
    camera: &Camera,
    cam_tf: &GlobalTransform,
    cursor: Vec2,
    game: &Game,
    snap_half: bool,
) -> Option<(f32, f32)> {
    let (mut x, mut y) = game.terrain.cursor(camera, cam_tf, cursor)?;
    if game.map_w > 0.0 {
        x = x.clamp(0.5, game.map_w - 0.5);
        y = y.clamp(0.5, game.map_h - 0.5);
    }
    if snap_half {
        x = (x * 2.0).floor() / 2.0 + 0.25;
        y = (y * 2.0).floor() / 2.0 + 0.25;
    }
    Some((x, y))
}

/// Индекс класса выбранного объекта: здания — вариантом глазами нации,
/// ВЫБРАННОЙ В ПАЛИТРЕ (`Game::building_class_for`, долг Я1б: украинский
/// частокол/ворота берут свои числа и меш), остальные — среди классов юнитов.
/// None — сим такого объекта не знает.
///
/// Нация тут именно палитровая, а не наша: в редакторе объекты ставятся за
/// любую из 24 наций (комбобокс `showeditorcontrol.inc:85-97`), и сторона
/// расстановщика к национальному варианту отношения не имеет.
fn class_index(game: &Game, sel: &SelectedUnit, cid: u8) -> Option<u16> {
    if sel.category == CATEGORY_BUILDINGS {
        game.building_class_for(&sel.sid, cid)
    } else {
        game.class_sids
            .iter()
            .position(|s| *s == sel.sid)
            .map(|i| i as u16)
    }
}

/// Тултип имени юнита у курсора при наведении на иконку палитры
/// (hint оригинала — showeditorcontrol.inc, шрифт serif 17).
#[allow(clippy::type_complexity)] // сигнатуры Query — идиома Bevy
pub fn tooltip_system(
    ed: Option<Res<EditorRes>>,
    windows: Query<&Window>,
    hovered: Query<(&Interaction, &UnitBtn)>,
    mut tip: Query<(&mut Node, &mut Visibility), With<TooltipNode>>,
    mut tip_text: Query<&mut Text, With<TooltipText>>,
) {
    let Some(ed) = ed else {
        return;
    };
    let Ok((mut node, mut vis)) = tip.single_mut() else {
        return;
    };
    let hover = hovered
        .iter()
        .find(|(it, _)| matches!(it, Interaction::Hovered | Interaction::Pressed))
        .map(|(_, b)| &b.0);
    let (Some(sel), Some(db), Some(cursor)) = (
        hover,
        ed.db.as_ref(),
        windows.single().ok().and_then(|w| w.cursor_position()),
    ) else {
        *vis = Visibility::Hidden;
        return;
    };
    let name = db.unit_name(&sel.sid);
    for mut t in &mut tip_text {
        if t.0 != name {
            t.0 = name.clone();
        }
    }
    // Слева от курсора: палитра у правого края, справа тултип не поместится.
    node.left = Val::Auto;
    node.right =
        Val::Px((windows.single().map(|w| w.width()).unwrap_or(1280.0) - cursor.x + 12.0).max(0.0));
    node.top = Val::Px(cursor.y + 14.0);
    *vis = Visibility::Visible;
}

/// Отладочная строка сетевого HUD в редакторе скрыта целиком: в редакторе
/// оригинала её нет (ревизия 1:1, п.30). Диагностика остаётся в матчах.
pub fn hud_tweak(
    ed: Option<Res<EditorRes>>,
    mut q: Query<&mut Visibility, With<crate::hud::HudText>>,
) {
    if ed.is_none() {
        return;
    }
    for mut vis in &mut q {
        if *vis != Visibility::Hidden {
            *vis = Visibility::Hidden;
        }
    }
}

/// Стартовая камера редактора — ровно как у оригинала: фокус в ЦЕНТРЕ карты и
/// МАКСИМАЛЬНАЯ высота.
///
/// `docreate.inc:296-297` на первом запуске зовёт
/// `_control_MoveCameraToPosition(0, 0, 0, True)`, где четвёртый аргумент
/// `bSetMaxHeight` означает буквально `height := RestrictInfo.SphereLength`
/// (`control.script:643-644`, `camera.cfg:9` — это 58), а точка (0,0) в
/// центрированных мировых координатах оригинала и есть центр карты
/// (`misc.script:66-72`). Следом `docreate.inc:349` зовёт `_misc_ZoomCamera`
/// с нулевой дельтой — это только кламп высоты в [20, 58]. Спека
/// `docs/spec/editor-parity.md` §3.3.
///
/// Прежний «ближний план» (высота 20) был нашей выдумкой ради масштаба
/// юнитов в кадре и ломал сверку: редактор оригинала открывается на
/// максимальном отдалении, зум колесом отсюда только приближает.
pub fn camera_start(
    ed: Option<Res<EditorRes>>,
    game: Res<Game>,
    mut rig: ResMut<crate::camera::CamRig>,
    mut done: Local<bool>,
) {
    if ed.is_none() || *done || game.map_w <= 0.0 {
        return;
    }
    *done = true;
    rig.focus = Vec2::new(game.map_w / 2.0, game.map_h / 2.0);
    rig.height = crate::camera::HEIGHT_MAX;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cold_client_specs_supply_vision_and_walk() {
        let Ok(game_dir) = importer::find_game_dir(None) else {
            eprintln!("ПРОПУСК: нет локальной установки Cossacks 3");
            return;
        };
        let root = std::env::temp_dir().join(format!("cr-client-specs-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let extracted = root.join("extracted");
        let units = extracted.join("units.ron");
        let buildings = extracted.join("buildings.ron");
        assert!(!extracted.exists());

        ensure_specs_at(Some(&game_dir), &extracted, false);
        let udb = data::SpecDb::load(&units).unwrap();
        let bdb = data::BuildingDb::load(&buildings).unwrap();
        let mut vision = client::logic::fow::VisionTable::new();
        vision.add_units(&udb);
        vision.add_buildings(&bdb);
        assert!(udb.units.keys().any(|sid| vision.unit_dov(sid) > 20));
        assert!(bdb
            .buildings
            .keys()
            .any(|(_, sid)| vision.building_dov(sid) > 20));
        let walk = client::logic::anim::walk_factors(&udb);
        assert!(walk
            .values()
            .any(|&factor| factor != client::logic::anim::WALK_FACTOR_DEFAULT));

        // Повторный вход читает тот же кэш, без повторного извлечения.
        let units_before = std::fs::read(&units).unwrap();
        let buildings_before = std::fs::read(&buildings).unwrap();
        ensure_specs_at(Some(&game_dir), &extracted, false);
        assert_eq!(std::fs::read(&units).unwrap(), units_before);
        assert_eq!(std::fs::read(&buildings).unwrap(), buildings_before);

        std::fs::remove_file(units).unwrap();
        std::fs::remove_file(buildings).unwrap();
        std::fs::remove_dir(extracted).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn modal_editor_palette_and_placement_capture() {
        use crate::{input, pause, resbar};

        let mut app = App::new();
        let selected = SelectedUnit {
            sid: "unit".into(),
            category: 0,
        };
        let world = sim::World::new(1, sim::Map::open(64, 64), vec![]);
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<crate::settings::SettingsStore>()
            .init_resource::<crate::settings::SettingsScreen>()
            .init_resource::<pause::PauseRes>()
            .init_resource::<pause::trade::Dialog>()
            .init_resource::<crate::stats_flow::StatsFlow>()
            .init_resource::<crate::hud::BannerRes>()
            .init_resource::<crate::minimap::MinimapRes>()
            .init_resource::<resbar::UiHover>()
            .init_resource::<crate::unitpanel::PanelRes>()
            .init_resource::<input::OrderModes>()
            .init_resource::<input::SelRes>()
            .init_resource::<input::FiredShortcuts>()
            .init_resource::<crate::order_feedback::OrderBrush>()
            .insert_resource(Game::new())
            .insert_resource(NetRes::for_test_world(world))
            .insert_resource(EditorRes {
                db: None,
                nation: 0,
                selected: Some(selected.clone()),
                maximized: true,
                dropdown: true,
                built: None,
                built_selected: None,
                ui_hover: false,
                rmb_consumed: false,
                last_spawn: Some((1., 1.)),
            })
            .add_systems(PreUpdate, input::shortcuts)
            .add_systems(
                Update,
                (
                    crate::game_input_gate(),
                    pause::toggle,
                    crate::game_modal_input_gate(),
                    hover_system,
                    palette_hotkey,
                    palette_buttons,
                    place_system,
                )
                    .chain(),
            );
        let w = app.world_mut();
        let nation = w.spawn((Interaction::None, NationOption(1))).id();
        let roll = w.spawn((Interaction::None, RollBtn(true))).id();
        let unit = w.spawn((Interaction::None, UnitBtn(selected.clone()))).id();
        let button = w.spawn((Interaction::None, NationBtn)).id();
        let entities = [nation, roll, unit, button];
        w.resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        app.update();

        for open in [true, false] {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::F10);
            app.update();
            {
                let w = app.world_mut();
                let mut keys = w.resource_mut::<ButtonInput<KeyCode>>();
                keys.clear();
                keys.release(KeyCode::F10);
                keys.press(KeyCode::KeyP);
                w.resource_mut::<ButtonInput<MouseButton>>()
                    .press(MouseButton::Right);
                for entity in entities {
                    *w.get_mut::<Interaction>(entity).unwrap() = Interaction::Pressed;
                }
            }
            app.update();
            assert_eq!(app.world().resource::<pause::PauseRes>().open, open);
            let ed = app.world().resource::<EditorRes>();
            assert!(ed.selected.as_ref() == Some(&selected));
            assert!(ed.maximized && ed.dropdown && !ed.rmb_consumed);
            assert_eq!(ed.nation, 0);
            assert_eq!(ed.last_spawn, Some((1., 1.)));
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .reset_all();
            app.update();
        }
        assert!(!app.world().resource::<resbar::UiHover>().modal);
        assert!(app.world().resource::<resbar::UiHover>().modal_mouse);
        // Даже новый Pressed от UI до окончания удержания поглощён.
        *app.world_mut().get_mut::<Interaction>(nation).unwrap() = Interaction::Pressed;
        app.update();
        assert_eq!(app.world().resource::<EditorRes>().nation, 0);
        {
            let w = app.world_mut();
            let mut buttons = w.resource_mut::<ButtonInput<MouseButton>>();
            buttons.clear();
            buttons.release(MouseButton::Left);
            buttons.release(MouseButton::Right);
            for entity in entities {
                *w.get_mut::<Interaction>(entity).unwrap() = Interaction::Hovered;
            }
        }
        app.update();
        assert!(app.world().resource::<EditorRes>().last_spawn.is_none());
        assert!(app.world().resource::<resbar::UiHover>().modal_mouse);
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .clear();
        app.update();
        assert!(!app.world().resource::<resbar::UiHover>().modal_mouse);
        *app.world_mut().get_mut::<Interaction>(nation).unwrap() = Interaction::Pressed;
        app.update();
        let ed = app.world().resource::<EditorRes>();
        assert_eq!(ed.nation, 1);
        assert!(ed.selected.is_none() && !ed.dropdown);

        // Тот же гейт для открытия через кнопку HUD. P не должен свернуть
        // палитру ни на кадре открытия, ни на кадре закрытия F10.
        let menu_button = app
            .world_mut()
            .spawn((resbar::GameMenuBtn, Interaction::None))
            .id();
        app.update();
        {
            let w = app.world_mut();
            *w.get_mut::<Interaction>(menu_button).unwrap() = Interaction::Pressed;
            w.resource_mut::<ButtonInput<MouseButton>>()
                .press(MouseButton::Left);
            w.resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyP);
        }
        app.update();
        assert!(app.world().resource::<pause::PauseRes>().open);
        assert!(app.world().resource::<EditorRes>().maximized);
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.release(KeyCode::KeyP);
            keys.press(KeyCode::F10);
        }
        app.update();
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.release(KeyCode::F10);
            keys.press(KeyCode::KeyP);
        }
        app.update();
        assert!(!app.world().resource::<pause::PauseRes>().open);
        assert!(app.world().resource::<EditorRes>().maximized);
        assert!(app.world().resource::<resbar::UiHover>().modal_mouse);
        {
            let w = app.world_mut();
            *w.get_mut::<Interaction>(menu_button).unwrap() = Interaction::None;
            w.resource_mut::<ButtonInput<MouseButton>>()
                .release(MouseButton::Left);
            w.resource_mut::<ButtonInput<KeyCode>>()
                .release(KeyCode::KeyP);
        }
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .clear();
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyP);
        app.update();
        assert!(!app.world().resource::<EditorRes>().maximized);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.update();

        // Обычный матч — никакого ресурса редактора, даже при P и мыши.
        app.world_mut().remove_resource::<EditorRes>();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyP);
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Right);
        app.update();
        assert!(!app.world().contains_resource::<EditorRes>());
        assert!(!app.world().resource::<resbar::UiHover>().over);
    }

    /// Раскладка и мышь Bevy. Только строки списка помечены EditorUi, так что
    /// проверка перехвата клика не может пройти за счёт фона палитры.
    #[test]
    fn native_widget_mouse_input() {
        #[derive(Component)]
        struct Resolution(usize);
        use crate::{bitfont, pause, resbar, widgets};
        use bevy::camera::{ComputedCameraValues, RenderTargetInfo};
        use bevy::input::{mouse::MouseButtonInput, ButtonState, InputPlugin};
        use bevy::window::{PrimaryWindow, WindowPlugin};
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            InputPlugin,
            WindowPlugin {
                primary_window: Some(Window {
                    resolution: (1920, 1023).into(),
                    ..default()
                }),
                ..default()
            },
            AssetPlugin::default(),
            ImagePlugin::default(),
            bevy::mesh::MeshPlugin,
            bevy::camera::CameraPlugin,
            bevy::text::TextPlugin,
            bevy::ui::UiPlugin,
            DefaultPickingPlugins,
        ))
        .init_resource::<Assets<TextureAtlasLayout>>()
        .init_resource::<resbar::UiHover>()
        .init_resource::<pause::PauseRes>()
        .init_resource::<pause::trade::Dialog>()
        .init_resource::<crate::settings::SettingsScreen>()
        .insert_resource(EditorRes {
            db: None,
            nation: 0,
            maximized: true,
            dropdown: true,
            selected: Some(SelectedUnit {
                sid: "unit".into(),
                category: 0,
            }),
            built: None,
            built_selected: None,
            ui_hover: false,
            rmb_consumed: false,
            last_spawn: None,
        })
        .insert_resource(HudAtlasRes::load(Some(&dir)))
        .add_systems(
            Startup,
            |mut commands: Commands,
             mut atlas: ResMut<HudAtlasRes>,
             mut images: ResMut<Assets<Image>>,
             fonts: Res<bitfont::BitFonts>| {
                commands
                    .spawn(Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(1619.0),
                        top: Val::Px(46.0),
                        ..default()
                    })
                    .with_children(|p| {
                        widgets::spawn_combobox(
                            p,
                            &mut atlas,
                            &mut images,
                            &fonts,
                            &widgets::ComboBox {
                                width: 236.0,
                                text: "Австрия",
                                items: &["Австрия".into(), "Польша".into()],
                                text_dx: 8.0,
                                ..default()
                            },
                            NationBtn,
                            |i| (NationOption(i), EditorUi),
                        );
                    });
                commands.spawn(Node::default()).with_children(|p| {
                    widgets::spawn_checkbox(
                        p,
                        &mut atlas,
                        &mut images,
                        &fonts,
                        "Верт. синхронизация",
                        false,
                        (),
                    );
                });
                commands
                    .spawn(Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(330.),
                        ..default()
                    })
                    .with_children(|p| {
                        let items: Vec<_> = (0..12).map(|n| n.to_string()).collect();
                        widgets::spawn_combobox(
                            p,
                            &mut atlas,
                            &mut images,
                            &fonts,
                            &widgets::ComboBox {
                                width: 236.,
                                visible: 9,
                                items: &items,
                                ..default()
                            },
                            (),
                            Resolution,
                        );
                    });
            },
        )
        .add_systems(
            Update,
            (
                resbar::hover,
                hover_system,
                palette_buttons,
                widgets::combo_hover,
                widgets::scroll_widgets,
                widgets::checkbox_toggle,
                bitfont::rebuild,
            )
                .chain(),
        );
        bitfont::insert_fonts(&mut app, Some(&dir));
        let world = app.world_mut();
        let window = world
            .query_filtered::<Entity, With<PrimaryWindow>>()
            .single(world)
            .unwrap();
        world.spawn((
            Camera2d,
            Camera {
                computed: ComputedCameraValues {
                    target_info: Some(RenderTargetInfo {
                        physical_size: UVec2::new(1920, 1023),
                        scale_factor: 1.0,
                    }),
                    ..default()
                },
                ..default()
            },
        ));

        app.update();
        app.update();
        let point = |app: &mut App, x: f32, y: f32| {
            app.world_mut()
                .get_mut::<Window>(window)
                .unwrap()
                .set_cursor_position(Some(Vec2::new(x, y)));
            app.update();
        };
        let click = |app: &mut App| {
            for state in [ButtonState::Pressed, ButtonState::Released] {
                app.world_mut().write_message(MouseButtonInput {
                    window,
                    state,
                    button: MouseButton::Left,
                });
                app.update();
                app.update();
            }
        };
        point(&mut app, 1660., 99.);
        click(&mut app);
        let ed = app.world().resource::<EditorRes>();
        assert!(ed.ui_hover && ed.selected.is_some() && !ed.dropdown);
        point(&mut app, 1660., 112.);
        let world = app.world_mut();
        let mut options = world.query::<(&NationOption, &ComputedNode, &UiGlobalTransform)>();
        for (idx, node, tf) in options.iter(world) {
            assert_eq!(node.size(), Vec2::new(236., 25.));
            assert_eq!(tf.translation.y, 87.5 + 25. * idx.0 as f32);
        }
        let mut rows = world.query::<(&NationOption, &Children, &ImageNode)>();
        assert_eq!(rows.iter(world).count(), 2);
        for (idx, children, _) in rows.iter(world) {
            let label = world.get::<bitfont::BitText>(children[0]).unwrap();
            assert_eq!(
                label.color,
                if idx.0 == 1 {
                    widgets::COMBOBOX_TEXT_HOVER
                } else {
                    widgets::COMBOBOX_TEXT
                }
            );
        }
        click(&mut app);
        let ed = app.world().resource::<EditorRes>();
        assert!(ed.ui_hover && ed.selected.is_none() && ed.nation == 1);
        point(&mut app, 1660., 74.);
        assert!(!app.world().resource::<EditorRes>().ui_hover);
        for (x, on) in [(5., true), (65., false), (260., false)] {
            point(&mut app, x, 10.);
            click(&mut app);
            let world = app.world_mut();
            assert_eq!(
                world
                    .query::<&widgets::WidgetCheckbox>()
                    .single(world)
                    .unwrap()
                    .on,
                on
            );
        }
        // gui.script:979–988,1139–1140,1168–1169. Из 12 разрешений видны 9.
        // Стрелка и колесо сдвигают окно на строку, бегунок проходит 154 px.
        for start in 0..=3 {
            if start == 1 {
                point(&mut app, 555., 242.);
                click(&mut app);
            } else if start > 1 {
                point(&mut app, 400., 85.);
                app.world_mut()
                    .write_message(bevy::input::mouse::MouseWheel {
                        window,
                        unit: bevy::input::mouse::MouseScrollUnit::Line,
                        phase: bevy::input::touch::TouchPhase::Moved,
                        x: 0.,
                        y: -1.,
                    });
                app.update();
            }
            let world = app.world_mut();
            let mut visible = world
                .query::<(&Resolution, &Node)>()
                .iter(world)
                .filter(|(_, node)| node.display != Display::None)
                .map(|(item, _)| item.0)
                .collect::<Vec<_>>();
            visible.sort_unstable();
            assert_eq!(visible, (start..start + 9).collect::<Vec<_>>());
            let thumb = world
                .query_filtered::<&Node, With<widgets::ScrollThumb>>()
                .single(world)
                .unwrap();
            assert_eq!(thumb.top, Val::Px(21. + 154. * start as f32 / 3.));
            if start == 1 {
                assert_eq!(thumb.left, Val::Px(236. - 21. + (21. - 18.) / 2.));
                let mut track = world.query::<(&Node, &ImageNode, &ChildOf)>();
                let (node, image, _) = track
                    .iter(world)
                    .find(|(node, _, parent)| {
                        world.get::<widgets::ComboScroll>(parent.parent()).is_some()
                            && node.left == Val::Px(215.)
                            && node.top == Val::Px(21.)
                    })
                    .unwrap();
                assert_eq!(node.height, Val::Px(183.));
                assert_eq!(image.rect.unwrap().height(), 183.);
                let mut arrows = world.query_filtered::<&Node, With<widgets::ComboStep>>();
                assert!(arrows.iter(world).any(|node| node.top == Val::Px(204.)));
            }
        }
    }

    /// §6.3 спеки: Австрия (нация по умолчанию) — 13/7/8/4/6/18 объектов по
    /// шести непустым категориям, седьмая («прочее») пуста всегда.
    const AUS: [usize; 7] = [13, 7, 8, 4, 6, 18, 0];

    #[test]
    fn austria_palette_matches_the_script() {
        let l = palette_layout(&AUS);
        // Y категорий внутри `selunit` — таблица §6.3.
        let ys: Vec<Option<f32>> = l.category_y.clone();
        assert_eq!(
            ys,
            vec![
                Some(38.0),
                Some(206.0),
                Some(326.0),
                Some(446.0),
                Some(518.0),
                Some(590.0),
                None,
            ]
        );
        assert_eq!(l.max_height, 732.0);
        // 6 в ряду: 47*5 + 48 = 283 < 301, значит ширина остаётся 301.
        assert_eq!(l.max_width, PANEL_W);
        // Фон: (−12, 0, 325, 776) от корня, то есть на экране 1920×1027
        // x ∈ [1607, 1932] (правые 12 за экраном), y ∈ [42, 818].
        let (x, y, w, h) = l.background();
        assert_eq!((x, y, w, h), (-12.0, 0.0, 325.0, 776.0));
        assert_eq!(PARENT_Y, 42.0);
        assert_eq!(PARENT_Y + h, 818.0);
        // Панель прибита к ВЕРХУ: нижний край не зависит от высоты окна
        // (миникарта — зависит), чек-лист §14 п. 4.
    }

    /// Здание из палитры получает национальный класс ПО НАЦИИ ПАЛИТРЫ, а не
    /// по нации нашей стороны: украинский частокол, поставленный австрийцем,
    /// всё равно украинский (свои hp и меш, `data.building-key-nation`).
    #[test]
    fn palette_nation_picks_the_national_building_class() {
        let mut game = Game::new();
        // Мир знает два класса с одним sid: общий и украинский.
        game.building_sids = vec!["ukrwwa".into(), "ukrwwa".into(), "eurcen".into()];
        game.building_cids = vec![None, Some(5), None];
        game.nation = 0; // сами играем за Австрию
        assert_eq!(game.building_class_for("ukrwwa", 5), Some(1), "палитра ukr");
        assert_eq!(game.building_class_for("ukrwwa", 0), Some(0), "палитра aus");
        assert_eq!(
            game.building_class_for("ukrwwa", game.nation),
            Some(0),
            "наша нация — общий класс"
        );
        // Здание без национального варианта одинаково у всех наций.
        for cid in [0u8, 5, 23] {
            assert_eq!(game.building_class_for("eurcen", cid), Some(2));
        }
        assert_eq!(game.building_class_for("nosuch", 5), None);
    }

    /// Пустая категория не создаёт ни заголовка, ни ряда и не увеличивает
    /// `countryindex`, но её нулевые ряды в накопитель входят (§11 п. 5).
    #[test]
    fn empty_category_shifts_nothing() {
        let with_hole = palette_layout(&[13, 0, 7]);
        let without = palette_layout(&[13, 7]);
        assert_eq!(with_hole.category_y[0], without.category_y[0]);
        assert_eq!(with_hole.category_y[1], None);
        assert_eq!(with_hole.category_y[2], without.category_y[1]);
        assert_eq!(with_hole.max_height, without.max_height);
    }

    /// Минимум `maxHeight` — `cParentSizeY` (:114): пустая палитра всё равно
    /// даёт фон 100 + 12 + 32.
    #[test]
    fn empty_palette_keeps_parent_size() {
        let l = palette_layout(&[0; 7]);
        assert_eq!(l.max_height, PANEL_MIN_H);
        assert_eq!(l.background().3, 144.0);
    }
}
