//! Экран «Настройки» (`ShowSettings`) и единое хранилище настроек на диске.
//!
//! Разбор оригинала — `docs/spec/profile-settings.md` (каталог опций, порядок
//! «Принять»/«Отмена», кнопка «По умолчанию»), раскладка —
//! `docs/spec/menu-screens.md` §6.3, устройство ползунка —
//! `docs/spec/gui-widgets.md` §4.13.
//!
//! Три решения владельца (`coverage/improvements.ron`), которые тут видно:
//!
//! * **`settings-global-single-store`** — у оригинала четыре файла с разной
//!   областью видимости (громкости и игровые опции на профиль, язык/окно и
//!   хоткеи общие, §4.1). У нас ОДИН глобальный файл на машину
//!   ([`settings_path`]), профиль будет хранить только прогресс.
//! * **`settings-screen-bugfixes`** — «По умолчанию» сбрасывает ТОЛЬКО текущую
//!   вкладку (оригинал заодно безусловно стирал все хоткеи, §9 п. 4), «Отмена»
//!   откатывает всё, что экран успел применить.
//! * **`sim-options-fixed-constants`** — чекбоксов «Всегда искать врага
//!   впереди» и «Центрировать отряд по первому ряду» у нас нет вовсе: эти
//!   значения зашиты в ядро (иначе lockstep рассинхронизируется).
//!
//! Устройство теневых копий — как в оригинале: правки идут в [`Draft`]
//! (`gProfileTmp`/`gSettingsTmp`), «Принять» копирует их в [`SettingsStore`] и
//! пишет файл, «Отмена» восстанавливает из хранилища
//! (`eventsettings.inc:692-739`). Громкости при этом применяются к движку
//! СРАЗУ, ещё до «Принять» (`:363-399`) — поэтому [`apply`] берёт звук из
//! черновика, пока экран открыт, и из хранилища, когда он закрыт: этим одним
//! правилом получается и «слышно на ходу», и откат по «Отмене».
//!
//! **Долги вкладки «Управление»** (правая колонка, N-C20b). Опция в хранилище
//! есть и переживает перезапуск, а потребителя у неё пока нет:
//!
//! | Опция | Кто должен читать | Чего нет |
//! |---|---|---|
//! | `igamespeed` | темп просмотра повтора | темп новой партии задаётся отдельно в лобби хоста |
//!
//! Остальные опции вкладки работают. Четыре ползунка передают значения в
//! [`ScrollProfile`], «Подсветка воинов» — в [`BrushSettings`], «Клавиша Z
//! выбирает юнитов всех типов» — в [`crate::logic::select::same_type_classes`],
//! «Бесконечный найм по левой кнопке» — в модификаторах количества найма
//! ([`crate::unitpanel::produce_amount`], N-C51). «Автосохранение» учитывается
//! при запуске одиночной партии из лобби ([`crate::lobby::start_args`]).
//!
//! **Долги вкладки «Видео»** (N-C20c, замер `docs/port/bricks/N-C20c.md`).
//! Опции без виджета: язык интерфейса (одна зашитая локаль), качество текстур, фильтрация/анизотропия
//! (у нас всегда 1×), тип шейдеров, отражения воды — правая
//! колонка «Качество» короче оригинала на все эти пункты разом. Разрешение
//! КАРТЫ ТЕНЕЙ (`shadow_map`) хранится и переживает «Принять», но
//! применяется только со следующего запуска: наш `render/vat.wgsl` печёт шаг
//! тапа тени в шейдер-деф `SHADOW_MAP_SIZE` (`render/mod.rs`), а не читает
//! его из ресурса каждый кадр, — живая смена расползлась бы несовпадением
//! текстуры и шага выборки (оригинал меняет её вживую, `SetShadowMapSize`,
//! `eventsettings.inc:490`). Остальные поля вкладки (разрешение окна,
//! режим дисплея, vsync, фиксация мыши, «Тени», SSAO, FXAA) применяются К
//! ДВИЖКУ СРАЗУ, как и в оригинале ([`apply_video`]).
//!
//! **Протокол §11 «Смена разрешения»** (круг 2 N-C20c). Явный выбор пункта
//! списка «Разрешение», отличного от прежнего, в `DisplayMode::Fullscreen`
//! заводит [`SettingsScreen::resolution_confirm`]: новое значение уже
//! применяется вживую в тот же кадр ([`apply_video`], это не изменилось), а
//! поверх экрана встаёт модалка «Принять»/«Отменить изменения»
//! ([`crate::modal::Dialog::Resolution`]) с 10-секундным автооткатом
//! ([`resolution_timeout`]) — молчание оригинал тоже читает как «Отменить»
//! (`eventsettings.inc:455-479`, `docreate.inc:353-381`,
//! `eventmodalmessage.inc:60-77`, `doprogress.inc:589-593`). Пока модалка
//! висит, [`buttons`] и [`keys`] режут весь остальной экран — «Принять»/
//! «Отмена»/вкладки/Escape/Enter реагируют только на неё саму (Enter = тег
//! 401 «Принять», Escape = тег 402 «Отменить», как в оригинальном роутинге
//! `EventModalMessage`).

//!
//! Пока экран открыт, игровые горячие клавиши глухие
//! (`gbool_gui_ignoreonshortcut := True`, `eventsettings.inc:14`,
//! `onshortcut.inc:4-5`): у нас это условие [`is_closed`] на системах, которые
//! читают клавиатуру напрямую, плюс `UiHover::modal` для всех остальных —
//! мыши, курсоров и краевой прокрутки.
//!
//! **Вкладка «Горячие клавиши» (N-C20d, §8).** Переназначения живут в
//! [`hotkeys::Overrides`] — поле [`SettingsStore::hotkeys`], наш аналог
//! пользовательского `hotkeys.cfg` (improvements
//! `settings-global-single-store`: у оригинала это отдельный файл в профиле
//! игрока, у нас — часть общего хранилища). Правка идёт в
//! `screen.draft.hotkeys` тем же путём, что и остальные вкладки; «Принять»
//! копирует её в хранилище, «Отмена» — выбрасывает. Живая раскладка
//! ([`crate::input::shortcuts`]) слышит переназначение СРАЗУ после
//! «Принять» через [`hotkeys::Shortcuts::tick_with_overrides`] — это и есть
//! «наш аналог файла хоткеев» из постановки кирпича, не только экран.
//!
//! Долги, признанные явно, а не молчанием:
//!
//! | Место | У нас | В оригинале |
//! |---|---|---|
//! | Прокрутка обеих подстраниц | колесо с привязкой к сетке, стрелки по строкам | бегунок можно ещё и тащить мышью (`scroller.btn`, `_gui_AddScroller`) |
//! | Правый столбец альтернативных клавиш | кнопки уже оригинальных, между последней кнопкой и скроллером остаётся зазор | кнопка `btn.small` шире, столбец дотягивается до дорожки скроллера |
//! | Ожидание клавиши | кнопка держит прежнюю подпись без изменений, буквально как у оригинала (`hotkeysettings.inc:262,289` — перерисовка только ПОСЛЕ разбора) | то же самое |
//!
//! Списки запрещённых клавиш/комбинаций (`hotkeysettings.inc:25-118`, 60+41
//! запись) транскрибированы в `logic::hotkeys` ЦЕЛИКОМ, хотя из наших 24
//! клавиш раскладки реально достижимы только немногие — сознательно не
//! урезано до «того, что могло бы сработать», чтобы якорь оставался
//! дословным, а не выведенным по аналогии.

use crate::bitfont::BitFonts;
use crate::brushes::BrushSettings;
use crate::camera::ScrollProfile;
use crate::hudatlas::HudAtlasRes;
use crate::resbar::HudUi;
use crate::sound::SoundSettings;
use crate::widgets;
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use bevy::window::{
    CursorGrabMode, CursorOptions, Monitor, OnMonitor, PrimaryMonitor, PrimaryWindow, VideoMode,
};
use client::logic::hotkeys;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

mod window;

// ======================================================================
// Хранилище (improvements: settings-global-single-store)
// ======================================================================

/// Все настройки игрока одним набором. Оригинал раскладывал их по четырём
/// файлам (`profile.dat`, `profile.cfg`, `resource.lib`, `hotkeys.cfg`) с
/// разной областью видимости — решение владельца от 14.08 схлопывает это в
/// один глобальный файл на машину.
///
/// Поля помечены `#[serde(default)]`: файл, записанный старой версией клиента,
/// читается без ошибок — недостающее берётся из умолчаний оригинала.
#[derive(Resource, Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsStore {
    /// Вкладка «Звук»: шесть значений `snd*` (`profile.script:11-16`).
    pub sound: SoundSettings,
    /// Вкладка «Управление», левая колонка: четыре скорости прокрутки
    /// (`profile.script:17-20`).
    pub scroll: ScrollProfile,
    /// `bbrushunderunit` — «Подсветка воинов» (правая колонка вкладки
    /// «Управление»). Тип — ресурс потребителя ([`crate::brushes`]), как у
    /// звука и прокрутки: одно поле хранилища = один ресурс на движке.
    pub brush: BrushSettings,
    /// Остальная правая колонка вкладки «Управление» — «Игровые настройки».
    pub game: GameOptions,
    /// Вкладка «Видео» (N-C20c) — см. долг-таблицу в шапке модуля.
    pub video: VideoOptions,
    /// Вкладка «Горячие клавиши» (N-C20d) — переназначения поверх умолчания
    /// поставки [`hotkeys::HOTKEYS_CFG`] (improvements
    /// `settings-global-single-store`: у оригинала это отдельный файл
    /// `hotkeys.cfg` в профиле игрока, у нас — поле общего хранилища).
    pub hotkeys: hotkeys::Overrides,
    /// Последние корректные адреса ручного подключения, общие для всех форм.
    pub last_lan: Option<String>,
    pub last_external: Option<String>,
    pub last_protected: Option<String>,
    pub last_host_public: Option<String>,
}

/// Правая колонка вкладки «Управление» — «Игровые настройки»
/// (`showsettings.inc:1056-1149`, `config.res:1056-1077 (ползунки/скорость), :880-942 (infinite/selectallonz), :1081-1086 (autosave)`) без двух опций:
/// `bsearchenemyinfront` и `bcenterfirstrow` у нас ЗАШИТЫ В ЯДРО (решение
/// владельца `sim-options-fixed-constants`, `coverage/improvements.ron`) —
/// в оригинале это личные настройки клиента, меняющие поведение юнитов, то
/// есть источник рассинхрона lockstep. Чекбоксов для них нет НАРОЧНО, см.
/// [`Check::CONTROL`].
///
/// `bbrushunderunit` живёт отдельным полем ([`SettingsStore::brush`]), потому
/// что у него уже есть свой ресурс-потребитель.
#[derive(Resource, Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct GameOptions {
    /// `igamespeed` — режим скорости игры 0..2 (`_misc_ClampInt(0, 3)`
    /// оригинала промахивается на единицу, спека §4.3; у нас честные 0..2).
    /// ПОТРЕБИТЕЛЯ НЕТ: темпом партии правит хост, у клиента тик фиксирован
    /// ([`crate::logic::pacing`]) — долг стыка, см. заголовок модуля.
    pub speed: u8,
    /// `bautosave` — при старте одиночной партии из лобби хост получает
    /// папку `saves` рядом с файлом настроек. Изменения действуют со старта
    /// следующей партии.
    pub autosave: bool,
    /// `binfiniteonleftclick` — `Ctrl xor флаг` при заказе юнита даёт
    /// бесконечное производство (`eventunitcontrol.inc:527-528`).
    /// Потребитель — таблица модификаторов клетки найма
    /// ([`crate::unitpanel::produce_amount`]): флаг инвертирует роль Ctrl.
    pub infinite_on_left_click: bool,
    /// `bselectallunitsonz` — при разнотипном выделении `Z` берёт ВСЕ типы
    /// выделения, а не тип первого юнита (`onshortcut.inc:562-596`).
    /// Потребитель есть: [`crate::logic::select::same_type_classes`].
    pub select_all_units_on_z: bool,
}

/// Умолчание `igamespeed` — «Быстрая» (`profile.script:21`, `config.res:793`).
pub const DEFAULT_GAME_SPEED: u8 = 1;
/// Сколько режимов скорости (`gc_settings_gamespeed_count`,
/// `dmscript.global:1025`).
pub const GAME_SPEED_COUNT: u8 = 3;
/// Факторы времени режимов (`gc_settings_gamespeed_*`,
/// `dmscript.global:1027-1029`): «Обычная» 7, «Быстрая» 10, «Очень быстрая» 14.
pub use server::GAME_SPEED_FACTORS;

impl Default for GameOptions {
    /// `_profile_SetDefault` (`profile.script:21, 27, 31-32`), они же
    /// «заводские» значения `config.res:793-799`.
    fn default() -> Self {
        GameOptions {
            speed: DEFAULT_GAME_SPEED,
            autosave: true,
            infinite_on_left_click: false,
            select_all_units_on_z: false,
        }
    }
}

impl GameOptions {
    /// Кнопка «По умолчанию» на вкладке «Управление»
    /// (`_profile_SetGameOptionsDefault`, `profile.script:256-261`).
    ///
    /// `bautosave` тут НЕ сбрасывается — расхождение самого оригинала (спека
    /// §9: `_profile_SetDefault` ставит его `True`, кнопка не трогает вовсе,
    /// а мёртвая кнопка старого конфигуратора ставила `-1`).
    pub fn reset(&mut self) {
        let keep_autosave = self.autosave;
        *self = GameOptions {
            autosave: keep_autosave,
            ..GameOptions::default()
        };
    }
}

/// Вкладка «Видео», каталог опций §5.1–5.2 — то, чем реально может управлять
/// наш рендер (перф-план §10.11, замер в блоке кирпича N-C20c): разрешение,
/// режим окна, вертикальная синхронизация, фиксация мыши, разрешение и
/// включённость карты теней. Долг-таблица опций без аналога — в шапке модуля.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoOptions {
    /// Эксклюзивный видеорежим, None — текущий режим монитора.
    pub resolution: Option<(u32, u32)>,
    /// Последний принятый физический размер клиентской области обычного окна.
    #[serde(default)]
    pub window_resolution: Option<(u32, u32)>,
    /// Старые оконные профили позволяли выбрать размер без подтверждения.
    /// Только подтверждённый размер переносим обратно в полный экран.
    pub fullscreen_confirmed: bool,
    /// `DisplayMode` (§5.1 №3, `config.res:319-357`).
    pub display_mode: DisplayMode,
    /// `VSyncMode` (§5.1 №4): `vsmSync` = `true`.
    pub vsync: bool,
    /// `bclipmouse` (§5.1 №5) — фиксация курсора в границах окна
    /// (`CursorOptions::grab_mode`, `CursorGrabMode::Confined`).
    pub clip_mouse: bool,
    pub free_zoom: bool,
    /// `ShadowMap` (§5.2 №5) — хранится, применяется только со следующего
    /// запуска, см. долг-таблицу в шапке модуля.
    pub shadow_map: ShadowMap,
    /// `ShadowMapEnabled` (§5.2 №6) — живой тумблер: булев флаг на
    /// компоненте `DirectionalLight` не завязан на шейдер-деф, в отличие от
    /// разрешения карты.
    pub shadow_enabled: bool,
    /// DOF и контраст задаются при запуске, SSAO и FXAA переключаются вживую.
    pub post: PostOptions,
}

/// Селектор основного прохода. Без DOF движок игнорирует SSAO и FXAA
/// (shaders-plan §6 п. 7, cossacks.exe:0x005d0160).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Resource)]
#[serde(default)]
pub struct PostOptions {
    pub dof: bool,
    pub ssao: bool,
    pub fxaa: bool,
    pub contrast: bool,
}

impl Default for PostOptions {
    fn default() -> Self {
        Self {
            dof: true,
            ssao: true,
            fxaa: true,
            contrast: true,
        }
    }
}

impl Default for VideoOptions {
    /// Умолчания движка (`engine.static`, `config.res:363-386`) плюс
    /// `bclipmouse` из `profile.script:29`: `ShadowMap=2048`,
    /// `ShadowMapEnabled=True`, `VSyncMode=vsmNoSync`. Разрешение — «как дал
    /// движок» ([`DEFAULT_RESOLUTION`]), режим дисплея — `dmWindowFullScreen`
    /// (спека §5.1 №3, безрамочная развёртка).
    fn default() -> Self {
        VideoOptions {
            resolution: None,
            window_resolution: None,
            fullscreen_confirmed: false,
            display_mode: DisplayMode::WindowedFullscreen,
            vsync: false,
            clip_mouse: true,
            free_zoom: false,
            shadow_map: ShadowMap::S2048,
            shadow_enabled: true,
            post: PostOptions::default(),
        }
    }
}

/// `DisplayMode` (`config.res:319-357`) — прямая проекция на
/// `bevy::window::WindowMode`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum DisplayMode {
    /// `dmWindow`.
    Window,
    /// `dmWindowFullScreen` — умолчание оригинала (§5.1 №3) и безрамочная
    /// развёртка Bevy.
    WindowedFullscreen,
    /// `dmFullScreen` — эксклюзивный режим; только в нём оригинал разрешает
    /// менять разрешение (§11 п.3).
    Fullscreen,
}

impl DisplayMode {
    /// Порядок пунктов комбобокса (`config.res:326-357`): полный экран,
    /// окно, окно-полный экран.
    pub const ORDER: [DisplayMode; 3] = [
        DisplayMode::Fullscreen,
        DisplayMode::Window,
        DisplayMode::WindowedFullscreen,
    ];

    /// Только для создания окна. В bevy_winit 0.19 (winit_windows.rs:74–90)
    /// у него ещё нет текущего монитора, а для Fullscreen монитор обязателен.
    /// Сохранённый размер применит apply_video по списку режимов живого окна.
    pub fn window_mode(self) -> bevy::window::WindowMode {
        use bevy::window::{MonitorSelection, VideoModeSelection, WindowMode};
        match self {
            Self::Fullscreen => {
                WindowMode::Fullscreen(MonitorSelection::Primary, VideoModeSelection::Current)
            }
            _ => self.window_mode_for(None),
        }
    }

    /// Для уже созданного окна — текущий монитор и КОНКРЕТНЫЙ видеорежим
    /// монитора под выбранное игроком разрешение (кирпич N-C134).
    ///
    /// `DisplayMode` задаёт режим окна (`config.res:319-357`). Для смены
    /// разрешения оригинал передаёт тег выбранной строки в `SetFullScreenMode(i)`
    /// (`eventsettings.inc:462-473`). `VideoModeSelection::Current` при
    /// принудительном `set_physical_resolution` давал рассинхрон логического
    /// разрешения и физического режима — леттербокс и съехавшую раскладку.
    /// `None` (игрок ничего не выбирал, либо у монитора нет такого режима) —
    /// текущий режим, как прежде.
    pub fn window_mode_for(
        self,
        mode: Option<bevy::window::VideoMode>,
    ) -> bevy::window::WindowMode {
        use bevy::window::{MonitorSelection, VideoModeSelection, WindowMode};
        match self {
            DisplayMode::Window => WindowMode::Windowed,
            DisplayMode::WindowedFullscreen => {
                WindowMode::BorderlessFullscreen(MonitorSelection::Current)
            }
            DisplayMode::Fullscreen => WindowMode::Fullscreen(
                MonitorSelection::Current,
                match mode {
                    Some(vm) => VideoModeSelection::Specific(vm),
                    None => VideoModeSelection::Current,
                },
            ),
        }
    }
}

/// Оригинал показывает `MaxFrequency` от 60 Гц и хранит `Index` в теге строки
/// (`showsettings.inc:247-281`). В Bevy подбираем для `(w, h)` режим с
/// максимальной частотой, при равенстве предпочитаем бо́льшую глубину цвета.
/// Нет такого размера — `None`.
pub fn pick_video_mode(
    modes: &[bevy::window::VideoMode],
    want: (u32, u32),
) -> Option<bevy::window::VideoMode> {
    modes
        .iter()
        .filter(|vm| (vm.physical_size.x, vm.physical_size.y) == want)
        .max_by_key(|vm| (vm.refresh_rate_millihertz, vm.bit_depth))
        .copied()
}

/// Список и откат относятся к тому же монитору, что и MonitorSelection::Current.
/// При создании окна OnMonitor может ещё отсутствовать.
#[derive(bevy::ecs::system::SystemParam)]
pub struct DisplayMonitor<'w, 's> {
    window: Query<'w, 's, &'static OnMonitor, With<PrimaryWindow>>,
    monitors: Query<'w, 's, (Entity, &'static Monitor, Has<PrimaryMonitor>)>,
}

impl DisplayMonitor<'_, '_> {
    fn current(&self) -> Option<(Entity, &Monitor)> {
        let (id, monitor, _) = match self.window.single() {
            Ok(on) => self.monitors.get(on.0).ok()?,
            Err(_) => self.monitors.iter().find(|(_, _, primary)| *primary)?,
        };
        Some((id, monitor))
    }
}

/// Как get_current_videomode в bevy_winit: при известной частоте сохраняем
/// именно её. Максимальная частота из списка могла не быть активной.
fn current_video_mode(monitor: &Monitor) -> Option<VideoMode> {
    monitor
        .video_modes
        .iter()
        .filter(|vm| vm.physical_size == monitor.physical_size())
        .max_by_key(|vm| {
            (
                Some(vm.refresh_rate_millihertz) == monitor.refresh_rate_millihertz,
                vm.refresh_rate_millihertz,
                vm.bit_depth,
            )
        })
        .copied()
}

/// `ShadowMap` (§5.2 №5, `config.res:555-574`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum ShadowMap {
    S1024,
    S2048,
    S4096,
}

impl ShadowMap {
    pub const ORDER: [ShadowMap; 3] = [ShadowMap::S1024, ShadowMap::S2048, ShadowMap::S4096];

    pub fn texels(self) -> u32 {
        match self {
            ShadowMap::S1024 => 1024,
            ShadowMap::S2048 => 2048,
            ShadowMap::S4096 => 4096,
        }
    }
}

/// Качество графики определяется тенями и доступными эффектами сцены.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Preset {
    Low,
    Medium,
    High,
    Custom,
}

impl Preset {
    pub const ORDER: [Preset; 4] = [Preset::Low, Preset::Medium, Preset::High, Preset::Custom];

    /// `_gui_FindCurrentVideoPreset` (`gui.script:2533-2602`).
    pub fn current(video: &VideoOptions) -> Preset {
        let preset = match (video.shadow_map, video.shadow_enabled) {
            (ShadowMap::S2048, true) => Preset::High,
            (ShadowMap::S1024, true) => Preset::Medium,
            (ShadowMap::S1024, false) => Preset::Low,
            _ => Preset::Custom,
        };
        let effects = preset == Preset::High;
        if video.post.dof && (video.post.ssao != effects || video.post.fxaa != effects) {
            return Preset::Custom;
        }
        preset
    }

    /// `SetupVideoPreset` (`config.res:689-755`).
    /// `Custom` в списке только «набегает» сам — нажатие на него не меняет
    /// ничего.
    pub fn apply(self, video: &mut VideoOptions) {
        match self {
            Preset::Low => {
                video.shadow_map = ShadowMap::S1024;
                video.shadow_enabled = false;
            }
            Preset::Medium => {
                video.shadow_map = ShadowMap::S1024;
                video.shadow_enabled = true;
            }
            Preset::High => {
                video.shadow_map = ShadowMap::S2048;
                video.shadow_enabled = true;
            }
            Preset::Custom => return,
        }
        if video.post.dof {
            video.post.ssao = self == Preset::High;
            video.post.fxaa = self == Preset::High;
        }
    }
}

/// Список видеорежимов монитора → строки комбобокса «Разрешение»
/// (`FillListBoxWithResolutions`, `showsettings.inc:247-288`): только частоты
/// от 60 Гц, без повторов по разрешению, сначала не-широкие (соотношение
/// сторон < 1.6), потом широкие. Точный порядок оригинала — движковый (спека
/// §17 п.4), это приближение по данным, которые нам даёт
/// `bevy::window::Monitor`.
pub fn resolution_list(modes: impl Iterator<Item = (u32, u32, u32)>) -> Vec<(u32, u32)> {
    let mut list: Vec<(u32, u32)> = Vec::new();
    for (w, h, hz_milli) in modes {
        if hz_milli < 60_000 || w == 0 || h == 0 {
            continue;
        }
        if !list.contains(&(w, h)) {
            list.push((w, h));
        }
    }
    list.sort_by(|a, b| {
        let wide = |r: &(u32, u32)| (r.0 as f32 / r.1 as f32) >= 1.6;
        wide(a).cmp(&wide(b)).then((a.0 * a.1).cmp(&(b.0 * b.1)))
    });
    list
}

/// Разрешение окна при пустом хранилище (`WindowResolution::default()` у
/// Bevy) — то самое «как дал движок» (§5.1 №2, [`VideoOptions::resolution`]).
pub const DEFAULT_RESOLUTION: (u32, u32) = (1280, 720);

/// Путь файла настроек: рядом с конфигом клиента
/// (`%APPDATA%\cossacks-remake\settings.ron`; без `APPDATA` — рабочая папка).
/// Отдельный файл от `config.ron` НАРОЧНО: тот пишется экраном первого запуска
/// и хранит путь к копии игры, а не выбор игрока.
pub fn settings_path() -> PathBuf {
    match std::env::var_os("APPDATA") {
        Some(base) => Path::new(&base)
            .join("cossacks-remake")
            .join("settings.ron"),
        None => PathBuf::from("cossacks-remake-settings.ron"),
    }
}

/// Прочитать настройки с диска. Нет файла или он битый — умолчания оригинала
/// (как `_profile_SetDefault` перед чтением профиля, `profile.script:729-731`).
pub fn load() -> SettingsStore {
    from_ron(&std::fs::read_to_string(settings_path()).unwrap_or_default())
}

/// Разбор содержимого файла (вынесен из [`load`] ради теста round-trip).
pub fn from_ron(text: &str) -> SettingsStore {
    let mut store: SettingsStore = ron::from_str(text).unwrap_or_default();
    let video = &mut store.video;
    if !video.fullscreen_confirmed && video.display_mode != DisplayMode::Fullscreen {
        let legacy = video.resolution.take();
        if video.display_mode == DisplayMode::Window {
            video.window_resolution = video.window_resolution.or(legacy);
        }
    }
    video.window_resolution = video.window_resolution.filter(|&(w, h)| w > 0 && h > 0);
    crate::menu::address::validate_saved(&mut store);
    store
}

/// Сериализация хранилища в текст файла.
pub fn to_ron(store: &SettingsStore) -> Result<String, ron::Error> {
    ron::ser::to_string_pretty(store, ron::ser::PrettyConfig::default())
}

