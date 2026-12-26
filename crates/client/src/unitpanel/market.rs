use super::*;
use crate::resbar::{HudUi, UiHover};
use sim::economy::{RES_COAL, RES_FOOD, RES_GOLD, RES_IRON, RES_STONE, RES_WOOD};

// showunitcontrol.inc:1058–1064,1088–1094: порядок предложения и спроса.
const RESOURCES: [u8; 6] = [RES_FOOD, RES_WOOD, RES_STONE, RES_IRON, RES_COAL, RES_GOLD];
const RESOURCE_NAMES: [&str; 6] = ["Еда", "Дерево", "Камень", "Золото", "Железо", "Уголь"];
// showunitcontrol.inc:1148, eventunitcontrol.inc:349: 10^(i/2+1)*(1-2*(i%2)).
const STEPS: [i64; 8] = [10, -10, 100, -100, 1000, -1000, 10000, -10000];

/// Черновик сделки сохраняется при смене выделения (спека §6.2).
#[derive(Default)]
pub(super) struct Draft {
    sell: u8,
    buy: u8,
    amount: i64,
}

impl Draft {
    fn plan(&self, w: &sim::World, market: BuildingId) -> Option<sim::market::TradePlan> {
        if self.sell == self.buy {
            return None;
        }
        w.can_trade(market, self.sell, self.buy, self.amount).ok()
    }

    fn command(&self, w: &sim::World, market: BuildingId) -> Option<Command> {
        let plan = self.plan(w, market).filter(|p| p.sell_amount > 0)?;
        Some(Command::Trade {
            market,
            sell: self.sell,
            buy: self.buy,
            amount: plan.sell_amount,
        })
    }
}

#[derive(Component)]
pub(crate) struct MarketRoot;

#[derive(Component, Clone, Copy)]
pub(crate) enum MarketAction {
    Sell(u8),
    Buy(u8),
    Amount(i64),
    Accept,
    Clear,
}

/// Рынок любого народа определяется общим признаком класса. Выделение
/// должно содержать только один тип и показывать достроенного представителя.
pub(super) fn selected_market(w: &sim::World, side: u8, sel: &SelRes) -> Option<BuildingId> {
    if !sel.current.is_empty() {
        return None;
    }
    let id = building_rep(w, &sel.buildings)?;
    let b = w.building(id)?;
    if !b.built || b.owner != side || !w.building_classes[b.class as usize].bmarket {
        return None;
    }
    if sel.buildings.iter().any(|&other| {
        w.building(other)
            .is_some_and(|other| other.owner != side || other.class != b.class)
    }) {
        return None;
    }
    Some(id)
}

const COLUMNS: usize = 9;
const WIDTH: f32 = COLUMNS as f32 * ICON + CONTROL_TAIL;
const TEXT_COLOR: Color = Color::srgb_u8(255, 225, 185);

// Рамка выступает на 10 px, справа нужна вся рамка миникарты (minimap.rs:66).
pub(super) fn columns(view_width: f32) -> usize {
    if view_width >= PARAMS_W + WIDTH + 10.0 + 280.0 {
        COLUMNS
    } else {
        0
    }
}

#[derive(Component)]
pub(crate) struct Selected(u8, bool);

#[derive(Component)]
pub(crate) struct NarrowBackground;

#[derive(Component)]
pub(crate) enum Value {
    Sell,
    Buy,
}

// showunitcontrol.inc:1065–1074,1095–1104,1123–1186. Рамка ресурсов
// начинается на пиксель правее рамок чисел. Кликабельна только иконка.
fn cells() -> impl Iterator<Item = (MarketAction, i8, u8)> {
    let resources = RESOURCES.into_iter().enumerate().flat_map(|(i, res)| {
        let x = (i / 3) as i8;
        let y = (i % 3) as u8;
        [
            (MarketAction::Sell(res), x, y),
            (MarketAction::Buy(res), x + 7, y),
        ]
    });
    let steps = STEPS.into_iter().enumerate().map(|(i, step)| {
        let x = 2 + 3 * (i / 4) as i8 + i8::from(step > 0);
        let y = (i & 2) as u8;
        (MarketAction::Amount(step), x, y)
    });
    resources
        .chain(steps)
        .chain([(MarketAction::Accept, 4, 0), (MarketAction::Clear, 4, 2)])
}

impl MarketAction {
    fn material(self) -> String {
        match self {
            Self::Buy(res) | Self::Sell(res) => format!("icons.res.{}", res + 1),
            Self::Amount(step) => format!("icons.market.num.{step}"),
            Self::Accept => "icons.market.accept".into(),
            Self::Clear => "icons.market.clear".into(),
        }
    }

