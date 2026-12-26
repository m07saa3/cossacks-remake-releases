//! Модель состояния экрана: слот лобби, настройки генератора карты,
//! дополнительные опции и ресурс [`LobbyState`] с маркерами узлов.

use super::*;

// Индекс строки соответствует стороне матча. Менять слот в LAN может
// только сервер, копия в UI нужна для тех же виджетов в Solo.
pub use server::room::RoomSlot as Slot;

/// Настройки генератора — `TMapSettingsGen` (`classes.script:58-67`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct GenSettings {
    /// 0 «Лето», 2 «Зима», 3 «Пустыня», −1 «Случайно».
    pub season: i32,
    /// 0..8 типов + 9 «Случайно».
    pub terrain_type: u8,
    /// 0..4 рельефов + 5 «Случайно».
    pub relief_type: u8,
    /// 0..3 наборов + 4 «Случайно».
    pub resource_start: u8,
    /// 0..2 плотностей + 3 «Случайно».
    pub resource_mines: u8,
    /// ТЕГ размера карты (3/0/1/2), не индекс.
    pub map_size: i32,
}

impl Default for GenSettings {
    /// Умолчания первого запуска (`map.script:250-253`, спека §12).
    fn default() -> Self {
        GenSettings {
            season: SEASON_SUMMER,
            terrain_type: 0,
            relief_type: 3,
            resource_start: 2,
            resource_mines: 1,
            map_size: 0,
        }
    }
}

/// «Дополнительные опции» — `TMapSettingsAdditional` (`classes.script:68-84`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Additional {
    pub starting_units: u8,
    pub balloon: u8,
    pub cannons: u8,
    /// КОД мирного времени (см. [`PEACETIME_ORDER`]).
    pub peacetime: u8,
    pub century18: u8,
    pub capture: u8,
    pub marketdip: u8,
    pub teams: u8,
    pub limit: u8,
    pub gamespeed: i32,
    pub adviser: u8,
    /// Какая строка селектора раскрыта в нижнем списке.
    pub active_option: usize,
}

impl Default for Additional {
    /// `map.script:254`, `:324-326`: союзники «Рядом», селектор на первой
    /// строке. Для новой партии сразу «Очень быстрая» (решение 20.12.2026).
    fn default() -> Self {
        Additional {
            starting_units: 0,
            balloon: 0,
            cannons: 0,
            peacetime: 0,
            century18: 0,
            capture: 0,
            marketdip: 0,
            teams: 1,
            limit: 0,
            gamespeed: server::DEFAULT_MATCH_SPEED.into(),
            adviser: 0,
            active_option: 0,
        }
    }
}

/// Какой комбобокс сейчас раскрыт.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Combo {
    Ai(usize),
    Nation(usize),
    Team(usize),
    Season,
    Terrain,
    Relief,
    ResourceStart,
    ResourceMines,
    MapSize,
    AddSelector,
    AddValue,
}

/// Состояние экрана лобби (живёт всю жизнь процесса — выбор игрока переживает
/// выход из партии в меню).
#[derive(Resource)]
pub struct LobbyState {
    // Настройки последней запущенной партии текущего сеанса клиента.
    pub(super) last_started: Option<(Vec<Slot>, GenSettings, Additional)>,
    pub slots: Vec<Slot>,
    pub gen: GenSettings,
    pub add: Additional,
    pub(super) room: Option<Box<room::Connection>>,
    pub(super) chat_draft: (String, bool),
    /// Выбор раскладки. При поиске сервера соединение уже есть, а экран ещё не сменился.
    pub online: bool,
    /// Куплены ли DLC зимы/пустыни/`exp1` (оригинал читает
    /// `gProfile.lastknowndlcs`; у нас всё доступно).
    pub dlcs: u8,
    /// Раскрытый комбобокс.
    pub open: Option<Combo>,
    /// Счётчик правок: экран пересобирается, когда он ушёл вперёд.
    pub(super) rev: u64,
    /// На какой правке собран показанный экран.
    pub(super) built: Option<u64>,
}

impl Default for LobbyState {
    /// Умолчания первого запуска (спека §12): слот 0 — человек, слот 1 — ИИ
    /// лёгкого уровня, остальные пусты; нации «Случайно», цвет = индекс слота.
    fn default() -> Self {
        let mut slots: Vec<Slot> = (0..MAX_PLAYER_COUNT).map(Slot::empty).collect();
        slots[0].exists = true;
        slots[0].name = "Игрок".into();
        slots[1].exists = true;
        slots[1].ai = true;
        slots[1].ai_difficulty = 0;
        LobbyState {
            last_started: None,
            slots,
            gen: GenSettings::default(),
            add: Additional::default(),
            online: false,
            room: None,
            chat_draft: default(),
            dlcs: data::nation::dlc::ALL,
            open: None,
            rev: 0,
            built: None,
        }
    }
}