/// Записать настройки на диск («Принять», `_profile_SaveUserProfile`).
pub fn save(store: &SettingsStore) -> anyhow::Result<()> {
    save_at(&settings_path(), store)
}

fn save_at(path: &Path, store: &SettingsStore) -> anyhow::Result<()> {
    server::saves::write_atomic(path, to_ron(store)?.as_bytes())
}

// ======================================================================
// Состояние экрана
// ======================================================================

/// Вкладка (`gInterface.settings`, `dmscript.global:259-265`). Код вкладки —
/// число оригинала: `video = 1`, `sound = 2`, `control = 3`, `hotkeys = 5`
/// (`keybinding = 4` пуст и кнопка его закомментирована, `showsettings.inc:712`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum Tab {
    /// Экран открывается на «Видео» (`gInterface.settings := gc_settings_video`,
    /// `_gui_ShowSettingsDialog`, `gui.script:2641`).
    #[default]
    Video,
    Sound,
    Control,
    Hotkeys,
}

impl Tab {
    /// Число оригинала: по нему сверяются вкладки в спеке и в тестах, а
    /// вкладки N-C20b/c/d будут ссылаться на него из своих обработчиков.
    #[allow(dead_code)]
    pub fn code(self) -> u8 {
        match self {
            Tab::Video => 1,
            Tab::Sound => 2,
            Tab::Control => 3,
            Tab::Hotkeys => 5,
        }
    }
    /// Порядок кнопок в колонке вкладок (`showsettings.inc:706-711`).
    pub const ORDER: [Tab; 4] = [Tab::Video, Tab::Sound, Tab::Control, Tab::Hotkeys];
}

/// Теневые копии (`gProfileTmp`, `gSettingsTmp`, `classes.script:7670-7675`).
pub type Draft = SettingsStore;

/// Протокол §11 «Смена разрешения»: пока `Some`, поверх экрана висит модалка
/// «Принять»/«Отменить изменения» (`_gui_ShowModalMessage`, `docreate.inc:
/// 376-378`), а сам экран заблокирован ([`buttons`], [`keys`]) — молчание
/// 10 секунд считается ответом «Отменить» ([`resolution_timeout`],
/// `doprogress.inc:589-593`). Заводится ТОЛЬКО когда меняют разрешение в
/// `DisplayMode::Fullscreen` на явный пункт списка, отличный от прежнего
/// (`eventsettings.inc:463-476`) — «Как дал движок» (`None`) риска
/// нечитаемого экрана не несёт, поэтому под протокол не подпадает
/// (`i > 0` в оригинале).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ResolutionConfirm {
    /// Разрешение ДО смены — то, куда откатываемся по «Отменить» или
    /// таймеру (`gint_gui_changeresolutionmode`).
    pub previous: Option<(u32, u32)>,
    /// Время показа модалки в секундах приложения ([`Time::elapsed_secs`]) —
    /// разница с текущим временем сравнивается с порогом в 10 с
    /// (`GetCurrentTime`/`gint_gui_revertresolutiontimer`).
    pub shown_at: f32,
}

/// Открытый экран настроек: где открыт, на какой вкладке и с какими правками.
#[derive(Resource, Default)]
pub struct SettingsScreen {
    pub open: bool,
    /// Экран открыт ИЗ МАТЧА (вход `eventmenu.inc:68-77`), а не из главного
    /// меню: у чёрной маски другая прозрачность (`showsettings.inc:700`), а
    /// кнопки «Профиль» в матче нет вовсе (§3).
    pub in_match: bool,
    pub tab: Tab,
    /// Правки идут сюда, а не в хранилище (`gProfileTmp`).
    pub draft: Draft,
    /// Ползунок, захваченный мышью (`gint_gui_sliderhnd`).
    pub drag: Option<Slider>,
    /// Раскрыт ли список комбобокса «Скорость игры» (`igamespeed`). Состояние
    /// раскрытия держит экран — так же, как в лобби ([`crate::lobby`]).
    pub speed_open: bool,
    /// Раскрыт ли список «Качество графики» (вкладка «Видео», N-C20c).
    pub preset_open: bool,
    /// Раскрыт ли список «Разрешение».
    pub resolution_open: bool,
    /// Раскрыт ли список «Режим дисплея».
    pub display_open: bool,
    /// Раскрыт ли список «Разрешение карты теней».
    pub shadow_map_open: bool,
    /// Протокол §11: `Some` пока не отвечено «Принять»/«Отменить» на смену
    /// разрешения (см. [`ResolutionConfirm`]).
    pub resolution_confirm: Option<ResolutionConfirm>,
    window: window::Control,
    /// Подстраница вкладки «Горячие клавиши» (`gint_settings_hotkeyspage`,
    /// N-C20d) — глобальная, не вкладочная: оригинал не сбрасывает её при
    /// уходе с вкладки, только при клике по одной из двух кнопок подстраниц
    /// (`eventsettings.inc:815-820`).
    pub hotkey_page: HotkeyPage,
    /// Положение бегунка открытой страницы, от 0 до 1.
    pub hotkey_scroll: f32,
    /// Кнопка, ждущая следующего нажатия клавиши (`gint_gui_hotkeytoedit`,
    /// §8.3 п.1) — `None`, если сейчас никто не переназначается.
    pub hotkey_editing: Option<HotkeyEdit>,
    /// Модалка «Эта клавиша уже используется» (`hotkey.alreadyset`,
    /// `hotkeysettings.inc:279-283`) — `_gui_ShowModalMessage` с ОДНОЙ
    /// кнопкой «Закрыть», в отличие от двухкнопочной модалки §11.
    pub hotkey_conflict: bool,
    /// Версия дерева: пересборка экрана только когда что-то видимо изменилось.
    rev: u64,
    // При переключении режима фактический размер может прийти из winit
    // позже выбора пункта. Центр окна и модалки зависит от обоих размеров.
    built: Option<(u64, Vec2, f32, UVec2, Option<Entity>)>,
}

/// Подстраница вкладки «Горячие клавиши» (§8, тег 115/116).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum HotkeyPage {
    /// Тег 115, `gint_settings_hotkeyspage = 0` — умолчание при первом входе
    /// в экран (глобальная переменная не инициализирована, `showsettings.inc:
    /// 1181`).
    #[default]
    Fixed,
    /// Тег 116, `gint_settings_hotkeyspage = 1`.
    Changeable,
}

/// Цель ожидаемого нажатия клавиши (§8.3 п.1): какую запись переназначают и
/// какое из двух полей — основную клавишу или альтернативную.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct HotkeyEdit {
    /// [`hotkeys::Entry::action`] редактируемой строки.
    pub action: &'static str,
    pub alt: bool,
}

impl SettingsScreen {
    fn dialog(&self) -> Option<crate::modal::Dialog> {
        if self.resolution_confirm.is_some() {
            Some(crate::modal::Dialog::Resolution)
        } else if self.hotkey_conflict {
            Some(crate::modal::Dialog::HotkeyConflict)
        } else {
            None
        }
    }

    /// Вход в экран (`_gui_ShowSettingsDialog`, `gui.script:2637-2656`):
    /// вкладка «Видео», теневые копии = текущие настройки.
    pub fn enter(&mut self, store: &SettingsStore, in_match: bool) {
        self.open = true;
        self.in_match = in_match;
        self.tab = Tab::Video;
        self.draft = store.clone();
        self.window.enter();
        self.drag = None;
        self.close_combo_lists();
        self.resolution_confirm = None;
        self.rev += 1;
    }

    /// «Принять» (тег 90, `eventsettings.inc:692-733`): черновик становится
    /// настройками. Записью на диск занимается вызывающий
    /// ([`accept_and_save`]) — чистой функции без ввода-вывода нужны тесты.
    pub fn accept(&mut self, store: &mut SettingsStore) {
        self.window.accept();
        *store = self.draft.clone();
        self.close();
    }

    /// «Отмена» (тег 91, `:735-739`): черновик выбрасывается. Наш откат полный
    /// — в том числе того, что уже применено к движку (improvements
    /// `settings-screen-bugfixes`: у оригинала разрешение оставалось).
    pub fn cancel(&mut self, store: &SettingsStore) {
        self.window.cancel();
        self.draft = store.clone();
        self.close();
    }

    fn close(&mut self) {
        self.open = false;
        self.drag = None;
        self.close_combo_lists();
        self.resolution_confirm = None;
        // Общий хвост «Принять»/«Отмена» чистит `gTmpHotkeyArray` и
        // `gint_gui_hotkeytoedit := -1` в обеих ветках (§10 п.4,
        // `eventsettings.inc:741-744`).
        self.hotkey_editing = None;
        self.hotkey_conflict = false;
        self.rev += 1;
    }

    /// Смена вкладки (`eventsettings.inc:805-834`): вместе с ней сбрасывается
    /// и ожидание клавиши (`gint_gui_hotkeytoedit := -1`, `:813`) — на любую
    /// вкладку, не только уходя с «Горячих клавиш».
    pub fn set_tab(&mut self, tab: Tab) {
        if self.tab != tab {
            self.drag = None;
            self.tab = tab;
            self.close_combo_lists();
            self.hotkey_editing = None;
            self.rev += 1;
        }
    }

    /// Клик по кнопке подстраницы (тег 115/116, `eventsettings.inc:815-820`).
    /// Не сбрасывает [`Self::hotkey_editing`] — оригинал этого тоже не делает.
    pub fn set_hotkey_page(&mut self, page: HotkeyPage) {
        // eventsettings.inc:815–833, включая клик по текущей странице.
        if self.hotkey_page != page || self.hotkey_scroll != 0.0 {
            self.hotkey_scroll = 0.0;
            self.hotkey_page = page;
            self.rev += 1;
        }
    }

    /// Клик по кнопке клавиши строки (§8.3 п.1): ждём следующего нажатия.
    pub fn start_hotkey_edit(&mut self, action: &'static str, alt: bool) {
        self.hotkey_editing = Some(HotkeyEdit { action, alt });
        self.rev += 1;
    }

    /// Нажатие клавиши, пока [`Self::hotkey_editing`] — `Some` (§8.3 п.3):
    /// принятое значение уходит в черновик; конфликт поднимает модалку
    /// [`Self::hotkey_conflict`]; заведомо недопустимая клавиша
    /// ([`hotkeys::Assign::Ignored`]) молча не делает ничего — ожидание
    /// остаётся открытым, как у оригинала (`hotkeysettings.inc:258-259`).
    pub fn try_assign_hotkey(&mut self, name: String) {
        let Some(edit) = self.hotkey_editing else {
            return;
        };
        match hotkeys::try_assign(edit.action, &name, &self.draft.hotkeys) {
            hotkeys::Assign::Ok => {
                hotkeys::apply_assign(&mut self.draft.hotkeys, edit.action, edit.alt, name);
                self.hotkey_editing = None;
                self.rev += 1;
            }
            hotkeys::Assign::Conflict => {
                self.hotkey_editing = None;
                self.hotkey_conflict = true;
                self.rev += 1;
            }
            hotkeys::Assign::Ignored => {}
        }
    }

    /// Закрыть модалку конфликта (кнопка «Закрыть» либо `Enter`).
    pub fn close_hotkey_conflict(&mut self) {
        self.hotkey_conflict = false;
        self.rev += 1;
    }

    /// Правый клик по кнопке клавиши (`eventsettings.inc:904-922`): снимает
    /// привязку НЕМЕДЛЕННО, без ожидания клавиши и без модалки конфликта.
    pub fn clear_hotkey(&mut self, action: &'static str, alt: bool) {
        hotkeys::clear_binding(&mut self.draft.hotkeys, action, alt);
        if self.hotkey_editing == Some(HotkeyEdit { action, alt }) {
            self.hotkey_editing = None;
        }
        self.rev += 1;
    }

    /// «По умолчанию» (тег 92): [`defaults_for_tab`] по ТЕКУЩЕЙ вкладке.
    pub fn set_defaults(&mut self) {
        self.drag = None;
        defaults_for_tab(&mut self.draft, self.tab);
        self.close_combo_lists();
        self.rev += 1;
    }

    /// Закрыть все раскрытые списки экрана разом: на экране одновременно
    /// раскрыт максимум один список (как у обычных выпадающих списков) —
    /// каждый `toggle_*_list` зовёт это перед тем, как открыть свой.
    fn close_combo_lists(&mut self) {
        self.speed_open = false;
        self.preset_open = false;
        self.resolution_open = false;
        self.display_open = false;
        self.shadow_map_open = false;
    }

    /// Клик по полю комбобокса «Скорость игры»: раскрыть/закрыть список.
    pub fn toggle_speed_list(&mut self) {
        let open = !self.speed_open;
        self.close_combo_lists();
        self.speed_open = open;
        self.rev += 1;
    }

    /// Выбор строки списка скорости (`eventsettings.inc:538-550`): кламп
    /// `_misc_ClampInt(0, gc_settings_gamespeed_count−1)` и закрытие списка.
    pub fn pick_speed(&mut self, speed: u8) {
        self.draft.game.speed = speed.min(GAME_SPEED_COUNT - 1);
        self.speed_open = false;
        self.rev += 1;
    }

    /// Клик по полю «Качество графики».
    pub fn toggle_preset_list(&mut self) {
        let open = !self.preset_open;
        self.close_combo_lists();
        self.preset_open = open;
        self.rev += 1;
    }

    /// Выбор пункта списка пресетов (`SetupVideoPreset`, `config.res:689-753`,
    /// урезано до [`ShadowMap`]/`shadow_enabled` — см. [`Preset::apply`]).
    pub fn pick_preset(&mut self, preset: Preset) {
        preset.apply(&mut self.draft.video);
        self.preset_open = false;
        self.rev += 1;
    }

    /// Клик по полю «Разрешение».
    pub fn toggle_resolution_list(&mut self) {
        if self.draft.video.display_mode == DisplayMode::WindowedFullscreen {
            return;
        }
        let open = !self.resolution_open;
        self.close_combo_lists();
        self.resolution_open = open;
        self.rev += 1;
    }

    /// Выбор пункта списка разрешений — значение уже готовое (посчитано на
    /// сборке дерева из `bevy::window::Monitor`, [`resolution_list`]). Явный
    /// пункт (`Some`), отличный от прежнего, в `DisplayMode::Fullscreen`
    /// заводит протокол §11 ([`ResolutionConfirm`]) — новое значение уже
    /// применяется вживую в тот же кадр ([`apply_video`]), модалка только
    /// СПРАШИВАЕТ подтверждение (`eventsettings.inc:463-476`).
    pub fn pick_resolution(&mut self, value: Option<(u32, u32)>, now: f32) {
        if self.draft.video.display_mode == DisplayMode::WindowedFullscreen {
            return;
        }
        self.resolution_open = false;
        self.rev += 1;
        if self.draft.video.display_mode == DisplayMode::Window {
            if let Some(size) = value.filter(|&(w, h)| w > 0 && h > 0) {
                self.window.choose(size);
            }
            return;
        }
        if value.is_some_and(|(w, h)| w == 0 || h == 0) {
            return;
        }
        let previous = self.draft.video.resolution;
        if let Some(new) = value {
            if Some(new) != previous {
                self.resolution_confirm = Some(ResolutionConfirm {
                    previous,
                    shown_at: now,
                });
            }
        }
        self.draft.video.resolution = value;
    }

    /// Тег 401 «Принять» (`eventmodalmessage.inc:60-65`): новое разрешение
    /// остаётся, модалка гаснет.
    pub fn approve_resolution(&mut self) {
        if self.resolution_confirm.take().is_some() {
            self.draft.video.fullscreen_confirmed = true;
        }
        self.rev += 1;
    }

    /// Тег 402 «Отменить изменения» — по клику или автоматически по таймеру
    /// (`eventmodalmessage.inc:66-77`, `doprogress.inc:589-593`): откат к
    /// разрешению ДО смены.
    pub fn revert_resolution(&mut self) {
        if let Some(confirm) = self.resolution_confirm.take() {
            self.draft.video.resolution = confirm.previous;
            self.rev += 1;
        }
    }

    /// Клик по полю «Режим дисплея».
    pub fn toggle_display_list(&mut self) {
        let open = !self.display_open;
        self.close_combo_lists();
        self.display_open = open;
        self.rev += 1;
    }

    /// Выбор пункта списка режимов дисплея (`:551-558`).
    pub fn pick_display(&mut self, mode: DisplayMode) {
        self.close_combo_lists();
        if mode != self.draft.video.display_mode {
            self.window.change_mode();
        }
        // Размер оконного режима может быть вдвое уже монитора. Не меняем
        // видеорежим по старому значению без явного выбора и таймера отката.
        if self.draft.video.display_mode == DisplayMode::Fullscreen {
            // Сохранённый полноэкранный профиль прежней версии.
            self.draft.video.fullscreen_confirmed = self.draft.video.resolution.is_some();
        } else if mode == DisplayMode::Fullscreen && !self.draft.video.fullscreen_confirmed {
            self.draft.video.resolution = None;
        }
        self.draft.video.display_mode = mode;
        self.display_open = false;
        self.rev += 1;
    }

    /// Клик по полю «Разрешение карты теней».
    pub fn toggle_shadow_map_list(&mut self) {
        let open = !self.shadow_map_open;
        self.close_combo_lists();
        self.shadow_map_open = open;
        self.rev += 1;
    }

    /// Выбор пункта списка разрешений карты теней (`:491-495`).
    pub fn pick_shadow_map(&mut self, size: ShadowMap) {
        self.draft.video.shadow_map = size;
        self.shadow_map_open = false;
        self.rev += 1;
    }
}

/// Кнопка «По умолчанию» (`_profile_SetGameOptionsDefault`,
/// `profile.script:231-267`) — сбрасывает ТОЛЬКО группу текущей вкладки.
///
/// Отступление `settings-screen-bugfixes` п. 1: оригинал сверх этого безусловно
/// перечитывал `hotkeys.cfg` и затирал пользовательские хоткеи с ЛЮБОЙ вкладки
/// (`eventsettings.inc:854-887`) — этого мы не делаем.
///
/// Числа звука — ровно из `:241-246`: mute выкл, все громкости `0.75`, а
/// интерфейсная `0.33` (не `0.5`, как при первом запуске: расхождение самого
/// оригинала, спека §9).
pub fn defaults_for_tab(draft: &mut Draft, tab: Tab) {
    match tab {
        // `:235` — сбрасывается `bfreezoom := False`. `:841-845` — ЕСЛИ вкладка
        // «Видео», ДОПОЛНИТЕЛЬНО применяется весь пресет High
        // (`SetupVideoPreset`, [`Preset::apply`]).
        // `:847-848` гасит vsync БЕЗУСЛОВНО, на любой вкладке — сужаем до
        // вкладки «Видео», как и остальные починки `settings-screen-bugfixes`.
        Tab::Video => {
            Preset::High.apply(&mut draft.video);
            draft.video.vsync = false;
            draft.video.free_zoom = false;
        }
        Tab::Sound => draft.sound = SoundSettings::after_reset(),
        // `:250-261` — четыре скорости прокрутки по `0.5`, «Подсветка воинов»
        // включена, скорость игры `1`, два флага выключены. `bclipmouse`
        // (`:254`) оригинал сбрасывает ЗДЕСЬ, хотя чекбокс живёт на вкладке
        // «Видео» — квирк воспроизведён буквально.
        Tab::Control => {
            draft.scroll = ScrollProfile::default();
            draft.brush = BrushSettings::default();
            draft.game.reset();
            draft.video.clip_mouse = true;
        }
        // Оригинал сверх диспетчера по вкладке БЕЗУСЛОВНО перечитывает
        // `hotkeys.cfg` и стирает пользовательские правки С ЛЮБОЙ вкладки
        // (§9 п.4, `eventsettings.inc:854-887`) — improvements
        // `settings-screen-bugfixes` сужает это до текущей вкладки, поэтому
        // здесь, и только здесь, «По умолчанию» чистит [`Overrides`] целиком.
        Tab::Hotkeys => draft.hotkeys.clear(),
    }
}

// ======================================================================
// Вкладка «Горячие клавиши» (N-C20d) — каталог видимых строк подстраницы
// «Изменяемые» (§8.2, `showsettings.inc:1291-1313`).
// ======================================================================

/// Видимые строки подстраницы «Изменяемые», в порядке файла
/// [`hotkeys::HOTKEYS_CFG`]: `build` без `%nat%`/`%com%` (шахты `gol`/`iro`/
/// `coa` — одной строкой `gol`), `unit`/`squad`/`select` целиком,
/// `interface` без `viewcollision`; `up` и `event` скрыты целиком.
pub fn hotkey_rows() -> Vec<&'static str> {
    hotkeys::HOTKEYS_CFG
        .iter()
        .filter_map(|e| {
            let (cat, tail) = e.action.split_once('|')?;
            match cat {
                "build" => {
                    let code = &tail[tail.len().saturating_sub(3)..];
                    (!matches!(code, "iro" | "coa")).then_some(e.action)
                }
                "unit" | "squad" | "select" => Some(e.action),
                "interface" => (tail != "viewcollision").then_some(e.action),
                // "up"/"event" — всегда скрыты.
                _ => None,
            }
        })
        .collect()
}

/// Ключ локали `new|settings.text.hotkey.<suffix>` для строки (§8.2,
/// `showsettings.inc:1291-1313`): `build` берёт последние три буквы действия
/// (`gol`/`iro`/`coa` → `min`), остальные категории — категория и хвост
/// склеены впритык (`unit|attack` → `unitattack`).
fn hotkey_label_suffix(action: &str) -> String {
    let Some((cat, tail)) = action.split_once('|') else {
        return action.to_string();
    };
    if cat == "build" {
        let code = &tail[tail.len().saturating_sub(3)..];
        let code = if matches!(code, "gol" | "iro" | "coa") {
            "min"
        } else {
            code
        };
        format!("build{code}")
    } else {
        format!("{cat}{tail}")
    }
}

/// Подпись строки (`new|settings.text.hotkey.<suffix>`, §8.2) с запасным
/// текстом — сырым действием, если локали ещё нет (нет копии игры).
pub fn hotkey_label(atlas: &HudAtlasRes, action: &'static str) -> String {
    let key = format!("settings.text.hotkey.{}", hotkey_label_suffix(action));
    atlas.new_text(&key, action)
}

/// Шаг строки подстраницы «Изменяемые» (`cOffsetYText = 43`,
/// `showsettings.inc:1211`).
const HOTKEY_TABLE_STEP: f32 = 43.0;
/// `posX = cBaseOffsetX+4`, `posY = cBaseOffsetY-16` (`:1246-1247`) —
/// относительно [панели `panel2`], как и весь остальной контент вкладок.
const HOTKEY_TABLE_X: f32 = BASE_OFFSET_X + 4.0;
const HOTKEY_TABLE_Y0: f32 = BASE_OFFSET_Y - 16.0;
/// `posX+510+cOffsetXButton` (`:1332`) — альтернативная клавиша всегда на
/// фиксированном отступе от начала строки, независимо от ширины подписи.
const HOTKEY_ALT_X: f32 = HOTKEY_TABLE_X + 510.0 - 10.0;
/// Ширина бокса подписи (`330`, `showsettings.inc:1319,1327`) — ФИКСИРОВАННАЯ
/// конфигурационная ширина элемента `_gui_CreateText`, не фактическая ширина
/// отрендеренного текста: именно её отдаёт `GetGUIElementWidth(elmtexthnd)`,
/// от которой считается позиция кнопки основной клавиши.
const HOTKEY_LABEL_W: f32 = 330.0;
/// `cOffsetXButton = -10` (`:1247`) — отступ основной клавиши от конца текста.
const HOTKEY_KEY_GAP: f32 = -10.0;

/// Отступ текста подстраницы «Фиксированные» (`cPaddingW+4, 5`,
/// `showsettings.inc:1189`) — другое начало координат, чем у таблицы: там
/// текст живёт в `elmScrollerLayer` прямо поверх `elmCol2Background`, без
/// отдельного `posX`/`posY`.
const HOTKEY_TEXT_X: f32 = PADDING_W + 4.0;
const HOTKEY_TEXT_Y0: f32 = 5.0;

fn hotkey_fixed_lines(fonts: &BitFonts, text: &str, panel_w: f32) -> Vec<String> {
    let wrap_w = panel_w - 35.0;
    let mut lines = Vec::new();
    for raw in text.lines() {
        if raw.is_empty() {
            lines.push(String::new());
        } else {
            lines.extend(wrap_paragraph(fonts, widgets::TOOLTIP_FONT, raw, wrap_w));
        }
    }
    lines
}

/// Ползунки экрана: пять на вкладке «Звук» (`showsettings.inc:995-1022`) и
/// четыре на вкладке «Управление» (`:1034-1054`). Все — непрерывные `0..1`
/// (`config.res:1008-1011` и др., кламп `profile.script:507-516`).
///
/// `sndvoice` ползунка не имеет: единственный вызов применения громкости
/// голосов закомментирован (`doambientsound.inc:223`), поэтому поля для неё
/// нет и у нас.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slider {
    Master,
    Music,
    Ambient,
    Fx,
    Interface,
    MouseScroll,
    Wheel,
    KeyScroll,
    MiddleScroll,
}

impl Slider {
    /// Вкладка «Звук», порядок сверху вниз (`showsettings.inc:995-1022`).
    pub const SOUND: [Slider; 5] = [
        Slider::Master,
        Slider::Music,
        Slider::Ambient,
        Slider::Fx,
        Slider::Interface,
    ];

    /// Вкладка «Управление», порядок сверху вниз (`showsettings.inc:1036-1053`):
    /// мышь → колесо → клавиши → перетаскивание. Это НЕ порядок полей
    /// `TProfile` (`keyscrollspeed` там первый) и не порядок сброса в
    /// `_profile_SetGameOptionsDefault` — экран расставляет их по-своему.
    pub const CONTROL: [Slider; 4] = [
        Slider::MouseScroll,
        Slider::Wheel,
        Slider::KeyScroll,
        Slider::MiddleScroll,
    ];

