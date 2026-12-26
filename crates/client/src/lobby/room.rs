//! Предматчевая комната LAN. Владелец состава — сервер, у окна только
//! снимок для показа. Сокет гостя переходит в игровой поток без переподключения.
use super::*;
use server::room::{GuestStatus, RoomGuest, RoomHost, RoomState};
use std::net::{Ipv4Addr, SocketAddr};

pub(super) const CLOSED: i32 = -3;
pub(super) const KICK: i32 = -4;
pub(super) use server::room::SPECTATOR;

#[derive(Resource)]
pub(crate) struct RoomLink(pub Option<net::UdpClientTransport>);

// Ровно один экземпляр на процесс, Connection уже размещён в Box.
#[allow(clippy::large_enum_variant)]
pub(super) enum Endpoint {
    Host(RoomHost, u64),
    Guest(RoomGuest, SocketAddr, String),
}

pub(super) struct Connection {
    endpoint: Endpoint,
    // При CR_LOOPBACK_ONLY интернет-транспорт запрещён. В тестах подставляем
    // только его признак, оставляя настоящие опрос комнаты и проверку ревизии.
    #[cfg(test)]
    simulate_internet: bool,
    view: Option<RoomState>,
    dlcs: u8,
    pub(super) copied: [bool; 10],
    pub(super) invite_status: String,
    host_addresses: Option<String>,
}

impl Connection {
    fn new(endpoint: Endpoint, dlcs: u8) -> Self {
        Self {
            endpoint,
            #[cfg(test)]
            simulate_internet: false,
            view: None,
            dlcs,
            copied: default(),
            invite_status: default(),
            host_addresses: None,
        }
    }
}

fn encode(gen: GenSettings, mut add: Additional, dlcs: u8) -> Vec<u8> {
    // Индекс раскрытого списка не часть согласуемой настройки.
    add.active_option = 0;
    bincode::serde::encode_to_vec((gen, add, dlcs), bincode::config::standard())
        .expect("fixed lobby settings")
}

fn host_addresses(local: Option<Ipv4Addr>, public: Option<Ipv4Addr>) -> String {
    let local = local.map_or_else(|| "не найден".into(), |ip| ip.to_string());
    let public = public.map_or_else(|| "не указан".into(), |ip| ip.to_string());
    format!("UDP 7778 · Общий пароль\nЛокальный IPv4: {local}\nВнешний IPv4: {public}")
}

#[test]
fn protected_host_shows_advertised_addresses() {
    let local = Some("192.168.1.20".parse().unwrap());
    let public = Some("8.8.8.8".parse().unwrap());
    assert_eq!(
        host_addresses(local, public),
        "UDP 7778 · Общий пароль\nЛокальный IPv4: 192.168.1.20\nВнешний IPv4: 8.8.8.8"
    );
    assert!(host_addresses(local, None).contains("Внешний IPv4: не указан"));
    assert!(host_addresses(None, public).contains("Локальный IPv4: не найден"));
}

impl LobbyState {
    pub(crate) fn create_room(
        &mut self,
        port: u16,
        name: String,
        seed: u64,
    ) -> std::io::Result<()> {
        self.open_room(name, seed, |name, options| {
            RoomHost::bind(port, name, options)
        })
    }
    pub(crate) fn create_invitations(
        &mut self,
        ip: Ipv4Addr,
        name: String,
        seed: u64,
    ) -> std::io::Result<()> {
        self.open_room(name, seed, |name, options| {
            RoomHost::internet_codes(ip, name, options)
        })
    }

    pub(crate) fn create_protected(
        &mut self,
        local: Option<Ipv4Addr>,
        public: Option<Ipv4Addr>,
        name: String,
        seed: u64,
        password: &str,
    ) -> std::io::Result<()> {
        self.open_room(name, seed, |name, options| {
            RoomHost::protected(local, public, name, options, password)
        })?;
        self.room.as_mut().unwrap().host_addresses = Some(host_addresses(local, public));
        Ok(())
    }