impl LobbyState {
    /// eventmainmenu.inc:64-76, map.script:216-229. Незавершённые
    /// изменения сбрасываются. Наёмник получает свой цвет в match_colors.
    pub fn open_solo(&mut self) {
        let last = self.last_started.take();
        *self = Self {
            dlcs: self.dlcs,
            last_started: last,
            ..default()
        };
        if let Some((slots, gen, add)) = &self.last_started {
            self.slots.clone_from(slots);
            self.gen = *gen;
            self.add = *add;
            for (i, slot) in self.slots.iter_mut().enumerate() {
                slot.color = i as u8;
            }
        }
        // showcustomgame.inc:42,46,756–757. В Solo без exp1 хозяин
        // принудительно выбирает «Без помощника». После восстановления
        // направляем клики в видимую строку, как в screen::labels.
        if self.dlcs & data::nation::dlc::EXP1 == 0 {
            self.add.adviser = 1;
            self.add.active_option = self.add.active_option.min(self.add_option_count() - 1);
        }
    }

    /// Пометить состояние изменённым — экран пересоберётся в этом же кадре.
    pub fn touch(&mut self) {
        self.rev = self.rev.wrapping_add(1);
    }

    /// Сколько строк игроков показывает экран (`:269-280`, `:560`).
    pub fn rows(&self) -> usize {
        if self.online {
            ONLINE_ROWS
        } else {
            OFFLINE_ROWS
        }
    }

    /// Высота панели игроков (`222 + cPlayerPanelAddHeight`).
    pub fn player_panel_h(&self) -> f32 {
        222.0
            + if self.online {
                PANEL_ADD_HEIGHT_ONLINE
            } else {
                PANEL_ADD_HEIGHT
            }
    }

    /// `totalnonspecplayers` (`:56-64`) — сколько играющих сейчас. Оффлайн
    /// спектаторов нет, поэтому считаются все существующие слоты.
    pub fn playing(&self) -> usize {
        self.slots
            .iter()
            .filter(|s| s.exists && s.cid != SPECTATOR)
            .count()
    }

    /// `baicountok` (`:575`) — можно ли добавить ещё играющего.
    pub fn can_add_player(&self) -> bool {
        self.playing() < MAX_NON_SPECTATORS
    }

    /// Строк селектора доп. опций: 11 только у сетевого клиента или владельца
    /// DLC `exp1` (`:833-837`).
    pub fn add_option_count(&self) -> usize {
        if self.guest() || self.dlcs & data::nation::dlc::EXP1 != 0 {
            ADD_OPTIONS.len()
        } else {
            ADD_OPTIONS_BASE
        }
    }
}

/// Корень экрана (сносится при пересборке и при уходе с экрана).
#[derive(Component)]
pub struct LobbyRoot;

/// Что делает клик по элементу экрана.
#[derive(Component, Clone, Copy)]
pub enum LobbyClick {
    /// Раскрыть/свернуть комбобокс.
    Open(Combo),
    /// Выбрать значение в раскрытом комбобоксе (число — ТЕГ строки).
    Pick(Combo, i32),
    CopyInvitation(u8),
    ExportInvitations,
    Start,
    Leave,
    Back,
}

/// Флажок цвета слота: он не кнопка, а активная картинка, и ПКМ у неё своё
/// значение (`eventcustomgame.inc:193-241`), поэтому клик ловится геометрией.
#[derive(Component, Clone, Copy)]
pub struct ColorFlag(pub usize);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_solo_restores_last_match_but_resets_colors_and_dropdown() {
        let mut lobby = LobbyState::default();
        lobby.slots[0].color = 5;
        lobby.slots[1].ai_difficulty = 3;
        lobby.gen.terrain_type = 4;
        lobby.last_started = Some((lobby.slots.clone(), lobby.gen, lobby.add));
        lobby.slots[1].ai_difficulty = 0;
        lobby.gen.terrain_type = 1;
        lobby.open = Some(Combo::Nation(1));
        lobby.open_solo();
        assert_eq!(lobby.slots[1].ai_difficulty, 3);
        assert_eq!(lobby.gen.terrain_type, 4);
        assert_eq!(lobby.open, None);
        assert_eq!(match_colors(&lobby), playercolor::default_colors());
    }
}
