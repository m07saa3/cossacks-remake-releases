//! Дерево узлов экрана: разовая сборка окна, таблицы игроков, панели
//! настроек и кнопок вместе с украшениями рамки.

use super::*;

pub(super) fn row_nations(
    lobby: &LobbyState,
    i: usize,
    items: &[(i32, String)],
) -> Vec<(i32, String)> {
    let mut nations = if lobby.spectator_only(i) {
        Vec::new()
    } else {
        items.to_vec()
    };
    if lobby.online && !lobby.slots[i].ai {
        nations.push((i32::from(SPECTATOR), "Наблюдатель".into()));
    }
    nations
}

/// Собрать дерево экрана.
#[allow(clippy::too_many_arguments)] // экран собирает и атлас, и шрифты, и состояние
pub(super) fn build(
    commands: &mut Commands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    fonts: &BitFonts,
    ui_font: &UiFont,
    lobby: &LobbyState,
    viewer_h: f32,
    origin: (f32, f32),
) {
    let l = labels(atlas, fonts, lobby);
    let tags = settings_tags(lobby);
    let rows = lobby.rows();
    // game-lobby §13, showcustomgame.inc:450–454.
    let trim = if lobby.online { 75.0 } else { 0.0 };
    let host = lobby.online && !lobby.guest();
    let panel_h = lobby.player_panel_h();
    let root = commands
        .spawn((
            MenuEnt,
            LobbyRoot,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
        ))
        .id();
    let window = commands
        .spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(origin.0),
            top: Val::Px(origin.1),
            width: Val::Px(WINDOW_W),
            height: Val::Px(WINDOW_H),
            ..default()
        })
        .id();
    // Рамка — СОСЕД окна, а не его ребёнок: её арт свисает наружу окна на
    // bordersize = 106 (спека §4.15, `widgets::spawn_frame`).
    let header = widgets::spawn_frame(commands, root, atlas, images, origin, (WINDOW_W, WINDOW_H));
    commands.entity(root).add_child(window);
    // Шапка окна: `misc|menu.customgame` оффлайн, `misc|menu.multiplayerroom`
    // онлайн (`:355`), шрифт serif16. Подпись живёт ВНУТРИ плашки
    // `mainframe.header` (`:356` создаёт `thead` ребёнком `head.head`,
    // `halParentMiddle/valParentMiddle` со смещением (9, 3)), а плашка висит
    // ВЫШЕ верхнего края окна на 25 px — поэтому подпись тоже сосед окна.
    if let Some((hx, hy, hw, _)) = header {
        let tw = fonts.text_width(widgets::TITLE_FONT, &l.title);
        let text = commands
            .spawn((
                widgets::title(&l.title),
                at(
                    hx + ((hw - tw) / 2.0).floor() + TITLE_TEXT_DX,
                    hy + TITLE_TEXT_DY,
                ),
            ))
            .id();
        commands.entity(root).add_child(text);
    }

    commands.entity(window).with_children(|w| {
        // Крестик `bback` (`:361-362`): `btn.close` в правом верхнем углу окна,
        // `halParentRightWidth/valParentTop` со смещением (4, −4). Оффлайн его
        // тег — `cTagBackToMainMenu` (101), то есть то же действие, что у
        // кнопки «В главное меню».
        let (close_w, _) = atlas.size_or("btn.close.normal", (54.0, 28.0));
        w.spawn(at(WINDOW_W - close_w + CLOSE_DX, CLOSE_DY))
            .with_children(|p| {
                widgets::spawn_button(
                    p,
                    atlas,
                    images,
                    fonts,
                    "btn.close",
                    &widgets::ButtonLabel::new(""),
                    LobbyClick::Back,
                );
            });

        // ---- декоративный каркас (`:457-509`, спека §5.3) ----
        decorations(w, atlas, images, lobby, panel_h);

        // Заголовки колонок: «Игроки» в sh_0 (+16), «Нация»/«Ком.»/«Цвет» в sh_1
        // на +16 / +247 / +292 (`:459-473`). Текст вертикально по центру шапки.
        let head_text_y = HEAD_Y + HEAD_TEXT_DY;
        for (x, text) in [
            (62.0 + 16.0, &l.columns[0]),
            (304.0 - trim + 16.0, &l.columns[1]),
            (304.0 - trim * 2.0 + 247.0, &l.columns[2]),
            (304.0 - trim * 2.0 + 292.0, &l.columns[3]),
        ] {
            w.spawn((widgets::caption(text), at(x, head_text_y)));
        }
        w.spawn((
            widgets::caption(&l.header_settings),
            at(674.0 + 16.0, head_text_y),
        ));

        if lobby.online {
            for (x, label) in [(500.0, "Поб."), (550.0, "Пинг"), (592.0, "Готов")] {
                w.spawn((widgets::caption(label), at(x, head_text_y)));
            }
            room_details(w, lobby, ui_font);
            if lobby.open.is_none() {
                if let Some(notice) = lobby.password_notice() {
                    let (x, y, width, _) = EMPTY_PANEL;
                    w.spawn((
                        Text::new(notice),
                        ui::font(ui_font, 16.),
                        TextColor(ui::TEXT_MAIN),
                        TextLayout::justify(Justify::Center),
                        Node {
                            width: px(width - 24.),
                            ..at(x + 12., y + 12.)
                        },
                    ));
                } else if lobby.personal_invitations() {
                    let conn = lobby.room.as_deref().unwrap();
                    invitations(w, ui_font, conn);
                }
            }
        }
        // ---- строки игроков (`:558-754`) ----
        let mut combo_index = 0usize;
        for i in 0..rows {
            let slot = &lobby.slots[i];
            // Имя хоста и участников сетевой комнаты фиксировано. Место для
            // будущего гостя в «Своей игре» можно вернуть ИИ или освободить.
            let bg = combo_background(combo_index);
            combo_index += 1;
            if i == 0 || (lobby.guest() && slot.exists && !slot.ai) {
                spawn_combo_at(
                    w,
                    atlas,
                    images,
                    fonts,
                    (COL_NAME_X, row_y(i)),
                    &ComboBox {
                        width: NAME_W - trim,
                        text: &slot.name,
                        arrow: false,
                        enabled: false,
                        background: bg,
                        ..default()
                    },
                    (),
                    |_| (),
                );
            } else {
                // При полном лобби у пустого слота остаётся ОДИН пункт «Пусто»
                // с тегом −2 (`:610-611`, `:630-634`).
                let full = !lobby.can_add_player() && !slot.exists;
                let human = host && slot.exists && !slot.ai;
                let items = if human {
                    vec![(KICK, "Выгнать".into())]
                } else if full {
                    l.roles
                        .iter()
                        .filter(|(tag, _)| *tag == 0 || *tag == CLOSED)
                        .cloned()
                        .collect()
                } else {
                    l.roles.clone()
                };
                let open = lobby.open == Some(Combo::Ai(i));
                let texts: Vec<String> = if open {
                    items.iter().map(|(_, s)| s.clone()).collect()
                } else {
                    Vec::new()
                };
                let role = if slot.closed { CLOSED } else { role_tag(slot) };
                let sel = items.iter().position(|(t, _)| *t == role).unwrap_or(0);
                let tags: Vec<i32> = items.iter().map(|(t, _)| *t).collect();
                spawn_combo_at(
                    w,
                    atlas,
                    images,
                    fonts,
                    (COL_NAME_X, row_y(i)),
                    &ComboBox {
                        width: NAME_W - trim,
                        text: if human { &slot.name } else { &items[sel].1 },
                        enabled: !lobby.guest(),
                        arrow: !lobby.guest(),
                        items: &texts,
                        selected: sel,
                        background: bg,
                        ..default()
                    },
                    LobbyClick::Open(Combo::Ai(i)),
                    move |k| LobbyClick::Pick(Combo::Ai(i), tags[k]),
                );
            }

            let bg = combo_background(combo_index);
            combo_index += 1;
            if slot.exists {
                // Нация (`:663-681`): видимость по `bexists`, текущий пункт — по ТЕГУ.
                let open = lobby.open == Some(Combo::Nation(i));
                let allow = lobby.can_change(Combo::Nation(i));
                let nations = row_nations(lobby, i, &l.nations);
                let texts: Vec<String> = if open {
                    nations.iter().map(|(_, s)| s.clone()).collect()
                } else {
                    Vec::new()
                };
                let sel = nations
                    .iter()
                    .position(|(t, _)| *t == i32::from(slot.cid))
                    .unwrap_or(0);
                let tags: Vec<i32> = nations.iter().map(|(t, _)| *t).collect();
                spawn_combo_at(
                    w,
                    atlas,
                    images,
                    fonts,
                    (COL_NATION_X - trim, row_y(i)),
                    &ComboBox {
                        width: NATION_W - trim,
                        enabled: allow,
                        arrow: allow,
                        // showcustomgame.inc:671
                        visible: ((viewer_h as usize).saturating_sub(14) / 50 + 9)
                            .saturating_sub(i),
                        text: &l.slot_nation[i],
                        items: &texts,
                        selected: sel,
                        background: bg,
                        ..default()
                    },
                    LobbyClick::Open(Combo::Nation(i)),
                    move |k| LobbyClick::Pick(Combo::Nation(i), tags[k]),
                );
            }

            let bg = combo_background(combo_index);
            combo_index += 1;
            if slot.exists {
                // Команда (`:683-695`): стрелка принудительно скрыта.
                let open = lobby.open == Some(Combo::Team(i));
                let texts: Vec<String> = if open {
                    l.teams.iter().map(|(_, s)| s.clone()).collect()
                } else {
                    Vec::new()
                };
                spawn_combo_at(
                    w,
                    atlas,
                    images,
                    fonts,
                    (COL_TEAM_X - trim * 2.0, row_y(i)),
                    &ComboBox {
                        width: TEAM_W,
                        enabled: lobby.can_change(Combo::Team(i)),
                        centered: true,
                        text_dx: 0.0,
                        text: &team_label(slot.team),
                        items: &texts,
                        selected: team_index(slot.team),
                        arrow: false,
                        background: bg,
                        ..default()
                    },
                    LobbyClick::Open(Combo::Team(i)),
                    move |k| LobbyClick::Pick(Combo::Team(i), k as i32),
                );
                // Флажок цвета (`:697-705`): активная картинка, не комбобокс.
                // Тинт — `gKeyColor[color] × 1.1` палитрой МОДЕЛЕЙ.
                // Элемент шириной 31 при материале 24×18 — картинка РАСТЯГИВАЕТСЯ
                // по горизонтали (`_gui_CreateImage(..., 31, 0, ...)`, `:697`);
                // на эталоне непрозрачная часть флажка занимает 29 px из 31.
                let (_, fh) = atlas.size_or("customgame.flag.2", (24.0, 18.0));
                let c = playercolor::key_color(slot.color);
                let k = playercolor::LOBBY_FLAG_KOEF;
                let tint = Color::srgb(c[0] * k, c[1] * k, c[2] * k);
                let mut flag = w.spawn((
                    ColorFlag(i),
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(COL_COLOR_X - trim * 2.0),
                        top: Val::Px(row_y(i) + 2.0),
                        width: Val::Px(COLOR_W),
                        height: Val::Px(fh),
                        ..default()
                    },
                ));
                match atlas.image("customgame.flag.2", images) {
                    Some(h) => {
                        flag.insert(ImageNode {
                            color: tint,
                            image_mode: bevy::ui::widget::NodeImageMode::Stretch,
                            ..ImageNode::new(h)
                        });
                    }
                    None => {
                        flag.insert(BackgroundColor(tint));
                    }
                }
            }
            // `ready|i` создаётся ВСЕГДА и оффлайн невидим (`:742-743`) — у нас
            // это просто пропуск номера в потоке фонов (спека §14 п. 2).
            combo_index += 1;
        }

        // ---- панель «Настройки»: шесть списков (`:759-826`) ----
        for (row, SettingRow { caption, items }) in l.settings.iter().enumerate() {
            let bg = combo_background(combo_index);
            combo_index += 1;
            w.spawn((
                widgets::caption(caption),
                at(SETTINGS_LABEL_X, settings_y(row) + 6.0),
            ));
            let combo = SETTINGS_COMBOS[row];
            let open = lobby.open == Some(combo);
            let texts: Vec<String> = if open {
                items.iter().map(|(_, s)| s.clone()).collect()
            } else {
                Vec::new()
            };
            let sel = items.iter().position(|(t, _)| *t == tags[row]).unwrap_or(0);
            let current = items
                .iter()
                .find(|(t, _)| *t == tags[row])
                .map(|(_, s)| s.clone())
                .unwrap_or_default();
            // «Сезон» без DLC зимы и пустыни заблокирован, стрелка скрыта
            // (`:45`, `:766`, `:769-772`) — в списке остаются «Лето» и «Случайно».
            let enabled = lobby.can_change(combo) && !(row == 0 && items.len() <= 2);
            let picks: Vec<i32> = items.iter().map(|(t, _)| *t).collect();
            spawn_combo_at(
                w,
                atlas,
                images,
                fonts,
                (SETTINGS_COMBO_X, settings_y(row)),
                &ComboBox {
                    width: SETTINGS_COMBO_W,
                    text: &current,
                    items: &texts,
                    selected: sel,
                    arrow: enabled,
                    enabled,
                    background: bg,
                    ..default()
                },
                LobbyClick::Open(combo),
                move |k| LobbyClick::Pick(combo, picks[k]),
            );
        }

        // ---- «Дополнительные опции»: селектор + значения (`:828-1279`) ----
        w.spawn((
            widgets::caption(&l.header_additional),
            at(SETTINGS_LABEL_X, ROW_Y0 + 6.0 * ROW_STEP + 3.0),
        ));
        let bg = combo_background(combo_index);
        combo_index += 1;
        let open = lobby.open == Some(Combo::AddSelector);
        let texts: Vec<String> = if open { l.add_rows.clone() } else { Vec::new() };
        let active = lobby
            .add
            .active_option
            .min(l.add_rows.len().saturating_sub(1));
        spawn_combo_at(
            w,
            atlas,
            images,
            fonts,
            (ADD_SELECTOR_X, settings_y(7)),
            &ComboBox {
                width: ADD_SELECTOR_W,
                text: l.add_rows.get(active).map_or("", |s| s.as_str()),
                items: &texts,
                selected: active,
                background: bg,
                ..default()
            },
            LobbyClick::Open(Combo::AddSelector),
            |k| LobbyClick::Pick(Combo::AddSelector, k as i32),
        );
        let bg = combo_background(combo_index);
        let open = lobby.open == Some(Combo::AddValue);
        let texts: Vec<String> = if open {
            l.add_values.iter().map(|(_, s)| s.clone()).collect()
        } else {
            Vec::new()
        };
        let cur_tag = add_value_tag(&lobby.add, active);
        let sel = l
            .add_values
            .iter()
            .position(|(t, _)| *t == cur_tag)
            .unwrap_or(0);
        let picks: Vec<i32> = l.add_values.iter().map(|(t, _)| *t).collect();
        spawn_combo_at(
            w,
            atlas,
            images,
            fonts,
            (ADD_VALUES_X, settings_y(8)),
            &ComboBox {
                width: ADD_VALUES_W,
                enabled: !lobby.guest(),
                arrow: !lobby.guest(),
                text: &l.add_current,
                items: &texts,
                selected: sel,
                background: bg,
                ..default()
            },
            LobbyClick::Open(Combo::AddValue),
            move |k| LobbyClick::Pick(Combo::AddValue, picks[k]),
        );

        // ---- нижний ряд кнопок (`:364-439`) ----
        // Оффлайн две кнопки на ∓134; онлайн три (третья — «Покинуть комнату»),
        // `posX = −floor(268·(btncount−1)/2)`.
        let (btn_w, btn_h) = atlas.size_or("btn.medium.normal", (BTN_W, 45.0));
        let btn_y = WINDOW_H - BTN_BOTTOM - btn_h;
        let count = if lobby.online { 3 } else { 2 };
        // Доступность «Начать игру» (`:424-425`): оффлайн — ВСЕГДА; в сети —
        // когда все готовы (с учётом `lobby-fixes` п.3: слот 0 тоже считается).
        let start_enabled = lobby.can_start();
        let disable_start = !start_enabled && lobby.internet() && !lobby.guest();
        // `UserBlend`: у «Начать игру» 1 при доступности и 0.7 при недоступности
        // (`:425`), у остальных кнопок ряда ВСЕГДА 0.7 (`:431`, `:439`).
        let dim = |on: bool| if on { 1.0 } else { BTN_DIM_BLEND };
        let mut buttons: Vec<(&String, Option<LobbyClick>, f32)> = vec![
            (
                &l.btn_start,
                start_enabled.then_some(LobbyClick::Start),
                dim(start_enabled),
            ),
            (&l.btn_back, Some(LobbyClick::Back), BTN_DIM_BLEND),
        ];
        if lobby.online {
            buttons.push((&l.btn_leave, Some(LobbyClick::Leave), BTN_DIM_BLEND));
        }
        for (n, (text, click, blend)) in buttons.into_iter().enumerate() {
            let x = WINDOW_W / 2.0 + button_dx(n, count) - btn_w / 2.0;
            let label = widgets::ButtonLabel::new(text)
                .with_font(BTN_LABEL_FONT)
                .with_enabled(n != 0 || !disable_start)
                .with_blend(blend);
            w.spawn(at(x, btn_y)).with_children(|p| match click {
                Some(c) => widgets::spawn_button(p, atlas, images, fonts, "btn.medium", &label, c),
                None => widgets::spawn_button(p, atlas, images, fonts, "btn.medium", &label, ()),
            });
        }
        // Строка статуса («Запускаю хост…» / ошибка).
        w.spawn((
            menu::StatusText,
            Text::new(""),
            ui::font(ui_font, 16.0),
            TextColor(ui::TEXT_DIM),
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(COL_NAME_X),
                top: Val::Px(WINDOW_H - BTN_BOTTOM - 100.0),
                max_width: Val::Px(560.0),
                ..default()
            },
        ));
    });
}