    /// Имя опции профиля (`showsettings.inc:565-579`) — оно же ключ в
    /// `config.res` и в `profile.dat` оригинала. Нужно сверке `data`: имена
    /// полей нашего хранилища должны читаться на них однозначно (потребитель —
    /// только тесты, экран берёт подписи из локали).
    #[allow(dead_code)]
    pub fn option(self) -> &'static str {
        match self {
            Slider::Master => "sndmaster",
            Slider::Music => "sndmusic",
            Slider::Ambient => "sndambient",
            Slider::Fx => "sndfx",
            Slider::Interface => "sndinterface",
            Slider::MouseScroll => "mousescrollspeed",
            Slider::Wheel => "wheelspeed",
            Slider::KeyScroll => "keyscrollspeed",
            Slider::MiddleScroll => "middlemousescrollspeed",
        }
    }

    /// Ключ локали подписи в таблице `tools` и запасной русский текст
    /// (`config.res:1006-1048`, `tools.txt:185-232`).
    pub fn label(self) -> (&'static str, &'static str) {
        match self {
            Slider::Master => ("CFG.PROFILE.SNDMASTER", "Общая громкость"),
            Slider::Music => ("CFG.PROFILE.SNDMUSIC", "Громкость музыки"),
            Slider::Ambient => ("CFG.PROFILE.SNDAMBIENT", "Громкость фона"),
            Slider::Fx => ("CFG.PROFILE.SNDFX", "Громкость эффектов"),
            Slider::Interface => ("CFG.PROFILE.SNDINTERFACE", "Громкость интерфейса"),
            Slider::MouseScroll => ("CFG.PROFILE.SCROLLSPEED", "Скорость прокрутки мышью"),
            Slider::Wheel => ("CFG.PROFILE.WHEELSPEED", "Скорость колеса мыши"),
            Slider::KeyScroll => ("CFG.PROFILE.KEYSPEED", "Скорость прокрутки клавишами"),
            Slider::MiddleScroll => (
                "CFG.PROFILE.MIDDLEMOUSESCROLLSPEED",
                "Скорость перетаскивания карты",
            ),
        }
    }

    pub fn get(self, d: &Draft) -> f32 {
        let s = &d.sound;
        match self {
            Slider::Master => s.master,
            Slider::Music => s.music,
            Slider::Ambient => s.ambient,
            Slider::Fx => s.fx,
            Slider::Interface => s.interface,
            Slider::MouseScroll => d.scroll.mouse,
            Slider::Wheel => d.scroll.wheel,
            Slider::KeyScroll => d.scroll.key,
            Slider::MiddleScroll => d.scroll.middle,
        }
    }

    /// Записать значение. Возвращает `true`, если оно изменилось — оригинал
    /// в каждом обработчике громкости сравнивает со старым и только тогда
    /// трогает движок (`eventsettings.inc:363-399`); у скоростей прокрутки
    /// сравнения нет, они просто ложатся в `gProfileTmp` (`:400-403`).
    pub fn set(self, d: &mut Draft, v: f32) -> bool {
        let v = v.clamp(0.0, 1.0);
        let s = &mut d.sound;
        let slot = match self {
            Slider::Master => &mut s.master,
            Slider::Music => &mut s.music,
            Slider::Ambient => &mut s.ambient,
            Slider::Fx => &mut s.fx,
            Slider::Interface => &mut s.interface,
            Slider::MouseScroll => &mut d.scroll.mouse,
            Slider::Wheel => &mut d.scroll.wheel,
            Slider::KeyScroll => &mut d.scroll.key,
            Slider::MiddleScroll => &mut d.scroll.middle,
        };
        if *slot == v {
            return false;
        }
        *slot = v;
        true
    }
}

/// Чекбоксы экрана: «Без звука» на вкладке «Звук» (`showsettings.inc:988-991`)
/// и правая колонка вкладки «Управление» (`:1094-1149`).
///
/// Чекбоксов `bsearchenemyinfront` (`:1112-1120`) и `bcenterfirstrow`
/// (`:1151-1162`) в этом списке НЕТ И НЕ БУДЕТ: обе опции зашиты константами
/// ядра (`sim-options-fixed-constants`) — в оригинале они меняют выбор цели и
/// целевые позиции строя, то есть в сети разводят модели мира. Из-за этого
/// оставшиеся строки правой колонки съезжают вверх на два шага
/// [`STEP_CHECKBOX`] относительно оригинала (см. [`control_rows`]).
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Check {
    Mute,
    Autosave,
    BrushUnderUnit,
    InfiniteOnLeftClick,
    SelectAllUnitsOnZ,
    /// `VSyncMode` (вкладка «Видео», §5.1 №4).
    VSync,
    /// `bclipmouse` (§5.1 №5).
    ClipMouse,
    FreeZoom,
    /// `ShadowMapEnabled` (§5.2 №6).
    ShadowEnabled,
    Ssao,
    Fxaa,
}

impl Check {
    /// Правая колонка вкладки «Управление» сверху вниз, без двух зашитых
    /// опций (`showsettings.inc:1094-1149`).
    pub const CONTROL: [Check; 4] = [
        Check::Autosave,
        Check::BrushUnderUnit,
        Check::InfiniteOnLeftClick,
        Check::SelectAllUnitsOnZ,
    ];

    /// Имя опции профиля (`showsettings.inc:565-585`) — как и у ползунка,
    /// это якорь сверки `data`, потребитель — тесты.
    #[allow(dead_code)]
    pub fn option(self) -> &'static str {
        match self {
            Check::Mute => "sndmute",
            Check::Autosave => "bautosave",
            Check::BrushUnderUnit => "bbrushunderunit",
            Check::InfiniteOnLeftClick => "binfiniteonleftclick",
            Check::SelectAllUnitsOnZ => "bselectallunitsonz",
            Check::VSync => "vsyncmode",
            Check::ClipMouse => "bclipmouse",
            Check::FreeZoom => "bfreezoom",
            Check::ShadowEnabled => "shadowmapenabled",
            Check::Ssao => "ssaoenable",
            Check::Fxaa => "fxaaenable",
        }
    }

    /// Полная подпись: таблица локали, ключ, запасной русский текст
    /// (`config.res:885/:923/:942 (Caption), autosave — :1081-1086`, `tools.txt:185-225`; мьют — `gui.txt:...`).
    pub fn label(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Check::Mute => ("gui", "settings.text.mute", "Без звука"),
            Check::Autosave => ("tools", "CFG.PROFILE.AUTOSAVE", "Автосохранение"),
            Check::BrushUnderUnit => ("tools", "CFG.PROFILE.BRUSHUNDERUNIT", "Подсветка воинов"),
            Check::InfiniteOnLeftClick => (
                "tools",
                "CFG.PROFILE.INFINITEONLEFTCLICK",
                "Непрерывное производство по левому клику",
            ),
            Check::SelectAllUnitsOnZ => (
                "tools",
                "CFG.PROFILE.SELECTALLUNITSONZ",
                "Клавиша Z выбирает юнитов всех типов",
            ),
            Check::VSync => (
                "tools",
                "CFG.PROFILE.VSYNCMODE",
                "Вертикальная синхронизация",
            ),
            Check::ClipMouse => ("gui", "settings.text.clampingmouse", "Фиксация мыши в окне"),
            Check::FreeZoom => ("tools", "CFG.PROFILE.FREEZOOM", "Снять ограничения камеры"),
            Check::ShadowEnabled => ("tools", "CFG.PROFILE.SHADOWMAPENABLED", "Тени"),
            Check::Ssao => ("tools", "CFG.PROFILE.SSAO", "SSAO"),
            Check::Fxaa => ("tools", "CFG.PROFILE.FXAA", "FXAA"),
        }
    }

    /// Короткая подпись `misc|<CAPTION>.SHORT` — есть только у двух последних
    /// чекбоксов вкладки (`showsettings.inc:1128, 1141`, `misc.txt:143-146`);
    /// в подсказке при этом стоит ПОЛНАЯ подпись, потому что ключа
    /// `misc|<CAPTION>.HINT` в поставке нет (`showsettings.inc:1129-1130,
    /// 1142-1143` — ветка «пустая подсказка → полный текст»).
    pub fn short(self) -> Option<(&'static str, &'static str)> {
        match self {
            Check::InfiniteOnLeftClick => Some((
                "CFG.PROFILE.INFINITEONLEFTCLICK.SHORT",
                "Непрерывное производство",
            )),
            Check::SelectAllUnitsOnZ => Some((
                "CFG.PROFILE.SELECTALLUNITSONZ.SHORT",
                "Клавиша Z выбирает всех",
            )),
            _ => None,
        }
    }

    pub fn get(self, d: &Draft) -> bool {
        match self {
            Check::Mute => d.sound.mute,
            Check::Autosave => d.game.autosave,
            Check::BrushUnderUnit => d.brush.under_units,
            Check::InfiniteOnLeftClick => d.game.infinite_on_left_click,
            Check::SelectAllUnitsOnZ => d.game.select_all_units_on_z,
            Check::VSync => d.video.vsync,
            Check::ClipMouse => d.video.clip_mouse,
            Check::FreeZoom => d.video.free_zoom,
            Check::ShadowEnabled => d.video.shadow_enabled,
            Check::Ssao => d.video.post.ssao,
            Check::Fxaa => d.video.post.fxaa,
        }
    }

    /// Тумблер (`bChecked := not GetGUIElementChecked(elm)`,
    /// `eventsettings.inc:615-657`).
    fn enabled(self, d: &Draft) -> bool {
        d.video.post.dof || !matches!(self, Self::Ssao | Self::Fxaa)
    }

    pub fn toggle(self, d: &mut Draft) {
        if !self.enabled(d) {
            return;
        }
        let slot = match self {
            Check::Mute => &mut d.sound.mute,
            Check::Autosave => &mut d.game.autosave,
            Check::BrushUnderUnit => &mut d.brush.under_units,
            Check::InfiniteOnLeftClick => &mut d.game.infinite_on_left_click,
            Check::SelectAllUnitsOnZ => &mut d.game.select_all_units_on_z,
            Check::VSync => &mut d.video.vsync,
            Check::ClipMouse => &mut d.video.clip_mouse,
            Check::FreeZoom => &mut d.video.free_zoom,
            Check::ShadowEnabled => &mut d.video.shadow_enabled,
            Check::Ssao => &mut d.video.post.ssao,
            Check::Fxaa => &mut d.video.post.fxaa,
        };
        *slot = !*slot;
    }
}

// ======================================================================
// Раскладка (menu-screens.md §6.3, showsettings.inc:675-739)
// ======================================================================

/// Окно-рамка: `cWidth = 946+100`, `cHeight = 509+60+13`, смещение вниз
/// `cHeadOffset div 2 = 11` (`showsettings.inc:1346-1347`).
pub const WINDOW_W: f32 = 1046.0;
pub const WINDOW_H: f32 = 582.0;
pub const WINDOW_DY: f32 = 11.0;
/// Невидимый контейнер `main`: `cRealWidth × (cHeight − cBorderOffset)`,
/// смещение вниз 10 (`:684`).
pub const MAIN_W: f32 = 1005.0;
pub const MAIN_H: f32 = 541.0;
pub const MAIN_DY: f32 = 10.0;
/// Колонки: ширина `main div 3 − 2`, высота `main − cButtonMarginY`,
/// вертикальное смещение `10 − 42 div 2` (`:688-691`).
pub const COL_W: f32 = 333.0;
pub const COL_H: f32 = 499.0;
pub const COL_DY: f32 = -11.0;
/// Колонка вкладок: `−(main div 3) − 43` от центра экрана (`:688`).
pub const COL1_DX: f32 = -378.0;
/// `cTabsOffsetX` (`:685`).
pub const TABS_OFFSET_X: f32 = -98.0;
/// Прибавка к ширине панели опций: 35 обычно, 250 на вкладке хоткеев (`:693-696`).
pub const COL2_EXTRA: f32 = 35.0;
pub const COL2_EXTRA_HOTKEYS: f32 = 250.0;
/// `skinHeadOffset = высота 'skin.header.l' + 5 = 37` (`:720`).
pub const SKIN_HEAD_OFFSET: f32 = 37.0;
/// `cPaddingW = 6+1+4`, `cPaddingH = 6+1+30` (`:661-662`).
pub const PADDING_W: f32 = 11.0;
pub const PADDING_H: f32 = 37.0;
/// Сетка опций внутри панели (`:648-660`).
pub const BASE_OFFSET_X: f32 = 10.0;
pub const BASE_OFFSET_Y: f32 = 31.0;
pub const CHECKBOX_DX: f32 = 2.0;
pub const SLIDER_DX: f32 = 14.0;
pub const SLIDER_HINT_DY: f32 = 27.0;
pub const SLIDER_HINT_PAD: f32 = 8.0;
pub const STEP_CHECKBOX: f32 = 32.0;
pub const STEP_SLIDER: f32 = 15.0 + SLIDER_HINT_DY;
/// Шаг между комбобоксами вкладки «Видео» (`cOffsetY`, `showsettings.inc:654`).
pub const STEP_COMBO: f32 = 56.0;
/// Нижний ряд: `baccept` на −100, `bcancel` на +100 от середины `main`,
/// оба на 18 px выше низа (`:715-718`).
pub const BUTTON_DX: f32 = 100.0;
pub const BUTTON_DY: f32 = 18.0;
/// Первая кнопка вкладок стоит на 40 от верха колонки, дальше шаг `cmargin2`,
/// а «По умолчанию» — через `cmargin2*3` (`:706-713`).
pub const TAB_FIRST_Y: f32 = 40.0;
pub const TAB_MARGIN: f32 = 12.0;
pub const TAB_DEFAULT_MARGIN: f32 = 36.0;
/// Слой экрана: выше меню матча (`GlobalZIndex(100)` у [`crate::pause`]).
const SETTINGS_Z: i32 = 200;
/// Затемнение фона: 0.35 в главном меню, 0 в матче (`showsettings.inc:700`).
const MASK_ALPHA_MENU: f32 = 0.35;

/// Прибавка ширины панели опций по вкладке (`:693-696`).
pub fn col2_extra(tab: Tab) -> f32 {
    if tab == Tab::Hotkeys {
        COL2_EXTRA_HOTKEYS
    } else {
        COL2_EXTRA
    }
}
/// Смещение центра панели опций от центра экрана (`:698`).
pub fn col2_dx(extra: f32) -> f32 {
    TABS_OFFSET_X + (extra / 2.0).floor()
}
pub fn col2_w(extra: f32) -> f32 {
    COL_W + extra
}

// ---- колонки вкладки «Горячие клавиши» ----
//
// Вкладка не просто расширяет `col2` на 250 (эта ветка `:692-696` работает на
// прочих вкладках): она ПЕРЕСТРАИВАЕТ колонки процедурой
// `RedrawColumns(elmParent, 1146+100, 509+60+13, true)`
// (`showsettings.inc:1168`, сама процедура — `:22-60`), где у `col2` своё
// смещение и своя ширина, а `col3` прячется. Высота и верх подложки при этом
// совпадают с обычными до полупикселя (колонка ниже на 10.5, подложка внутри
// колонки выше на 10, `−cButtonMarginY div 2` против `10−cButtonMarginY div 2`
// и `+cPaddingH−10` против `+cPaddingH`), поэтому здесь только горизонталь.

/// `cBorderOffset` (`showsettings.inc:41`).
pub const COL_BORDER_OFFSET: f32 = 41.0;
/// `cInWidth` вызова `:1168`.
pub const HOTKEYS_COLUMNS_W: f32 = 1146.0 + 100.0;
/// Ширина `col2`: `(cRealWidth div 2) + 100` (`:48`) = 702, где
/// `cRealWidth = cInWidth − cBorderOffset` (`:46`) и деление ЦЕЛОЧИСЛЕННОЕ.
pub const HOTKEYS_COL2_W: f32 =
    ((((HOTKEYS_COLUMNS_W as i32) - (COL_BORDER_OFFSET as i32)) / 2) + 100) as f32;
/// Подложка ШИРЕ своей колонки: `ширина − 2·cPaddingW + 33` (`:50`) = 713.
pub const HOTKEYS_PANEL_W: f32 = HOTKEYS_COL2_W - PADDING_W * 2.0 + 33.0;
/// Центр `col2` от центра окна: `cTabsOffsetX + 170` (`:48`), причём
/// `cTabsOffsetX` внутри `RedrawColumns` СВОЙ, −30, а не −98 вкладок (`:42`).
pub const HOTKEYS_COL2_DX: f32 = -30.0 + 170.0;
/// Подложка ещё на `−2+16−52` от центра колонки (`:50`).
pub const HOTKEYS_PANEL_DX: f32 = -2.0 + 16.0 - 52.0;

/// Левый край подложки колонки-2 на вкладке «Горячие клавиши».
pub fn hotkeys_panel_left(center_x: f32) -> f32 {
    center_x + HOTKEYS_COL2_DX + HOTKEYS_PANEL_DX - HOTKEYS_PANEL_W / 2.0
}
/// Смещение центра правой панели (`:699`).
pub fn col3_dx(extra: f32) -> f32 {
    TABS_OFFSET_X + extra + 14.0 + (MAIN_W / 3.0).floor()
}

/// `SetGUIElementUserBlend` правой колонки: `_misc_SwitchFloat(1, 0.7,
/// gInterface.settings = gc_settings_sound)` (`showsettings.inc:739`;
/// `_misc_SwitchFloat(falseval, trueval, bswitch)` — `misc.script:402-408`,
/// то есть 0.7 ТОЛЬКО на «Звуке», на прочих вкладках 1). Блендинг стоит на
/// самой колонке `col3` (`:699`), значит гасит ВСЁ её содержимое: подложку
/// `back2` (`:722`), шапку (`:731`) и шесть металлических линий (`:732-737`).
/// На «Звуке» больше в колонке ничего нет — ветка `gc_settings_sound`
/// (`:980-1023`) в `elmCol3Background` не кладёт ни текста, ни виджетов, и
/// заголовок `'thead'` там не создаётся (он есть только у «Видео» `:753` и
/// «Игры» `:1030`).
pub const COL3_BLEND_SOUND: f32 = 0.7;

/// Множитель альфы правой колонки по вкладке (`showsettings.inc:739`).
pub fn col3_blend(tab: Tab) -> f32 {
    if tab == Tab::Sound {
        COL3_BLEND_SOUND
    } else {
        1.0
    }
}

/// Левый край колонки по её смещению от центра экрана.
///
/// Измерено против кадра (2026-09-06, `probe.ps1 -Patch/-Search`, круг 2
/// N-C20d): в `col1`/`col3` ширина всегда `COL_W = 333` независимо от
/// вкладки, и Bevy стабильно кладёт их дробный `.5` от `w / 2.0` ТАК ЖЕ, как
/// оригинал (`menu.settings.video` 13.93% при допуске 14% — этот путь не
/// трогаем: пробная глобальная замена на `floor` перед `+ dx` подняла
/// `menu.settings.video` до 14.65% — регрессия, откачена). Ширина `col2`
/// — единственная, что МЕНЯЕТСЯ между вкладками (`col2_w`) и становится
/// НЕЧЁТНОЙ только на вкладке «Горячие клавиши» (`COL2_EXTRA_HOTKEYS = 250`
/// даёт `w = 583`); там дробь `.5` та же самая, но Bevy кладёт её на пиксель
/// иначе — конкретно этот путь флорит [`col2_left`].
pub fn col_left(center_x: f32, dx: f32, w: f32) -> f32 {
    center_x + dx - w / 2.0
}

/// Левый край панели опций (`col2`) — тот же общий вид, что [`col_left`], но
/// с явным `floor` дробной половины ширины: `floor(center_x − w/2) + dx`.
/// Разница видна только при нечётной `w` (только вкладка «Горячие клавиши»,
/// `col2_w(COL2_EXTRA_HOTKEYS) = 583`); при чётной `w` (все прочие вкладки,
/// `w = 368`) `floor` — no-op, число совпадает с [`col_left`] бит-в-бит.
/// Круг 2 N-C20d: `menu.settings.hotkeys` 11.96%→8.97%, `.table` 14.78%→
/// 10.897%, обе перемерены — числа в блоке кирпича, а не подобранная
/// константа.
pub fn col2_left(center_x: f32, dx: f32, w: f32) -> f32 {
    (center_x - w / 2.0).floor() + dx
}

/// Подложка колонки (`_gui_CreateSkinWindow`, `:721-722`): по центру колонки,
/// ниже шапки, размером `ширина − 2·cPaddingW` на `высота − 37 − 2·cPaddingH`.
/// `bg_w` передаётся отдельно, потому что у правой колонки оригинал берёт
/// ширину ЛЕВОЙ (`:722` — квирк, воспроизводим).
///
/// Центрирование — ЦЕЛОЧИСЛЕННОЕ: движок считает выравнивание в пикселях
/// (`div 2`), поэтому у правой колонки смещение −7, а не −6.5.
pub fn panel_rect(col_left: f32, col_top: f32, col_w: f32, bg_w: f32) -> (f32, f32, f32, f32) {
    (
        col_left + ((col_w - bg_w) / 2.0).floor(),
        col_top + SKIN_HEAD_OFFSET + PADDING_H,
        bg_w,
        COL_H - SKIN_HEAD_OFFSET - PADDING_H * 2.0,
    )
}

/// Металлическая окантовка подложки колонки: шесть линий `_gui_CreateMetalLine`
/// детьми `elmCol2Background` (`showsettings.inc:725-730`; у `col3` те же
/// числа — `:732-737`; на вкладке «Горячие клавиши» `RedrawColumns` ставит
/// их же — `:54-59`). Отсчёт от подложки `(x, y, w, h)`, `skinHeadOffset`
/// = [`SKIN_HEAD_OFFSET`]; `halParentRight` кладёт ЛЕВЫЙ край линии на
/// правую кромку подложки (`docs/spec/gui-widgets.md` §3.3). Кортеж —
/// `(x, y, w, h, blefttop)`, как у [`widgets::spawn_metal_line`]:
///
/// | имя | `:строка` | линия |
/// |---|---|---|
/// | `mft_0` | `:725` | верх подложки, `(−4, −4, w+8, 0, top)` |
/// | `mft_1` | `:726` | над шапкой, `(−4, −sho−3, w+8, 0, top)` |
/// | `mfb_0` | `:727` | низ, `valParentBottom (−4, 1, w+8, 0, top)` |
/// | `mfl_0` | `:728` | слева, `(−4, −sho−2, 0, h+sho+3, left)` |
/// | `mfr_1` | `:729` | справа, `halParentRight (0, −3, 0, h+4, right)` |
/// | `mfr_2` | `:730` | справа, `halParentRight (3, −sho−3, 0, h+sho+4, left)` |
///
/// Порядок создания = порядок рисования: `mfr_2` ложится поверх `mfr_1`.
pub fn panel_metal_lines(panel: (f32, f32, f32, f32)) -> [(f32, f32, f32, f32, bool); 6] {
    let (x, y, w, h) = panel;
    let sho = SKIN_HEAD_OFFSET;
    [
        (x - 4.0, y - 4.0, w + 8.0, 0.0, true),
        (x - 4.0, y - sho - 3.0, w + 8.0, 0.0, true),
        (x - 4.0, y + h + 1.0, w + 8.0, 0.0, true),
        (x - 4.0, y - sho - 2.0, 0.0, h + sho + 3.0, true),
        (x + w, y - 3.0, 0.0, h + 4.0, false),
        (x + w + 3.0, y - sho - 3.0, 0.0, h + sho + 4.0, true),
    ]
}

fn spawn_panel_metal_lines(
    p: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    panel: (f32, f32, f32, f32),
    blend: f32,
) {
    for (x, y, w, h, lefttop) in panel_metal_lines(panel) {
        widgets::spawn_metal_line(p, atlas, images, (x, y), (w, h), lefttop, blend);
    }
}

/// Вертикали вкладки «Звук» внутри подложки (`showsettings.inc:982-1022`):
/// чекбокс, затем пять ползунков шагом [`STEP_SLIDER`].
pub fn sound_rows() -> (f32, [f32; 5]) {
    let checkbox_y = BASE_OFFSET_Y - 16.0;
    let first = checkbox_y + STEP_CHECKBOX + SLIDER_HINT_DY - 8.0;
    let mut ys = [0.0; 5];
    for (i, y) in ys.iter_mut().enumerate() {
        *y = first + STEP_SLIDER * i as f32;
    }
    (checkbox_y, ys)
}

/// Шаг «поля» между комбобоксом скорости и первым чекбоксом
/// (`cOffsetYMargin`, `showsettings.inc:657, 1092`).
pub const STEP_MARGIN: f32 = 2.0;
/// Подпись над комбобоксом: `(4, −22)` от его левого верха
/// (`showsettings.inc:1066, 1087`).
pub const COMBO_HINT_DX: f32 = 4.0;
pub const COMBO_HINT_DY: f32 = 22.0;
/// Ширина комбобокса «Скорость игры» — литерал `256` (`showsettings.inc:1086`).
pub const COMBO_W: f32 = 256.0;

/// Вертикали вкладки «Управление» внутри подложек (`showsettings.inc:1024-1149`):
/// слева четыре ползунка, справа комбобокс скорости и чекбоксы.
///
/// Правая колонка у нас на ДВА чекбокса короче оригинала: `bsearchenemyinfront`
/// (после «Подсветки воинов») и `bcenterfirstrow` (в самом низу) зашиты в ядро
/// (`sim-options-fixed-constants`), поэтому оставшиеся строки едут вверх, а не
/// оставляют дыры. Числа оригинала для справки: 65, 97, **129**, 161, 193,
/// **225**; наши — 65, 97, 129, 161.
pub fn control_rows() -> ([f32; 4], f32, [f32; 4]) {
    // Ползунки: `posY := cBaseOffsetY−16 + cSliderHintYOffset` (`:1026, 1033`).
    let first_slider = BASE_OFFSET_Y - 16.0 + SLIDER_HINT_DY;
    let mut sliders = [0.0; 4];
    for (i, y) in sliders.iter_mut().enumerate() {
        *y = first_slider + STEP_SLIDER * i as f32;
    }
    // Правая колонка: комбобокс на `cBaseOffsetY` (`:1057`), затем «поле» и
    // чекбоксы шагом `cOffsetYCheckbox` (`:1092-1095`).
    let combo = BASE_OFFSET_Y;
    let mut checks = [0.0; 4];
    for (i, y) in checks.iter_mut().enumerate() {
        *y = combo + STEP_MARGIN + STEP_CHECKBOX * (i as f32 + 1.0);
    }
    (sliders, combo, checks)
}

/// Вертикали ЛЕВОЙ колонки «Экран» вкладки «Видео» (`showsettings.inc:746-849`,
/// §5.1): три комбобокса (Качество графики/Разрешение/Режим дисплея) шагом
/// [`STEP_COMBO`], затем три чекбокса.
pub fn video_rows() -> ([f32; 3], [f32; 3]) {
    let mut combos = [0.0; 3];
    for (i, y) in combos.iter_mut().enumerate() {
        *y = BASE_OFFSET_Y + STEP_COMBO * i as f32;
    }
    let last_combo = combos[2];
    let mut checks = [0.0; 3];
    for (i, y) in checks.iter_mut().enumerate() {
        *y = last_combo + STEP_MARGIN + STEP_CHECKBOX * (i as f32 + 1.0);
    }
    (combos, checks)
}

/// Вертикали ПРАВОЙ колонки «Качество» вкладки «Видео» (§5.2). У оригинала
/// перед «Разрешением карты теней» стоят ещё пять строк (текстуры/
/// фильтрация/шейдер/вода) — у нас их нет (долг), поэтому четыре пункта
/// (комбобокс + три чекбокса) едут к верху панели, как и укороченная правая
/// колонка вкладки «Управление» ([`control_rows`]).
pub fn video_quality_rows() -> (f32, f32) {
    let combo = BASE_OFFSET_Y;
    let check = combo + STEP_MARGIN + STEP_CHECKBOX;
    (combo, check)
}