    fn open_room(
        &mut self,
        name: String,
        seed: u64,
        bind: impl FnOnce(String, Vec<u8>) -> std::io::Result<RoomHost>,
    ) -> std::io::Result<()> {
        self.open_solo();
        self.add.gamespeed = server::DEFAULT_MATCH_SPEED.into();
        let mut host = bind(name, encode(self.gen, self.add, self.dlcs))?;
        host.set_exp1(self.dlcs & data::nation::dlc::EXP1 != 0);
        self.room = Some(Box::new(Connection::new(
            Endpoint::Host(host, seed),
            self.dlcs,
        )));
        self.refresh();
        Ok(())
    }

    pub(crate) fn join_room(&mut self, addr: SocketAddr, name: String) -> std::io::Result<()> {
        let guest = RoomGuest::connect(addr, name.clone())?;
        self.use_guest(guest, addr, name);
        Ok(())
    }
    pub(crate) fn join_invited(
        &mut self,
        invitation: net::udp::Invitation,
        name: String,
    ) -> std::io::Result<()> {
        let addr = invitation.address();
        let guest = RoomGuest::invited(invitation, name.clone())?;
        self.use_guest(guest, addr, name);
        Ok(())
    }
    fn use_guest(&mut self, guest: RoomGuest, addr: SocketAddr, name: String) {
        self.room = Some(Box::new(Connection::new(
            Endpoint::Guest(guest, addr, name),
            self.dlcs,
        )));
    }

    pub(crate) fn leave_room(&mut self) {
        self.room = None;
        self.online = false;
        self.open = None;
        self.chat_draft = default();
    }

    pub(crate) fn internet(&self) -> bool {
        self.room.as_ref().is_some_and(|c| {
            #[cfg(test)]
            if c.simulate_internet {
                return true;
            }
            match &c.endpoint {
                Endpoint::Guest(guest, ..) => guest.is_internet(),
                Endpoint::Host(host, ..) => host.is_internet(),
            }
        })
    }

    pub(super) fn personal_invitations(&self) -> bool {
        matches!(self.room.as_deref().map(|conn| &conn.endpoint),
            Some(Endpoint::Host(host, ..)) if host.is_internet() && !host.password_enabled())
    }

    pub(super) fn password_notice(&self) -> Option<String> {
        let conn = self.room.as_deref()?;
        match &conn.endpoint {
            Endpoint::Host(..) => conn.host_addresses.clone(),
            Endpoint::Guest(guest, addr, _) => {
                let persisted = guest.password_persisted()?;
                let route = match addr.ip() {
                    std::net::IpAddr::V4(ip) if net::udp::is_private_ipv4(ip) => "Локальный",
                    _ => "Внешний",
                };
                let mut notice = format!("{route} IPv4 хоста: {addr}");
                if !persisted {
                    notice.push_str("\nЗащищённое хранилище недоступно. Вернуться в матч можно только до закрытия игры.");
                }
                Some(notice)
            }
        }
    }

    pub(super) fn invitation_action(
        &mut self,
        action: LobbyClick,
        window: Option<&bevy::window::RawHandleWrapper>,
    ) {
        let Some(conn) = self.room.as_deref_mut() else {
            return;
        };
        let Endpoint::Host(host, _) = &conn.endpoint else {
            return;
        };
        if !host.is_internet() || host.password_enabled() {
            return;
        }
        conn.invite_status = match action {
            LobbyClick::CopyInvitation(seat) => {
                match host
                    .invitation_code(seat)
                    .map(|code| menu::internet::clipboard::copy(window, &code))
                {
                    Some(Ok(())) => {
                        conn.copied[usize::from(seat - 1)] = true;
                        format!("Приглашение №{seat} скопировано")
                    }
                    Some(Err(error)) => error.to_string(),
                    None => "Приглашение недоступно. Создайте новую комнату".into(),
                }
            }
            LobbyClick::ExportInvitations => match export_invitations(host) {
                Ok(folder) => format!("Сохранено в Invitations/{folder}"),
                Err(_) => "Не удалось записать файлы в Invitations".into(),
            },
            _ => return,
        };
        self.touch();
    }