    fn hint(self, atlas: &HudAtlasRes) -> String {
        match self {
            Self::Buy(res) | Self::Sell(res) => atlas.gui_text(
                &format!("restype.{}", res + 1),
                RESOURCE_NAMES[res as usize],
            ),
            Self::Amount(step) => {
                let template = if step > 0 {
                    atlas.gui_text("control.btn.market.plusres", "+%amount% ед. ресурса")
                } else {
                    atlas.gui_text("control.btn.market.minusres", "%amount% ед. ресурса")
                };
                template.replace("%amount%", &step.to_string())
            }
            Self::Accept => atlas.gui_text("control.btn.market.accept", "Совершить обмен"),
            Self::Clear => atlas.gui_text("control.btn.market.clear", "Отменить сделку"),
        }
    }
}

// hud.mat:3109–3216, hud.tex:263–272. Кнопки рынка 40×40 растягиваются
// до 46×46 с линейным фильтром в sRGB. У Bevy фильтрация идёт после
// декодирования в линейный RGB, поэтому здесь масштабируем сами.
pub(super) fn button_art(images: &mut Assets<Image>, handle: Handle<Image>) -> Handle<Image> {
    let Some(source) = images.get(&handle) else {
        return handle;
    };
    let Some(data) = source.data.as_deref() else {
        return handle;
    };
    let side = ICON as usize;
    let width = source.width() as usize;
    if source.width() != source.height() || width == side {
        return handle;
    }
    let mut image = source.clone();
    let mut size = image.texture_descriptor.size;
    size.width = side as u32;
    size.height = side as u32;
    image.resize(size);
    let pixels = image.data.as_mut().unwrap();
    let coordinate = |n: usize| {
        let pos = ((n as f32 + 0.5) * width as f32 / ICON - 0.5).clamp(0.0, (width - 1) as f32);
        let start = pos as usize;
        (start, (start + 1).min(width - 1), pos.fract())
    };
    for (i, dst) in pixels.chunks_exact_mut(4).enumerate() {
        let (x0, x1, dx) = coordinate(i % side);
        let (y0, y1, dy) = coordinate(i / side);
        for (c, byte) in dst.iter_mut().enumerate() {
            let sample = |x, y| f32::from(data[4 * (y * width + x) + c]);
            let a = sample(x0, y0).lerp(sample(x1, y0), dx);
            let b = sample(x0, y1).lerp(sample(x1, y1), dx);
            *byte = a.lerp(b, dy).round() as u8;
        }
    }
    images.add(image)
}

fn label(
    p: &mut ChildSpawnerCommands,
    fonts: Option<&crate::bitfont::BitFonts>,
    font: &TextFont,
    text: String,
    mut box_node: Node,
    value: Option<Value>,
) {
    box_node.align_items = AlignItems::Center;
    box_node.justify_content = JustifyContent::Center;
    if value.is_none() {
        box_node.overflow = Overflow::clip();
    }
    let mut container = p.spawn(box_node);
    if let Some(value) = value {
        container.insert(value);
    }
    container.with_children(|p| {
        if let Some(fonts) = fonts {
            p.spawn((
                BitText::new("serif14", text.clone(), TEXT_COLOR).with_shadow(Vec2::ONE),
                Node {
                    height: Val::Px(fonts.char_height("serif14")),
                    width: Val::Px(fonts.text_width("serif14", &text)),
                    ..default()
                },
            ));
        } else {
            p.spawn((
                Text::new(text),
                font.clone(),
                TextColor(TEXT_COLOR),
                shadow(),
            ));
        }
    });
}

