//! Раскладка экрана и система кадра: геометрия окна и строк, подписи
//! изменчивых полей и `sync` — пересборка дерева при смене состояния.

use super::*;

/// Левый верх окна экрана. `_gui_CreateParent` с `halParentMiddle/
/// valParentMiddle` считает ЦЕЛЫМИ — `(родитель − размер) div 2`, то есть с
/// округлением ВНИЗ; flex-центрирование Bevy даёт другое округление половинки
/// и уводит весь экран на пиксель-два (замер 2026-08-14: при клиентской
/// области 1920×1025 оригинал ставит окно в (441, 137)).
pub fn window_origin(viewport: (f32, f32)) -> (f32, f32) {
    (
        ((viewport.0 - WINDOW_W) / 2.0).floor().max(0.0),
        ((viewport.1 - WINDOW_H) / 2.0).floor().max(0.0),
    )
}

/// Y строки игрока `i` (`posy = 103 + i*29`).
pub fn row_y(i: usize) -> f32 {
    ROW_Y0 + ROW_STEP * i as f32
}

/// Y строки правой колонки настроек (тот же шаг `cOffY = 29`).
pub fn settings_y(i: usize) -> f32 {
    ROW_Y0 + ROW_STEP * i as f32
}

/// Номер фона `combobox.background.N` для комбобокса номер `index` в порядке
/// создания. Оригинал фиксирует `SetRandomKey(260)` и тратит один `RandomExt`
/// на комбобокс (`showcustomgame.inc:511-512`, `gui.script:1044`), чем делает
/// раскладку фонов детерминированной. Поток движка нам недоступен (спека §17
/// п. 2), поэтому берём СВОЙ детерминированный поток от того же ключа 260:
/// картинка стабильна между кадрами и запусками, что и требуется для сверки.
pub fn combo_background(index: usize) -> u8 {
    let mut rng = sim::rng::Rng::new(260);
    let mut n = 1;
    for _ in 0..=index {
        n = 1 + rng.range(6) as u8;
    }
    n
}

/// Пересборка экрана: живёт, пока `MenuState::screen == Screen::Custom`, и
/// собирается заново на каждую правку [`LobbyState`] (раскрытый комбобокс —
/// тоже правка), как `bupdate = True` оригинала (спека §3.2).
#[allow(clippy::too_many_arguments)] // экран собирает и атлас, и шрифты, и состояние
pub fn sync(
    mut commands: Commands,
    mut atlas: ResMut<HudAtlasRes>,
    mut images: ResMut<Assets<Image>>,
    fonts: Res<BitFonts>,
    ui_font: Res<UiFont>,
    menu: Res<MenuState>,
    mut lobby: ResMut<LobbyState>,
    roots: Query<Entity, With<LobbyRoot>>,
    windows: Query<&Window>,
) {
    if menu.screen != Screen::Custom {
        if !roots.is_empty() {
            for e in &roots {
                commands.entity(e).despawn();
            }
            lobby.built = None;
        }
        return;
    }
    if lobby.built == Some(lobby.rev) && !roots.is_empty() {
        return;
    }
    for e in &roots {
        commands.entity(e).despawn();
    }
    // Нормализация цветов идёт при КАЖДОМ показе экрана (`:419-420`).
    if !lobby.online {
        normalize_colors(&mut lobby.slots);
    }
    lobby.built = Some(lobby.rev);
    let viewport = windows.iter().next().map_or((WINDOW_W, WINDOW_H), |w| {
        (w.resolution.width(), w.resolution.height())
    });
    build(
        &mut commands,
        &mut atlas,
        &mut images,
        &fonts,
        &ui_font,
        &lobby,
        viewport.1,
        window_origin(viewport),
    );
}

/// Строки комбобокса: (ТЕГ, подпись). Тег, а не индекс, — потому что половина
/// списков оригинала ищет текущий пункт именно по тегу.
pub type ComboItems = Vec<(i32, String)>;

/// Одна строка панели «Настройки»: подпись слева и список значений справа.
pub(super) struct SettingRow {
    pub(super) caption: String,
    pub(super) items: ComboItems,
}

/// Все подписи экрана, собранные ДО построения дерева: дальше `atlas` занят
/// изменяемым заимствованием (нарезка спрайтов), а локаль читается из него же.
pub(super) struct Labels {
    pub(super) title: String,
    pub(super) columns: [String; 4],
    pub(super) header_settings: String,
    pub(super) header_additional: String,
    pub(super) settings: [SettingRow; 6],
    pub(super) nations: ComboItems,
    pub(super) roles: ComboItems,
    pub(super) teams: ComboItems,
    pub(super) slot_nation: Vec<String>,
    pub(super) add_rows: Vec<String>,
    pub(super) add_values: ComboItems,
    pub(super) add_current: String,
    pub(super) btn_start: String,
    pub(super) btn_back: String,
    pub(super) btn_leave: String,
}