    pub(super) fn guest(&self) -> bool {
        self.online
            && !matches!(
                self.room.as_deref().map(|r| &r.endpoint),
                Some(Endpoint::Host(..))
            )
    }

    pub(super) fn local_row(&self) -> usize {
        match self.room.as_deref().map(|r| &r.endpoint) {
            Some(Endpoint::Guest(guest, ..)) => guest.index(),
            _ => 0,
        }
    }

    pub(super) fn room_dlcs(&self) -> u8 {
        self.room.as_deref().map_or(self.dlcs, |c| c.dlcs)
    }

    pub(super) fn view(&self) -> Option<&RoomState> {
        self.room.as_deref()?.view.as_ref()
    }

    pub(super) fn can_change(&self, c: Combo) -> bool {
        if !self.online {
            return true;
        }
        match c {
            Combo::Team(i) | Combo::Nation(i) => self
                .slots
                .get(i)
                .is_some_and(|s| s.exists && (i == self.local_row() || (!self.guest() && s.ai))),
            Combo::Ai(i) => !self.guest() && i > 0 && i < ONLINE_ROWS,
            Combo::AddSelector => true,
            _ => !self.guest(),
        }
    }

    // showcustomgame.inc:573,663–674. Нулевой слот тоже человек.
    // При заполненной комнате зритель может выбрать только наблюдение.
    pub(super) fn spectator_only(&self, i: usize) -> bool {
        self.online
            && self.slots.get(i).is_some_and(|s| s.cid == SPECTATOR)
            && !self.can_add_player()
    }

    pub(super) fn can_start(&self) -> bool {
        if !self.online {
            return true;
        }
        if self.guest() {
            self.slots
                .get(self.local_row())
                .is_some_and(|s| s.exists && !s.ready)
        } else {
            self.view().is_some_and(|s| s.can_start()) && all_ready(&self.slots, ONLINE_ROWS)
        }
    }

    fn refresh(&mut self) -> bool {
        let Some(conn) = self.room.as_deref_mut() else {
            return false;
        };
        let state = match &conn.endpoint {
            Endpoint::Host(host, _) => host.state(),
            Endpoint::Guest(guest, ..) => guest.state(),
        };
        if conn.view.as_ref() == Some(state) {
            return true;
        }
        let Ok(((gen, mut add, dlcs), len)) = bincode::serde::decode_from_slice::<
            (GenSettings, Additional, u8),
            _,
        >(&state.options, bincode::config::standard()) else {
            return false;
        };
        if len != state.options.len() {
            return false;
        }
        if !self.online {
            self.open = None;
            self.add.active_option = 0;
        }
        self.online = true;
        add.active_option = self.add.active_option;
        self.gen = gen;
        self.add = add;
        self.slots[..ONLINE_ROWS].clone_from_slice(&state.slots);
        conn.dlcs = dlcs;
        conn.view = Some(state.clone());
        if self.open.is_some_and(|c| !self.can_change(c)) {
            self.open = None
        }
        self.touch();
        true
    }

    pub(super) fn publish_slot(&mut self, i: usize) {
        let Some(conn) = self.room.as_deref_mut() else {
            return;
        };
        let slot = self.slots[i].clone();
        match &mut conn.endpoint {
            Endpoint::Host(host, _) => {
                host.edit(i, slot);
            }
            Endpoint::Guest(guest, ..) => {
                guest.edit(slot);
            }
        }
        // Включая отказ: не оставлять локальную догадку о состоянии комнаты.
        conn.view = None;
        self.refresh();
    }