pub(crate) fn setup_market(
    mut commands: Commands,
    font: Res<UiFont>,
    serif: Res<UiSerif>,
    fonts: Option<Res<crate::bitfont::BitFonts>>,
    mut atlas: ResMut<HudAtlasRes>,
    mut images: ResMut<Assets<Image>>,
) {
    let font = ui::serif(&font, &serif, 14.0);
    let fonts = fonts.as_deref().filter(|fonts| fonts.is_ready());
    let frame = atlas.image("btn.56x56.frame", &mut images);
    let mask = atlas.image("misc.color.orange", &mut images);
    let background = atlas.image("unitpanel.rightbackground", &mut images);
    let mut root = node(PARAMS_W, 0.0, WIDTH, PANEL_H);
    root.top = Val::Auto;
    root.bottom = Val::Px(PANEL_BOTTOM);
    commands
        .spawn((
            MarketRoot,
            GameEnt,
            HudUi,
            GlobalZIndex(2),
            Visibility::Hidden,
            root,
        ))
        .with_children(|p| {
            p.spawn((
                NarrowBackground,
                img_cropped(background, WIDTH, PARAMS_H),
                node(0.0, PARAMS_TOP, WIDTH, PARAMS_H),
            ));
            // showunitcontrol.inc:1044–1054,1083–1084,1113–1119.
            let height = fonts.map_or(14.0, |f| f.char_height("serif14")) + 24.0;
            for (x, key, fallback) in [
                (0.0, "control.market.offer", "Предложение"),
                (7.0, "control.market.demand", "Спрос"),
            ] {
                label(
                    p,
                    fonts,
                    &font,
                    atlas.gui_text(key, fallback),
                    node(
                        CONTROL_LEFT + (ICON - 1.0) * x,
                        PARAMS_TOP - height,
                        2.0 * (ICON - 1.0),
                        height,
                    ),
                    None,
                );
            }
            for (x, value) in [(2.0, Value::Sell), (5.0, Value::Buy)] {
                label(
                    p,
                    fonts,
                    &font,
                    String::new(),
                    node(
                        CONTROL_LEFT + ICON * x - 1.0 + 8.0,
                        PARAMS_TOP + CONTROL_TOP + ICON + ICON_MARGIN_Y - 1.0,
                        ICON * 2.0,
                        ICON,
                    ),
                    Some(value),
                );
            }
            for (action, gx, gy) in cells() {
                let (x, y) = cell_pos(gx, gy);
                let resource = matches!(action, MarketAction::Sell(_) | MarketAction::Buy(_));
                let x = x - PARAMS_W - if resource { 0.0 } else { 1.0 };
                let y = y - 1.0;
                p.spawn((
                    img(frame.clone(), 1.0),
                    node(x - CELL_ICON_OFF, y - CELL_ICON_OFF, 56.0, 56.0),
                ));
                let material = action.material();
                let handle = atlas
                    .image(&material, &mut images)
                    .map(|handle| button_art(&mut images, handle));
                let mut icon = p.spawn((
                    action,
                    crate::hint::GuiHint::Panel(action.hint(&atlas)),
                    // Эталон m4-bazaar-tooltip-1000: привязка подсказки на
                    // пиксель ниже верхней кромки иконки. Область клика та же.
                    crate::hint::HintAnchorOffset(Vec2::Y),
                    node(x, y, ICON, ICON),
                    img(handle, 1.0),
                ));
                if let MarketAction::Sell(res) | MarketAction::Buy(res) = action {
                    icon.with_child((
                        Selected(res, matches!(action, MarketAction::Sell(_))),
                        img(mask.clone(), 0.5),
                        node(0.0, 0.0, ICON, ICON),
                    ));
                }
                if !atlas.has(&material) {
                    let fallback = match action {
                        MarketAction::Sell(res) | MarketAction::Buy(res) => {
                            RESOURCE_NAMES[res as usize].into()
                        }
                        MarketAction::Amount(step) => format!("{step:+}"),
                        MarketAction::Accept => "✓".into(),
                        MarketAction::Clear => "×".into(),
                    };
                    icon.insert(BackgroundColor(ui::BTN_BG));
                    icon.with_child((Text::new(fallback), font.clone(), TextColor(ui::TEXT_MAIN)));
                }
            }
        });
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn update_market(
    game: Res<Game>,
    net: Option<Res<NetRes>>,
    sel: Res<SelRes>,
    panel: Res<PanelRes>,
    editor: Option<Res<crate::editor::EditorRes>>,
    watching: Option<Res<crate::replay_menu::Watching>>,
    windows: Query<&Window>,
    minimap: Query<&Node, (With<crate::minimap::MinimapRoot>, Without<MarketRoot>)>,
    mut root: Query<(&mut Visibility, &mut Node), With<MarketRoot>>,
    mut background: Query<
        &mut Visibility,
        (
            With<NarrowBackground>,
            Without<MarketRoot>,
            Without<Selected>,
        ),
    >,
    mut masks: Query<(&Selected, &mut Visibility), Without<MarketRoot>>,
    mut actions: Query<(&MarketAction, &mut ImageNode)>,
    values: Query<(&Value, &Children)>,
    mut text: Query<
        (&mut Node, Option<&mut BitText>, Option<&mut Text>),
        (Without<MarketRoot>, Without<crate::minimap::MinimapRoot>),
    >,
    fonts: Option<Res<crate::bitfont::BitFonts>>,
) {
    let Ok((mut vis, mut node)) = root.single_mut() else {
        return;
    };
    let market = net.as_deref().and_then(|n| n.world()).and_then(|w| {
        if editor.is_some() || watching.is_some() {
            return None;
        }
        Some((w, selected_market(w, game.play_side()?, &sel)?))
    });
    vis.set_if_neq(visible(market.is_some()));
    let Some((w, id)) = market else { return };
    let wide = windows
        .single()
        .is_ok_and(|w| columns(w.width()) == COLUMNS);
    let frame_h = minimap
        .single()
        .ok()
        .and_then(|frame| match frame.height {
            Val::Px(h) => Some(h),
            _ => None,
        })
        .unwrap_or_default();
    let left = Val::Px(if wide { PARAMS_W } else { 0.0 });
    let bottom = Val::Px(if wide {
        PANEL_BOTTOM
    } else {
        (PANEL_BOTTOM + PANEL_H).max(frame_h)
    });
    if node.left != left || node.bottom != bottom {
        node.left = left;
        node.bottom = bottom;
    }
    if let Ok(mut bg) = background.single_mut() {
        bg.set_if_neq(visible(!wide));
    }
    let draft = &panel.market;
    for (selected, mut mask) in &mut masks {
        let resource = if selected.1 { draft.sell } else { draft.buy };
        // Visible обходит скрытый MarketRoot при смене выделения.
        mask.set_if_neq(if selected.0 == resource {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
    let enabled = draft.plan(w, id).is_some_and(|p| p.sell_amount > 0);
    for (action, mut icon) in &mut actions {
        if matches!(action, MarketAction::Accept) {
            let alpha = if enabled { 1.0 } else { 0.3 };
            if icon.color.alpha() != alpha {
                icon.color.set_alpha(alpha);
            }
        }
    }
    for (value, children) in &values {
        let amount = match value {
            Value::Sell => draft.amount.to_string(),
            Value::Buy if draft.sell == draft.buy => String::new(),
            Value::Buy => w
                .market_quote(draft.sell, draft.buy, draft.amount)
                .to_string(),
        };
        let Some(child) = children.first() else {
            continue;
        };
        let Ok((mut node, bit, raw)) = text.get_mut(*child) else {
            continue;
        };
        if let (Some(mut bit), Some(fonts)) = (bit, fonts.as_deref()) {
            if bit.text != amount {
                node.width = Val::Px(fonts.text_width("serif14", &amount));
                bit.text = amount;
            }
        } else if let Some(mut raw) = raw {
            if raw.0 != amount {
                raw.0 = amount;
            }
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn click_market(
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    windows: Query<&Window>,
    hover: Res<UiHover>,
    game: Res<Game>,
    net: Res<NetRes>,
    sel: Res<SelRes>,
    editor: Option<Res<crate::editor::EditorRes>>,
    mut panel: ResMut<PanelRes>,
    mut sound: ResMut<crate::sound::UiSoundQueue>,
    actions: Query<(
        &MarketAction,
        &ComputedNode,
        &UiGlobalTransform,
        &InheritedVisibility,
    )>,
) {
    if editor.is_some()
        || hover.modal
        || hover.modal_mouse
        || !buttons.just_pressed(MouseButton::Left)
    {
        return;
    }
    let Some(cursor) = windows
        .single()
        .ok()
        .and_then(|w| w.physical_cursor_position())
    else {
        return;
    };
    let Some(action) = actions.iter().find_map(|(action, node, tf, vis)| {
        (vis.get() && node.contains_point(*tf, cursor)).then_some(*action)
    }) else {
        return;
    };
    let Some(w) = net.world() else { return };
    let Some(id) = game
        .play_side()
        .and_then(|side| selected_market(w, side, &sel))
    else {
        return;
    };
    let draft = &mut panel.market;
    match action {
        MarketAction::Sell(res) => draft.sell = res,
        MarketAction::Buy(res) => draft.buy = res,
        MarketAction::Amount(step) => {
            // eventunitcontrol.inc:350–354: Shift ×100, нижняя граница ноль.
            let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
            draft.amount = draft
                .amount
                .saturating_add(step * if shift { 100 } else { 1 })
                .max(0);
        }
        MarketAction::Accept => {
            let Some(command) = draft.command(w, id) else {
                return;
            };
            net.send_commands(vec![command]);
        }
        MarketAction::Clear => draft.amount = 0, // eventunitcontrol.inc:369
    }
    sound.click();
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::camera::{CameraProjection, ComputedCameraValues, RenderTargetInfo};
    use bevy::ecs::system::RunSystemOnce;
    use bevy::input::{mouse::MouseButtonInput, ButtonState, InputPlugin};
    use bevy::window::{PrimaryWindow, WindowPlugin};
    use sim::building::{BuildingClass, Footprint};

    fn market_world() -> (sim::World, BuildingId) {
        let mut class = BuildingClass::simple("turmar", 4500, Footprint::rect(3, 3));
        class.bmarket = true;
        let mut world =
            sim::World::new(1, sim::Map::open(64, 64), vec![]).with_building_classes(vec![class]);
        let id = world
            .place_building_forced(0, 0, sim::Map::tile_center(10, 10))
            .unwrap();
        world.set_resources(0, [500; sim::class::NUM_RESOURCES]);
        world.start_match(&[0, 1]);
        (world, id)
    }

    fn setup_scene(app: &mut App, size: UVec2) -> BuildingId {
        let (world, id) = market_world();
        let mut game = Game::new();
        game.side = Some(0);
        game.stage = sim::MatchStage::Running;
        game.map_w = 64.;
        game.map_h = 64.;
        game.buildings = client::logic::view_buildings(&world);
        let mut sel = SelRes::default();
        sel.buildings.push(id);
        app.init_resource::<Assets<TextureAtlasLayout>>()
            .insert_resource(NetRes::for_test_world(world))
            .insert_resource(game)
            .insert_resource(sel)
            .init_resource::<HudAtlasRes>()
            .init_resource::<PanelRes>()
            .init_resource::<UiHover>()
            .init_resource::<crate::sound::UiSoundQueue>()
            .init_resource::<crate::pause::PauseRes>()
            .init_resource::<crate::pause::trade::Dialog>()
            .init_resource::<crate::settings::SettingsScreen>()
            .init_resource::<crate::settings::GameOptions>()
            .init_resource::<crate::input::FiredShortcuts>()
            .init_resource::<crate::input::OrderModes>()
            .init_resource::<crate::order_feedback::OrderBrush>()
            .init_resource::<crate::fow::FowRes>()
            .init_resource::<crate::marker::MarkerRes>()
            .init_resource::<crate::camera::CamRig>()
            .init_resource::<crate::minimap::MinimapRes>()
            .add_systems(Startup, setup_market)
            .add_systems(
                Update,
                (
                    crate::resbar::hover,
                    click_market,
                    crate::minimap::click,
                    crate::input::select_system,
                    crate::input::orders_system,
                    update_market,
                )
                    .chain(),
            );
        ui::insert_font(app);
        app.world_mut().spawn((
            crate::minimap::MinimapRoot,
            node(size.x as f32 - 280., size.y as f32 - 279., 280., 279.),
        ));
        id
    }

    fn setup_world_camera(app: &mut App, size: UVec2) {
        let mut projection = PerspectiveProjection::default();
        projection.update(size.x as f32, size.y as f32);
        app.world_mut().spawn((
            Camera3d::default(),
            Camera {
                computed: ComputedCameraValues {
                    target_info: Some(RenderTargetInfo {
                        physical_size: size,
                        scale_factor: 1.0,
                    }),
                    clip_from_view: projection.get_clip_from_view(),
                    ..default()
                },
                ..default()
            },
            GlobalTransform::from(
                Transform::from_xyz(32., 40., 32.).looking_at(Vec3::new(32., 0., 32.), Vec3::NEG_Z),
            ),
        ));
    }

    fn scene(size: UVec2) -> (App, BuildingId) {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            InputPlugin,
            WindowPlugin {
                primary_window: Some(Window {
                    resolution: (size.x, size.y).into(),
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
        ));
        let id = setup_scene(&mut app, size);
        setup_world_camera(&mut app, size);
        app.world_mut().spawn((
            Camera2d,
            Camera {
                computed: ComputedCameraValues {
                    target_info: Some(RenderTargetInfo {
                        physical_size: size,
                        scale_factor: 1.0,
                    }),
                    ..default()
                },
                ..default()
            },
        ));
        app.update();
        (app, id)
    }

    fn click(app: &mut App, x: f32, y: f32) {
        let world = app.world_mut();
        let window = world
            .query_filtered::<Entity, With<PrimaryWindow>>()
            .single(world)
            .unwrap();
        world
            .get_mut::<Window>(window)
            .unwrap()
            .set_cursor_position(Some(Vec2::new(x, y)));
        for state in [ButtonState::Pressed, ButtonState::Released] {
            app.world_mut().write_message(MouseButtonInput {
                window,
                state,
                button: MouseButton::Left,
            });
            app.update();
            assert!(app.world().resource::<UiHover>().over);
            let rig = app.world().resource::<crate::camera::CamRig>();
            assert_eq!(rig.focus, Vec2::ZERO);
            assert_eq!(rig.glide, None);
            assert!(crate::minimap::cursor_world(
                Vec2::new(x, y),
                app.world().get::<Window>(window).unwrap().width(),
                app.world().get::<Window>(window).unwrap().height(),
                64.,
                64.
            )
            .is_none());
        }
    }

    fn market_and_hall(app: &mut App) -> (BuildingId, BuildingId) {
        let (mut world, market) = market_world();
        world.classes = sim::scenario::m1_classes();
        world.classes[0].build_ticks = 100;
        world.classes[0].sid = "peaaus".into();
        let mut hall = BuildingClass::simple("algcen", 1000, Footprint::rect(3, 3));
        hall.produces = vec![sim::production::ProduceEntry::new(0, 0, 0)];
        world.building_classes.push(hall);
        let hall = world
            .place_building_forced(0, 1, sim::Map::tile_center(20, 10))
            .unwrap();
        world.buildings[hall.index as usize].orders = vec![sim::production::ProduceOrder {
            class: 0,
            amount: sim::production::INFINITE,
            restype: 0,
            progress: 50,
        }];
        app.world_mut().resource_mut::<Game>().buildings = client::logic::view_buildings(&world);
        app.insert_resource(NetRes::for_test_world(world));
        app.world_mut().resource_mut::<SelRes>().buildings = vec![market];
        (market, hall)
    }

    #[test]
    fn market_masks_follow_selection_and_restore_draft() {
        for size in [UVec2::new(1280, 720), UVec2::new(640, 480)] {
            let (mut app, _) = scene(size);
            let (market, hall) = market_and_hall(&mut app);
            app.init_resource::<crate::resbar::IdleRes>()
                .add_systems(Update, crate::unitpanel::update.after(update_market));
            app.world_mut()
                .run_system_once(crate::unitpanel::setup)
                .unwrap();
            let check = |app: &mut App, expected: Option<(u8, u8)>| {
                app.update();
                let world = app.world_mut();
                let mut masks =
                    world.query::<(&Selected, &InheritedVisibility, &UiGlobalTransform)>();
                assert_eq!(masks.iter(world).count(), 12);
                let mut shown: Vec<_> = masks
                    .iter(world)
                    .filter(|(_, vis, _)| vis.get())
                    .map(|(mask, _, tf)| (mask.1, mask.0, tf.translation))
                    .collect();
                if let Some((sell, buy)) = expected {
                    shown.sort_by_key(|(selling, _, _)| !selling);
                    assert_eq!(shown.len(), 2);
                    assert_eq!((shown[0].0, shown[0].1), (true, sell));
                    assert_eq!((shown[1].0, shown[1].1), (false, buy));
                    if sell == RES_FOOD && buy == RES_FOOD {
                        assert_eq!(shown[1].2 - shown[0].2, Vec2::new(322., 0.));
                    }
                } else {
                    assert!(
                        shown.is_empty(),
                        "маски остались при скрытом рынке: {shown:?}"
                    );
                    let mut actions = world.query::<(&MarketAction, &InheritedVisibility)>();
                    assert!(actions.iter(world).all(|(_, vis)| !vis.get()));
                }
            };
            check(&mut app, Some((RES_FOOD, RES_FOOD)));
            app.world_mut().resource_mut::<SelRes>().buildings = vec![hall];
            check(&mut app, None);
            let world = app.world_mut();
            let mut overlays = world.query::<(&SlotOverlay, &InheritedVisibility)>();
            for kind in [OverlayKind::Infinity, OverlayKind::Progress] {
                assert!(overlays
                    .iter(world)
                    .any(|(slot, vis)| slot.kind == kind && vis.get()));
            }
            let mut meter =
                world.query_filtered::<(&Node, &InheritedVisibility), With<SlotMeter>>();
            assert!(meter
                .iter(world)
                .any(|(node, vis)| vis.get() && matches!(node.width, Val::Px(w) if w > 0.)));
            app.world_mut().resource_mut::<SelRes>().buildings = vec![market];
            check(&mut app, Some((RES_FOOD, RES_FOOD)));

            let (left, top) = if size.x == 1280 {
                (209., 560.)
            } else {
                (0., 50.)
            };
            for (x, y) in [(34., 79.), (402., 126.), (171., 32.)] {
                click(&mut app, left + x, top + y);
            }
            let expected = Some((RES_WOOD, RES_GOLD));
            check(&mut app, expected);
            for selection in [vec![], vec![market, hall], vec![hall]] {
                app.world_mut().resource_mut::<SelRes>().buildings = selection;
                check(&mut app, None);
                app.world_mut().resource_mut::<SelRes>().buildings = vec![market];
                check(&mut app, expected);
            }
            app.init_resource::<crate::replay_menu::Watching>();
            check(&mut app, None);
            let world = app.world_mut();
            let mut windows = world.query_filtered::<&mut Window, With<PrimaryWindow>>();
            windows
                .single_mut(world)
                .unwrap()
                .set_cursor_position(Some(Vec2::new(left + 171., top + 32.)));
            world
                .resource_mut::<ButtonInput<MouseButton>>()
                .press(MouseButton::Left);
            world.run_system_once(click_market).unwrap();
            assert_eq!(world.resource::<PanelRes>().market.amount, 10);
            world.resource_mut::<ButtonInput<MouseButton>>().reset_all();
            app.world_mut()
                .remove_resource::<crate::replay_menu::Watching>();
            check(&mut app, expected);
            app.insert_resource(crate::GameDirRes(None))
                .insert_resource(crate::menu::PendingSession {
                    addr: "127.0.0.1:0".parse().unwrap(),
                    label: String::new(),
                    name: String::new(),
                    side: Some(0),
                    editor: true,
                    colors: vec![],
                });
            app.world_mut()
                .run_system_once(crate::editor::setup)
                .unwrap();
            check(&mut app, None);
            app.world_mut()
                .remove_resource::<crate::editor::EditorRes>();
            check(&mut app, expected);
            assert_eq!(app.world().resource::<PanelRes>().market.amount, 10);
        }
    }

    #[test]
    fn market_tooltip_keeps_amount_on_the_bazaar_scene() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let (mut app, _) = scene(UVec2::new(5120, 1417));
        crate::bitfont::insert_fonts(&mut app, Some(&dir));
        app.init_resource::<crate::hint::HintRes>()
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(25),
            ))
            .add_systems(Update, crate::hint::hover.after(update_market));
        for (x, y) in [(565., 1333.), (382., 1285.), (611., 1383.), (518., 1289.)] {
            click(&mut app, x, y);
        }
        for _ in 0..8 {
            app.update();
        }
        let world = app.world_mut();
        let draft = &world.resource::<PanelRes>().market;
        assert_eq!(
            (draft.sell, draft.buy, draft.amount),
            (RES_FOOD, RES_GOLD, 1010)
        );
        let mut texts = world.query_filtered::<&BitText, With<ChildOf>>();
        assert!(texts
            .iter(world)
            .any(|text| text.text == "+1000 ед. ресурса"));
    }

    #[test]
    #[ignore = "M4-bazaar: нужны GPU и каталог игры"]
    fn render_market_tooltip() {
        use bevy::camera::RenderTarget;
        use bevy::render::render_resource::{TextureFormat, TextureUsages};
        use bevy::render::view::screenshot::{save_to_disk, Screenshot, ScreenshotCaptured};
        use bevy::ui::IsDefaultUiCamera;
        use std::time::{Duration, Instant};

        let size = UVec2::new(5120, 1417);
        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: None,
                    exit_condition: bevy::window::ExitCondition::DontExit,
                    ..default()
                })
                .disable::<bevy::winit::WinitPlugin>()
                .disable::<bevy::audio::AudioPlugin>(),
        );
        app.add_plugins(crate::render::tone::TonePlugin);
        app.world_mut().spawn((
            Window {
                resolution: (size.x, size.y).into(),
                ..default()
            },
            PrimaryWindow,
        ));
        setup_scene(&mut app, size);
        let dir = importer::find_game_dir(None).unwrap();
        app.insert_resource(HudAtlasRes::load(Some(&dir)));
        crate::bitfont::insert_fonts(&mut app, Some(&dir));
        app.init_resource::<crate::resbar::IdleRes>()
            .init_resource::<crate::hint::HintRes>()
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                Duration::from_millis(25),
            ))
            .add_systems(Startup, crate::unitpanel::setup)
            .add_systems(
                Update,
                (
                    crate::unitpanel::update,
                    crate::hint::hover,
                    crate::bitfont::rebuild,
                    crate::hint::fade,
                )
                    .chain()
                    .after(update_market),
            );
        let mut image =
            Image::new_target_texture(size.x, size.y, TextureFormat::Rgba8UnormSrgb, None);
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
        app.world_mut().spawn((
            Camera2d,
            CompositingSpace::Srgb,
            IsDefaultUiCamera,
            RenderTarget::Image(target.clone().into()),
        ));
        while app.plugins_state() == bevy::app::PluginsState::Adding {
            bevy::tasks::tick_global_task_pools_on_main_thread();
        }
        app.finish();
        app.cleanup();
        for _ in 0..10 {
            app.update();
        }
        for (x, y) in [(565., 1333.), (382., 1285.), (611., 1383.), (518., 1289.)] {
            click(&mut app, x, y);
        }
        let draft = &app.world().resource::<PanelRes>().market;
        assert_eq!(
            (draft.sell, draft.buy, draft.amount),
            (RES_FOOD, RES_GOLD, 1010)
        );
        for _ in 0..40 {
            app.update();
            std::thread::sleep(Duration::from_millis(10));
        }
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../asset-cache/reference");
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        app.world_mut()
            .spawn(Screenshot::image(target))
            .observe(save_to_disk(dir.join("M4-bazaar.ours.png")))
            .observe(move |_: On<ScreenshotCaptured>| {
                tx.send(()).unwrap();
            });
        let start = Instant::now();
        while rx.try_recv().is_err() {
            app.update();
            assert!(start.elapsed() < Duration::from_secs(60));
        }
    }

    #[test]
    fn market_click_through_udp_updates_host_and_client_treasury() {
        use net::{
            ClientMsg, ClientState, HostSession, Transport, TransportEvent, UdpServerTransport,
        };
        use std::time::{Duration, Instant};

        let (world, id) = market_world();
        let mut host = HostSession::new(world, vec![], default()).with_local_host();
        let mut server = UdpServerTransport::bind(0, false).unwrap();
        let link = net::udp::LocalHostLink::default();
        server.authorize_local(&link);
        let addr = server.local_addr();
        let (mut app, _) = scene(UVec2::new(1280, 720));
        app.insert_resource(NetRes::new(
            addr,
            addr.to_string(),
            "market".into(),
            Some(0),
            Some(link.clone()),
            None,
        ))
        .insert_resource(Game::new())
        .insert_resource(crate::GameDirRes(None))
        .init_resource::<crate::perfprobe::FrameProbe>()
        .add_systems(PostUpdate, crate::game::pump);

        let mut expected = host.world().resources(0);
        expected[RES_FOOD as usize] = 0;
        expected[RES_GOLD as usize] = 540;
        let mut clicked = false;
        let mut received = false;
        let mut now_ms = 0;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            assert!(
                Instant::now() < deadline,
                "market timeout: clicked={clicked}, received={received}, host={:?}, client={:?}",
                host.world().resources(0),
                app.world()
                    .resource::<NetRes>()
                    .world()
                    .map(|w| w.resources(0))
            );
            for event in server.poll() {
                match event {
                    TransportEvent::Connected(peer) => link.on_connect(&mut host, &server, peer),
                    TransportEvent::Disconnected(peer) => panic!("disconnected: {peer}"),
                    TransportEvent::Message(peer, bytes) => {
                        let msg = ClientMsg::decode(&bytes).unwrap();
                        if let ClientMsg::Commands { cmds } = &msg {
                            assert!(clicked && !received);
                            assert_eq!(
                                cmds,
                                &[Command::Trade {
                                    market: id,
                                    sell: RES_FOOD,
                                    buy: RES_GOLD,
                                    amount: 500,
                                }]
                            );
                            received = true;
                        }
                        host.on_msg(peer, msg);
                    }
                }
            }
            // До доставки держим стартовый курс. Покупка попадает в казну на WriteRes.
            if received && host.world().resources(0) != expected {
                now_ms += 50;
            }
            host.advance(now_ms);
            for (peer, msg) in host.drain_outbox() {
                server.send(peer, msg.encode().unwrap());
            }
            server.flush();
            app.update();
            let net = app.world().resource::<NetRes>();
            // Live может прийти на кадр раньше первой копии мира.
            if let (ClientState::Live, Some(0), Some(client)) =
                (net.state(), net.side(), net.world())
            {
                if !clicked {
                    assert_eq!(client.resources(0), host.world().resources(0));
                    // До первого снимка select_system очищает выделение.
                    app.world_mut().resource_mut::<SelRes>().buildings = vec![id];
                    app.update();
                    click(&mut app, 243., 592.);
                    click(&mut app, 611., 686.);
                    click(&mut app, 518., 592.);
                    click(&mut app, 426., 592.);
                    clicked = true;
                } else if received && client.resources(0) == expected {
                    assert_eq!(host.world().resources(0), expected);
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    #[test]
    fn market_click_matrix() {
        for (width, height, left, top) in [
            (640, 480, 0., 50.),
            (1280, 720, 209., 560.),
            (5120, 1440, 209., 1280.),
        ] {
            let (mut app, id) = scene(UVec2::new(width, height));
            let hit = |app: &mut App, x: f32, y: f32| click(app, left + x, top + y);
            for (i, res) in RESOURCES.into_iter().enumerate() {
                let x = 34. + 46. * (i / 3) as f32;
                let y = 32. + 47. * (i % 3) as f32;
                hit(&mut app, x, y);
                hit(&mut app, x + 322., y);
                let draft = &app.world().resource::<PanelRes>().market;
                assert_eq!((draft.sell, draft.buy), (res, res));
            }
            hit(&mut app, 34., 32.);
            hit(&mut app, 356., 32.);
            for (x, y, amount) in [
                (171., 32., 10),
                (125., 32., 0),
                (171., 126., 100),
                (125., 126., 0),
                (309., 32., 1000),
                (263., 32., 0),
                (309., 126., 10000),
                (263., 126., 0),
                (263., 126., 0),
            ] {
                hit(&mut app, x, y);
                assert_eq!(app.world().resource::<PanelRes>().market.amount, amount);
            }
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::ShiftRight);
            hit(&mut app, 309., 126.);
            assert_eq!(app.world().resource::<PanelRes>().market.amount, 1_000_000);
            hit(&mut app, 217., 32.);
            let command = |app: &App| {
                let world = app.world().resource::<NetRes>().world().unwrap();
                app.world().resource::<PanelRes>().market.command(world, id)
            };
            assert_eq!(command(&app), None);
            hit(&mut app, 402., 126.);
            hit(&mut app, 217., 32.);
            assert_eq!(
                command(&app),
                Some(Command::Trade {
                    market: id,
                    sell: RES_FOOD,
                    buy: RES_GOLD,
                    amount: 500,
                })
            );
            let draft = &app.world().resource::<PanelRes>().market;
            assert_eq!(draft.amount, 1_000_000);
            hit(&mut app, 217., 126.);
            assert_eq!(app.world().resource::<PanelRes>().market.amount, 0);
            assert_eq!(app.world().resource::<SelRes>().buildings, [id]);
        }
    }
}