/// Декоративный каркас экрана: шапки секций, панели и металлические линии
/// (`showcustomgame.inc:457-509`). Числа — оффлайновые производные:
/// `cPlayerPanelAddHeight = cPanelAddHeight = 23`, `cAddOffsetL = cAddOffsetX
/// = 20`, `cAddParamY = 29`, `readyTabResize = pingrankTabResize = 0`.
pub(super) fn decorations(
    w: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    lobby: &LobbyState,
    panel_h: f32,
) {
    let trim = if lobby.online { 75.0 } else { 0.0 };
    let add_h = PANEL_ADD_HEIGHT; // правая колонка всегда оффлайновой высоты
    widgets::spawn_skin_head(w, atlas, images, (62.0, HEAD_Y), 235.0 - trim, 1.0);
    widgets::spawn_skin_window(
        w,
        atlas,
        images,
        (62.0, PANEL_Y),
        (236.0 - trim, panel_h),
        1.0,
    );
    widgets::spawn_skin_head(w, atlas, images, (304.0 - trim, HEAD_Y), 333.0 + trim, 1.0);
    widgets::spawn_skin_window(
        w,
        atlas,
        images,
        (302.0 - trim, PANEL_Y),
        (238.0 - trim, panel_h),
        1.0,
    );
    widgets::spawn_skin_window(
        w,
        atlas,
        images,
        (544.0 - trim * 2.0, PANEL_Y),
        (95.0, panel_h),
        1.0,
    );
    // s_3 (45×245 на 593) — ОФФЛАЙН СКРЫТА (`:482`, спека §14 п. 1).
    if lobby.online {
        widgets::spawn_skin_window(w, atlas, images, (493.0, PANEL_Y), (145.0, panel_h), 1.0);
    }
    widgets::spawn_skin_head(w, atlas, images, (674.0, HEAD_Y), 303.0, 1.0);
    widgets::spawn_skin_window(
        w,
        atlas,
        images,
        (674.0, PANEL_Y),
        (303.0, 222.0 + add_h + 29.0),
        1.0,
    );
    // Пустая панель `s_6` — решение §23.1: внутрь НИЧЕГО не кладётся.
    widgets::spawn_skin_window(
        w,
        atlas,
        images,
        (EMPTY_PANEL.0, EMPTY_PANEL.1),
        (EMPTY_PANEL.2, EMPTY_PANEL.3),
        1.0,
    );
    // Металлические линии (`:486-509`), (x, y, w, h, blefttop).
    let ph = 262.0 + (panel_h - 222.0);
    let rh = 262.0 + add_h + 29.0;
    for (x, y, lw, lh, lt) in [
        (58.0, 54.0, 0.0, ph, true),
        (670.0, 54.0, 0.0, rh, true),
        (298.0 - trim, 54.0, 0.0, ph, false),
        (540.0 - trim * 2.0, 54.0, 0.0, ph, false),
        (638.0 - trim * 2.0, 54.0, 0.0, ph, false),
        (61.0, 90.0, 578.0, 0.0, true),
        (639.0, 54.0, 0.0, ph, true),
        (978.0, 54.0, 0.0, rh, false),
        (60.0, 53.0, 580.0, 0.0, false),
        (670.0, 53.0, 310.0, 0.0, false),
        (58.0, 316.0 + (panel_h - 222.0), 583.0, 0.0, true),
        (671.0, 90.0, 307.0, 0.0, true),
        (670.0, 316.0 + add_h + 29.0, 311.0, 0.0, true),
        (670.0, 381.0, 0.0, 264.0 + add_h - 29.0, true),
        (978.0, 380.0, 0.0, 266.0 + add_h - 29.0, false),
        (671.0, 380.0, 309.0, 0.0, true),
        (670.0, 316.0 + add_h + 300.0, 311.0, 0.0, true),
    ] {
        widgets::spawn_metal_line(w, atlas, images, (x, y), (lw, lh), lt, 1.0);
    }
}