pub(super) fn labels(atlas: &HudAtlasRes, fonts: &BitFonts, lobby: &LobbyState) -> Labels {
    let count = lobby.add_option_count();
    let active = lobby.add.active_option.min(count.saturating_sub(1));
    let add_values = add_value_items(atlas, active, lobby.online);
    let tag = add_value_tag(&lobby.add, active);
    let mut roles = ai_items(atlas);
    if lobby.online {
        roles.push((CLOSED, "Закрыто".into()));
    }
    if !lobby.online {
        roles.push((LAN_PLAYER, "Игрок LAN".into()));
    }
    Labels {
        title: if lobby.internet() {
            "Интернет · UDP 7778".into()
        } else if lobby.online {
            atlas.misc_text("menu.multiplayerroom", "Комната")
        } else {
            atlas.misc_text("menu.customgame", "Случайная карта")
        },
        columns: [
            atlas.gui_text("customgame.text.player", "Игроки"),
            atlas.gui_text("customgame.text.nation", "Нация"),
            atlas.gui_text("customgame.text.team", "Ком."),
            atlas.gui_text("customgame.text.color", "Цвет"),
        ],
        header_settings: atlas.gui_text("settings.text.header", "Настройки"),
        header_additional: atlas.gui_text("customgame.text.additional", "Дополнительные опции"),
        settings: [
            SettingRow {
                caption: atlas.new_text("customgame.text.season", "Сезон"),
                items: season_items(
                    atlas,
                    allow_winter(lobby.room_dlcs()),
                    allow_desert(lobby.room_dlcs()),
                ),
            },
            SettingRow {
                caption: atlas.gui_text("customgame.text.terraintype", "Тип карты"),
                items: terrain_items(atlas),
            },
            SettingRow {
                caption: atlas.gui_text("customgame.text.relieftype", "Вид рельефа"),
                items: relief_items(atlas),
            },
            SettingRow {
                caption: atlas.gui_text("customgame.text.initialresources", "Стартовые ресурсы"),
                items: resource_start_items(atlas),
            },
            SettingRow {
                caption: atlas.gui_text("customgame.text.minerals", "Ресурсы"),
                items: resource_mines_items(atlas),
            },
            SettingRow {
                caption: atlas.new_text("map.size", "Размер карты"),
                items: map_size_items(atlas),
            },
        ],
        nations: nation_items(atlas, lobby.room_dlcs()),
        roles,
        teams: team_items(),
        slot_nation: lobby
            .slots
            .iter()
            .map(|s| nation_label(atlas, s.cid))
            .collect(),
        add_rows: (0..count)
            .map(|i| {
                truncate_to_width(
                    &add_option_row(atlas, &lobby.add, i, lobby.online),
                    ADD_SELECTOR_TEXT_W,
                    |s| fonts.text_width(widgets::COMBOBOX_FONT, s),
                )
            })
            .collect(),
        add_current: add_values
            .iter()
            .find(|(t, _)| *t == tag)
            .map(|(_, s)| s.clone())
            .unwrap_or_default(),
        add_values,
        btn_start: if lobby.guest() {
            "Готов".into()
        } else {
            atlas.gui_text("customgame.btn.startgame", "Начать игру")
        },
        btn_back: atlas.gui_text("menu.btn.backtomainmenu", "В главное меню"),
        btn_leave: atlas.gui_text("menu.btn.leaveroom", "Покинуть комнату"),
    }
}

/// Текущее значение шести списков «Настроек» — теги в порядке строк.
pub(super) fn settings_tags(lobby: &LobbyState) -> [i32; 6] {
    [
        lobby.gen.season,
        i32::from(lobby.gen.terrain_type),
        i32::from(lobby.gen.relief_type),
        i32::from(lobby.gen.resource_start),
        i32::from(lobby.gen.resource_mines),
        lobby.gen.map_size,
    ]
}

/// Какие комбобоксы стоят в шести строках «Настроек».
pub(super) const SETTINGS_COMBOS: [Combo; 6] = [
    Combo::Season,
    Combo::Terrain,
    Combo::Relief,
    Combo::ResourceStart,
    Combo::ResourceMines,
    Combo::MapSize,
];