// ======================================================================
// Дерево экрана
// ======================================================================

#[derive(Component)]
pub struct SettingsRoot;

/// Рамка-приёмник перетаскивания ползунка (`sliderline`). Ширина бегунка
/// лежит здесь же: она нужна пересчёту значения, а взята из АТЛАСА при сборке
/// (`GetGUIElementWidth(elmSliderBtn)`, `eventsettings.inc:204`).
#[derive(Component)]
pub struct SliderTrack {
    pub slider: Slider,
    pub line_w: f32,
    pub btn_w: f32,
}

/// Кнопка клавиши строки таблицы (N-C20d) — правый клик снимает привязку
/// (`eventsettings.inc:904-922`) геометрически ([`hotkey_right_click`]), а не
/// через `SettingsClick`: `Interaction` в Bevy не различает кнопку мыши,
/// левый клик той же кнопки уже разобран через [`SettingsClick::HotkeyMain`]/
/// [`SettingsClick::HotkeyAlt`] (CLAUDE.md: курсор «над UI» — геометрия, а
/// правая кнопка мыши вообще мимо `Interaction`, см. `unitpanel/systems.rs`).
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub struct HotkeyKeyButton {
    pub action: &'static str,
    pub alt: bool,
}

/// Бегунок ползунка: его двигает [`slider_positions`] по размерам, спрошенным
/// у атласа при сборке экрана.
#[derive(Component)]
pub struct SliderHandle {
    pub slider: Slider,
    pub line_w: f32,
    pub btn_w: f32,
}

/// Что делает кнопка экрана (теги `showsettings.inc:386-397`).
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub enum SettingsClick {
    /// Теги 102/103/104/114.
    Tab(Tab),
    /// Тег 90.
    Accept,
    /// Тег 91 (и крестик `btn.close`).
    Cancel,
    /// Тег 92.
    Default,
    /// Любой чекбокс экрана (в оригинале все они носят один бессмысленный тег
    /// 112, а разбираются по ИМЕНИ элемента — `eventsettings.inc:600-664`).
    Check(Check),
    /// Поле комбобокса «Скорость игры»: раскрыть/закрыть список.
    SpeedField,
    /// Строка списка скорости.
    SpeedPick(u8),
    /// Поле комбобокса «Качество графики» (вкладка «Видео», N-C20c).
    PresetField,
    PresetPick(Preset),
    /// Поле комбобокса «Разрешение».
    ResolutionField,
    ResolutionPick(Option<(u32, u32)>),

    /// Поле комбобокса «Режим дисплея».
    DisplayField,
    DisplayPick(DisplayMode),
    /// Поле комбобокса «Разрешение карты теней».
    ShadowMapField,
    ShadowMapPick(ShadowMap),
    /// Кнопка подстраницы (тег 115/116, N-C20d).
    HotkeyPage(HotkeyPage),
    /// Кнопка основной клавиши строки (§8.3 п.1) — правый клик обрабатывает
    /// отдельная геометрическая система ([`hotkey_right_click`]), не этот клик.
    HotkeyMain(&'static str),
    /// Кнопка альтернативной клавиши строки.
    HotkeyAlt(&'static str),
}

fn at(x: f32, y: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(x),
        top: Val::Px(y),
        ..default()
    }
}

/// Пересборка дерева при смене вкладки/значений и снос при закрытии.
#[allow(clippy::too_many_arguments)]
pub fn sync(
    mut commands: Commands,
    mut atlas: ResMut<HudAtlasRes>,
    mut images: ResMut<Assets<Image>>,
    fonts: Res<BitFonts>,
    mut screen: ResMut<SettingsScreen>,
    roots: Query<Entity, With<SettingsRoot>>,
    windows: Query<&Window>,
    monitors: DisplayMonitor,
    mouse: Option<Res<ButtonInput<MouseButton>>>,
) {
    let _s = crate::perfprobe::span("  наст: sync");
    if !screen.open {
        if !roots.is_empty() {
            for e in &roots {
                commands.entity(e).despawn();
            }
            screen.built = None;
        }
        return;
    }
    let (viewport, scale, physical) =
        windows
            .iter()
            .next()
            .map_or((Vec2::new(1280., 720.), 1., UVec2::new(1280, 720)), |w| {
                let dpi = widgets::dpi_scale(w.physical_height() as f32);
                (
                    w.physical_size().as_vec2() / dpi,
                    dpi / w.scale_factor(),
                    w.physical_size(),
                )
            });
    let monitor = monitors.current();
    let layout = Some((
        screen.rev,
        viewport,
        scale,
        physical,
        monitor.map(|(id, _)| id),
    ));
    if !roots.is_empty()
        && (screen.built == layout
            || mouse.is_some_and(|m| {
                m.pressed(MouseButton::Left) && !m.just_pressed(MouseButton::Left)
            }))
    {
        return;
    }
    for e in &roots {
        commands.entity(e).despawn();
    }
    screen.drag = None; // ShowSettings, showsettings.inc:1354
    screen.built = layout;
    // Список разрешений — только на вкладке «Видео» (комбобокс живёт там),
    // но считать его дёшево (десяток видеорежимов), а вкладка меняется редко.
    let resolutions = monitor
        .map(|(_, m)| {
            resolution_list(m.video_modes.iter().map(|vm| {
                (
                    vm.physical_size.x,
                    vm.physical_size.y,
                    vm.refresh_rate_millihertz,
                )
            }))
        })
        .unwrap_or_default();
    build(
        &mut commands,
        &mut atlas,
        &mut images,
        &fonts,
        &screen,
        (viewport, scale, physical),
        &resolutions,
    );
}

fn build(
    commands: &mut Commands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    fonts: &BitFonts,
    screen: &SettingsScreen,
    viewport: (Vec2, f32, UVec2),
    resolutions: &[(u32, u32)],
) {
    let (size, scale, physical) = viewport;
    let (cx, cy) = (size.x / 2.0, size.y / 2.0);
    let alpha = if screen.in_match {
        0.0
    } else {
        MASK_ALPHA_MENU
    };
    // Корень — полноэкранная маска, ПРИНИМАЮЩАЯ мышь (`blackmask`,
    // `_gui_CreateImageActive`, `:683`): она же гейт мирового ввода
    // ([`crate::resbar::UiHover`]).
    let mask = commands
        .spawn((
            SettingsRoot,
            HudUi,
            FocusPolicy::Block,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, alpha)),
            GlobalZIndex(SETTINGS_Z),
        ))
        .id();

    // gui.script:140–162. Масштаб от высоты окна распространяется на всю
    // раскладку и зоны ввода. У модалок свой масштаб (modal::scale).
    let root = if scale == 1.0 {
        mask
    } else {
        let area = 100.0 / scale;
        commands
            .spawn((
                ChildOf(mask),
                UiTransform::from_scale(Vec2::splat(scale)),
                // При 125% преждевременное округление в layout сдвинуло бы
                // X=1050 до 1313 / 1.25 = 1050.4 и сделало бы край недоступным.
                bevy::ui::LayoutConfig {
                    use_rounding: false,
                },
                Node {
                    position_type: PositionType::Absolute,
                    width: percent(area),
                    height: percent(area),
                    left: percent((100.0 - area) / 2.0),
                    top: percent((100.0 - area) / 2.0),
                    ..default()
                },
            ))
            .id()
    };
    // Рамка окна (`_gui_CreateMainWindow('background', …, 0, 11, 1046, 582)`).
    let origin = (cx - WINDOW_W / 2.0, cy - WINDOW_H / 2.0 + WINDOW_DY);
    let header = widgets::spawn_frame(commands, root, atlas, images, origin, (WINDOW_W, WINDOW_H));
    let title = atlas.gui_text("settings.text.header", "Настройки");
    if let Some((hx, hy, hw, _)) = header {
        let tw = fonts.text_width(widgets::TITLE_FONT, &title);
        let text = commands
            .spawn((
                widgets::title(&title),
                at(hx + ((hw - tw) / 2.0).floor() + 9.0, hy + 14.0),
            ))
            .id();
        commands.entity(root).add_child(text);
    }

    let extra = col2_extra(screen.tab);
    let col_top = cy + COL_DY - COL_H / 2.0;
    let col1_x = col_left(cx, COL1_DX, COL_W);
    let col2_x = col2_left(cx, col2_dx(extra), col2_w(extra));
    let col3_x = col_left(cx, col3_dx(extra), COL_W);
    let bg_w = col2_w(extra) - PADDING_W * 2.0;
    let panel2 = panel_rect(col2_x, col_top, col2_w(extra), bg_w);
    // Вкладка «Горячие клавиши» перестраивает колонки ([`hotkeys_panel_left`]):
    // подложка шире и стоит правее, `col3` в этот момент спрятан.
    let panel2 = if screen.tab == Tab::Hotkeys {
        (hotkeys_panel_left(cx), panel2.1, HOTKEYS_PANEL_W, panel2.3)
    } else {
        panel2
    };
    let panel3 = panel_rect(col3_x, col_top, COL_W, bg_w);

    let labels = Labels::read(atlas);
    commands.entity(root).with_children(|p| {
        // Крестик окна (`bback`, тег закрытия = «Отмена»).
        let (close_w, _) = atlas.size_or("btn.close.normal", (54.0, 28.0));
        p.spawn(at(origin.0 + WINDOW_W - close_w + 4.0, origin.1 - 4.0))
            .with_children(|c| {
                widgets::spawn_button(
                    c,
                    atlas,
                    images,
                    fonts,
                    "btn.close",
                    &widgets::ButtonLabel::new(""),
                    SettingsClick::Cancel,
                );
            });

        // ---- колонка вкладок ----
        let (tab_w, tab_h) = atlas.size_or("btn.medium.normal", (268.0, 45.0));
        let tab_x = col1_x + (COL_W - tab_w) / 2.0;
        let mut y = col_top + TAB_FIRST_Y;
        for (i, tab) in Tab::ORDER.iter().enumerate() {
            if i > 0 {
                y += tab_h + TAB_MARGIN;
            }
            let mut node = p.spawn(at(tab_x, y));
            node.with_children(|c| {
                // Активная вкладка отмечена: `SetGUIElementChecked(elm,
                // gInterface.settings = gc_settings_*)` (`showsettings.inc:706-710`).
                widgets::spawn_button_checked(
                    c,
                    atlas,
                    images,
                    fonts,
                    "btn.medium",
                    &widgets::ButtonLabel::new(&labels.tabs[i]),
                    screen.tab == *tab,
                    SettingsClick::Tab(*tab),
                );
            });
        }
        y += tab_h + TAB_DEFAULT_MARGIN;
        p.spawn(at(tab_x, y)).with_children(|c| {
            widgets::spawn_button(
                c,
                atlas,
                images,
                fonts,
                "btn.medium",
                &widgets::ButtonLabel::new(&labels.set_default),
                SettingsClick::Default,
            );
        });

        // ---- подложки колонок ----
        widgets::spawn_skin_window(
            p,
            atlas,
            images,
            (panel2.0, panel2.1),
            (panel2.2, panel2.3),
            1.0,
        );
        let head_h = widgets::spawn_skin_head(
            p,
            atlas,
            images,
            (panel2.0, panel2.1 - SKIN_HEAD_OFFSET),
            panel2.2,
            1.0,
        );
        spawn_panel_metal_lines(p, atlas, images, panel2, 1.0);
        // Правая колонка на вкладке хоткеев скрыта (`:723`).
        if screen.tab != Tab::Hotkeys {
            let blend = col3_blend(screen.tab);
            widgets::spawn_skin_window(
                p,
                atlas,
                images,
                (panel3.0, panel3.1),
                (panel3.2, panel3.3),
                blend,
            );
            widgets::spawn_skin_head(
                p,
                atlas,
                images,
                (panel3.0, panel3.1 - SKIN_HEAD_OFFSET),
                panel3.2,
                blend,
            );
            spawn_panel_metal_lines(p, atlas, images, panel3, blend);
        }

        // Заголовок левой панели по центру её шапки (`:724`, `halMiddle`) —
        // ОТСУТСТВУЕТ на вкладке «Горячие клавиши»: там шапку целиком
        // занимают две кнопки подстраниц, а вызов `_gui_CreateText('thead',
        // …)` закомментирован (`showsettings.inc:1229`).
        if screen.tab != Tab::Hotkeys {
            let head = tab_header(&labels, screen.tab);
            let hw = fonts.text_width(widgets::CAPTION_FONT, head);
            p.spawn((
                widgets::caption(head),
                at(
                    panel2.0 + (panel2.2 - hw) / 2.0,
                    panel2.1 - SKIN_HEAD_OFFSET
                        + (head_h - fonts.char_height(widgets::CAPTION_FONT)) / 2.0,
                ),
            ));
        }

        // ---- содержимое вкладки ----
        match screen.tab {
            Tab::Sound => sound_tab(p, atlas, images, fonts, screen, &labels, panel2),
            Tab::Control => {
                // Заголовок правой колонки «Игровые настройки» (`:1030`) — он
                // есть только на вкладках с непустой правой панелью.
                let hw = fonts.text_width(widgets::CAPTION_FONT, &labels.gameplay_header);
                p.spawn((
                    widgets::caption(&labels.gameplay_header),
                    at(
                        panel3.0 + (panel3.2 - hw) / 2.0,
                        panel3.1 - SKIN_HEAD_OFFSET
                            + (head_h - fonts.char_height(widgets::CAPTION_FONT)) / 2.0,
                    ),
                ));
                control_tab(p, atlas, images, fonts, screen, &labels, panel2, panel3);
            }
            Tab::Video => {
                // Заголовок правой колонки «Качество» (`:753`) — есть только
                // на вкладках с непустой правой панелью.
                let hw = fonts.text_width(widgets::CAPTION_FONT, &labels.quality_header);
                p.spawn((
                    widgets::caption(&labels.quality_header),
                    at(
                        panel3.0 + (panel3.2 - hw) / 2.0,
                        panel3.1 - SKIN_HEAD_OFFSET
                            + (head_h - fonts.char_height(widgets::CAPTION_FONT)) / 2.0,
                    ),
                ));
                video_tab(
                    p,
                    atlas,
                    images,
                    fonts,
                    screen,
                    &labels,
                    resolutions,
                    physical,
                    panel2,
                    panel3,
                );
            }
            Tab::Hotkeys => hotkeys_tab(p, atlas, images, fonts, screen, &labels, panel2, head_h),
        }

        // ---- «Принять» / «Отмена» ----
        let (btn_w, btn_h) = atlas.size_or("btn.small.normal", (205.0, 45.0));
        let bottom_y = cy + MAIN_DY + MAIN_H / 2.0 - BUTTON_DY - btn_h;
        for (dx, text, click) in [
            (-BUTTON_DX, &labels.accept, SettingsClick::Accept),
            (BUTTON_DX, &labels.cancel, SettingsClick::Cancel),
        ] {
            p.spawn(at(cx + dx - btn_w / 2.0, bottom_y))
                .with_children(|c| {
                    widgets::spawn_button(
                        c,
                        atlas,
                        images,
                        fonts,
                        "btn.small",
                        &widgets::ButtonLabel::new(text),
                        click,
                    );
                });
        }
    });
    if let Some(dialog) = screen.dialog() {
        commands.spawn((ChildOf(mask), dialog));
    }
}

fn wrap_paragraph(fonts: &BitFonts, font: &str, text: &str, max_w: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let candidate = if line.is_empty() {
            word.to_string()
        } else {
            format!("{line} {word}")
        };
        if !line.is_empty() && fonts.text_width(font, &candidate) > max_w {
            lines.push(line);
            line = word.to_string();
        } else {
            line = candidate;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// Вкладка «Звук» (`showsettings.inc:980-1023`): чекбокс «Без звука» и пять
/// ползунков громкости. Правая колонка на этой вкладке пуста и полупрозрачна
/// (`:739`) — прозрачности у нас пока нет (долг pixel-сверки).
fn sound_tab(
    p: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    fonts: &BitFonts,
    screen: &SettingsScreen,
    labels: &Labels,
    panel: (f32, f32, f32, f32),
) {
    let (check_y, slider_ys) = sound_rows();
    spawn_check(
        p,
        atlas,
        images,
        fonts,
        (panel.0 + BASE_OFFSET_X + CHECKBOX_DX, panel.1 + check_y),
        Check::Mute,
        &labels.checks[0],
        screen,
    );
    spawn_sliders(
        p,
        atlas,
        images,
        panel,
        &Slider::SOUND,
        &slider_ys,
        &labels.sound_sliders,
        screen,
    );
}

/// Вкладка «Управление» (`showsettings.inc:1024-1163`): слева четыре ползунка
/// прокрутки, справа комбобокс «Скорость игры» и чекбоксы «Игровых настроек».
///
/// Долг: подсказок (`SetGUIElementHint`, `:1100, 1133, 1148`) экран не
/// показывает вовсе — тултипов у наших чекбоксов ещё нет. Тексты подсказок
/// известны и лежат в [`Check::label`] (при пустом `misc|*.HINT` оригинал
/// берёт полную подпись).
#[allow(clippy::too_many_arguments)] // сборка дерева: атлас, шрифты, две панели
fn control_tab(
    p: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    fonts: &BitFonts,
    screen: &SettingsScreen,
    labels: &Labels,
    panel2: (f32, f32, f32, f32),
    panel3: (f32, f32, f32, f32),
) {
    let (slider_ys, combo_y, check_ys) = control_rows();
    spawn_sliders(
        p,
        atlas,
        images,
        panel2,
        &Slider::CONTROL,
        &slider_ys,
        &labels.control_sliders,
        screen,
    );

    // ---- комбобокс «Скорость игры» ----
    let combo_x = panel3.0 + BASE_OFFSET_X;
    let combo_top = panel3.1 + combo_y;
    p.spawn((
        widgets::caption(&labels.game_speed),
        at(combo_x + COMBO_HINT_DX, combo_top - COMBO_HINT_DY),
    ));
    let items: Vec<String> = if screen.speed_open {
        labels.speeds.to_vec()
    } else {
        Vec::new()
    };
    let selected = (screen.draft.game.speed as usize).min(labels.speeds.len() - 1);
    p.spawn(at(combo_x, combo_top)).with_children(|c| {
        widgets::spawn_combobox(
            c,
            atlas,
            images,
            fonts,
            &widgets::ComboBox {
                background: crate::lobby::combo_background(0),
                width: COMBO_W,
                text: &labels.speeds[selected],
                items: &items,
                selected,
                // Список обязан лечь ПОВЕРХ панелей экрана: у корня экрана
                // свой глобальный слой (`SETTINGS_Z`), и умолчательные 30
                // спрятали бы раскрытый список под подложку.
                list_z: SETTINGS_Z + 1,
                ..default()
            },
            SettingsClick::SpeedField,
            |i| SettingsClick::SpeedPick(i as u8),
        );
    });

    // ---- чекбоксы правой колонки ----
    for (i, check) in Check::CONTROL.iter().enumerate() {
        spawn_check(
            p,
            atlas,
            images,
            fonts,
            (
                panel3.0 + BASE_OFFSET_X + CHECKBOX_DX,
                panel3.1 + check_ys[i],
            ),
            *check,
            &labels.checks[i + 1],
            screen,
        );
    }
}

/// Вкладка «Видео» (`showsettings.inc:746-849`, каталог §5.1-5.2). Правая
/// колонка короче оригинала на четыре пункта (текстуры, фильтрация,
/// шейдеры, отражения воды).
#[allow(clippy::too_many_arguments)]
fn video_tab(
    p: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    fonts: &BitFonts,
    screen: &SettingsScreen,
    labels: &Labels,
    resolutions: &[(u32, u32)],
    physical: UVec2,
    panel2: (f32, f32, f32, f32),
    panel3: (f32, f32, f32, f32),
) {
    let (combo_ys, check_ys) = video_rows();
    let combo_x = panel2.0 + BASE_OFFSET_X;
    let hint = |y: f32| at(combo_x + COMBO_HINT_DX, panel2.1 + y - COMBO_HINT_DY);
    let field = |y: f32| at(combo_x, panel2.1 + y);

    // ---- «Качество графики» (preset) ----
    let preset = Preset::current(&screen.draft.video);
    let mut preset_items: Vec<String> = Vec::new();
    if screen.preset_open {
        preset_items.extend(labels.presets.iter().cloned());
        if preset == Preset::Custom {
            preset_items.push(labels.preset_custom.clone());
        }
    }
    let preset_text = match preset {
        Preset::Low => &labels.presets[0],
        Preset::Medium => &labels.presets[1],
        Preset::High => &labels.presets[2],
        Preset::Custom => &labels.preset_custom,
    };
    let preset_selected = Preset::ORDER.iter().position(|&x| x == preset).unwrap_or(0);
    p.spawn((widgets::caption(&labels.preset_label), hint(combo_ys[0])));
    p.spawn(field(combo_ys[0])).with_children(|c| {
        widgets::spawn_combobox(
            c,
            atlas,
            images,
            fonts,
            &widgets::ComboBox {
                background: crate::lobby::combo_background(0),
                width: COMBO_W,
                text: preset_text,
                items: &preset_items,
                selected: preset_selected,
                list_z: SETTINGS_Z + 1,
                ..default()
            },
            SettingsClick::PresetField,
            |i| SettingsClick::PresetPick(Preset::ORDER[i.min(Preset::ORDER.len() - 1)]),
        );
    });

    // ---- «Разрешение» ----
    // Фактический размер клиентской области, в том числе при отказе ОС
    // от запрошенного режима и при масштабе рабочего стола выше 100%.
    let selectable = screen.draft.video.display_mode != DisplayMode::WindowedFullscreen
        && !resolutions.is_empty();
    let res_text = format!("{} x {}", physical.x, physical.y);
    let res_selected = resolutions
        .iter()
        .position(|&r| r == (physical.x, physical.y))
        .unwrap_or(resolutions.len());
    let res_items: Vec<String> = if selectable && screen.resolution_open {
        resolutions
            .iter()
            .map(|(w, h)| format!("{w} x {h}"))
            .collect()
    } else {
        Vec::new()
    };
    p.spawn((
        widgets::caption(&labels.resolution_label),
        hint(combo_ys[1]),
    ));
    p.spawn(field(combo_ys[1])).with_children(|c| {
        widgets::spawn_combobox(
            c,
            atlas,
            images,
            fonts,
            &widgets::ComboBox {
                background: crate::lobby::combo_background(1),
                width: COMBO_W,
                enabled: selectable,
                arrow: selectable,
                text: &res_text,
                items: &res_items,
                selected: res_selected,
                list_z: SETTINGS_Z + 1,
                visible: 9,
                ..default()
            },
            SettingsClick::ResolutionField,
            |i| SettingsClick::ResolutionPick(resolutions.get(i).copied()),
        );
    });

    // ---- «Режим дисплея» ----
    let display = screen.draft.video.display_mode;
    let display_selected = DisplayMode::ORDER
        .iter()
        .position(|&x| x == display)
        .unwrap_or(0);
    let display_items: Vec<String> = if screen.display_open {
        labels.displays.to_vec()
    } else {
        Vec::new()
    };
    p.spawn((widgets::caption(&labels.display_label), hint(combo_ys[2])));
    p.spawn(field(combo_ys[2])).with_children(|c| {
        widgets::spawn_combobox(
            c,
            atlas,
            images,
            fonts,
            &widgets::ComboBox {
                background: crate::lobby::combo_background(2),
                width: COMBO_W,
                text: &labels.displays[display_selected],
                items: &display_items,
                selected: display_selected,
                list_z: SETTINGS_Z + 1,
                ..default()
            },
            SettingsClick::DisplayField,
            |i| SettingsClick::DisplayPick(DisplayMode::ORDER[i.min(DisplayMode::ORDER.len() - 1)]),
        );
    });

    // ---- чекбоксы левой колонки: VSync, Фиксация мыши ----
    spawn_check(
        p,
        atlas,
        images,
        fonts,
        (combo_x + CHECKBOX_DX, panel2.1 + check_ys[0]),
        Check::VSync,
        &labels.vsync_text,
        screen,
    );
    spawn_check(
        p,
        atlas,
        images,
        fonts,
        (combo_x + CHECKBOX_DX, panel2.1 + check_ys[1]),
        Check::ClipMouse,
        &labels.clip_mouse_text,
        screen,
    );
    spawn_check(
        p,
        atlas,
        images,
        fonts,
        (combo_x + CHECKBOX_DX, panel2.1 + check_ys[2]),
        Check::FreeZoom,
        &labels.free_zoom_text,
        screen,
    );
    if screen.draft.video.free_zoom {
        p.spawn((
            widgets::caption("Может снизить FPS"),
            at(combo_x, panel2.1 + check_ys[2] + STEP_CHECKBOX),
        ));
    }

    // ---- правая колонка «Качество»: разрешение карты теней + «Тени» ----
    let (q_combo_y, q_check_y) = video_quality_rows();
    let quality_x = panel3.0 + BASE_OFFSET_X;
    let shadow_selected = ShadowMap::ORDER
        .iter()
        .position(|&x| x == screen.draft.video.shadow_map)
        .unwrap_or(0);
    let shadow_items: Vec<String> = if screen.shadow_map_open {
        labels.shadow_map_items.to_vec()
    } else {
        Vec::new()
    };
    p.spawn((
        widgets::caption(&labels.shadow_map_label),
        at(
            quality_x + COMBO_HINT_DX,
            panel3.1 + q_combo_y - COMBO_HINT_DY,
        ),
    ));
    p.spawn(at(quality_x, panel3.1 + q_combo_y))
        .with_children(|c| {
            widgets::spawn_combobox(
                c,
                atlas,
                images,
                fonts,
                &widgets::ComboBox {
                    background: crate::lobby::combo_background(3),
                    width: COMBO_W,
                    text: &labels.shadow_map_items[shadow_selected],
                    items: &shadow_items,
                    selected: shadow_selected,
                    list_z: SETTINGS_Z + 1,
                    ..default()
                },
                SettingsClick::ShadowMapField,
                |i| {
                    SettingsClick::ShadowMapPick(
                        ShadowMap::ORDER[i.min(ShadowMap::ORDER.len() - 1)],
                    )
                },
            );
        });
    for (index, check) in [Check::ShadowEnabled, Check::Ssao, Check::Fxaa]
        .into_iter()
        .enumerate()
    {
        spawn_check(
            p,
            atlas,
            images,
            fonts,
            (
                quality_x + CHECKBOX_DX,
                panel3.1 + q_check_y + STEP_CHECKBOX * index as f32,
            ),
            check,
            &labels.quality_checks[index],
            screen,
        );
    }
}

/// Вкладка «Горячие клавиши» (N-C20d, §8): шапка панели — две кнопки
/// подстраниц вместо обычного заголовка (`showsettings.inc:1229` — вызов
/// `_gui_CreateText('thead', …)` закомментирован), тело — одна из двух
/// подстраниц (§8.1).
#[allow(clippy::too_many_arguments)] // сборка дерева: атлас, шрифты, панель, шапка
fn hotkeys_tab(
    p: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    fonts: &BitFonts,
    screen: &SettingsScreen,
    labels: &Labels,
    panel2: (f32, f32, f32, f32),
    head_h: f32,
) {
    // ---- кнопки подстраниц (`showsettings.inc:1167-1179`) ----
    let head_y = panel2.1 - SKIN_HEAD_OFFSET;
    let (_, btn_h) = atlas.size_or("btn.small.normal", (205.0, 45.0));
    let btn_center_y = head_y + (head_h - btn_h) / 2.0;
    for (dx, page, text) in [
        (
            180.0,
            HotkeyPage::Changeable,
            &labels.hotkey_page_changeable,
        ),
        (370.0, HotkeyPage::Fixed, &labels.hotkey_page_fixed),
    ] {
        p.spawn(at(panel2.0 + dx, btn_center_y)).with_children(|c| {
            widgets::spawn_button_checked(
                c,
                atlas,
                images,
                fonts,
                "btn.small",
                &widgets::ButtonLabel::new(text),
                screen.hotkey_page == page,
                SettingsClick::HotkeyPage(page),
            );
        });
    }

    // showsettings.inc:1184–1200,1206–1214,1328–1333. Высота слоя
    // фиксированных клавиш — высота текста, таблицы — конечная posY.
    let fixed = screen.hotkey_page == HotkeyPage::Fixed;
    let lines = if fixed {
        hotkey_fixed_lines(fonts, &labels.hotkey_constant_text, panel2.2)
    } else {
        Vec::new()
    };
    let rows = if fixed { Vec::new() } else { hotkey_rows() };
    let (height, step) = if fixed {
        let step = fonts.char_height(widgets::TOOLTIP_FONT).max(1.0);
        (lines.len() as f32 * step, step)
    } else {
        (
            HOTKEY_TABLE_Y0 + rows.len() as f32 * HOTKEY_TABLE_STEP,
            HOTKEY_TABLE_STEP,
        )
    };
    // _gui_AddScroller получает высоту панели + 7 + 14, уменьшает
    // на две стрелки (gui.script:736,752–753). Tag не устанавливается.
    let arrow = atlas
        .size_or(widgets::SCROLLER_BTN_UP, widgets::SCROLLER_ARROW_SIZE)
        .1;
    let down = atlas
        .size_or(widgets::SCROLLER_BTN_DOWN, widgets::SCROLLER_ARROW_SIZE)
        .1;
    let track_h = panel2.3 + SCROLLER_DY - 2.0 * down;
    let scroll = height > track_h + 2.0 * arrow;
    let bar = widgets::ScrollBar {
        visible: scroll,
        tag: 0.0,
        height: track_h,
        arrow,
        thumb: atlas
            .size_or(widgets::SCROLLER_BTN, widgets::SCROLLER_THUMB_SIZE)
            .1,
    };
    // Фон ловит колесо над свободным местом. Строки и обе стрелки
    // принадлежат слою, поэтому путь вверх работает и с кнопок.
    p.spawn((
        FocusPolicy::Block,
        Node {
            width: Val::Px(panel2.2),
            height: Val::Px(panel2.3),
            overflow: Overflow::clip_y(),
            ..at(panel2.0, panel2.1)
        },
    ))
    .with_children(|viewport| {
        viewport
            .spawn((
                HotkeyLayer,
                widgets::ScrollLayer {
                    parent: "backsettings",
                    height,
                    viewport: panel2.3,
                    vertical: Some(bar),
                    horizontal: None,
                },
                widgets::LayerPosition(screen.hotkey_scroll),
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..at(0.0, 0.0)
                },
            ))
            .with_children(|layer| {
                layer
                    .spawn((
                        widgets::LayerContent,
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(height),
                            ..at(0.0, 0.0)
                        },
                    ))
                    .with_children(|p| {
                        if fixed {
                            for (i, line) in lines.iter().enumerate() {
                                if !line.is_empty() {
                                    p.spawn((
                                        crate::bitfont::BitText::new(
                                            widgets::TOOLTIP_FONT,
                                            line,
                                            widgets::CAPTION_COLOR,
                                        ),
                                        at(HOTKEY_TEXT_X, HOTKEY_TEXT_Y0 + i as f32 * step),
                                    ));
                                }
                            }
                        } else {
                            hotkey_table_page(p, atlas, images, fonts, screen, &rows);
                        }
                    });
                if scroll {
                    widgets::spawn_scroller(
                        layer,
                        atlas,
                        images,
                        (panel2.2 + SCROLLER_DX, SCROLLER_DY),
                        track_h,
                        0.0,
                        widgets::LayerStep(-step),
                        widgets::LayerStep(step),
                    );
                }
            });
    });
}

