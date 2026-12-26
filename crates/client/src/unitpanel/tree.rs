//! Дерево узлов панели: разовая сборка корня (`setup`) и пересборка при
//! смене раскладки (`rebuild`) вместе с мелкими помощниками узлов.

use super::*;

/// Позиция иконки клетки внутри корня панели (hud.md §6):
/// `x = 209 + 8 + 46·gx + 3`, `y = 9 − 2 + 47·gy + 3`; абсолютно при 1027 —
/// `(220 + 46·gx, 877 + 47·gy)`.
pub(super) fn cell_pos(gx: i8, gy: u8) -> (f32, f32) {
    (
        PARAMS_W + CONTROL_LEFT + ICON * f32::from(gx) + CELL_ICON_OFF,
        PARAMS_TOP + CONTROL_TOP + (ICON + ICON_MARGIN_Y) * f32::from(gy) + CELL_ICON_OFF,
    )
}

/// Позиция клетки с поправкой на её вид.
///
/// Клетка ряда «внутри» стои́т на ПИКСЕЛЬ выше остальных: её рамку скрипт
/// создаёт со смещением `cControlMarginTop + y·(cIconSize+cIconMarginY) − 1`
/// (`showunitcontrol.inc:915`), а иконку кладёт внутрь рамки на (3,3)
/// (`:920`), — тогда как `CreateControlButton` рамки не делает вовсе и
/// ставит иконку прямо на `cControlMarginTop + … + 3` (`:1198`). Лишнего
/// `−1` в ряду управления нет, вот весь источник разницы.
pub(super) fn cell_pos_for(action: SlotAction, gx: i8, gy: u8) -> (f32, f32) {
    let (x, y) = cell_pos(gx, gy);
    let dy = if matches!(action, SlotAction::GoOutside(_)) {
        -1.0
    } else {
        0.0
    };
    (x, y + dy)
}

/// Высота столбика перезарядки в px (`showunitcontrol.inc:846-848`):
///
/// ```text
/// height = ClampInt(Round((attackmaxdelay - (attackdelay -
///          (GetGameTime - lastprogresstime))) / attackmaxdelay * 134), 1, 134)
/// ```
///
/// `delay` — сколько тиков осталось до готовности ([`UnitView::cooldown`],
/// он же `attackdelay`: ядро ставит его в `pause_ticks` после выстрела и
/// снимает по единице за тик, `sim/combat/fire.rs:32`, `:99`), `max` —
/// `attackmaxdelay`, то есть пауза оружия (`WeaponClass::pause_ticks`).
/// `alpha` — доля тика, прошедшая с последнего прогресса ([`Game::alpha`]):
/// ровно то, что оригинал вычитает как `GetGameTime - lastprogresstime`,
/// чтобы столбик рос плавно, а не ступенькой.
///
/// Нижний зажим — ЕДИНИЦА, а не ноль (`:848`): сразу после выстрела столбик
/// не исчезает, а остаётся ниткой в 1 px.
pub(super) fn reload_height(delay: u16, max: u16, alpha: f32) -> f32 {
    if max == 0 {
        return 0.0; // `:844` — без `attackmaxdelay` элемента нет вовсе
    }
    let done = f32::from(max) - (f32::from(delay) - alpha.clamp(0.0, 1.0));
    let h = (done / f32::from(max) * RELOAD_MAX_H).round();
    h.clamp(1.0, RELOAD_MAX_H)
}

/// Цвет полоски hp (`:696-708`): зелёная вверху, жёлтая в середине, красная
/// внизу; синий всегда 0.
pub(super) fn hp_color(hp: i32, maxhp: i32) -> Color {
    let frac = (hp.max(0) as f32 / maxhp.max(1) as f32).clamp(0.0, 1.0);
    let perc = frac * 1.2 - 0.2;
    let (r, g) = if perc >= 0.66 {
        (1.0 - (perc - 0.5) * 2.0, 1.0)
    } else {
        (1.0, perc * 2.0)
    };
    Color::srgb(r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), 0.0)
}

/// Ширина полоски hp: `clamp(round(hp/maxhp·46), 2, 46)` (`:693`).
pub(super) fn hp_width(hp: i32, maxhp: i32) -> f32 {
    (hp.max(0) as f32 / maxhp.max(1) as f32 * ICON)
        .round()
        .clamp(2.0, ICON)
}