    pub(super) fn pick(&mut self, c: Combo, tag: i32) {
        if !self.can_change(c) {
            return;
        }
        if let Combo::Nation(i) = c {
            if self.spectator_only(i) && tag != i32::from(SPECTATOR) {
                return;
            }
        }
        if !self.online || c == Combo::AddSelector {
            apply_pick(self, c, tag);
            return;
        }
        match c {
            Combo::Ai(i) if self.slots[i].exists && !self.slots[i].ai => {
                if tag == KICK {
                    if let Some(Endpoint::Host(host, _)) =
                        self.room.as_deref_mut().map(|r| &mut r.endpoint)
                    {
                        host.kick(i);
                        self.refresh();
                    }
                }
            }
            Combo::Ai(i) | Combo::Nation(i) | Combo::Team(i) => {
                if c == Combo::Ai(i) && tag == CLOSED {
                    self.slots[i] = Slot::empty(i);
                    self.slots[i].closed = true;
                } else {
                    apply_pick(self, c, tag);
                    if matches!(c, Combo::Ai(_)) && self.slots[i].exists {
                        self.slots[i].color =
                            check_double_color(&self.slots, i, self.slots[i].color, false, true);
                    }
                }
                self.publish_slot(i);
            }
            _ => {
                apply_pick(self, c, tag);
                if let Some(conn) = self.room.as_deref_mut() {
                    if let Endpoint::Host(host, _) = &mut conn.endpoint {
                        host.options(encode(self.gen, self.add, self.dlcs));
                        conn.view = None;
                        self.refresh();
                    }
                }
            }
        }
    }

    pub(super) fn start_lan(
        &mut self,
        commands: &mut Commands,
        menu: &mut MenuState,
        game_dir: &GameDirRes,
    ) {
        let Some((args, start)) = self.take_start(menu) else {
            return;
        };
        use crate::hostctl::{HostGuard, HostHandle, HostMode};
        commands.insert_resource(HostGuard(HostHandle::spawn_with_room(
            args,
            HostMode::Multiplayer,
            Some((start, GameDirRes(game_dir.0.clone()))),
        )));
    }

    /// Гость подтверждает ревизию. Только у хозяина после проверки состава
    /// есть комната для передачи в хост-поток.
    fn take_start(
        &mut self,
        menu: &mut MenuState,
    ) -> Option<(server::HostArgs, server::room::RoomStart)> {
        if !self.can_start() {
            return None;
        }
        let internet = self.internet();
        let mut conn = self.room.take()?;
        match conn.endpoint {
            Endpoint::Guest(ref mut guest, ..) => {
                guest.ready();
                self.room = Some(conn);
                None
            }
            Endpoint::Host(host, seed) => {
                let name = self.slots[0].name.clone();
                let args = to_host_args(self, host.local_addr().port(), seed);
                match host.start() {
                    Ok(start) => {
                        menu.pending_name = name;
                        menu.pending_editor = false;
                        menu.pending_colors = match_colors(self);
                        menu.starting = true;
                        menu.error = None;
                        self.leave_room();
                        menu.screen = if internet {
                            Screen::InternetStarting
                        } else {
                            Screen::Host
                        };
                        Some((args, start))
                    }
                    Err(host) => {
                        conn.endpoint = Endpoint::Host(*host, seed);
                        self.room = Some(conn);
                        self.refresh();
                        menu.error = Some("Состав комнаты изменился. Проверьте готовность.".into());
                        None
                    }
                }
            }
        }
    }
}

fn export_invitations(host: &RoomHost) -> std::io::Result<String> {
    let root = std::env::current_exe()?.with_file_name("Invitations");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(std::io::Error::other)?
        .as_millis();
    let folder = format!("room-{stamp}");
    std::fs::create_dir_all(&root)?;
    host.export_invitations(&root.join(&folder))?;
    Ok(folder)
}