#[derive(Component)]
pub struct HotkeyLayer;

fn hotkey_table_page(
    p: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    fonts: &BitFonts,
    screen: &SettingsScreen,
    rows: &[&'static str],
) {
    let (_, btn_h) = atlas.size_or("btn.small.normal", (205.0, 45.0));
    for (i, action) in rows.iter().enumerate() {
        let action = *action;
        let y = HOTKEY_TABLE_Y0 + (i as f32) * HOTKEY_TABLE_STEP;
        let label = hotkey_label(atlas, action);
        // НЕ ширина рендера подписи: `_gui_CreateText` строки заведена с
        // явной шириной бокса 330 (`showsettings.inc:1319,1327`,
        // `GetGUIElementWidth(elmtexthnd)` отдаёт КОНФИГУРАЦИОННУЮ ширину
        // элемента, а не фактическую ширину текста) — кнопка клавиши сидит
        // на фиксированном отступе от начала строки НЕЗАВИСИМО от длины
        // подписи, что и видно на кадре: колонка кнопок идёт ровно, хотя
        // подписи разной длины.
        let label_w = HOTKEY_LABEL_W;
        p.spawn((
            widgets::caption(&label),
            at(
                HOTKEY_TABLE_X,
                y + (btn_h - fonts.char_height(widgets::CAPTION_FONT)) / 2.0,
            ),
        ));
        let entry = hotkeys::HOTKEYS_CFG.iter().find(|e| e.action == action);
        let (key, alt) = entry
            .map(|e| hotkeys::effective_binding(e, &screen.draft.hotkeys))
            .unwrap_or_default();
        // Кнопка, ждущая клавишу, держит ПРЕЖНЮЮ подпись без изменений —
        // буквально как у оригинала: клик только переключает
        // `SetGUIEventStateOnKeyDown`, экран не перерисовывается до самого
        // разбора нажатия (`ExecuteState('ShowSettings')` вызывается уже
        // ПОСЛЕ, `hotkeysettings.inc:262, 289`), визуального «ожидания» нет
        // вовсе.
        p.spawn(at(HOTKEY_TABLE_X + label_w + HOTKEY_KEY_GAP, y))
            .with_children(|c| {
                widgets::spawn_button(
                    c,
                    atlas,
                    images,
                    fonts,
                    "btn.small",
                    &widgets::ButtonLabel::new(&key),
                    (
                        SettingsClick::HotkeyMain(action),
                        HotkeyKeyButton { action, alt: false },
                    ),
                );
            });
        p.spawn(at(HOTKEY_ALT_X, y)).with_children(|c| {
            widgets::spawn_button(
                c,
                atlas,
                images,
                fonts,
                "btn.small",
                &widgets::ButtonLabel::new(&alt),
                (
                    SettingsClick::HotkeyAlt(action),
                    HotkeyKeyButton { action, alt: true },
                ),
            );
        });
    }
}

/// Полоса прокрутки колонки-2 (`_gui_AddScroller(elmCol2Scroller,
/// gc_halParentRight, gc_valParentTop, 2-20, 17+4, 0, scrollerheight+14,
/// true)`, `showsettings.inc:1214`, и сам скроллер — `gui.script:726-820`).
///
/// Числа оригинала: дорожка шириной `scroller.tile` (21 px) левым краем на
/// `правый край панели − 18`, верх на `верх панели + 21`, высота — до нижнего
/// края панели (`iheight = height − scroller.btn.down.height*2 =
/// (bgH+21) − 42`); стрелки 22×21 вылезают над дорожкой и под ней; бегунок
/// `scroller.btn` 18×29 ФИКСИРОВАННОГО размера ездит по дорожке.
///
/// До N-C135 здесь стоял плоский прямоугольник цвета [`widgets::CAPTION_COLOR`]
/// — на кадре он читался светлой полосой, которой в оригинале нет.
const SCROLLER_DX: f32 = -18.0;
const SCROLLER_DY: f32 = 21.0;

/// Столбик ползунков с подписями над ними (`showsettings.inc:995-1022`,
/// `:1034-1054` — обе вкладки строят их одинаково).
#[allow(clippy::too_many_arguments)] // сборка дерева: атлас, шрифты, панель
fn spawn_sliders(
    p: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    panel: (f32, f32, f32, f32),
    sliders: &[Slider],
    ys: &[f32],
    labels: &[String],
    screen: &SettingsScreen,
) {
    let ((line_w, _), (btn_w, _)) = widgets::slider_sizes(atlas);
    for (i, slider) in sliders.iter().enumerate() {
        let x = panel.0 + BASE_OFFSET_X + SLIDER_DX;
        let y = panel.1 + ys[i];
        // Подпись над ползунком: `(4 − cSliderXOffset, −27 + 8)` (`:998`).
        p.spawn((
            widgets::caption(&labels[i]),
            at(x + 4.0 - SLIDER_DX, y - SLIDER_HINT_DY + SLIDER_HINT_PAD),
        ));
        widgets::spawn_slider(
            p,
            atlas,
            images,
            (x, y),
            slider.get(&screen.draft),
            SliderTrack {
                slider: *slider,
                line_w,
                btn_w,
            },
            SliderHandle {
                slider: *slider,
                line_w,
                btn_w,
            },
        );
    }
}

/// Один чекбокс экрана в абсолютной позиции.
#[allow(clippy::too_many_arguments)] // сборка дерева: атлас, шрифты, позиция
fn spawn_check(
    p: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    fonts: &BitFonts,
    pos: (f32, f32),
    check: Check,
    label: &str,
    screen: &SettingsScreen,
) {
    p.spawn(at(pos.0, pos.1)).with_children(|c| {
        widgets::spawn_optional_checkbox(
            c,
            atlas,
            images,
            fonts,
            label,
            check.get(&screen.draft),
            check.enabled(&screen.draft).then(|| {
                (
                    SettingsClick::Check(check),
                    crate::hint::GuiHint::Explicit(label.to_owned()),
                )
            }),
        );
    });
}

/// Все подписи экрана, прочитанные из локали игры ДО построения дерева.
struct Labels {
    tabs: [String; 4],
    set_default: String,
    accept: String,
    cancel: String,
    /// Подписи чекбоксов В ПОРЯДКЕ: сначала «Без звука», затем
    /// [`Check::CONTROL`]. У двух последних — КОРОТКИЙ вариант `misc|*.SHORT`
    /// (`showsettings.inc:1132, 1147`).
    checks: [String; 5],
    sound_header: String,
    video_header: String,
    control_header: String,
    gameplay_header: String,
    hotkeys_header: String,
    /// Заголовок правой колонки вкладки «Видео» (`gui|settings.text.quality`).
    quality_header: String,
    sound_sliders: [String; 5],
    control_sliders: [String; 4],
    game_speed: String,
    speeds: [String; 3],
    /// Подпись комбобокса «Качество графики» (`gui|settings.text.graphicsquality`,
    /// оригинал зовёт переменную `cTextPreset`).
    preset_label: String,
    /// Пункты «Низкое/Среднее/Высокое» (`GUI.SET.LOW/MEDIUM/HIGH`).
    presets: [String; 3],
    /// «Пользовательское» (`gui|settings.text.presetcustom`) — виден только
    /// когда текущие значения не совпали ни с одним пресетом.
    preset_custom: String,
    /// Подпись комбобокса «Разрешение» (`gui|settings.text.resolution`).
    resolution_label: String,
    /// Подпись комбобокса «Режим дисплея» (`CFG.PROFILE.DISPLAYMODE`).
    display_label: String,
    /// Пункты в порядке [`DisplayMode::ORDER`]: полный экран, окно,
    /// окно-полный экран (`config.res:328-353`).
    displays: [String; 3],
    /// Текст чекбокса «Вертикальная синхронизация».
    vsync_text: String,
    /// Текст чекбокса «Фиксация мыши в окне».
    clip_mouse_text: String,
    free_zoom_text: String,
    /// Подпись комбобокса «Разрешение карты теней».
    shadow_map_label: String,
    /// Пункты в порядке [`ShadowMap::ORDER`]: 1024/2048/4096 — числа, не
    /// локализуются (`config.res:560-574` хранит их как строки значений, а
    /// не ключи локали).
    shadow_map_items: [String; 3],
    /// Тени, SSAO, FXAA.
    quality_checks: [String; 3],

    /// Кнопки подстраниц (§8, тег 115/116): «Фиксированные», «Изменяемые».
    hotkey_page_fixed: String,
    hotkey_page_changeable: String,
    /// Текст подстраницы «Фиксированные» (`new|hotkeys.constant`) —
    /// многострочный, [`HudAtlasRes::new_text_multiline`].
    hotkey_constant_text: String,
}

impl Labels {
    fn read(atlas: &HudAtlasRes) -> Self {
        let slider_label = |s: &Slider| {
            let (key, fallback) = s.label();
            atlas.tools_text(key, fallback)
        };
        let sound_sliders = Slider::SOUND.map(|s| slider_label(&s));
        let control_sliders = Slider::CONTROL.map(|s| slider_label(&s));
        // Подпись чекбокса: короткая, если она есть, иначе полная.
        let check_label = |c: &Check| match c.short() {
            Some((key, fallback)) => atlas.misc_text(key, fallback),
            None => {
                let (table, key, fallback) = c.label();
                atlas.table_text(table, key, fallback)
            }
        };
        let mut checks = std::array::from_fn(|_| String::new());
        checks[0] = check_label(&Check::Mute);
        for (i, c) in Check::CONTROL.iter().enumerate() {
            checks[i + 1] = check_label(c);
        }
        // Строки списка скорости — `CFG.VALUE.GAMESPEED.<0..2>`
        // (`config.res:1064-1077`, `tools.txt:199-203`).
        let speed_fallback = ["Обычная", "Быстрая", "Очень быстрая"];
        let speeds = std::array::from_fn(|i| {
            atlas.tools_text(&format!("CFG.VALUE.GAMESPEED.{i}"), speed_fallback[i])
        });
        Labels {
            tabs: [
                atlas.gui_text("settings.tab.video", "Видео"),
                atlas.gui_text("settings.tab.sound", "Звук"),
                atlas.gui_text("settings.tab.control", "Управление"),
                atlas.new_text("settings.hotkeys", "Горячие клавиши"),
            ],
            set_default: atlas.tools_text("GUI.SET.DEFAULT.INTERFACE", "По умолчанию"),
            accept: atlas.tools_text("CFG.BTN.ACCEPT", "Принять"),
            cancel: atlas.tools_text("CFG.BTN.CANCEL", "Отмена"),
            checks,
            sound_header: atlas.gui_text("settings.text.soundsettings", "Настройки звука"),
            video_header: atlas.gui_text("settings.text.screen", "Экран"),
            control_header: atlas.gui_text("settings.text.control", "Управление"),
            gameplay_header: atlas.gui_text("settings.text.gameplay", "Игровые настройки"),
            hotkeys_header: atlas.new_text("settings.hotkeys", "Горячие клавиши"),
            quality_header: atlas.gui_text("settings.text.quality", "Качество"),
            sound_sliders,
            control_sliders,
            game_speed: atlas.tools_text("CFG.PROFILE.GAMESPEED", "Скорость игры"),
            speeds,
            preset_label: atlas.gui_text("settings.text.graphicsquality", "Качество графики"),
            presets: [
                atlas.tools_text("GUI.SET.LOW", "Низкое"),
                atlas.tools_text("GUI.SET.MEDIUM", "Среднее"),
                atlas.tools_text("GUI.SET.HIGH", "Высокое"),
            ],
            preset_custom: atlas.gui_text("settings.text.presetcustom", "Пользовательское"),
            resolution_label: atlas.gui_text("settings.text.resolution", "Разрешение"),
            display_label: atlas.tools_text("CFG.PROFILE.DISPLAYMODE", "Режим дисплея"),
            displays: [
                atlas.tools_text("CFG.PROFILE.DISPLAYMODE.FULLSCREEN", "Полный экран"),
                atlas.tools_text("CFG.PROFILE.DISPLAYMODE.WINDOW", "Окно"),
                atlas.tools_text(
                    "CFG.PROFILE.DISPLAYMODE.WINDOWEDFULLSCREEN",
                    "Окно (во весь экран)",
                ),
            ],
            vsync_text: atlas.tools_text("CFG.PROFILE.VSYNCMODE", "Вертикальная синхронизация"),
            free_zoom_text: check_label(&Check::FreeZoom),
            clip_mouse_text: atlas.gui_text("settings.text.clampingmouse", "Фиксация мыши в окне"),
            shadow_map_label: atlas
                .tools_text("CFG.PROFILE.SHADOWMAPRESOLUTION", "Разрешение карты теней"),
            shadow_map_items: ShadowMap::ORDER.map(|s| s.texels().to_string()),
            quality_checks: [Check::ShadowEnabled, Check::Ssao, Check::Fxaa]
                .map(|c| check_label(&c)),

            hotkey_page_fixed: atlas.new_text("settings.hotkey.constant", "Фиксированные"),
            hotkey_page_changeable: atlas.new_text("settings.hotkey.customizable", "Изменяемые"),
            hotkey_constant_text: atlas.new_text_multiline("hotkeys.constant", ""),
        }
    }
}

fn tab_header(l: &Labels, tab: Tab) -> &str {
    match tab {
        Tab::Video => &l.video_header,
        Tab::Sound => &l.sound_header,
        Tab::Control => &l.control_header,
        Tab::Hotkeys => &l.hotkeys_header,
    }
}

// ======================================================================
// Системы
// ======================================================================

/// «Принять» целиком: черновик в хранилище и хранилище на диск
/// (`_profile_SaveUserProfile`, `eventsettings.inc:701`). Файл не записался —
/// строка в журнал: терять экран из-за диска незачем.
fn accept_and_save(screen: &mut SettingsScreen, store: &mut SettingsStore) {
    if screen.window.waiting() {
        return;
    }
    screen.accept(store);
    if let Err(e) = save(store) {
        warn!("настройки не записались: {e:#}");
    }
}

/// Экран ЗАКРЫТ — условие запуска игровых систем, которые читают клавиатуру
/// напрямую (`gbool_gui_ignoreonshortcut`, `eventsettings.inc:14`,
/// `onshortcut.inc:4-5`). Те, что уже спрашивают `UiHover::modal`, гейтятся
/// сами: [`crate::resbar::hover`] поднимает флаг на открытом экране.
pub fn is_closed(screen: Res<SettingsScreen>) -> bool {
    !screen.open
}

/// Кнопки экрана: вкладки, «По умолчанию», «Принять», «Отмена», чекбокс мьюта.
///
/// При открытом диалоге клики обрабатывает только [`keys`].
pub fn buttons(
    interactions: Query<(&Interaction, &SettingsClick), Changed<Interaction>>,
    mut screen: ResMut<SettingsScreen>,
    mut store: ResMut<SettingsStore>,
    time: Res<Time<Real>>,
) {
    let _s = crate::perfprobe::span("  наст: хвост");
    if !screen.open || screen.dialog().is_some() {
        return;
    }
    for (it, click) in &interactions {
        if *it != Interaction::Pressed {
            continue;
        }

        match click {
            SettingsClick::Tab(tab) => screen.set_tab(*tab),
            SettingsClick::Default => screen.set_defaults(),
            SettingsClick::Accept => accept_and_save(&mut screen, &mut store),
            SettingsClick::Cancel => screen.cancel(&store),
            SettingsClick::Check(check) => {
                // Тумблер черновика; `bprocess` у звука пересчитывается сам
                // ([`SoundSettings::world_enabled`], `eventsettings.inc:627`).
                //
                // Дерево здесь НЕ пересобирается: картинку чекбокса
                // переключает [`crate::widgets::checkbox_toggle`] по тому же
                // клику. Пересборка стоила бы двойного срабатывания — Bevy
                // держит `Pressed` всё удержание ЛКМ (CLAUDE.md), и свежий
                // чекбокс под курсором получил бы нажатие ещё раз.
                let preset = Preset::current(&screen.draft.video);
                check.toggle(&mut screen.draft);
                if Preset::current(&screen.draft.video) != preset {
                    // sync обновит подпись пресета после отпускания ЛКМ.
                    screen.rev += 1;
                }
            }
            SettingsClick::SpeedField => screen.toggle_speed_list(),
            SettingsClick::SpeedPick(i) => screen.pick_speed(*i),
            SettingsClick::PresetField => screen.toggle_preset_list(),
            SettingsClick::PresetPick(preset) => screen.pick_preset(*preset),
            SettingsClick::ResolutionField => screen.toggle_resolution_list(),
            SettingsClick::ResolutionPick(value) => {
                screen.pick_resolution(*value, time.elapsed_secs());
            }

            SettingsClick::DisplayField => screen.toggle_display_list(),
            SettingsClick::DisplayPick(mode) => screen.pick_display(*mode),
            SettingsClick::ShadowMapField => screen.toggle_shadow_map_list(),
            SettingsClick::ShadowMapPick(size) => screen.pick_shadow_map(*size),
            SettingsClick::HotkeyPage(page) => screen.set_hotkey_page(*page),
            SettingsClick::HotkeyMain(action) => screen.start_hotkey_edit(action, false),
            SettingsClick::HotkeyAlt(action) => screen.start_hotkey_edit(action, true),
        }
    }
}

/// Escape и Enter экрана (`eventsettings.inc:677-690`): Escape = «Отмена»,
/// Enter = «Принять».
///
/// Пока висит модалка §11, оба хоткея переадресуются ЕЙ, а не экрану
/// (`EventModalMessage` роутит `gc_gui_hotkey_btnEnter` на первую кнопку
/// диалога — «Принять», `btnEscape` на вторую — «Отменить»,
/// `eventmodalmessage.inc:26-44`): экран настроек снизу их не видит вовсе.
///
/// Клавиша при этом СЪЕДАЕТСЯ (`clear_just_pressed`) — ровно то, что делает
/// оригинал: видимый модальный экран перехватывает шорткат и выходит из
/// `OnShortcut` до разбора клавиш (`onshortcut.inc:157-191`). Без этого один
/// Escape закрыл бы и настройки, и меню матча под ними — а оригинал меню
/// оставляет открытым (`eventsettings.inc:791-797` возвращает ему маску,
/// значит оно живо). Съедание делает результат независимым от того, кто в
/// кадре отработал раньше; порядок в `main.rs` закреплён ЕЩЁ И явно
/// (`pause::toggle.after(settings::keys)`).
pub fn keys(
    mut clicks: crate::modal::Clicks,
    mut keyboard: ResMut<ButtonInput<KeyCode>>,
    mut screen: ResMut<SettingsScreen>,
    mut store: ResMut<SettingsStore>,
) {
    let _s = crate::perfprobe::span("  наст: хвост");
    let released = clicks.released_keys(&keyboard);
    if !screen.open {
        return;
    }
    if let Some(dialog) = screen.dialog() {
        use crate::modal::Tag;
        match clicks.answer(dialog, released) {
            Some(Tag::ResolutionApprove) => screen.approve_resolution(),
            Some(Tag::ResolutionRevert) => screen.revert_resolution(),
            Some(Tag::Close) => screen.close_hotkey_conflict(),
            _ => {}
        }
        return;
    }
    if keyboard.just_pressed(KeyCode::Escape) {
        screen.cancel(&store);
        keyboard.clear_just_pressed(KeyCode::Escape);
    } else if keyboard.just_pressed(KeyCode::Enter) || keyboard.just_pressed(KeyCode::NumpadEnter) {
        accept_and_save(&mut screen, &mut store);
        keyboard.clear_just_pressed(KeyCode::Enter);
        keyboard.clear_just_pressed(KeyCode::NumpadEnter);
    }
}

/// Автооткат по таймеру (§11 п.6, `doprogress.inc:589-593`): молчание 10
/// секунд после показа модалки — тоже ответ, «Отменить изменения». Реальные
/// часы не замедляются вслед за игровым временем при просадке частоты кадров.
pub fn resolution_timeout(mut screen: ResMut<SettingsScreen>, time: Res<Time<Real>>) {
    let _s = crate::perfprobe::span("  наст: хвост");
    if !screen.open {
        return;
    }
    if let Some(confirm) = screen.resolution_confirm {
        if time.elapsed_secs() - confirm.shown_at > 10.0 {
            screen.revert_resolution();
        }
    }
}

/// Линия и выступающий бегунок захватывают одну и ту же настройку.
/// В eventsettings.inc:358 elmName = Settings, поэтому въезд с зажатой
/// кнопкой не захватывает линию (misc.script:1929–1940).
pub fn slider_drag(
    mouse: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    tracks: Query<(
        &SliderTrack,
        &ComputedNode,
        &UiGlobalTransform,
        &InheritedVisibility,
    )>,
    handles: Query<(
        &SliderHandle,
        &ComputedNode,
        &UiGlobalTransform,
        &InheritedVisibility,
    )>,
    mut screen: ResMut<SettingsScreen>,
) {
    let _s = crate::perfprobe::span("  наст: хвост");
    if !screen.open {
        return;
    }
    let down = mouse.just_pressed(MouseButton::Left);
    let held = mouse.pressed(MouseButton::Left);
    // onmousemove.inc:36–58. Сброс работает и за пределами окна.
    if !held || mouse.just_released(MouseButton::Left) || screen.dialog().is_some() {
        screen.drag = None;
    }
    if screen.dialog().is_some() || (!down && screen.drag.is_none()) {
        return;
    }
    let Some(window) = windows.iter().next() else {
        screen.drag = None;
        return;
    };
    let Some(cursor) = window.physical_cursor_position() else {
        return;
    };
    let active = screen.drag.or_else(|| {
        tracks
            .iter()
            .find(|(_, node, tf, vis)| vis.get() && widgets::rect_hit(node, tf, cursor))
            .map(|(track, ..)| track.slider)
            .or_else(|| {
                handles
                    .iter()
                    .find(|(_, node, tf, vis)| vis.get() && widgets::rect_hit(node, tf, cursor))
                    .map(|(handle, ..)| handle.slider)
            })
    });
    let Some(active) = active else {
        return;
    };
    let Some((track, node, tf, _)) = tracks
        .iter()
        .find(|(t, _, _, vis)| t.slider == active && vis.get())
    else {
        screen.drag = None;
        return;
    };
    // Быстрый клик за один кадр обновляет значение без продолжения захвата.
    screen.drag = held.then_some(active);
    let left = tf.transform_point2(-node.size() * 0.5).x;
    let dpi = widgets::dpi_scale(window.physical_height() as f32);
    // В скриптах найден только сброс dragX (onmousemove.inc:50).
    let value = widgets::slider_value_at(cursor.x - left, track.line_w, track.btn_w, 0.0, dpi);
    // Значение применяется К ЧЕРНОВИКУ; звук слышен сразу, а скорости
    // прокрутки — только после «Принять» ([`apply`]).
    active.set(&mut screen.draft, value);
}

/// Позиция бегунка по значению черновика — без пересборки дерева: тянуть
/// ползунок значит менять число каждый кадр.
pub fn slider_positions(
    screen: Res<SettingsScreen>,
    mut handles: Query<(&SliderHandle, &mut Node)>,
) {
    let _s = crate::perfprobe::span("  наст: хвост");
    if !screen.open {
        return;
    }
    for (h, mut node) in &mut handles {
        let want = Val::Px(widgets::slider_button_x(
            h.slider.get(&screen.draft),
            h.line_w,
            h.btn_w,
        ));
        if node.left != want {
            node.left = want;
        }
    }
}

/// Применение настроек к «движку»: громкости берутся из ЧЕРНОВИКА, пока экран
/// открыт (оригинал двигает ползунок — звук меняется сразу,
/// `eventsettings.inc:363-399`), и из хранилища, когда закрыт (там же —
/// общий хвост `:741-804` применяет `gProfile`, то есть откатывает «Отмену»).
///
/// По тому же правилу применяется «Подсветка воинов»: её обработчик зовёт
/// `SetHighlightRenderSettings` прямо из `gProfileTmp`
/// (`eventsettings.inc:634-641`), а общий хвост выхода — из `gProfile`
/// (`:755`), то есть «Отмена» откатывает и её.
///
/// Скорости прокрутки и «Игровые настройки» применяются ТОЛЬКО из хранилища:
/// их обработчики правят лишь `gProfileTmp` (`:400-403`, `:629-657`), а
/// потребители читают `gProfile` (`oncamera.inc:10-11`,
/// `onshortcut.inc:562`, `doprogress.inc:524`).
pub fn apply(
    screen: Res<SettingsScreen>,
    store: Res<SettingsStore>,
    mut sound: ResMut<SoundSettings>,
    mut scroll: ResMut<ScrollProfile>,
    mut brush: ResMut<BrushSettings>,
    mut game: ResMut<GameOptions>,
) {
    let _s = crate::perfprobe::span("  наст: apply");
    let (want_sound, want_brush) = if screen.open {
        (screen.draft.sound, screen.draft.brush)
    } else {
        (store.sound, store.brush)
    };
    if *sound != want_sound {
        *sound = want_sound;
    }
    if *brush != want_brush {
        *brush = want_brush;
    }
    if *scroll != store.scroll {
        *scroll = store.scroll;
    }
    if *game != store.game {
        *game = store.game;
    }
}

/// Применение вкладки «Видео» к движку — тот же принцип черновик/хранилище,
/// что у [`apply`]: оригинал применяет разрешение/режим/vsync/тени вживую по
/// каждому клику (`eventsettings.inc` §5.1-5.2), у нас один системный кадр
/// не отличит «клик» от «конца кадра», поэтому применяем каждый раз.
///
/// `shadow_map` (разрешение карты теней) сюда НАРОЧНО не входит — см. долг
/// в шапке модуля и документацию [`VideoOptions::shadow_map`].
#[allow(clippy::too_many_arguments)] // настройки стенда отдельно от профиля
pub fn apply_video(
    mut screen: ResMut<SettingsScreen>,
    store: Res<SettingsStore>,
    overrides: Option<Res<crate::perfprobe::VideoOverrides>>,
    mut windows: Query<(Entity, &mut Window, &mut CursorOptions), With<PrimaryWindow>>,
    mut lights: Query<&mut DirectionalLight>,
    monitors: DisplayMonitor,
    mut original: Local<Option<(Entity, VideoMode)>>,
    mut pointer: Option<ResMut<crate::pointer::PointerAvailability>>,
    _main_thread: bevy::ecs::system::NonSendMarker,
) {
    let _s = crate::perfprobe::span("  наст: apply-видео");
    let mut want = if screen.open {
        screen.draft.video
    } else {
        store.video
    };
    // Как при создании окна. Подменяем только локальную копию и ДО
    // обработки fullscreen, чтобы CR_WINDOW=window допускал внешний ресайз.
    let display_override = overrides.as_ref().and_then(|o| o.display);
    if let Some(display) = display_override {
        want.display_mode = display;
    }
    if let Ok((entity, mut window, mut cursor)) = windows.single_mut() {
        let open = screen.open;
        if let Some(size) =
            screen
                .window
                .apply(entity, &mut window, want, open, display_override.is_some())
        {
            screen.draft.video.window_resolution = Some(size);
        }
        if screen.resolution_confirm.is_some()
            && want.resolution.is_some_and(|size| {
                monitors
                    .current()
                    .is_none_or(|(_, m)| pick_video_mode(&m.video_modes, size).is_none())
            })
        {
            screen.revert_resolution();
            want.resolution = screen.draft.video.resolution;
        }
        // Сохраняем фактический режим ДО переключения (eventsettings.inc:471).
        // При откате к None запрос Current уже вернул бы новый режим. Снимок
        // живёт только до смены монитора или выхода из эксклюзивного режима.
        let video_mode = if want.display_mode == DisplayMode::Fullscreen {
            monitors.current().and_then(|(id, monitor)| {
                if original.is_some_and(|(old, _)| old != id) {
                    *original = None;
                }
                if let Some(res) = want.resolution {
                    if original.is_none() {
                        *original = current_video_mode(monitor).map(|vm| (id, vm));
                    }
                    pick_video_mode(&monitor.video_modes, res)
                        .or_else(|| original.map(|(_, vm)| vm))
                } else {
                    original.map(|(_, vm)| vm)
                }
            })
        } else {
            *original = None;
            None
        };
        let mode = want.display_mode.window_mode_for(video_mode);
        if window.mode != mode {
            if let Some(pointer) = pointer.as_mut() {
                pointer.invalidate();
            }
            window.mode = mode;
        }
        // Для fullscreen winit меняет режим через set_fullscreen. Только полученный от ОС
        // Resized задаёт размер поверхности и карты ввода (bevy_winit 0.19,
        // state.rs:915). Второй request_inner_size в тот же кадр растягивал
        // 2560×1440 на 5120×1440 и мог повторяться после каждого события.
        let present = overrides
            .as_ref()
            .and_then(|o| o.present)
            .unwrap_or_else(|| crate::perfprobe::auto_present(want.vsync));
        if window.present_mode != present {
            window.present_mode = present;
        }
        let grab = if want.clip_mouse && pointer.as_ref().is_none_or(|p| p.confinement_allowed()) {
            CursorGrabMode::Confined
        } else {
            CursorGrabMode::None
        };
        if cursor.grab_mode != grab {
            cursor.grab_mode = grab;
        }
    }
    // «Тени» вкл/выкл — булев на компоненте `DirectionalLight`, живёт только
    // в матче (`GameEnt`, `scene::setup`); экрана настроек в лобби это не
    // касается, запрос просто не найдёт сущностей.
    let shadows_enabled = want.shadow_enabled && crate::perfprobe::shadow_map_size() > 0;
    for mut light in &mut lights {
        if light.shadow_maps_enabled != shadows_enabled {
            light.shadow_maps_enabled = shadows_enabled;
        }
    }
}

// ======================================================================
// Вкладка «Горячие клавиши» (N-C20d) — переназначение (§8.3)
// ======================================================================

/// Нажатие клавиши, пока [`SettingsScreen::hotkey_editing`] — `Some` (§8.3
/// п.1-3, `hotkeysettings.inc:227-283`): собирает префикс `Ctrl+Shift+Alt+`
/// из зажатых модификаторов, `Escape` снимает привязку, остальное уходит в
/// [`SettingsScreen::try_assign_hotkey`]. Модальная гонка с самой модалкой
/// конфликта закрыта её же гейтом в [`buttons`] ([`SettingsClick`] не
/// проходит), а тут достаточно, что `hotkey_editing` гасится при конфликте.
///
/// Клавиши с именем длиннее двух символов ([`LAYOUT_KEYS`] — единственные
/// 24, у которых оно короче) на глаза этой системе вообще не попадают: она
/// смотрит `keys.get_just_pressed()` по [`LAYOUT_KEYS`], а не по всей
/// клавиатуре — молчаливый игнор получается сам собой, без отдельной проверки
/// длины (`hotkeysettings.inc:236-237`).
pub fn hotkey_capture(mut keys: ResMut<ButtonInput<KeyCode>>, mut screen: ResMut<SettingsScreen>) {
    let _s = crate::perfprobe::span("  наст: хвост");
    if !screen.open
        || screen.dialog().is_some()
        || screen.tab != Tab::Hotkeys
        || screen.hotkey_editing.is_none()
    {
        return;
    }
    // Съедаем `Escape` — иначе следом отработавший `settings::keys` закрыл бы
    // весь экран тем же нажатием (у оригинала это гарантирует переключение
    // `SetGUIEventStateOnKeyDown('HotkeySettings')`, крадущее клавиатуру у
    // обычного роутинга целиком, пока идёт ожидание).
    if keys.just_pressed(KeyCode::Escape) {
        screen.try_assign_hotkey(String::new());
        keys.clear_just_pressed(KeyCode::Escape);
        return;
    }
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    let mods = hotkeys::Mods::new(ctrl, shift, alt);
    for (code, key) in crate::input::LAYOUT_KEYS {
        if keys.just_pressed(code) {
            let name = hotkeys::key_name(key, mods);
            screen.try_assign_hotkey(name);
            // Один такт — одна клавиша: движок тоже читает ровно одно
            // нажатие за `OnKeyDown` (`hotkeysettings.inc:227`).
            keys.clear_just_pressed(code);
            return;
        }
    }
}

/// Правый клик по кнопке клавиши (`eventsettings.inc:904-922`) — снимает
/// привязку немедленно, минуя ожидание и конфликт-модалку. Геометрия, а не
/// `Interaction`/`SettingsClick`: правая кнопка мыши мимо `Interaction`
/// (CLAUDE.md, тот же приём — `unitpanel/systems.rs`).
pub fn hotkey_right_click(
    mouse: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    panels: Query<(&ComputedNode, &UiGlobalTransform), With<HotkeyLayer>>,
    buttons_q: Query<(
        &HotkeyKeyButton,
        &ComputedNode,
        &UiGlobalTransform,
        &InheritedVisibility,
    )>,
    mut screen: ResMut<SettingsScreen>,
) {
    let _s = crate::perfprobe::span("  наст: хвост");
    if !screen.open
        || screen.dialog().is_some()
        || screen.tab != Tab::Hotkeys
        || !mouse.just_pressed(MouseButton::Right)
    {
        return;
    }
    let Some(cursor) = windows
        .iter()
        .next()
        .and_then(|w| w.physical_cursor_position())
    else {
        return;
    };
    if !panels
        .iter()
        .any(|(node, tf)| node.contains_point(*tf, cursor))
    {
        return;
    }
    let Some((btn, ..)) = buttons_q
        .iter()
        .find(|(_, node, tf, vis)| vis.get() && node.contains_point(**tf, cursor))
    else {
        return;
    };
    screen.clear_hotkey(btn.action, btn.alt);
}

/// Сохраняем позицию при пересборках экрана, сами события не перестраивают дерево.
pub fn remember_hotkey_scroll(
    layers: Query<&widgets::LayerPosition, (With<HotkeyLayer>, Changed<widgets::LayerPosition>)>,
    mut screen: ResMut<SettingsScreen>,
) {
    if let Ok(pos) = layers.single() {
        screen.hotkey_scroll = pos.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Настоящее дерево экрана, раскладка и события Bevy без игры и GPU.
    #[test]
    fn slider_capture_and_release() {
        use bevy::camera::{ComputedCameraValues, RenderTargetInfo};
        use bevy::input::{mouse::MouseButtonInput, ButtonState, InputPlugin};
        use bevy::window::WindowPlugin;
        use ButtonState::{Pressed, Released};

        for (height, dpi, os) in [(1535, 1., 1.), (1536, 2., 1.), (1368, 1., 1.25)] {
            let mut app = App::new();
            let mut screen = SettingsScreen::default();
            screen.enter(&SettingsStore::default(), false);
            screen.set_tab(Tab::Sound);
            screen.draft.sound.master = 0.;
            let music = screen.draft.sound.music;
            app.add_plugins((
                MinimalPlugins,
                TransformPlugin,
                InputPlugin,
                WindowPlugin {
                    primary_window: Some(Window {
                        resolution: bevy::window::WindowResolution::new(2560, height)
                            .with_scale_factor_override(os),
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
            .init_resource::<HudAtlasRes>()
            .init_resource::<BitFonts>()
            .insert_resource(screen)
            .init_resource::<SettingsStore>()
            .init_resource::<SoundSettings>()
            .init_resource::<ScrollProfile>()
            .init_resource::<BrushSettings>()
            .init_resource::<GameOptions>()
            .add_systems(Update, (sync, slider_drag, slider_positions, apply).chain());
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
                            physical_size: UVec2::new(2560, height),
                            scale_factor: os,
                        }),
                        ..default()
                    },
                    ..default()
                },
            ));
            app.update();
            app.update();
            let world = app.world_mut();
            let mut tracks = world.query::<(&SliderTrack, &ComputedNode, &UiGlobalTransform)>();
            let (_, node, tf) = tracks
                .iter(world)
                .find(|(t, ..)| t.slider == Slider::Master)
                .unwrap();
            let origin = tf.transform_point2(-node.size() * 0.5);
            if height == 1368 {
                assert_eq!(origin.x, 1050.);
            }
            assert_eq!(
                tf.transform_point2(node.size() * 0.5) - origin,
                Vec2::new(229., 22.) * dpi
            );
            let step = |app: &mut App, x, y, events: &[ButtonState]| {
                let world = app.world_mut();
                world
                    .get_mut::<Window>(window)
                    .unwrap()
                    .set_physical_cursor_position(Some((origin + Vec2::new(x, y)).as_dvec2()));
                for &state in events {
                    world.write_message(MouseButtonInput {
                        window,
                        state,
                        button: MouseButton::Left,
                    });
                }
                app.update();
                let screen = app.world().resource::<SettingsScreen>();
                assert_eq!(screen.draft.sound.music, music);
                assert_eq!(
                    screen.draft.sound.master,
                    app.world().resource::<SoundSettings>().master
                );
                (screen.drag, screen.draft.sound.master)
            };
            // Снаружи, затем заезд на линию с зажатой кнопкой.
            step(&mut app, 100., -dpi, &[Pressed]);
            assert_eq!(step(&mut app, 100., 0., &[]), (None, 0.));
            step(&mut app, 100., 0., &[Released]);
            // Самый верх бегунка. Даже без движения сразу пересчитывается v.
            let captured = Some(Slider::Master);
            let x = 16. * dpi;
            let value = (x - 8. * dpi - 3.) / (207. * dpi);
            assert_eq!(step(&mut app, x, -dpi, &[Pressed]), (captured, value));
            assert_eq!(step(&mut app, 500., 43. * dpi, &[]), (captured, 1.));
            assert_eq!(step(&mut app, 0., 43. * dpi, &[Released]), (None, 1.));
            assert_eq!(step(&mut app, 0., 0., &[]), (None, 1.));
            // Обычная линия, середина при D=2 приходится на X=226.
            let mid = 111.5 * dpi + 3.;
            assert_eq!(step(&mut app, mid, 0., &[Pressed, Released]), (None, 0.5));
            assert_eq!(step(&mut app, 0., 0., &[Pressed]), (captured, 0.));
            assert_eq!(step(&mut app, 215. * dpi + 3., 0., &[]), (captured, 1.));
            let mut screen = app.world_mut().resource_mut::<SettingsScreen>();
            screen.set_defaults();
            assert_eq!(screen.drag, None);
            screen.drag = captured;
            screen.set_tab(Tab::Control);
            assert_eq!(screen.drag, None);
        }
    }

    /// Раскладка каркаса — числа `menu-screens.md` §6.3: при обычной вкладке
    /// панель опций стоит на −81 шириной 368, правая — на 286.
    #[test]
    fn frame_geometry_matches_the_spec() {
        let extra = col2_extra(Tab::Sound);
        assert_eq!(extra, 35.0);
        assert_eq!(col2_dx(extra), -81.0);
        assert_eq!(col2_w(extra), 368.0);
        assert_eq!(col3_dx(extra), 286.0);
        // Вкладка хоткеев расширяет колонку до 250 и правую панель прячет.
        assert_eq!(col2_extra(Tab::Hotkeys), 250.0);
        assert_eq!(col2_w(250.0), 583.0);
        // Подложка: ширина колонки − 22, высота 499 − 37 − 74 = 388.
        let (x, y, w, h) = panel_rect(0.0, 0.0, 368.0, 346.0);
        assert_eq!((x, y, w, h), (11.0, 74.0, 346.0, 388.0));
        // Правая колонка у́же своей подложки: оригинал берёт для неё ширину
        // ЛЕВОЙ (`showsettings.inc:722`), а центрирует ЦЕЛОЧИСЛЕННО — −7.
        assert_eq!(panel_rect(0.0, 0.0, COL_W, 346.0).0, -7.0);
        // Коды вкладок — числа `gc_settings_*`.
        assert_eq!(
            Tab::ORDER.map(|t| t.code()),
            [1, 2, 3, 5],
            "keybinding (4) в списке кнопок нет — он закомментирован"
        );
    }

    /// `SetGUIElementUserBlend(elmCol3, _misc_SwitchFloat(1, 0.7,
    /// gInterface.settings=gc_settings_sound))` (`showsettings.inc:739`):
    /// правая колонка приглушена ТОЛЬКО на «Звуке», где она пустая; на
    /// «Видео» и «Игре» она полной яркости, потому что там в ней лежат
    /// виджеты (`:887-976`, `:1065-1159`).
    #[test]
    fn col3_is_dimmed_only_on_the_sound_tab() {
        assert_eq!(col3_blend(Tab::Sound), 0.7);
        assert_eq!(col3_blend(Tab::Video), 1.0);
        assert_eq!(col3_blend(Tab::Control), 1.0);
        // Хоткеи колонку прячут целиком (`:723`) — бленд там не применяется.
        assert_eq!(col3_blend(Tab::Hotkeys), 1.0);
    }

    /// `col2_left` флорит дробную половину ширины ДО прибавления `dx`, в
    /// отличие от [`col_left`] — иначе Bevy кладёт нечётную `col2_w` вкладки
    /// «Горячие клавиши» на пиксель правее оригинала (круг 2 N-C20d,
    /// `probe.ps1` дал `dx=-1` при чётной ширине других вкладок без сдвига).
    /// Окантовка подложки колонки-2 на вкладке «Звук» в кадре 2560×1369
    /// (`showsettings.inc:725-730`): подложка `(1026, 498, 346, 388)`, левая
    /// линия `mfl_0` занимает x 1022…1025 — столбцы замера судьи N-C137.
    #[test]
    fn panel_metal_lines_hug_the_sound_tab_panel() {
        let extra = col2_extra(Tab::Sound);
        let cx = 1280.0;
        let col_top = 684.5 + COL_DY - COL_H / 2.0;
        let col2_x = col2_left(cx, col2_dx(extra), col2_w(extra));
        let bg_w = col2_w(extra) - PADDING_W * 2.0;
        let panel = panel_rect(col2_x, col_top, col2_w(extra), bg_w);
        assert_eq!(panel, (1026.0, 498.0, 346.0, 388.0));
        let l = panel_metal_lines(panel);
        assert_eq!(l[0], (1022.0, 494.0, 354.0, 0.0, true));
        assert_eq!(l[1], (1022.0, 458.0, 354.0, 0.0, true));
        assert_eq!(l[2], (1022.0, 887.0, 354.0, 0.0, true));
        assert_eq!(l[3], (1022.0, 459.0, 0.0, 428.0, true));
        assert_eq!(l[4], (1372.0, 495.0, 0.0, 392.0, false));
        assert_eq!(l[5], (1375.0, 458.0, 0.0, 429.0, true));
    }

    #[test]
    fn col2_left_floors_only_the_odd_width() {
        // Чётная ширина (обычные вкладки) — floor не меняет число, совпадает
        // с `col_left`.
        let w = col2_w(35.0);
        assert_eq!(w, 368.0);
        assert_eq!(
            col2_left(640.0, col2_dx(35.0), w),
            col_left(640.0, col2_dx(35.0), w)
        );
        // Нечётная ширина (хоткеи) — floor даёт число на 1 меньше, чем
        // наивное `center - w/2.0 + dx` (373.5 → 373, а не 374 от округления
        // Bevy вверх).
        let w = col2_w(250.0);
        assert_eq!(w, 583.0);
        let dx = col2_dx(250.0);
        assert_eq!(col_left(640.0, dx, w), 375.5);
        assert_eq!(col2_left(640.0, dx, w), 375.0);
    }

    /// Вертикали вкладки «Звук»: чекбокс на 15, первый ползунок на 66, шаг 42
    /// (`showsettings.inc:982-1022`).
    #[test]
    fn sound_tab_rows() {
        let (check, ys) = sound_rows();
        assert_eq!(check, 15.0);
        assert_eq!(ys, [66.0, 108.0, 150.0, 192.0, 234.0]);
    }

    /// Теневые копии: правка черновика хранилища не трогает, «Принять»
    /// переносит её целиком, «Отмена» — выбрасывает (§10).
    #[test]
    fn draft_accept_and_cancel() {
        let mut store = SettingsStore::default();
        let mut screen = SettingsScreen::default();
        screen.enter(&store, false);
        assert_eq!(screen.tab, Tab::Video, "экран открывается на «Видео»");

        Slider::Master.set(&mut screen.draft, 0.2);
        screen.draft.sound.mute = true;
        assert_eq!(store.sound.master, 0.75, "черновик хранилище не трогает");
        assert!(!store.sound.mute);

        // «Отмена» — черновик выброшен, хранилище на месте.
        screen.cancel(&store);
        assert!(!screen.open);
        assert_eq!(screen.draft.sound.master, 0.75);
        assert!(!screen.draft.sound.mute);
        assert_eq!(store.sound.master, 0.75);

        // «Принять» — правка доехала до хранилища.
        screen.enter(&store, true);
        Slider::Music.set(&mut screen.draft, 0.1);
        screen.accept(&mut store);
        assert!(!screen.open);
        assert_eq!(store.sound.music, 0.1);
        assert_eq!(store.sound.master, 0.75, "остальное не тронуто");
    }

    /// «По умолчанию» — числами `_profile_SetGameOptionsDefault`
    /// (`profile.script:241-260`) и только по ТЕКУЩЕЙ вкладке
    /// (improvements `settings-screen-bugfixes` п. 1).
    #[test]
    fn defaults_are_per_tab() {
        let mut draft = SettingsStore::default();
        draft.sound.mute = true;
        draft.sound.master = 0.1;
        draft.sound.interface = 1.0;
        draft.scroll.key = 0.9;

        // Вкладка «Видео» звука не трогает вовсе.
        defaults_for_tab(&mut draft, Tab::Video);
        assert!(draft.sound.mute);
        assert_eq!(draft.sound.master, 0.1);

        defaults_for_tab(&mut draft, Tab::Sound);
        assert!(!draft.sound.mute);
        assert_eq!(draft.sound.master, 0.75);
        assert_eq!(draft.sound.music, 0.75);
        assert_eq!(draft.sound.ambient, 0.75);
        assert_eq!(draft.sound.fx, 0.75);
        assert_eq!(
            draft.sound.interface, 0.33,
            "интерфейс после сброса 0.33, а не 0.5 (расхождение оригинала, §9)"
        );
        assert_eq!(draft.scroll.key, 0.9, "звук не трогает вкладку управления");

        defaults_for_tab(&mut draft, Tab::Control);
        assert_eq!(draft.scroll.key, 0.5);
        assert_eq!(draft.scroll.mouse, 0.5);
        assert_eq!(draft.scroll.middle, 0.5);
        assert_eq!(draft.scroll.wheel, 0.5);

        // «По умолчанию» с ДРУГОЙ вкладки хоткеи не трогает вовсе (у
        // оригинала эта кнопка безусловно стирала пользовательский
        // `hotkeys.cfg` с любой вкладки, §9 п.4 — improvements
        // `settings-screen-bugfixes` сужает до текущей).
        draft.hotkeys.insert(
            "build|%nat%cen".to_string(),
            hotkeys::Rebind {
                key: "V".to_string(),
                alt: String::new(),
            },
        );
        let before = draft.clone();
        defaults_for_tab(&mut draft, Tab::Control);
        assert_eq!(draft, before, "хоткеи не трогает вкладка «Управление»");

        // А НА вкладке «Горячие клавиши» «По умолчанию» чистит именно
        // переназначения — аналог того самого §9 п.4, но по своей вкладке.
        defaults_for_tab(&mut draft, Tab::Hotkeys);
        assert!(draft.hotkeys.is_empty());
        assert_eq!(
            draft.scroll.key, 0.5,
            "хоткеи не трогают остальные вкладки в обратную сторону"
        );
    }

    #[cfg(windows)]
    #[test]
    fn locked_profile_keeps_previous_settings_until_retry() {
        use std::fs;
        use std::os::windows::fs::OpenOptionsExt;
        use std::time::SystemTime;

        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("settings-{}-{stamp}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("settings.ron");
        let mut store = SettingsStore::default();
        store.sound.master = 0.25;
        save_at(&path, &store).unwrap();
        let previous = fs::read(&path).unwrap();
        // Другой процесс разрешает запись, но не замену открытого файла.
        let reader = fs::File::options()
            .read(true)
            .share_mode(3) // FILE_SHARE_READ | FILE_SHARE_WRITE
            .open(&path)
            .unwrap();
        store.sound.master = 0.75;
        assert!(save_at(&path, &store).is_err());
        assert_eq!(fs::read(&path).unwrap(), previous);
        drop(reader);
        save_at(&path, &store).unwrap();
        assert_eq!(from_ron(&fs::read_to_string(&path).unwrap()), store);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    /// Round-trip хранилища: записали → прочитали → то же самое; мусор и
    /// пустой файл дают умолчания, а файл со старым набором полей читается
    /// (недостающее — из умолчаний).
    #[test]
    fn store_round_trip() {
        let mut store = SettingsStore::default();
        store.sound.mute = true;
        store.sound.master = 0.125;
        store.sound.interface = 0.33;
        store.scroll.wheel = 0.875;
        store.brush.under_units = false;
        store.game = GameOptions {
            speed: 2,
            autosave: false,
            infinite_on_left_click: true,
            select_all_units_on_z: true,
        };
        let text = to_ron(&store).expect("сериализация");
        assert_eq!(from_ron(&text), store);

        assert_eq!(from_ron(""), SettingsStore::default());
        assert_eq!(from_ron("не рон вовсе"), SettingsStore::default());
        // Частичный файл: звук свой, остальное — умолчания. Ровно так
        // читается файл, записанный клиентом ДО вкладки «Управление».
        let partial = from_ron("(sound: (master: 0.5))");
        assert_eq!(partial.sound.master, 0.5);
        assert_eq!(partial.sound.music, 0.75);
        assert_eq!(partial.scroll, ScrollProfile::default());
        assert_eq!(partial.brush, BrushSettings::default());
        assert_eq!(partial.game, GameOptions::default());
        // И наоборот: файл со «старым» набором полей вкладки управления не
        // теряет новые — недостающие берутся из умолчаний оригинала.
        let old = from_ron("(scroll: (key: 0.25, mouse: 0.5, middle: 0.5, wheel: 0.5))");
        assert_eq!(old.scroll.key, 0.25);
        assert_eq!(old.game.speed, DEFAULT_GAME_SPEED);
        assert!(old.game.autosave);
    }

    /// Escape закрывает ТОЛЬКО экран настроек: меню матча под ним остаётся
    /// открытым, потому что клавиша съедена перехватом
    /// (`onshortcut.inc:157-191`). Регресс, который это ловит: Escape в
    /// настройках закрывал заодно и меню матча, и игрок оказывался в партии.
    #[test]
    fn escape_closes_the_screen_but_not_the_match_menu() {
        let store = SettingsStore::default();
        let mut screen = SettingsScreen::default();
        screen.enter(&store, true);

        let mut app = App::new();
        app.insert_resource(store);
        app.insert_resource(screen);
        app.insert_resource(crate::pause::PauseRes { open: true });
        app.insert_resource(crate::unitpanel::PanelRes::default());
        app.insert_resource(crate::input::OrderModes::default());
        let mut keyboard = ButtonInput::<KeyCode>::default();
        keyboard.press(KeyCode::Escape);
        app.insert_resource(keyboard);
        app.world_mut()
            .spawn((crate::pause::PausePanel, Visibility::Visible));
        // Регистрация — та же, что в `main.rs` (см. проверку ниже).
        app.add_systems(
            Update,
            (
                keys,
                crate::pause::toggle.run_if(is_closed).after(keys),
                crate::pause::mask_under_settings,
            ),
        );
        app.update();

        assert!(
            !app.world().resource::<SettingsScreen>().open,
            "Escape закрывает экран настроек"
        );
        assert!(
            app.world().resource::<crate::pause::PauseRes>().open,
            "меню матча под настройками остаётся открытым"
        );
        // Порядок и гейт закреплены в самом `main.rs`, а не только здесь:
        // без них тот же Escape доехал бы до меню матча.
        let main_rs = include_str!("main.rs").replace("\r\n", "\n");
        assert!(
            main_rs.contains("pause::toggle\n                    .run_if(settings::is_closed)\n                    .after(settings::keys)"),
            "в main.rs потерялся порядок pause::toggle после settings::keys"
        );
        assert!(
            main_rs.contains("pause::mask_under_settings"),
            "в main.rs не зарегистрировано гашение маски меню"
        );
    }

    /// Маска меню матча гаснет под экраном настроек и возвращается после
    /// (`eventmenu.inc:72-74`, `eventsettings.inc:791-797`).
    #[test]
    fn match_menu_mask_hides_under_the_settings_screen() {
        assert_eq!(crate::pause::menu_mask_alpha(true), 0.0);
        assert!(crate::pause::menu_mask_alpha(false) > 0.0);
    }

    /// Ползунок пишет в черновик и сообщает об изменении ровно один раз —
    /// оригинал по этому признаку решает, трогать ли движок (`:363-399`).
    #[test]
    fn slider_reports_change_once() {
        let mut d = Draft::default();
        assert!(Slider::Fx.set(&mut d, 0.4));
        assert!(!Slider::Fx.set(&mut d, 0.4));
        assert_eq!(d.sound.fx, 0.4);
        // Клампы диапазона `Clamp(0, 1)` (`profile.script:507-512`).
        assert!(Slider::Fx.set(&mut d, 5.0));
        assert_eq!(d.sound.fx, 1.0);
        assert!(Slider::Fx.set(&mut d, -5.0));
        assert_eq!(d.sound.fx, 0.0);
        // `bprocess`: нулевые эффекты глушат мировой звук (`:368`).
        assert!(!d.sound.world_enabled());
        // Тот же кламп у ползунков прокрутки (`profile.script:513-516`).
        assert!(Slider::KeyScroll.set(&mut d, 2.0));
        assert_eq!(d.scroll.key, 1.0);
        assert!(!Slider::KeyScroll.set(&mut d, 1.0));
    }

    // ==================================================================
    // Вкладка «Управление» (N-C20b)
    // ==================================================================

    /// Раскладка строк вкладки: слева четыре ползунка (42 и шаг 42), справа
    /// комбобокс скорости на 31 и четыре чекбокса (65 и шаг 32) —
    /// `showsettings.inc:1026-1149` с константами `:648-657`.
    #[test]
    fn control_tab_rows() {
        let (sliders, combo, checks) = control_rows();
        assert_eq!(sliders, [42.0, 84.0, 126.0, 168.0]);
        assert_eq!(combo, 31.0);
        assert_eq!(checks, [65.0, 97.0, 129.0, 161.0]);
        // Ползунки идут В ПОРЯДКЕ ЭКРАНА, а не полей профиля.
        assert_eq!(
            Slider::CONTROL.map(|s| s.option()),
            [
                "mousescrollspeed",
                "wheelspeed",
                "keyscrollspeed",
                "middlemousescrollspeed"
            ]
        );
    }

    /// Правая колонка: ровно четыре чекбокса, и среди них НЕТ двух опций,
    /// зашитых в ядро (`sim-options-fixed-constants`) — оригинал показывает
    /// шесть (`showsettings.inc:1094-1162`).
    #[test]
    fn control_tab_hides_the_two_fixed_sim_options() {
        let names = Check::CONTROL.map(|c| c.option());
        assert_eq!(
            names,
            [
                "bautosave",
                "bbrushunderunit",
                "binfiniteonleftclick",
                "bselectallunitsonz"
            ]
        );
        for hidden in ["bsearchenemyinfront", "bcenterfirstrow"] {
            assert!(
                !names.contains(&hidden),
                "{hidden} — константа ядра, чекбокса для неё быть не должно"
            );
        }
        // Короткая подпись `misc|*.SHORT` есть только у двух последних (§7.2).
        assert!(Check::Autosave.short().is_none());
        assert!(Check::BrushUnderUnit.short().is_none());
        assert!(Check::InfiniteOnLeftClick.short().is_some());
        assert!(Check::SelectAllUnitsOnZ.short().is_some());
        // Скоростей ровно три, факторы времени — 7/10/14.
        assert_eq!(GAME_SPEED_COUNT, 3);
        assert_eq!(GAME_SPEED_FACTORS, [7, 10, 14]);
    }

    /// Чекбоксы — тумблеры черновика, каждый над своим полем
    /// (`eventsettings.inc:629-657`), а список скорости клампится 0..2
    /// (`:541`).
    #[test]
    fn checkboxes_and_speed_write_the_draft() {
        let store = SettingsStore::default();
        let mut screen = SettingsScreen::default();
        screen.enter(&store, false);
        // Умолчания оригинала (`profile.script:21, 27-32`).
        assert_eq!(screen.draft.game.speed, 1);
        assert!(screen.draft.game.autosave);
        assert!(screen.draft.brush.under_units);
        assert!(!screen.draft.game.infinite_on_left_click);
        assert!(!screen.draft.game.select_all_units_on_z);

        for c in Check::CONTROL {
            let before = c.get(&screen.draft);
            c.toggle(&mut screen.draft);
            assert_eq!(c.get(&screen.draft), !before, "{} — тумблер", c.option());
        }
        assert!(!screen.draft.game.autosave);
        assert!(!screen.draft.brush.under_units);
        assert!(screen.draft.game.select_all_units_on_z);
        assert_eq!(store.game, GameOptions::default(), "хранилище не тронуто");

        screen.speed_open = true;
        screen.pick_speed(2);
        assert_eq!(screen.draft.game.speed, 2);
        assert!(!screen.speed_open, "выбор строки закрывает список");
        screen.pick_speed(9);
        assert_eq!(screen.draft.game.speed, 2, "кламп 0..2");
    }

    /// «По умолчанию» на вкладке «Управление» — числа `profile.script:250-261`:
    /// прокрутка по 0.5, подсветка воинов вкл, скорость 1, два флага выкл,
    /// а `bautosave` НЕ сбрасывается (расхождение оригинала, §9).
    #[test]
    fn control_defaults_match_the_script() {
        let mut draft = SettingsStore {
            scroll: ScrollProfile {
                key: 0.9,
                mouse: 0.1,
                middle: 0.2,
                wheel: 0.3,
            },
            brush: BrushSettings { under_units: false },
            game: GameOptions {
                speed: 0,
                autosave: false,
                infinite_on_left_click: true,
                select_all_units_on_z: true,
            },
            ..SettingsStore::default()
        };
        // Звук вкладку управления не трогает и наоборот.
        draft.sound.master = 0.1;

        defaults_for_tab(&mut draft, Tab::Control);
        assert_eq!(draft.scroll, ScrollProfile::default());
        assert!(draft.brush.under_units);
        assert_eq!(draft.game.speed, 1);
        assert!(!draft.game.infinite_on_left_click);
        assert!(!draft.game.select_all_units_on_z);
        assert!(
            !draft.game.autosave,
            "bautosave кнопка «По умолчанию» не трогает (profile.script:248-261)"
        );
        assert_eq!(draft.sound.master, 0.1, "звук не тронут");
    }

    /// Применение к «движку»: скорости прокрутки и «Игровые настройки» едут
    /// из ХРАНИЛИЩА (то есть только после «Принять»), а подсветка воинов —
    /// из черновика, пока экран открыт (`eventsettings.inc:634-641`).
    #[test]
    fn control_options_reach_their_resources() {
        let mut app = App::new();
        app.insert_resource(SettingsStore::default());
        app.insert_resource(SettingsScreen::default());
        app.insert_resource(SoundSettings::default());
        app.insert_resource(ScrollProfile::default());
        app.insert_resource(BrushSettings::default());
        app.insert_resource(GameOptions::default());
        app.add_systems(Update, apply);

        {
            let store = app.world().resource::<SettingsStore>().clone();
            let mut screen = app.world_mut().resource_mut::<SettingsScreen>();
            screen.enter(&store, true);
            Slider::KeyScroll.set(&mut screen.draft, 0.25);
            Slider::Wheel.set(&mut screen.draft, 1.0);
            Check::BrushUnderUnit.toggle(&mut screen.draft);
            Check::SelectAllUnitsOnZ.toggle(&mut screen.draft);
        }
        app.update();
        assert_eq!(
            app.world().resource::<ScrollProfile>().key,
            0.5,
            "пока «Принять» не нажато, камера едет по старым числам"
        );
        assert!(
            !app.world().resource::<BrushSettings>().under_units,
            "подсветка воинов гаснет СРАЗУ, как громкость"
        );
        assert!(
            !app.world().resource::<GameOptions>().select_all_units_on_z,
            "флаги ввода ждут «Принять»"
        );

        // «Принять» — доехало всё.
        let mut store = app.world().resource::<SettingsStore>().clone();
        app.world_mut()
            .resource_mut::<SettingsScreen>()
            .accept(&mut store);
        app.insert_resource(store);
        app.update();
        let scroll = *app.world().resource::<ScrollProfile>();
        assert_eq!((scroll.key, scroll.wheel), (0.25, 1.0));
        assert_eq!(scroll.factor(true, false), 1.0, "keyscrollspeed·4");
        assert!(app.world().resource::<GameOptions>().select_all_units_on_z);
        assert!(!app.world().resource::<BrushSettings>().under_units);

        // «Отмена» после повторного входа откатывает и подсветку.
        let store = app.world().resource::<SettingsStore>().clone();
        {
            let mut screen = app.world_mut().resource_mut::<SettingsScreen>();
            screen.enter(&store, true);
            Check::BrushUnderUnit.toggle(&mut screen.draft);
        }
        app.update();
        assert!(app.world().resource::<BrushSettings>().under_units);
        app.world_mut()
            .resource_mut::<SettingsScreen>()
            .cancel(&store);
        app.update();
        assert!(
            !app.world().resource::<BrushSettings>().under_units,
            "«Отмена» вернула значение хранилища"
        );
    }

    /// Каталог §5.1-5.2, числа `engine.static` (`config.res:363-386`) плюс
    /// `bclipmouse` из `profile.script:29`.
    #[test]
    fn video_defaults_match_engine_static() {
        let v = VideoOptions::default();
        assert_eq!(v.resolution, None);
        assert_eq!(v.display_mode, DisplayMode::WindowedFullscreen);
        assert!(!v.vsync, "VSyncMode = vsmNoSync, config.res:379");
        assert!(v.clip_mouse, "bclipmouse := True, profile.script:29");
        assert_eq!(v.shadow_map, ShadowMap::S2048);
        assert!(v.shadow_enabled);
    }

    /// `ShadowMap` (`config.res:555-574`) — числа в текселях, не строки.
    #[test]
    fn shadow_map_texels_match_config_res() {
        assert_eq!(ShadowMap::S1024.texels(), 1024);
        assert_eq!(ShadowMap::S2048.texels(), 2048);
        assert_eq!(ShadowMap::S4096.texels(), 4096);
    }

    /// `_gui_FindCurrentVideoPreset`/`SetupVideoPreset` (`config.res:689-755`):
    /// High = 2048/вкл, Medium = 1024/вкл,
    /// Low = 1024/выкл, всё остальное — «Пользовательское».
    #[test]
    fn preset_current_and_apply_round_trip() {
        for preset in [Preset::Low, Preset::Medium, Preset::High] {
            let mut v = VideoOptions {
                shadow_map: ShadowMap::S4096,
                shadow_enabled: preset != Preset::Low,
                ..VideoOptions::default()
            };
            preset.apply(&mut v);
            assert_eq!(Preset::current(&v), preset, "{preset:?} набегает сам собой");
        }
        let custom = VideoOptions {
            shadow_map: ShadowMap::S4096,
            shadow_enabled: true,
            ..VideoOptions::default()
        };
        assert_eq!(Preset::current(&custom), Preset::Custom);
        // «Пользовательское» нажать нельзя — выбор ничего не меняет.
        let mut untouched = custom;
        Preset::Custom.apply(&mut untouched);
        assert_eq!(untouched, custom);
    }

    /// `DisplayMode` — прямая проекция на `bevy::window::WindowMode`
    /// (`config.res:328-353`).
    #[test]
    fn fullscreen_starts_on_primary_before_the_window_has_a_monitor() {
        use bevy::window::{MonitorSelection, VideoModeSelection, WindowMode};
        assert_eq!(DisplayMode::Window.window_mode(), WindowMode::Windowed);
        assert_eq!(
            DisplayMode::WindowedFullscreen.window_mode(),
            WindowMode::BorderlessFullscreen(MonitorSelection::Current)
        );
        assert_eq!(
            DisplayMode::Fullscreen.window_mode(),
            WindowMode::Fullscreen(MonitorSelection::Primary, VideoModeSelection::Current)
        );
    }

    /// N-C134: выбранное разрешение → конкретный видеорежим монитора
    /// (`SetFullScreenMode`, `eventsettings.inc:473`), лучший по частоте;
    /// незнакомый размер — текущий режим, как прежде.
    #[test]
    fn fullscreen_asks_the_monitor_for_the_chosen_mode() {
        use bevy::window::{MonitorSelection, VideoMode, VideoModeSelection, WindowMode};
        let vm = |w: u32, h: u32, hz: u32| VideoMode {
            physical_size: bevy::math::UVec2::new(w, h),
            bit_depth: 32,
            refresh_rate_millihertz: hz,
        };
        let modes = [
            vm(1920, 1080, 60_000),
            vm(1920, 1080, 144_000),
            vm(1280, 1024, 75_000),
        ];
        let picked = pick_video_mode(&modes, (1920, 1080)).expect("режим есть");
        assert_eq!(
            picked.refresh_rate_millihertz, 144_000,
            "самый частый из равных"
        );
        assert_eq!(pick_video_mode(&modes, (800, 600)), None);
        assert_eq!(
            DisplayMode::Fullscreen.window_mode_for(Some(picked)),
            WindowMode::Fullscreen(
                MonitorSelection::Current,
                VideoModeSelection::Specific(picked)
            )
        );
        assert_eq!(
            DisplayMode::Fullscreen.window_mode_for(None),
            WindowMode::Fullscreen(MonitorSelection::Current, VideoModeSelection::Current)
        );
        // Окну и безрамочному режиму видеорежим не нужен.
        assert_eq!(
            DisplayMode::Window.window_mode_for(Some(picked)),
            WindowMode::Windowed
        );
    }

    /// `FillListBoxWithResolutions` (`showsettings.inc:247-288`), урезано до
    /// данных `bevy::window::Monitor`: частоты от 60 Гц, без повторов,
    /// не-широкие раньше широких.
    #[test]
    fn resolution_list_filters_and_orders() {
        let modes = [
            (1920, 1080, 60_000),
            (1920, 1080, 144_000), // повтор разрешения — не должен задвоиться
            (1280, 1024, 75_000),  // не-широкое (4:3)
            (640, 480, 59_000),    // ниже 60 Гц — отсеян
            (2560, 1440, 60_000),
        ];
        let list = resolution_list(modes.into_iter());
        assert_eq!(list, vec![(1280, 1024), (1920, 1080), (2560, 1440)]);
    }

    /// «По умолчанию» на вкладке «Видео» (`eventsettings.inc:841-848`):
    /// пресет High (в наших двух полях) и БЕЗУСЛОВНЫЙ сброс vsync, сужено до
    /// вкладки «Видео» (`settings-screen-bugfixes`).
    #[test]
    fn video_defaults_apply_high_preset_and_kill_vsync() {
        let mut draft = SettingsStore {
            video: VideoOptions {
                shadow_map: ShadowMap::S1024,
                shadow_enabled: false,
                vsync: true,
                ..VideoOptions::default()
            },
            ..SettingsStore::default()
        };
        Check::FreeZoom.toggle(&mut draft);
        assert!(from_ron(&ron::to_string(&draft).unwrap()).video.free_zoom);
        defaults_for_tab(&mut draft, Tab::Video);
        assert!(!draft.video.free_zoom);
        assert_eq!(draft.video.shadow_map, ShadowMap::S2048);
        assert!(draft.video.shadow_enabled);
        assert!(!draft.video.vsync);
    }

    /// Квирк оригинала: `bclipmouse` сбрасывается на вкладке «Управление»,
    /// хотя чекбокс живёт на «Видео» (`profile.script:254`, спека §9).
    #[test]
    fn control_defaults_also_reset_clip_mouse() {
        let mut draft = SettingsStore {
            video: VideoOptions {
                clip_mouse: false,
                ..VideoOptions::default()
            },
            ..SettingsStore::default()
        };
        defaults_for_tab(&mut draft, Tab::Control);
        assert!(draft.video.clip_mouse);
    }

    /// Чекбоксы вкладки «Видео» пишут черновик, как и у «Управления».
    #[test]
    fn video_checkboxes_write_the_draft() {
        let store = SettingsStore::default();
        let mut screen = SettingsScreen::default();
        screen.enter(&store, false);
        for c in [
            Check::VSync,
            Check::ClipMouse,
            Check::FreeZoom,
            Check::ShadowEnabled,
            Check::Ssao,
            Check::Fxaa,
        ] {
            let before = c.get(&screen.draft);
            c.toggle(&mut screen.draft);
            assert_eq!(c.get(&screen.draft), !before, "{} — тумблер", c.option());
        }
    }

    #[test]
    fn post_flags_and_presets_respect_dof_and_round_trip() {
        let mut store = SettingsStore::default();
        let mut screen = SettingsScreen::default();
        screen.enter(&store, false);
        for preset in [Preset::Low, Preset::Medium, Preset::High] {
            screen.pick_preset(preset);
            let post = screen.draft.video.post;
            assert_eq!(
                (post.ssao, post.fxaa),
                (preset == Preset::High, preset == Preset::High)
            );
            for check in [Check::Ssao, Check::Fxaa] {
                check.toggle(&mut screen.draft);
                assert_eq!(Preset::current(&screen.draft.video), Preset::Custom);
                check.toggle(&mut screen.draft);
            }
        }
        Check::Fxaa.toggle(&mut screen.draft);
        screen.accept(&mut store);
        let saved = from_ron(&to_ron(&store).unwrap());
        assert_eq!(saved.video.post, store.video.post);
        screen.enter(&saved, true);
        Check::Ssao.toggle(&mut screen.draft);
        screen.cancel(&saved);
        assert_eq!(screen.draft.video.post, saved.video.post);
        let mut draft = saved;
        draft.video.post.dof = false;
        let post = draft.video.post;
        for check in [Check::Ssao, Check::Fxaa] {
            assert!(!check.enabled(&draft));
            check.toggle(&mut draft);
        }
        for preset in [Preset::Low, Preset::Medium, Preset::High] {
            preset.apply(&mut draft.video);
            assert_eq!(Preset::current(&draft.video), preset);
            assert_eq!(draft.video.post, post);
        }
    }

    #[test]
    fn vsync_click_updates_present_mode_and_reverts_or_survives_restart() {
        use bevy::window::PresentMode;
        let mut app = App::new();
        let store = SettingsStore::default();
        let mut screen = SettingsScreen::default();
        screen.enter(&store, false);
        let window = app
            .world_mut()
            .spawn((Window::default(), PrimaryWindow))
            .id();
        let checkbox = app
            .world_mut()
            .spawn((SettingsClick::Check(Check::VSync), Interaction::None))
            .id();
        app.insert_resource(store.clone())
            .insert_resource(screen)
            .init_resource::<Time<Real>>()
            .add_systems(Update, (buttons, apply_video).chain());
        let present = |app: &App| app.world().get::<Window>(window).unwrap().present_mode;
        app.update();
        assert_eq!(present(&app), PresentMode::AutoNoVsync);
        let click = |app: &mut App| {
            *app.world_mut().get_mut::<Interaction>(checkbox).unwrap() = Interaction::Pressed;
            app.update();
            app.update();
            assert_eq!(present(app), PresentMode::AutoVsync);
            *app.world_mut().get_mut::<Interaction>(checkbox).unwrap() = Interaction::None;
        };
        click(&mut app);
        app.world_mut()
            .resource_mut::<SettingsScreen>()
            .cancel(&store);
        app.update();
        assert_eq!(present(&app), PresentMode::AutoNoVsync);
        app.world_mut()
            .resource_mut::<SettingsScreen>()
            .enter(&store, false);
        click(&mut app);
        let mut saved = store;
        app.world_mut()
            .resource_mut::<SettingsScreen>()
            .accept(&mut saved);
        app.insert_resource(from_ron(&to_ron(&saved).unwrap()));
        app.update();
        assert_eq!(present(&app), PresentMode::AutoVsync);
    }

    #[test]
    fn present_overrides_use_startup_and_live_priority() {
        use bevy::window::PresentMode;
        // Изолируем переменные от параллельных тестов.
        let cases = [
            ("immediate", "1", PresentMode::Immediate),
            ("mailbox", "1", PresentMode::Mailbox),
            ("fifo", "0", PresentMode::Fifo),
            ("relaxed", "0", PresentMode::FifoRelaxed),
            ("", "1", PresentMode::AutoVsync),
            ("", "0", PresentMode::AutoNoVsync),
        ];
        if let Ok(case) = std::env::var("CR_WINDOW_TEST_CASE") {
            let (_, _, expected) = cases[case.parse::<usize>().unwrap()];
            assert_eq!(crate::perfprobe::present_mode(false), expected);
            assert_eq!(crate::perfprobe::present_mode(true), expected);
            let mut app = App::new();
            crate::perfprobe::install(&mut app);
            assert_eq!(
                app.world()
                    .resource::<crate::perfprobe::VideoOverrides>()
                    .present,
                Some(expected)
            );
            return;
        }
        for (index, (mode, vsync, _)) in cases.into_iter().enumerate() {
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "settings::tests::present_overrides_use_startup_and_live_priority",
                ])
                .env("CR_WINDOW_TEST_CASE", index.to_string())
                .env("CR_PRESENT", mode)
                .env("CR_VSYNC", vsync)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stdout)
            );
        }
    }

    /// Раскладка вкладки «Видео»: три комбобокса шагом 56 (31/87/143), два
    /// чекбокса шагом 32 после поля 2 (177/209) — левая колонка совпадает с
    /// оригиналом буквально (в ней ничего не сжато, §5.1 №1-5 подряд).
    /// Правая колонка сжата к верху (комбобокс 31, чекбокс 65) — у нас нет
    /// пяти строк, что стоят перед `ShadowMap` в оригинале (§5.2).
    #[test]
    fn video_rows_match_the_grid() {
        let (combos, checks) = video_rows();
        assert_eq!(combos, [31.0, 87.0, 143.0]);
        assert_eq!(checks, [177.0, 209.0, 241.0]);
        let (combo, check) = video_quality_rows();
        assert_eq!(combo, 31.0);
        assert_eq!(check, 65.0);
    }

    /// Применение к «движку»: режим окна/vsync/фиксация мыши едут из
    /// ЧЕРНОВИКА, пока экран открыт (оригинал применяет их вживую по каждому
    /// клику, `eventsettings.inc` §5.1) — «Тени» так же, живой булев на
    /// `DirectionalLight`. Видеорежим запрашивается ТОЛЬКО в эксклюзивном
    /// полном экране (§11 п.3) — в окне оно не должно откатывать внешний
    /// ресайз (в том числе съёмку кадров, `Set-WinSize`).
    #[test]
    fn video_options_reach_the_window() {
        let mut app = App::new();
        app.insert_resource(SettingsStore::default());
        app.insert_resource(SettingsScreen::default());
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        app.world_mut().spawn(DirectionalLight {
            shadow_maps_enabled: true,
            ..default()
        });
        app.add_systems(Update, apply_video);

        {
            let store = app.world().resource::<SettingsStore>().clone();
            let mut screen = app.world_mut().resource_mut::<SettingsScreen>();
            screen.enter(&store, false);
            screen.draft.video.vsync = true;
            screen.draft.video.clip_mouse = false;
            screen.draft.video.display_mode = DisplayMode::Window;
            screen.draft.video.resolution = Some((1600, 900));
            screen.draft.video.shadow_enabled = false;
        }
        app.update();

        {
            let mut q = app.world_mut().query::<&Window>();
            let window = q.single(app.world()).expect("окно спавнится один раз");
            assert_eq!(
                (
                    window.resolution.physical_width(),
                    window.resolution.physical_height()
                ),
                (
                    Window::default().resolution.physical_width(),
                    Window::default().resolution.physical_height()
                ),
                "режим «Окно» не навязывает разрешение — внешний ресайз не откатится"
            );
        }
        // Без списка режимов запрашиваем Current и ждём фактического размера ОС.
        app.world_mut()
            .resource_mut::<SettingsScreen>()
            .draft
            .video
            .display_mode = DisplayMode::Fullscreen;
        app.update();

        let mut q = app.world_mut().query::<(&Window, &CursorOptions)>();
        let (window, cursor) = q.single(app.world()).expect("окно спавнится один раз");
        assert_eq!(
            window.mode,
            bevy::window::WindowMode::Fullscreen(
                bevy::window::MonitorSelection::Current,
                bevy::window::VideoModeSelection::Current
            )
        );
        assert_eq!(
            (
                window.resolution.physical_width(),
                window.resolution.physical_height()
            ),
            (
                Window::default().physical_width(),
                Window::default().physical_height()
            ),
            "без ответа ОС размер окна не меняется"
        );
        assert_eq!(window.present_mode, bevy::window::PresentMode::AutoVsync);
        assert_eq!(cursor.grab_mode, CursorGrabMode::None);
        let mut lights = app.world_mut().query::<&DirectionalLight>();
        assert!(!lights.single(app.world()).unwrap().shadow_maps_enabled);

        // «Отмена» откатывает всё, включая уже применённое к движку
        // (`settings-screen-bugfixes`, в отличие от оригинала — §11).
        let store = app.world().resource::<SettingsStore>().clone();
        app.world_mut()
            .resource_mut::<SettingsScreen>()
            .cancel(&store);
        app.update();
        let mut q = app.world_mut().query::<(&Window, &CursorOptions)>();
        let (window, cursor) = q.single(app.world()).expect("окно спавнится один раз");
        assert_eq!(
            window.mode,
            DisplayMode::WindowedFullscreen.window_mode(),
            "откат к умолчанию хранилища"
        );
        assert_eq!(cursor.grab_mode, CursorGrabMode::Confined);
    }

    #[test]
    fn pointer_occlusion_video_clip_respects_recovery_draft_and_mode_change() {
        use crate::pointer::PointerAvailability;
        let mut app = App::new();
        let mut store = SettingsStore::default();
        store.video.display_mode = DisplayMode::Window;
        app.insert_resource(store.clone());
        app.init_resource::<SettingsScreen>();
        app.insert_resource(PointerAvailability::fake(false));
        let window = app
            .world_mut()
            .spawn((Window::default(), PrimaryWindow))
            .id();
        app.add_systems(Update, apply_video);
        let grab = |app: &App| app.world().get::<CursorOptions>(window).unwrap().grab_mode;

        app.update();
        assert_eq!(grab(&app), CursorGrabMode::None);
        app.insert_resource(PointerAvailability::fake_visibility(true, false));
        app.update();
        assert_eq!(grab(&app), CursorGrabMode::None);
        app.insert_resource(PointerAvailability::fake(true));
        app.update();
        assert_eq!(grab(&app), CursorGrabMode::Confined);

        let mut screen = app.world_mut().resource_mut::<SettingsScreen>();
        screen.enter(&store, false);
        screen.draft.video.clip_mouse = false;
        app.update();
        assert_eq!(grab(&app), CursorGrabMode::None);
        app.world_mut()
            .resource_mut::<SettingsScreen>()
            .cancel(&store);
        app.update();
        assert_eq!(grab(&app), CursorGrabMode::Confined);

        let mut screen = app.world_mut().resource_mut::<SettingsScreen>();
        screen.enter(&store, false);
        screen.draft.video.display_mode = DisplayMode::WindowedFullscreen;
        app.update();
        assert_eq!(grab(&app), CursorGrabMode::None);
        app.insert_resource(PointerAvailability::fake(true));
        app.update();
        assert_eq!(grab(&app), CursorGrabMode::Confined);
    }

    // ---- протокол §11 «Смена разрешения» (круг 2 N-C20c) ----

    /// Явный пункт списка, отличный от прежнего, в `DisplayMode::Fullscreen`
    /// заводит протокол; «Как дал движок» (`None`) риска не несёт и его не
    /// заводит вовсе (`eventsettings.inc:463`: `i > 0`).
    #[test]
    fn picking_a_resolution_in_fullscreen_opens_the_confirm_protocol() {
        let store = SettingsStore::default();
        let mut screen = SettingsScreen::default();
        screen.enter(&store, false);
        screen.draft.video.display_mode = DisplayMode::Fullscreen;

        screen.pick_resolution(None, 1.0);
        assert!(
            screen.resolution_confirm.is_none(),
            "«как дал движок» не рискует нечитаемым экраном"
        );

        screen.pick_resolution(Some((1920, 1080)), 2.0);
        let confirm = screen.resolution_confirm.expect("протокол заведён");
        assert_eq!(
            confirm.previous, None,
            "прежнее значение — то, что было ДО смены"
        );
        assert_eq!(confirm.shown_at, 2.0);
        assert_eq!(screen.draft.video.resolution, Some((1920, 1080)));
    }

    #[test]
    fn window_accepts_picks_without_a_timer_and_borderless_ignores_them() {
        let mut screen = SettingsScreen::default();
        screen.enter(&SettingsStore::default(), false);
        screen.pick_display(DisplayMode::Window);
        screen.toggle_resolution_list();
        assert!(screen.resolution_open);
        screen.pick_resolution(Some((1920, 1080)), 5.0);
        assert!(screen.window.waiting());
        assert!(screen.resolution_confirm.is_none());
        assert_eq!(screen.draft.video.resolution, None);
        screen.toggle_resolution_list();
        screen.pick_display(DisplayMode::WindowedFullscreen);
        assert!(!screen.resolution_open);
        screen.toggle_resolution_list();
        assert!(!screen.resolution_open);
        screen.pick_resolution(Some((1920, 1080)), 5.0);
        assert!(!screen.window.waiting());
        assert!(screen.resolution_confirm.is_none());
        assert_eq!(screen.draft.video.resolution, None);
    }

    /// «Принять» (тег 401) просто гасит модалку, новое разрешение остаётся.
    #[test]
    fn approve_resolution_keeps_the_new_value() {
        let store = SettingsStore::default();
        let mut screen = SettingsScreen::default();
        screen.enter(&store, false);
        screen.draft.video.display_mode = DisplayMode::Fullscreen;
        screen.pick_resolution(Some((1920, 1080)), 0.0);
        screen.approve_resolution();
        assert!(screen.resolution_confirm.is_none());
        assert_eq!(screen.draft.video.resolution, Some((1920, 1080)));
    }

    /// «Отменить изменения» (тег 402) откатывает к прежнему значению — как по
    /// клику, так и (в системе [`resolution_timeout`]) по молчанию.
    #[test]
    fn revert_resolution_restores_the_previous_value() {
        let store = SettingsStore::default();
        let mut screen = SettingsScreen::default();
        screen.enter(&store, false);
        screen.draft.video.display_mode = DisplayMode::Fullscreen;
        screen.draft.video.resolution = Some((1280, 720));
        screen.pick_resolution(Some((1920, 1080)), 0.0);
        screen.revert_resolution();
        assert!(screen.resolution_confirm.is_none());
        assert_eq!(screen.draft.video.resolution, Some((1280, 720)));
    }

    #[test]
    fn fullscreen_starts_at_monitor_mode_until_explicit_resolution_pick() {
        let mut store = SettingsStore::default();
        store.video.resolution = Some((2560, 1440));
        let mut screen = SettingsScreen::default();
        screen.enter(&store, false);
        screen.pick_display(DisplayMode::Fullscreen);
        assert_eq!(screen.draft.video.resolution, None);
        screen.pick_resolution(Some((2560, 1440)), 0.0);
        assert!(screen.resolution_confirm.is_some());
        screen.revert_resolution();
        assert_eq!(screen.draft.video.resolution, None);
        assert_eq!(store.video.resolution, Some((2560, 1440)));
        screen.pick_resolution(Some((1920, 1080)), 1.0);
        screen.approve_resolution();
        screen.pick_display(DisplayMode::Window);
        screen.pick_display(DisplayMode::Fullscreen);
        assert_eq!(screen.draft.video.resolution, Some((1920, 1080)));
        screen.pick_display(DisplayMode::WindowedFullscreen);
        screen.accept(&mut store);
        let saved = from_ron(&ron::to_string(&store).unwrap());
        let mut reopened = SettingsScreen::default();
        reopened.enter(&saved, false);
        reopened.pick_display(DisplayMode::Fullscreen);
        assert_eq!(reopened.draft.video.resolution, Some((1920, 1080)));
    }

    /// N-C134: первая смена при «как дал движок» сохраняет исходную частоту.
    #[test]
    fn fullscreen_restores_desktop_or_saved_mode_on_cancel_and_timeout() {
        let desktop = VideoMode {
            physical_size: UVec2::new(1920, 1080),
            refresh_rate_millihertz: 60_000,
            bit_depth: 32,
        };
        let trial = VideoMode {
            physical_size: UVec2::new(1280, 720),
            refresh_rate_millihertz: 75_000,
            ..desktop
        };
        let saved = VideoMode {
            physical_size: UVec2::new(2560, 1440),
            ..desktop
        };
        for (previous, timeout) in [
            (None, false),
            (None, true),
            (Some(saved), false),
            (Some(saved), true),
        ] {
            let mut app = App::new();
            app.insert_resource(Time::<Real>::default());
            let mut store = SettingsStore::default();
            store.video.display_mode = DisplayMode::Fullscreen;
            let resolution = previous.map(|vm| (vm.physical_size.x, vm.physical_size.y));
            store.video.resolution = resolution;
            let initial = store.video.display_mode.window_mode();
            let mut screen = SettingsScreen::default();
            screen.enter(&store, false);
            app.insert_resource(store);
            app.insert_resource(screen);
            app.add_systems(Update, (resolution_timeout, apply_video).chain());
            let monitor = app
                .world_mut()
                .spawn(Monitor {
                    name: None,
                    physical_height: 1080,
                    physical_width: 1920,
                    physical_position: IVec2::ZERO,
                    refresh_rate_millihertz: Some(60_000),
                    scale_factor: 1.0,
                    video_modes: vec![
                        desktop,
                        VideoMode {
                            refresh_rate_millihertz: 144_000,
                            ..desktop
                        },
                        trial,
                        saved,
                    ],
                })
                .id();
            let window = app
                .world_mut()
                .spawn((
                    Window {
                        mode: initial,
                        resolution: (1920, 1080).into(),
                        ..default()
                    },
                    PrimaryWindow,
                    OnMonitor(monitor),
                ))
                .id();
            app.update();
            let w = app.world().get::<Window>(window).unwrap();
            assert_eq!(w.mode, DisplayMode::Fullscreen.window_mode_for(previous));
            assert_eq!(w.physical_size(), desktop.physical_size);
            app.world_mut()
                .resource_mut::<SettingsScreen>()
                .pick_resolution(Some((1280, 720)), 0.0);
            app.update();
            let check = |app: &App, mode: VideoMode, actual: VideoMode| {
                let w = app.world().get::<Window>(window).unwrap();
                assert_eq!(w.mode, DisplayMode::Fullscreen.window_mode_for(Some(mode)));
                // До события Resized сохраняется фактический размер.
                assert_eq!(w.physical_size(), actual.physical_size);
            };
            check(&app, trial, desktop);
            // Теперь ОС сообщает уже пробный режим, а не тот, с которого начали.
            {
                let mut m = app.world_mut().get_mut::<Monitor>(monitor).unwrap();
                m.physical_width = 1280;
                m.physical_height = 720;
                m.refresh_rate_millihertz = Some(75_000);
                app.world_mut()
                    .get_mut::<Window>(window)
                    .unwrap()
                    .resolution
                    .set_physical_resolution(1280, 720);
            }
            app.update();
            if timeout {
                app.world_mut()
                    .resource_mut::<Time<Real>>()
                    .advance_by(std::time::Duration::from_secs(11));
            } else {
                app.world_mut()
                    .resource_mut::<SettingsScreen>()
                    .revert_resolution();
            }
            app.update();
            check(&app, previous.unwrap_or(desktop), trial);
            let screen = app.world().resource::<SettingsScreen>();
            assert!(screen.resolution_confirm.is_none());
            assert_eq!(screen.draft.video.resolution, resolution);
            let restored = previous.unwrap_or(desktop);
            let size = restored.physical_size;
            app.world_mut()
                .get_mut::<Window>(window)
                .unwrap()
                .resolution
                .set_physical_resolution(size.x, size.y);
            app.update();
            check(&app, restored, restored);
        }
    }

    /// Автооткат по таймеру (`doprogress.inc:589-593`, порог 10 с): молчание
    /// до 10 с включительно ничего не делает, за порогом — откатывает и сам,
    /// одним прогоном системы (без ручного клика).
    #[test]
    fn resolution_timeout_reverts_after_ten_seconds_of_silence() {
        let mut app = App::new();
        app.insert_resource(Time::<Real>::default());
        app.insert_resource(SettingsStore::default());
        let mut screen = SettingsScreen::default();
        screen.enter(&SettingsStore::default(), false);
        screen.draft.video.display_mode = DisplayMode::Fullscreen;
        screen.draft.video.resolution = Some((1280, 720));
        screen.pick_resolution(Some((1920, 1080)), 0.0);
        app.insert_resource(screen);
        app.add_systems(Update, resolution_timeout);

        app.world_mut()
            .resource_mut::<Time<Real>>()
            .advance_by(std::time::Duration::from_secs_f32(9.0));
        app.update();
        assert!(
            app.world()
                .resource::<SettingsScreen>()
                .resolution_confirm
                .is_some(),
            "9 секунд — молчание ещё не превысило порог"
        );

        app.world_mut()
            .resource_mut::<Time<Real>>()
            .advance_by(std::time::Duration::from_secs_f32(2.0));
        app.update();
        let screen = app.world().resource::<SettingsScreen>();
        assert!(screen.resolution_confirm.is_none(), "11 секунд — автооткат");
        assert_eq!(screen.draft.video.resolution, Some((1280, 720)));
    }

    /// Пока модалка висит, «Принять»/«Отмена» экрана и переключение вкладок
    /// заблокированы ([`buttons`]) — проходят только клики модалки.
    #[test]
    fn buttons_ignore_the_screen_while_the_resolution_modal_is_up() {
        let mut app = App::new();
        app.insert_resource(Time::<Real>::default());
        app.insert_resource(SettingsStore::default());
        // `buttons` считает длину подстраницы хоткеев для стрелок скроллера —
        // ему нужны атлас и шрифты; пустых достаточно.
        app.insert_resource(HudAtlasRes::load(None));
        app.insert_resource(BitFonts::default());
        let mut screen = SettingsScreen::default();
        screen.enter(&SettingsStore::default(), false);
        screen.draft.video.display_mode = DisplayMode::Fullscreen;
        screen.pick_resolution(Some((1920, 1080)), 0.0);
        let tab_before = screen.tab;
        app.insert_resource(screen);
        app.add_systems(Update, buttons);

        app.world_mut()
            .spawn((Interaction::Pressed, SettingsClick::Tab(Tab::Sound)));
        app.update();
        let screen = app.world().resource::<SettingsScreen>();
        assert_eq!(
            screen.tab, tab_before,
            "вкладка не переключилась под модалкой"
        );
        assert!(screen.resolution_confirm.is_some());
    }

    /// `keys()` сама переадресует Enter/Escape модалке, а не зовёт
    /// `accept_and_save`/`cancel` экрана напрямую — Enter уходит на тег 401
    /// «Принять», Escape на тег 402 «Отменить» (`eventmodalmessage.inc:26-44`).
    /// Прогоняем именно систему `keys`, а не `approve_resolution`/
    /// `revert_resolution` руками: иначе тест не ловит регресс в самой
    /// переадресации.
    #[test]
    fn keys_route_enter_to_modal_approve_and_escape_to_modal_revert() {
        // Enter -> «Принять»: модалка гаснет, новое разрешение остаётся.
        let mut app = App::new();
        let store = SettingsStore::default();
        let mut screen = SettingsScreen::default();
        screen.enter(&store, false);
        screen.draft.video.display_mode = DisplayMode::Fullscreen;
        screen.draft.video.resolution = Some((1280, 720));
        screen.pick_resolution(Some((1920, 1080)), 0.0);
        assert!(screen.resolution_confirm.is_some(), "протокол заведён");
        app.insert_resource(store);
        app.insert_resource(screen);
        let mut keyboard = ButtonInput::<KeyCode>::default();
        keyboard.press(KeyCode::Enter);
        app.insert_resource(keyboard);
        app.add_systems(Update, keys);
        app.update();
        assert!(app
            .world()
            .resource::<SettingsScreen>()
            .resolution_confirm
            .is_some());
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::Enter);
        app.update();
        let screen = app.world().resource::<SettingsScreen>();
        assert!(screen.resolution_confirm.is_none(), "Enter гасит модалку");
        assert_eq!(
            screen.draft.video.resolution,
            Some((1920, 1080)),
            "Enter уходит на «Принять» — новое разрешение остаётся"
        );

        // Escape -> «Отменить»: модалка гаснет, разрешение откатывается.
        let mut app = App::new();
        let store = SettingsStore::default();
        let mut screen = SettingsScreen::default();
        screen.enter(&store, false);
        screen.draft.video.display_mode = DisplayMode::Fullscreen;
        screen.draft.video.resolution = Some((1280, 720));
        screen.pick_resolution(Some((1920, 1080)), 0.0);
        assert!(screen.resolution_confirm.is_some(), "протокол заведён");
        app.insert_resource(store);
        app.insert_resource(screen);
        let mut keyboard = ButtonInput::<KeyCode>::default();
        keyboard.press(KeyCode::Escape);
        app.insert_resource(keyboard);
        app.add_systems(Update, keys);
        app.update();
        assert!(app
            .world()
            .resource::<SettingsScreen>()
            .resolution_confirm
            .is_some());
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::Escape);
        app.update();
        let screen = app.world().resource::<SettingsScreen>();
        assert!(screen.resolution_confirm.is_none(), "Escape гасит модалку");
        assert_eq!(
            screen.draft.video.resolution,
            Some((1280, 720)),
            "Escape уходит на «Отменить» — откат к прежнему разрешению"
        );
    }

    // ---- N-C20d: вкладка «Горячие клавиши» -------------------------------

    /// Видимые строки: `build` без `%nat%`/`%com%`, шахты — одной строкой
    /// `gol` (`iro`/`coa` спрятаны), `interface` без `viewcollision`,
    /// `up`/`event` не показаны вовсе (§8.2). Число видимых — 45 из 55 по
    /// счёту спеки: 18 build (20 минус iro/coa) + 15 unit/squad + 1 interface
    /// (minimap, без viewcollision) + 11 select.
    #[test]
    fn hotkey_rows_match_the_visibility_filter() {
        let rows = hotkey_rows();
        assert_eq!(rows.len(), 45);
        assert!(rows.contains(&"build|%com%gol"), "шахта видна как gol");
        assert!(!rows.contains(&"build|%com%iro"));
        assert!(!rows.contains(&"build|%com%coa"));
        assert!(rows.contains(&"interface|minimap"));
        assert!(!rows.contains(&"interface|viewcollision"));
        assert!(!rows.iter().any(|a| a.starts_with("event|")));
        assert!(!rows.iter().any(|a| a.starts_with("up|")));
    }

    /// Ключ локали строки (§8.2): `build` берёт последние три буквы действия
    /// (шахты — `min`), остальные категории клеят хвост впритык.
    #[test]
    fn hotkey_label_suffix_matches_the_locale_keys() {
        assert_eq!(hotkey_label_suffix("build|%nat%cen"), "buildcen");
        assert_eq!(hotkey_label_suffix("build|%com%mil"), "buildmil");
        assert_eq!(hotkey_label_suffix("build|%com%gol"), "buildmin");
        assert_eq!(hotkey_label_suffix("build|%com%iro"), "buildmin");
        assert_eq!(hotkey_label_suffix("unit|attack"), "unitattack");
        assert_eq!(hotkey_label_suffix("select|allunits"), "selectallunits");
        assert_eq!(hotkey_label_suffix("interface|minimap"), "interfaceminimap");
    }

    /// «По умолчанию» на вкладке «Горячие клавиши» чистит [`Overrides`]
    /// целиком (наш аналог §9 п.4, суженный до текущей вкладки) — уже
    /// проверено в [`defaults_are_per_tab`], здесь — прямой путь через
    /// [`SettingsScreen::set_defaults`].
    #[test]
    fn set_defaults_on_hotkeys_tab_clears_overrides() {
        let mut screen = SettingsScreen {
            tab: Tab::Hotkeys,
            ..Default::default()
        };
        screen.draft.hotkeys.insert(
            "build|%nat%cen".to_string(),
            hotkeys::Rebind {
                key: "V".to_string(),
                alt: String::new(),
            },
        );
        screen.set_defaults();
        assert!(screen.draft.hotkeys.is_empty());
    }

    /// Успешное переназначение (§8.3 п.3-4): черновик получает новую
    /// привязку, ожидание клавиши гасится, модалка конфликта не встаёт.
    #[test]
    fn try_assign_hotkey_ok_writes_the_draft_and_clears_editing() {
        let mut screen = SettingsScreen {
            hotkey_editing: Some(HotkeyEdit {
                action: "build|%nat%cen",
                alt: false,
            }),
            ..Default::default()
        };
        screen.try_assign_hotkey("Ctrl+Shift+Alt+A".to_string());
        assert_eq!(
            screen.draft.hotkeys["build|%nat%cen"].key,
            "Ctrl+Shift+Alt+A"
        );
        assert!(screen.hotkey_editing.is_none());
        assert!(!screen.hotkey_conflict);
    }

    /// Конфликт (§8.3 п.3): черновик НЕ меняется, ожидание гасится, модалка
    /// встаёт («клавиша уже используется» — `hotkeysettings.inc:279-283`).
    #[test]
    fn try_assign_hotkey_conflict_shows_the_modal_without_writing() {
        let mut screen = SettingsScreen {
            hotkey_editing: Some(HotkeyEdit {
                action: "build|%nat%hou",
                alt: false,
            }),
            ..Default::default()
        };
        // `C` уже занята `build|%nat%cen` — та же группа `build`.
        screen.try_assign_hotkey("C".to_string());
        assert!(!screen.draft.hotkeys.contains_key("build|%nat%hou"));
        assert!(screen.hotkey_editing.is_none());
        assert!(screen.hotkey_conflict);
    }

    /// Заведомо недопустимая клавиша (`P` голым, зашита под палитру) —
    /// молчаливый игнор: ожидание остаётся открытым, черновик не трогается,
    /// модалки нет (`hotkeysettings.inc:258-259`).
    #[test]
    fn try_assign_hotkey_ignored_keeps_waiting() {
        let mut screen = SettingsScreen {
            hotkey_editing: Some(HotkeyEdit {
                action: "build|%nat%cen",
                alt: false,
            }),
            ..Default::default()
        };
        screen.try_assign_hotkey("P".to_string());
        assert!(!screen.draft.hotkeys.contains_key("build|%nat%cen"));
        assert_eq!(
            screen.hotkey_editing,
            Some(HotkeyEdit {
                action: "build|%nat%cen",
                alt: false
            })
        );
        assert!(!screen.hotkey_conflict);
    }

    /// Escape во время ожидания снимает привязку (§8.3 п.3, пустая строка).
    #[test]
    fn try_assign_hotkey_empty_string_clears_the_binding() {
        let mut screen = SettingsScreen {
            hotkey_editing: Some(HotkeyEdit {
                action: "build|%nat%cen",
                alt: false,
            }),
            ..Default::default()
        };
        screen.draft.hotkeys.insert(
            "build|%nat%cen".to_string(),
            hotkeys::Rebind {
                key: "C".to_string(),
                alt: String::new(),
            },
        );
        screen.try_assign_hotkey(String::new());
        assert_eq!(screen.draft.hotkeys["build|%nat%cen"].key, "");
        assert!(screen.hotkey_editing.is_none());
    }

    /// Правый клик снимает привязку немедленно, минуя ожидание и конфликт.
    #[test]
    fn clear_hotkey_wipes_the_binding_without_a_modal() {
        let mut screen = SettingsScreen::default();
        screen.clear_hotkey("build|%nat%cen", false);
        assert_eq!(screen.draft.hotkeys["build|%nat%cen"].key, "");
        assert!(!screen.hotkey_conflict);
    }

    /// Смена вкладки гасит ожидание клавиши (`eventsettings.inc:813`), смена
    /// подстраницы — нет (оригинал `gint_gui_hotkeytoedit` там не трогает).
    #[test]
    fn tab_switch_clears_editing_but_subpage_switch_does_not() {
        let mut screen = SettingsScreen {
            tab: Tab::Hotkeys,
            hotkey_editing: Some(HotkeyEdit {
                action: "build|%nat%cen",
                alt: false,
            }),
            ..Default::default()
        };
        screen.set_hotkey_page(HotkeyPage::Changeable);
        assert!(screen.hotkey_editing.is_some(), "подстраница не гасит");
        screen.set_tab(Tab::Video);
        assert!(screen.hotkey_editing.is_none(), "вкладка гасит");
    }

    #[test]
    fn wheel_position_survives_rebuild_until_page_click() {
        let mut app = App::new();
        app.init_resource::<SettingsScreen>()
            .add_systems(Update, remember_hotkey_scroll);
        app.world_mut()
            .spawn((HotkeyLayer, widgets::LayerPosition(0.75)));
        app.update();
        let mut screen = app.world_mut().resource_mut::<SettingsScreen>();
        assert_eq!(screen.hotkey_scroll, 0.75);
        assert_eq!(screen.rev, 0);
        screen.set_hotkey_page(HotkeyPage::Fixed);
        assert_eq!(screen.hotkey_scroll, 0.);
        assert_eq!(screen.rev, 1);
        screen.hotkey_scroll = 0.3;
        screen.set_hotkey_page(HotkeyPage::Changeable);
        assert_eq!(screen.hotkey_scroll, 0.);
        assert_eq!(screen.rev, 2);
    }
}