/// Картинка клетки сетки: иконка с маской `dim` и альфой `blend`, обе —
/// в sRGB, как у движка GSC (кирпич N-C109). Приглушённая клетка ЗАРАНЕЕ
/// накладывается на фон правого блока `unitpanel.rightbackground` в точке
/// клетки — тем же путём, что иконки параметров левого блока
/// ([`crate::hudatlas::HudAtlasRes::image_blended_on`]): альфой узла Bevy
/// смешивает в линейном пространстве, и исчерпанная клетка «+» выходила
/// luma 32.2 против 22.8 по модели оригинала `bg + 0.3·(icon − bg)`.
///
/// Фон правого блока стоит в `node(PARAMS_W, PARAMS_TOP)` левым верхним
/// углом материала, поэтому координаты куска фона под клеткой —
/// `cell − (PARAMS_W, PARAMS_TOP)`.
pub(super) fn slot_image(
    atlas: &mut HudAtlasRes,
    s: &Slot,
    images: &mut Assets<Image>,
) -> Option<Handle<Image>> {
    let n = s.icon.as_ref()?;
    if s.blend < 1.0 {
        let (x, y) = cell_pos_for(s.action, s.gx, s.gy);
        let at = (
            (x - PARAMS_W).max(0.0) as u32,
            (y - PARAMS_TOP).max(0.0) as u32,
        );
        atlas.image_dimmed_blended_on(n, s.dim, s.blend, "unitpanel.rightbackground", at, images)
    } else if s.dim < 1.0 {
        atlas.image_dimmed(n, s.dim, images)
    } else if matches!(s.action, SlotAction::UpgradeUnit(_)) {
        // showunitcontrol.inc:1913–1914. Значок парома 39×39
        // растягивается до 46×46 тем же способом, что кнопки рынка.
        atlas
            .image(n, images)
            .map(|handle| market::button_art(images, handle))
    } else {
        atlas.image(n, images)
    }
}

/// Спрайт с множителем альфы (`UserBlend` оригинала); без картинки — пустышка,
/// узел остаётся ради хит-зоны.
pub(super) fn img(handle: Option<Handle<Image>>, alpha: f32) -> ImageNode {
    match handle {
        Some(h) => ImageNode {
            color: Color::srgba(1.0, 1.0, 1.0, alpha),
            ..ImageNode::new(h)
        },
        None => ImageNode::solid_color(Color::NONE),
    }
}

/// Спрайт, обрезанный по левому краю материала (`_gui_CreateTileScaleImage`).
pub(super) fn img_cropped(handle: Option<Handle<Image>>, w: f32, h: f32) -> ImageNode {
    match handle {
        Some(handle) => ImageNode {
            rect: Some(Rect::new(0.0, 0.0, w.max(1.0), h.max(1.0))),
            ..ImageNode::new(handle)
        },
        None => ImageNode::solid_color(Color::NONE),
    }
}

/// Абсолютный узел заданного размера.
pub(super) fn node(left: f32, top: f32, w: f32, h: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(left),
        top: Val::Px(top),
        width: Val::Px(w),
        height: Val::Px(h),
        ..default()
    }
}

/// showunitcontrol.inc:1341–1345. Блок шириной ICON начинается в (1, −4).
/// Учитываем отступ справа 3 px и измеряем строку по шагам пера sans14.
pub(super) fn infinite_count_node(fonts: &BitFonts, text: &str) -> Node {
    let width = fonts.text_width("sans14", text);
    node(1.0 + ICON - 3.0 - width, -4.0, width, ICON)
}

/// Абсолютный узел с автоматическим размером (под текст).
pub(super) fn text_node(left: f32, top: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(left),
        top: Val::Px(top),
        ..default()
    }
}

fn panel_root_node(width: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(0.0),
        bottom: Val::Px(PANEL_BOTTOM),
        width: Val::Px(width),
        height: Val::Px(PANEL_H),
        ..default()
    }
}

pub fn setup(mut commands: Commands) {
    commands.spawn((
        UnitPanelRoot,
        GameEnt,
        panel_root_node(PARAMS_W),
        Visibility::Hidden,
    ));
}