/// Переход к матчу с тем же сокетом, в том числе при входе по адресу
/// действующего хоста без комнаты. CLI остаётся прямым путём в матч.
pub(crate) fn room_poll(
    mut commands: Commands,
    mut lobby: ResMut<LobbyState>,
    mut menu: ResMut<MenuState>,
    mut next: ResMut<NextState<crate::AppState>>,
) {
    let Some(conn) = lobby.room.as_deref_mut() else {
        return;
    };
    let internet = matches!(&conn.endpoint,Endpoint::Guest(guest,..) if guest.is_internet());
    let status = match &mut conn.endpoint {
        Endpoint::Host(host, _) => {
            host.poll();
            GuestStatus::Lobby
        }
        Endpoint::Guest(guest, ..) => guest.poll(),
    };
    let err = match status {
        GuestStatus::Connecting => return,
        GuestStatus::Lobby => {
            if lobby.refresh() {
                if menu.screen != Screen::Custom {
                    menu.screen = Screen::Custom;
                    menu.error = None;
                }
                return;
            }
            "Несовместимые настройки комнаты".into()
        }
        GuestStatus::Match => {
            if let Some(conn) = lobby.room.take() {
                if let Endpoint::Guest(guest, addr, name) = conn.endpoint {
                    commands.insert_resource(RoomLink(Some(guest.into_transport())));
                    commands.insert_resource(menu::PendingSession {
                        addr,
                        label: addr.to_string(),
                        name,
                        side: None,
                        editor: false,
                        colors: match_colors(&lobby),
                    });
                    next.set(crate::AppState::Game);
                    lobby.leave_room();
                    menu.starting = true;
                    return;
                }
            }
            "Неожиданный старт комнаты".into()
        }
        GuestStatus::Refused(reason) => reason,
        GuestStatus::Disconnected
            if internet && !lobby.online && menu.screen == Screen::Internet =>
        {
            "Не удалось войти. Проверьте IPv4, пароль и UDP 7778.".into()
        }
        GuestStatus::Disconnected if internet && !lobby.online => {
            "Не удалось войти. Проверьте приглашение и UDP 7778.".into()
        }
        GuestStatus::Disconnected => "Соединение с комнатой потеряно".into(),
    };
    lobby.leave_room();
    menu.screen = if internet && menu.screen == Screen::Invitations {
        Screen::Invitations
    } else if internet {
        Screen::Internet
    } else {
        Screen::Join
    };
    menu.error = Some(err);
}

pub(crate) fn room_chat(
    mut lobby: ResMut<LobbyState>,
    mut fields: Query<&mut ui::TextField>,
    mut keys: MessageReader<bevy::input::keyboard::KeyboardInput>,
) {
    use bevy::input::keyboard::Key;
    let Some(mut f) = fields.iter_mut().find(|f| f.id == ui::FieldId::Chat) else {
        keys.clear();
        return;
    };
    if f.is_added() && lobby.chat_draft.1 {
        f.focused = true;
    }
    // Обновление снимка комнаты пересоздаёт поле на следующем кадре.
    // Сначала применяем ввод по порядку, в том числе символы перед Enter.
    for ev in keys.read() {
        if !f.focused || !ev.state.is_pressed() {
            continue;
        }
        f.edit(ev);
        if ev.logical_key == Key::Enter && !f.value.trim().is_empty() {
            if let Some(conn) = lobby.room.as_deref_mut() {
                let message = f.value.trim().to_string();
                let sent = match &mut conn.endpoint {
                    Endpoint::Host(host, _) => host.chat(message),
                    Endpoint::Guest(guest, ..) => guest.chat(message),
                };
                if sent {
                    f.value.clear();
                }
            }
        }
    }
    if f.value != lobby.chat_draft.0 || f.focused != lobby.chat_draft.1 {
        lobby.chat_draft = (f.value.clone(), f.focused);
    }
}

#[cfg(test)]
mod tests;