/// Абсолютный узел в точке окна.
pub(super) fn at(x: f32, y: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(x),
        top: Val::Px(y),
        ..default()
    }
}

/// Комбобокс в абсолютной позиции окна (обёртка-контейнер нужна, чтобы
/// раскрытый список позиционировался от поля).
#[allow(clippy::too_many_arguments)] // прокладка к widgets::spawn_combobox
pub(super) fn spawn_combo_at<M: Bundle>(
    parent: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    fonts: &BitFonts,
    pos: (f32, f32),
    cb: &ComboBox<'_>,
    field: impl Bundle,
    row: impl Fn(usize) -> M,
) {
    parent
        .spawn(at(pos.0, pos.1))
        .with_children(|p| widgets::spawn_combobox(p, atlas, images, fonts, cb, field, row));
}

fn invitations(w: &mut ChildSpawnerCommands, font: &UiFont, conn: &room::Connection) {
    let (x, y, width, _) = EMPTY_PANEL;
    w.spawn(Node {
        width: px(width),
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Center,
        row_gap: px(6.),
        ..at(x, y + 9.)
    })
    .with_children(|panel| {
        panel.spawn((
            Text::new("Копировать приглашение"),
            ui::font(font, 18.),
            TextColor(ui::TEXT_ACCENT),
        ));
        panel.spawn((
            Text::new("Каждому другу — свой номер"),
            ui::font(font, 15.),
            TextColor(ui::TEXT_MAIN),
        ));
        for start in [1u8, 6] {
            panel
                .spawn(Node {
                    column_gap: px(6.),
                    ..default()
                })
                .with_children(|row| {
                    for seat in start..start + 5 {
                        let label = if conn.copied[usize::from(seat - 1)] {
                            format!("{seat} ✓")
                        } else {
                            seat.to_string()
                        };
                        ui::spawn_button(
                            row,
                            ui::font(font, 18.),
                            &label,
                            48.,
                            LobbyClick::CopyInvitation(seat),
                        );
                    }
                });
        }
        ui::spawn_button(
            panel,
            ui::font(font, 16.),
            "Экспорт .c3join",
            264.,
            LobbyClick::ExportInvitations,
        );
        panel.spawn((
            Text::new(conn.invite_status.clone()),
            ui::font(font, 14.),
            TextColor(ui::TEXT_MAIN),
            TextLayout::justify(Justify::Center),
            Node {
                max_width: px(280.),
                ..default()
            },
        ));
    });
}