/// Прежняя рамка подсказок панели выделения.
pub(crate) fn hint_frame(
    p: &mut ChildSpawnerCommands,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
) {
    let bg = atlas.tooltip_image("background", images);
    // Рамка шаблона (`_gui_CreateWindowByTemplate`, gui.script:2274-2360):
    // четыре полосы и четыре угла вокруг фона.
    let edges: Vec<(&str, Option<Handle<Image>>)> = crate::hudatlas::TOOLTIP_PARTS
        .iter()
        .skip(1) // нулевой кусок — фон, он уже взят
        .map(|part| (*part, atlas.tooltip_image(part, images)))
        .collect();
    let (edge_w, _) = atlas.size_or("tex02.tooltip.left", (HINT_EDGE, 1024.0));
    let (_, edge_h) = atlas.size_or("tex02.tooltip.top", (128.0, HINT_EDGE));
    p.spawn((
        // Полоса-градиент 128×1024 растягивается на окно
        // (`bGradientWidth/Height = True` у `_gui_CreateWindowByTemplate`,
        // onhint.inc:48). Без `Stretch` Bevy держит пропорции картинки
        // и рисует вместо фона узкую вертикальную полоску.
        //
        // Фон стоит МЕЖДУ полосами рамки, а не на всё окно
        // (`twLeft + i*twBackground`, `thTop + j*thBackground`,
        // gui.script:2286-2300): иначе он подпирает скруглённые углы
        // и сквозь их прозрачную дугу видно не мир, а тон фона.
        ImageNode {
            image_mode: bevy::ui::widget::NodeImageMode::Stretch,
            ..img(bg, 1.0)
        },
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(edge_w),
            right: Val::Px(edge_w),
            top: Val::Px(edge_h),
            bottom: Val::Px(edge_h),
            ..default()
        },
    ));
    // Рамка поверх фона: у полос по внешнему краю 2 px чёрного, у
    // углов тот же кант скруглён альфой (hudatlas §TOOLTIP_PARTS).
    // Полосы растягиваются между углами — в оригинале они мостятся
    // плитками, но плитка тут постоянна вдоль своей оси.
    for (part, handle) in edges {
        p.spawn((
            ImageNode {
                image_mode: bevy::ui::widget::NodeImageMode::Stretch,
                ..img(handle, 1.0)
            },
            hint_edge_node(part, edge_w, edge_h),
        ));
    }
}

/// Пересборка дерева панели под модель кадра.
#[allow(clippy::too_many_arguments)] // сборке панели нужны все ресурсы UI
pub(super) fn rebuild(
    commands: &mut Commands,
    root: Entity,
    model: &PanelModel,
    atlas: &mut HudAtlasRes,
    images: &mut Assets<Image>,
    serif13: &TextFont,
    serif12: &TextFont,
    sans14: &TextFont,
    bit_fonts: Option<&BitFonts>,
) {
    use crate::resbar::HudUi;

    commands.entity(root).despawn_related::<Children>();
    let iwidth = model.control_width();
    let total_w = PARAMS_W + iwidth + CONTROL_TAIL;

    let left_bg = atlas.image("unitpanel.leftbackground", images);
    let control_bg = atlas.image("unitpanel.rightbackground", images);
    let name_bg = atlas.image("unitpanel.unitname.background", images);
    let (name_w, name_h) = atlas.size_or("unitpanel.unitname.background", (380.0, 39.0));
    let topframe = atlas.image("unitpanel.topframe", images);
    let (_, top_h) = atlas.size_or("unitpanel.topframe", (1872.0, 15.0));
    let topshadow = atlas.image("unitpanel.topframe.shadow", images);
    let (_, tops_h) = atlas.size_or("unitpanel.topframe.shadow", (1872.0, 18.0));
    let bottomframe = atlas.image("unitpanel.bottomframe", images);
    let (_, bot_h) = atlas.size_or("unitpanel.bottomframe", (1872.0, 15.0));
    let rightframe = atlas.image("unitpanel.rightframe", images);
    let (rf_w, rf_h) = atlas.size_or("unitpanel.rightframe", (35.0, 160.0));
    let picked_frame = atlas.image("icons.control.frame.active.3", images);
    let pbar_frame = atlas.image("icons.progress.frame", images);
    let pbar_bg = atlas.image("icons.progress.background", images);
    let pbar_meter = atlas.image("icons.progress.meter", images);
    let (meter_w, meter_h) = atlas.size_or("icons.progress.meter", (40.0, 4.0));
    let (frame_w, frame_h) = atlas.size_or("icons.progress.frame", (42.0, 6.0));
    // Знак бесконечного найма (`sign.infinity`, hud.mat:6676-6683 — 20×10).
    let infinity = atlas.image("sign.infinity", images);
    let (inf_w, inf_h) = atlas.size_or("sign.infinity", (20.0, 10.0));

    // Картинки кадра — заранее: внутри замыкания `atlas` уже занят.
    // Иконка недоступного слота берётся ПРЕДУМНОЖЕННОЙ на 0.25 вместо
    // оверлея чёрного (см. `HudAtlasRes::image_dimmed`).
    let icons: Vec<Option<Handle<Image>>> = model
        .slots
        .iter()
        .map(|s| slot_image(atlas, s, images))
        .collect();
    // Бейдж уровня: та же маска, что и на иконке (в оригинале чёрный
    // прямоугольник — БРАТ бейджа внутри одного элемента и рисуется поверх
    // него, `:1917` против `:1978`), и та же альфа `UserBlend` родителя.
    let badges: Vec<Option<(Handle<Image>, f32, f32)>> = model
        .slots
        .iter()
        .map(|s| {
            if s.level <= 1 {
                return None; // `:1916` — бейдж только со второго уровня
            }
            let name = format!("icons.num.small.{}", s.level);
            let (bw, bh) = atlas.size(&name)?;
            let handle = if s.dim < 1.0 {
                atlas.image_dimmed(&name, s.dim, images)?
            } else {
                atlas.image(&name, images)?
            };
            Some((handle, bw, bh))
        })
        .collect();
    let portrait = model
        .left
        .as_ref()
        .and_then(|l| l.icon.as_ref())
        .and_then(|n| atlas.image(n, images));
    // Размеры иконок рядов — из `hud.mat`, а не из `cParamIconSize`
    // (см. [`param_size`]): от ширины зависит X числа справа.
    let param_sizes: Vec<(f32, f32)> = model
        .left
        .as_ref()
        .map(|l| {
            l.params
                .iter()
                .map(|p| param_size(atlas, &p.icon))
                .collect()
        })
        .unwrap_or_default();
    // Иконки параметров: гаснущие (`UserBlend = 0.125`) заранее наложены на
    // фон левого блока в sRGB — по той же причине, что и маска слотов.
    let param_imgs: Vec<Option<Handle<Image>>> = model
        .left
        .as_ref()
        .map(|l| {
            l.params
                .iter()
                .map(|p| {
                    if p.value > 0 {
                        atlas.image(&p.icon, images)
                    } else {
                        atlas.image_blended_on(
                            &p.icon,
                            ALPHA_ZERO_PARAM,
                            "unitpanel.leftbackground",
                            (p.x as u32, p.y as u32),
                            images,
                        )
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    // Подсказка иконки убийств: `cTextKills` (локаль `gui`,
    // `unitpanel.info.kills`, `:137`) уходит в `_gui_CreateImageActive`
    // параметром hint (`:800`). У соседних рядов подсказки свои (`:759`,
    // `:788`, `:826`) — они пока не перенесены, см. док [`hint`].
    let kills_hint = atlas.gui_text("unitpanel.info.kills", "");
    let left = model.left.clone();
    let slots = model.slots.clone();

    commands
        .entity(root)
        .insert(panel_root_node(total_w))
        .with_children(|p| {
            // 1. фон левого блока
            p.spawn((
                HudUi,
                img(left_bg, 1.0),
                node(0.0, PARAMS_TOP, PARAMS_W, PARAMS_H),
            ));
            if let Some(l) = &left {
                // 2. плашка имени + текст (`:672-678`) — ребёнок `elmInfo`,
                // созданный ДО обрамления (`:672` против `:2019-2021`).
                p.spawn((
                    HudUi,
                    img(name_bg, 1.0),
                    node(-16.0, PARAMS_TOP - 48.0, name_w, name_h),
                ))
                .with_children(|plate| {
                    plate
                        .spawn(Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(NAME_LEFT),
                            top: Val::Px(0.0),
                            height: Val::Px(name_h - 3.0),
                            align_items: AlignItems::FlexEnd,
                            ..default()
                        })
                        .with_children(|row| {
                            row.spawn((
                                Text::new(l.name.clone()),
                                serif13.clone(),
                                TextColor(BROWN),
                                shadow(),
                            ));
                        });
                });
            }
            // 3. Обрамление панели — ПОД сеткой иконок. `controltopborder` и
            // `controlbottomborder` в оригинале дети `elmInfo` (`:2020-2021`),
            // а `elmInfo` создан РАНЬШЕ `elmControl` (`:592` против `:593`),
            // в котором живут и правый фон, и все иконки. Поэтому рамки
            // уходят под сетку: иначе верхняя (15 px) съедает 5 верхних строк
            // иконок первого ряда, а нижняя — 5 строк третьего, и у построек
            // пропадает срезанный уголок (спека build-panel-hint §5.1).
            if iwidth > 0.0 {
                if let Some(h) = topshadow {
                    let w = PARAMS_W + iwidth + 10.0;
                    p.spawn((
                        img_cropped(Some(h), w, tops_h),
                        node(0.0, PARAMS_TOP - top_h - 12.0, w, tops_h),
                    ));
                }
                if let Some(h) = topframe {
                    let w = PARAMS_W + iwidth;
                    p.spawn((
                        HudUi,
                        img_cropped(Some(h), w, top_h),
                        node(0.0, PARAMS_TOP - top_h + 6.0, w, top_h),
                    ));
                }
                if let Some(h) = bottomframe {
                    // `gc_valBottomHeight` считает от нижней кромки ЭКРАНА:
                    // абс. y = viewerHeight − 15 (проверено: (0, 1012) при 1027).
                    let w = PARAMS_W + iwidth;
                    p.spawn((
                        HudUi,
                        img_cropped(Some(h), w, bot_h),
                        node(0.0, PANEL_H + PANEL_BOTTOM - bot_h, w, bot_h),
                    ));
                }
                // 4. фон правого блока (`elmControl`) — ЛЕВАЯ часть материала
                // 1663×142, поверх рамок и под иконками.
                p.spawn((
                    HudUi,
                    img_cropped(control_bg, iwidth, PARAMS_H),
                    node(PARAMS_W, PARAMS_TOP, iwidth, PARAMS_H),
                ));
            }
            if let Some(l) = &left {
                // 5. портрет, счётчик выделенных, полоска hp, число hp
                let (px, py) = (PORTRAIT.0, PARAMS_TOP + PORTRAIT.1);
                p.spawn((HudUi, img(portrait, 1.0), node(px, py, ICON, ICON)));
                p.spawn((CountText, text_node(px + 2.0, py)))
                    .with_children(|n| {
                        n.spawn((
                            Text::new(l.count.to_string()),
                            serif13.clone(),
                            TextColor(Color::WHITE),
                            shadow(),
                        ));
                    });
                p.spawn((
                    HpMeter,
                    node(
                        px,
                        py + ICON - HP_BAR_H + HP_BAR_OFF_Y,
                        hp_width(l.hp, l.maxhp),
                        HP_BAR_H,
                    ),
                    BackgroundColor(hp_color(l.hp, l.maxhp)),
                ));
                p.spawn(Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(px),
                    top: Val::Px(py + ICON + HP_BAR_OFF_Y),
                    width: Val::Px(ICON),
                    justify_content: JustifyContent::Center,
                    ..default()
                })
                .with_children(|n| {
                    n.spawn((
                        HpText,
                        Text::new(l.hp.to_string()),
                        serif13.clone(),
                        TextColor(BROWN),
                        shadow(),
                    ));
                });
                // 5. параметры: оружие, щит, защита
                if l.info {
                    for (i, prm) in l.params.iter().enumerate() {
                        // Гашение нулевого параметра уже впечатано в спрайт
                        // (см. `param_imgs` выше).
                        let (iw, ih) = param_sizes
                            .get(i)
                            .copied()
                            .unwrap_or((PARAM_ICON, PARAM_ICON));
                        let mut icon = p.spawn((
                            HudUi,
                            img(param_imgs.get(i).cloned().flatten(), 1.0),
                            node(prm.x, PARAMS_TOP + prm.y, iw, ih),
                        ));
                        if prm.kind == ParamKind::Kills && !kills_hint.is_empty() {
                            icon.insert(crate::hint::GuiHint::Panel(kills_hint.clone()));
                        }
                        if !prm.show_value {
                            continue;
                        }
                        // Общее у обоих начертаний: `halParentRight` от ИКОНКИ
                        // (её ширина — из материала) + `cParamValueMarginLeft`
                        // (`:760`, `:791`, `:801`).
                        let left_px = Val::Px(param_value_left(prm.x, iw));
                        let top_px = Val::Px(PARAMS_TOP + prm.y);
                        match prm.kind {
                            // Коробка высотой в иконку (`GetGUIElementHeight`),
                            // текст по центру.
                            ParamKind::Value => {
                                p.spawn(Node {
                                    position_type: PositionType::Absolute,
                                    left: left_px,
                                    top: top_px,
                                    height: Val::Px(ih),
                                    align_items: AlignItems::Center,
                                    ..default()
                                })
                                .with_children(|n| {
                                    n.spawn((
                                        Text::new(prm.value.to_string()),
                                        serif13.clone(),
                                        TextColor(BROWN),
                                        shadow(),
                                    ));
                                });
                            }
                            // Коробка в одну строку `serif12`, прижата к верху
                            // иконки (см. [`ParamKind`] и [`PARAM_KILLS_BOX_H`]).
                            ParamKind::Kills => {
                                p.spawn(Node {
                                    position_type: PositionType::Absolute,
                                    left: left_px,
                                    top: top_px,
                                    height: Val::Px(PARAM_KILLS_BOX_H),
                                    align_items: AlignItems::Center,
                                    ..default()
                                })
                                .with_children(|n| {
                                    n.spawn((
                                        KillsText,
                                        Text::new(prm.value.to_string()),
                                        serif12.clone(),
                                        TextColor(BROWN),
                                        shadow(),
                                    ));
                                });
                            }
                        }
                    }
                }
                // 6. столбик перезарядки (`:841-853`) — ребёнок ПРАВОГО
                // блока (`elmControl`, `:849`), поэтому X считается от
                // `PARAMS_W`, а не от левого блока. Материал —
                // `gc_gui_material_white` с `UseUserColor`, цвет
                // `(0.9, 0.8, 0, 1)` в долях 0..1 (`:850`); у нас это просто
                // фон узла в тех же долях sRGB.
                //
                // Высота правится на месте ([`systems::update`]): в неё
                // входит доля тика, то есть меняется каждый кадр.
                if let Some(h) = l.reload.filter(|_| l.info) {
                    p.spawn((
                        HudUi,
                        ReloadMeter,
                        BackgroundColor(RELOAD_COLOR),
                        node(
                            PARAMS_W + RELOAD_X,
                            PARAMS_TOP + RELOAD_BOTTOM - h,
                            RELOAD_W,
                            h,
                        ),
                    ));
                }
                // 7. текстовые блоки: «шахта/транспорт» (`:893`) и лимиты
                // артдепо (`:1806`). Оба — `gc_font_serif_12` и `colorBrown`,
                // выравнивание `halLeft`/`valTop`, многострочность даёт
                // `gc_gui_breakline`; у нас строки складываются переводом
                // строки в одном текстовом узле, а не отдельными элементами.
                //
                // Гейт «достроено» стоит в МОДЕЛИ ([`build::building_left`]),
                // а не здесь: у оригинала оба блока лежат внутри
                // `if (TObj(pobj).bbuilt) or (bmorethenonetype)` (`:727`,
                // закрывается на `:1808`), а `bshowinside` (`:651`) и
                // `bshowartlimits` (`:665`) требуют ОДНОГО типа — значит
                // условие сводится к `bbuilt`, то есть ровно к `l.info`
                // (`:650`). Фундамент шахты в оригинале не показывает ничего.
                //
                // Метка [`InfoTextBox`] обязательна: числа «внутри» и счёт
                // орудий меняются без смены раскладки, и правит их на месте
                // [`systems::mutable`] — как hp (`:893`, `:1806` с `bupdate`).
                for (i, t) in l.texts.iter().enumerate() {
                    let mut block =
                        p.spawn((HudUi, InfoTextBox(i), text_node(t.x, PARAMS_TOP + t.y)));
                    let text = t.lines.join("\n");
                    if t.transport && bit_fonts.is_some() {
                        // showunitcontrol.inc:861–862,889–893. Пустая первая
                        // строка занимает полный шаг растрового serif12.
                        block.insert(BitText::new("serif12", text, BROWN));
                    } else {
                        block.insert((
                            Text::new(text),
                            serif12.clone(),
                            TextColor(BROWN),
                            shadow(),
                        ));
                    }
                }
                // Полосы прогресса стройки в панели оригинала НЕТ: недострой
                // показывает её тем же измерителем hp (см. LeftBlock::info).
            }
            // 7. клетки сетки
            for (i, s) in slots.iter().enumerate() {
                let (x, y) = cell_pos_for(s.action, s.gx, s.gy);
                p.spawn((
                    HudUi,
                    GridSlot {
                        index: i,
                        action: s.action,
                        gx: s.gx,
                        gy: s.gy,
                        enabled: s.enabled,
                        blend: s.blend,
                    },
                    // Альфа `UserBlend` уже вмешана в спрайт в sRGB
                    // ([`slot_image`], N-C109) — узел непрозрачный.
                    img(icons[i].clone(), 1.0),
                    node(x, y, ICON, ICON),
                ))
                .with_children(|cell| {
                    // Бейдж уровня апгрейда у правого нижнего угла (`:1917`).
                    // Создаётся РАНЬШЕ рамки прогресса (`:1917` против
                    // `:1927`), то есть полоса ложится поверх бейджа.
                    if let Some((h, bw, bh)) = badges[i].clone() {
                        let (dx, dy) = BADGE_OFF;
                        cell.spawn((
                            img(Some(h), s.blend),
                            node(ICON - bw + dx, ICON - bh + dy, bw, bh),
                        ));
                    }
                    // При смене выделения update вернётся сразу после rebuild.
                    // Рисуем уже текущий заказ, включая приостановленный.
                    let fill = meter_width(s.queue.0);
                    cell.spawn((
                        SlotOverlay {
                            index: i,
                            kind: OverlayKind::Progress,
                        },
                        pbar_frame.clone().map(ImageNode::new).unwrap_or_else(|| {
                            ImageNode::solid_color(Color::srgb_u8(250, 171, 70))
                        }),
                        node(2.0, ICON - frame_h - 2.0, frame_w, frame_h),
                        visible(s.queue.0.is_some()),
                    ))
                    .with_children(|bar| {
                        bar.spawn((
                            pbar_bg.clone().map(ImageNode::new).unwrap_or_else(|| {
                                ImageNode::solid_color(Color::srgb_u8(32, 32, 32))
                            }),
                            node(1.0, 1.0, meter_w, meter_h),
                        ));
                        bar.spawn((
                            SlotMeter(i),
                            match pbar_meter.clone() {
                                Some(h) => img_cropped(Some(h), fill.min(meter_w), meter_h),
                                None => ImageNode::solid_color(Color::WHITE),
                            },
                            node(1.0, 1.0, fill, meter_h),
                            visible(fill > 0.0),
                        ));
                    });
                    // :1336–1348. Знак закреплён слева, количество
                    // бесконечных приказов выравнивается по правому краю.
                    cell.spawn((
                        SlotOverlay {
                            index: i,
                            kind: OverlayKind::Infinity,
                        },
                        visible(s.queue.2 > 0),
                        match infinity.clone() {
                            Some(h) => ImageNode {
                                color: QUEUE_GREEN,
                                ..ImageNode::new(h)
                            },
                            None => ImageNode::solid_color(Color::NONE),
                        },
                        node(1.0, 2.0, inf_w, inf_h),
                    ));
                    let counter = SlotCount {
                        index: i,
                        infinite: true,
                        number: false,
                    };
                    let text = slot_count_text(0, 0, s.queue.2, true);
                    if let Some(fonts) = bit_fonts {
                        cell.spawn((
                            counter,
                            infinite_count_node(fonts, &text),
                            BitText::new("sans14", text, QUEUE_GREEN).with_shadow(Vec2::ONE),
                        ));
                    } else {
                        cell.spawn((
                            counter,
                            Node {
                                justify_content: JustifyContent::FlexEnd,
                                align_items: AlignItems::FlexStart,
                                padding: UiRect::right(Val::Px(3.0)),
                                ..node(1.0, -1.0, ICON, ICON)
                            },
                        ))
                        .with_children(|n| {
                            n.spawn((
                                Text::new(text),
                                TextLayout::no_wrap(),
                                sans14.clone(),
                                TextColor(QUEUE_GREEN),
                                shadow(),
                            ));
                        });
                    }
                    // Счётчик очереди / выделенных этого типа / состава.
                    //
                    // Число ПОЛОСЫ СОСТАВА набрано иначе, чем очередь найма, и
                    // цветом, и МЕСТОМ:
                    // `_txt_officersunits<i>_<j>` — обычный `_gui_CreateText`
                    // белым с отступом `(2, 0)` (`colorWhite`,
                    // `showunitcontrol.inc:1697`), а очередь `_t_p` —
                    // `_gui_CreateTextShadowed` цветом `color2 = (0,1,0)` с
                    // тенью и отступом `(2, −3)` (`:1326-1330`, `:1350`).
                    // Шрифт общий — `gc_font_sans_14`.
                    //
                    // Значит число полосы стоит на 3 px НИЖЕ числа очереди. У
                    // нас базовая линия подменного шрифта иная, и эти тексты
                    // переведены одним сдвигом «наш y = y оригинала + 3»
                    // (при подмене счётчика бесконечности `(1, −4)` → `(1.0, −1.0)`),
                    // поэтому очередь `(2, −3)` → `0.0`, а полоса `(2, 0)` →
                    // `3.0`.
                    //
                    // Число сидящих ВНУТРИ набрано третьим способом: белым
                    // `cFont = gc_font_serif_13` (`showunitcontrol.inc:7`) с
                    // отступом `(2, 0)` и БЕЗ тени (`_gui_CreateText`, `:926`)
                    // — то есть местом как полоса состава, а шрифтом как
                    // параметры левого блока.
                    //
                    // Свой сдвиг у него потому, что перевод «y оригинала ->
                    // наш y» зависит от ШРИФТА: у `serif13` строка выше
                    // базовой линии толще, чем у `sans14`, и при общем узле
                    // ink уезжает на 4 px вниз. Число снято с кадра
                    // (`_c49.ours.png` против `_c49.ref.png`, кирпич N-C49):
                    // цифра оригинала лежит в строках 880..890, наша при
                    // `y = 3` — в 884..894 при одинаковых x 223..228 и
                    // одинаковой высоте 11 px, поэтому здесь `y = -1`.
                    //
                    // Число кнопки ПРОСТОЯ набрано четвёртым способом:
                    // `gc_font_serif_14` белым с отступом `(3, 0)` и без тени
                    // (`_gui_CreateText`, `showunitcontrol.inc:1764`,
                    // `:1782`) — на пиксель правее полосы состава и КРУПНЕЕ
                    // всех прочих чисел клетки. Подмены TTF ему не даём:
                    // растровый `serif14` у нас есть и тем же числом набрана
                    // кнопка ленты ресурсов ([`crate::resbar`],
                    // `showresourcepanel.inc:224`, `:237`) — два дубля одной
                    // кнопки обязаны выглядеть одинаково.
                    if let SlotAction::Idle(_) = s.action {
                        cell.spawn((
                            SlotCount {
                                index: i,
                                infinite: false,
                                number: false,
                            },
                            BitText::new("serif14", String::new(), Color::WHITE),
                            text_node(3.0, 0.0),
                        ));
                        // Ранний выход: у кнопки простоя нет ни рамки
                        // «нажато», ни полоски удержания — блок `:1744-1786`
                        // создаёт ровно рамку-подложку, иконку, кнопку и
                        // число.
                        return;
                    }
                    let roster = matches!(s.action, SlotAction::FormUnit(..));
                    // Счётчик СПИСКА ТИПОВ — тот же вызов, что у сидящих
                    // внутри: `_gui_CreateText(... 2, 0 ... cFont, colorWhite)`
                    // без тени — `:1001` у типов, `:962` у клеток отрядов,
                    // `:926` у «внутри». Раньше он был набран как очередь
                    // найма (зелёный `sans14` с тенью) — кирпич N-C78.
                    let insider = matches!(
                        s.action,
                        SlotAction::GoOutside(_)
                            | SlotAction::SelectType(_)
                            | SlotAction::SelectBuildingType(_)
                            | SlotAction::SelectSquad(_)
                    );
                    cell.spawn((
                        SlotCount {
                            index: i,
                            infinite: false,
                            number: false,
                        },
                        text_node(
                            2.0,
                            match (roster, insider) {
                                (_, true) => -1.0,
                                (true, _) => 3.0,
                                _ => 0.0,
                            },
                        ),
                    ))
                    .with_children(|n| {
                        let mut e = n.spawn((
                            Text::new(slot_count_text(s.count, s.queue.1, s.queue.2, false)),
                            if insider {
                                serif13.clone()
                            } else {
                                sans14.clone()
                            },
                            TextColor(if roster || insider {
                                Color::WHITE
                            } else {
                                QUEUE_GREEN
                            }),
                        ));
                        // Номер отложенного улучшения — зелёный текст без тени
                        // (showunitcontrol.inc:1943–1964).
                        let count_shadow = if !roster && !insider {
                            (!matches!(s.action, SlotAction::UpgradeUnit(_))).then(shadow)
                        } else {
                            None
                        };
                        if let Some(shadow) = count_shadow {
                            e.insert(shadow);
                        }
                    });
                    // НОМЕР ОТРЯДА снизу справа (`_txt_squadindex`,
                    // `:967-968`): `_gui_CreateTextShadowed` — коробка во всю
                    // кнопку со смещением `(−2, 0)`, текст `halRight`/
                    // `valBottom`, `cFont` белым, тень тем же текстом чёрным
                    // со сдвигом `(2, 2)` (gui.script:348-368). Вертикаль
                    // коробки — как у счётчика `serif13` (`y = −1`, см. выше):
                    // база шрифта одна.
                    if s.number > 0 {
                        cell.spawn((
                            SlotCount {
                                index: i,
                                infinite: false,
                                number: true,
                            },
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Px(-2.0),
                                top: Val::Px(SQUAD_NUMBER_TOP),
                                width: Val::Px(ICON),
                                height: Val::Px(ICON),
                                justify_content: JustifyContent::FlexEnd,
                                align_items: AlignItems::FlexEnd,
                                ..default()
                            },
                        ))
                        .with_children(|n| {
                            n.spawn((
                                Text::new(s.number.to_string()),
                                serif13.clone(),
                                TextColor(Color::WHITE),
                                TextShadow {
                                    offset: Vec2::splat(2.0),
                                    color: Color::BLACK,
                                },
                            ));
                        });
                    }
                    // Полоска удержания (`holdprogress`, `:1490-1491`) —
                    // ребёнок КНОПКИ `unit|standground` и только её. Белый
                    // материал без перекраски, высота 4 px,
                    // `gc_valParentBottomHeight` — прижата к нижней кромке
                    // кнопки. Ширина и видимость правятся на месте
                    // ([`systems::update`]): прогресс растёт каждый тик.
                    //
                    // Создаётся ПОСЛЕ кнопки и ДО рамки «нажато» (`:1490`
                    // против `:1202` у родителя) — рамка ложится поверх.
                    if s.action == SlotAction::Control(ControlButton::StandGround) {
                        cell.spawn((
                            HoldMeter,
                            BackgroundColor(Color::WHITE),
                            node(0.0, ICON - HOLD_BAR_H, ICON, HOLD_BAR_H),
                            Visibility::Hidden,
                        ));
                    }
                    // рамка «выбрано для постройки» (`:1371-1372`)
                    cell.spawn((
                        SlotOverlay {
                            index: i,
                            kind: OverlayKind::Picked,
                        },
                        img(picked_frame.clone(), 1.0),
                        node(0.0, 0.0, ICON, ICON),
                        Visibility::Hidden,
                    ));
                    // Чёрной маски «требования не выполнены» (`:1387-1388`)
                    // отдельным узлом НЕТ: она впечатана в спрайт иконки.
                });
            }
            // 8. правая рамка — ребёнок `elmControl` (`:2018`), то есть
            // ПОВЕРХ сетки; геометрически она и так за последним столбцом.
            if iwidth > 0.0 {
                if let Some(h) = rightframe {
                    p.spawn((
                        ImageNode::new(h),
                        node(PARAMS_W + iwidth - 25.0, 0.0, rf_w, rf_h),
                    ));
                }
            }
        });
}