fn room_details(w: &mut ChildSpawnerCommands, lobby: &LobbyState, font: &UiFont) {
    let Some(room) = lobby.view() else { return };
    for (i, slot) in room.slots.iter().enumerate().filter(|(_, s)| s.exists) {
        let y = row_y(i) + 5.0;
        // LAN не ведёт статистику аккаунта. Пустую статистику не выдаём за ноль.
        let ping = if slot.ai || i == 0 {
            "—".into()
        } else {
            room.ping_ms[i].to_string()
        };
        for (x, label) in [
            (507.0, "—"),
            (550.0, ping.as_str()),
            (596.0, if slot.ready { "Да" } else { "Нет" }),
        ] {
            w.spawn((widgets::caption(label), at(x, y)));
        }
    }
    let own = &room.slots[lobby.local_row()];
    let caption = if lobby.guest() {
        "Гость"
    } else {
        "Хост"
    };
    let info = format!("{caption} · Место {} · {}", lobby.local_row() + 1, own.name);
    w.spawn((
        Text::new(info),
        ui::font(font, 16.0),
        TextColor(ui::TEXT_MAIN),
        at(COL_NAME_X, 431.0),
    ));
    let history = room.chat.iter().skip(room.chat.len().saturating_sub(5));
    for (i, (nick, msg)) in history.enumerate() {
        w.spawn((
            Text::new(format!("{nick}: {msg}")),
            ui::font(font, 15.0),
            TextColor(ui::TEXT_MAIN),
            TextLayout::no_wrap(),
            Node {
                width: Val::Px(558.0),
                height: Val::Px(19.0),
                overflow: Overflow::clip(),
                ..at(COL_NAME_X, 458.0 + i as f32 * 19.0)
            },
        ));
    }
    w.spawn(at(COL_NAME_X, 560.0)).with_children(|p| {
        ui::spawn_field(
            p,
            ui::font(font, 16.0),
            ui::FieldId::Chat,
            &lobby.chat_draft.0,
            false,
            560.0,
        );
    });
    w.spawn((
        Text::new("Чат комнаты · Enter — отправить"),
        ui::font(font, 14.0),
        TextColor(ui::TEXT_DIM),
        at(COL_NAME_X, 603.0),
    ));
}
