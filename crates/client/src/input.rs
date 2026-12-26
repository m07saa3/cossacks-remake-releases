//! Ввод: выделение (клик/рамка/Shift/группы), приказы (ПКМ) и раскладка
//! `hotkeys.cfg`. Вся содержательная логика — в
//! `client::logic::{select, orders, hotkeys}`; здесь только перевод экрана в
//! мир, `KeyCode` Bevy в клавишу игры и раздача по ресурсам.
//!
//! Два гейта, которые легко перепутать и которые оригинал держит РАЗДЕЛЬНО:
//! барьер доставки шортката (модальный экран, `onshortcut.inc:157-191`) —
//! клавиатурный, а `GetGUIElementUnderMouse` — мышиный. Третий, специально для
//! веток `unit`/`squad`, — ВИДИМАЯ КНОПКА ПАНЕЛИ
//! ([`client::logic::hotkeys::buttons`]).

use crate::camera::{cursor_ground, CamRig};
use crate::game::{Game, NetRes};
use crate::GameEnt;
use bevy::prelude::*;
use client::logic::hotkeys::{self, Action};
use client::logic::select::{self, Groups};
use client::logic::{orders, UnitView};
use sim::{Command, UnitId};

/// Цвет рамки выделения — `LineColor : Red = 1, Green = 1, Blue = 0,
/// Alpha = 1` (`data/brushes/selection.cfg:1`), то есть чистый жёлтый
/// `#FFFF00` без прозрачности.
const RECT_LINE: Color = Color::srgb(1.0, 1.0, 0.0);
/// `LineWidth = 1` (`selection.cfg:1`) — линия толщиной в пиксель; заливки в
/// конфиге нет вовсе (у брата `stretch.cfg` материал заливки есть, у рамки
/// выделения — ни одного поля), `LinePattern = 65535` — сплошная,
/// `AntiAliased = False` — без сглаживания.
const RECT_LINE_PX: f32 = 1.0;

/// Клавиши раскладки `hotkeys.cfg`, которые разбирает клиент. Что делает
/// каждая — решает таблица [`client::logic::hotkeys::HOTKEYS_CFG`], а не этот
/// список: здесь только перевод `KeyCode` Bevy в имя клавиши игры.
///
/// Список — ВСЯ раскладка, включая буквы, у которых сегодня работает одна
/// лишь ветка стройки: пропущенная здесь клавиша молчала бы, сколько бы
/// записей ни стояло в таблице (кирпич N-C40 наступил ровно на это — `B`,
/// `H`, `I`, `O`, `P`, `T` не были переведены вовсе).
pub const LAYOUT_KEYS: [(KeyCode, hotkeys::Key); 24] = [
    (KeyCode::KeyA, hotkeys::Key::A),
    (KeyCode::KeyB, hotkeys::Key::B),
    (KeyCode::KeyC, hotkeys::Key::C),
    (KeyCode::KeyD, hotkeys::Key::D),
    (KeyCode::KeyE, hotkeys::Key::E),
    (KeyCode::KeyF, hotkeys::Key::F),
    (KeyCode::KeyG, hotkeys::Key::G),
    (KeyCode::KeyH, hotkeys::Key::H),
    (KeyCode::KeyI, hotkeys::Key::I),
    (KeyCode::KeyJ, hotkeys::Key::J),
    (KeyCode::KeyK, hotkeys::Key::K),
    (KeyCode::KeyL, hotkeys::Key::L),
    (KeyCode::KeyM, hotkeys::Key::M),
    (KeyCode::KeyN, hotkeys::Key::N),
    (KeyCode::KeyO, hotkeys::Key::O),
    (KeyCode::KeyP, hotkeys::Key::P),
    (KeyCode::KeyQ, hotkeys::Key::Q),
    (KeyCode::KeyR, hotkeys::Key::R),
    (KeyCode::KeyS, hotkeys::Key::S),
    (KeyCode::KeyT, hotkeys::Key::T),
    (KeyCode::KeyU, hotkeys::Key::U),
    (KeyCode::KeyX, hotkeys::Key::X),
    (KeyCode::KeyZ, hotkeys::Key::Z),
    (KeyCode::Backquote, hotkeys::Key::Backquote),
];

/// Режимы-защёлки, которые меняют смысл СЛЕДУЮЩЕГО клика (спека
/// `input-cursors.md` §6.5, §3.3): `gbool_gui_goinattackmode` (клавиша `A`),
/// `gbool_gui_guardmode` (`G`) и `gbool_gui_attackpointmode` (`R`). У
/// оригинала их четыре — не приехал только `patrolmode` (патруля нет в ядре),
/// поэтому гашение сделано общим ([`OrderModes::cancel`]).
///
/// Гасят режимы, по оригиналу, пять событий: ЛКМ-нажатие для атаки
/// (`onmousedown.inc:111-115`), отпускание ЛКМ после рамки (`:384-388`),
/// нажатие ПКМ (`:446-453`, со звуком отмены), исполнение приказа ПКМ без
/// Shift/Ctrl (`:863-867`) и `Escape`/`F10` (`onshortcut.inc:870-872, 905-907`
/// — там звука отмены НЕТ, единственный `_sound_PlaySound(gc_snd_ind_cancel)`
/// стоит в ветке ПКМ, `onmousedown.inc:452`).
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrderModes {
    /// `gbool_gui_goinattackmode` — следующий ПКМ по земле идёт attack-move.
    pub attack: bool,
    /// `gbool_gui_guardmode` — следующий ЛКМ назначает охрану цели.
    pub guard: bool,
    /// `gbool_gui_attackpointmode` — следующий ЛКМ задаёт точку обстрела
    /// (кирпич N-C22; ядро — `Command::AttackPoint`, N-K18).
    pub attack_point: bool,
}

impl OrderModes {
    /// Погасить все режимы разом; `true` — что-то действительно погасло (по
    /// этому признаку оригинал играет звук отмены на ПКМ, `:446-453`).
    pub fn cancel(&mut self) -> bool {
        let any = self.any();
        *self = OrderModes::default();
        any
    }

    /// Взведён хоть один режим: пока это так, ЛКМ не выделяет
    /// (`onmousedown.inc:144-145`), а порог рамки вырастает до 0.25 тайла
    /// (`onmousemove.inc:33-34`).
    ///
    /// **Не дословно**: порог 0.25 у оригинала дают РОВНО два режима —
    /// `attackpointmode` и `guardmode` (`onmousemove.inc:33-34`), а здесь в
    /// сумму входит ещё и `goinattackmode`. Наблюдаемого расхождения нет:
    /// режим атаки гаснет на ЛКМ-НАЖАТИИ (`onmousedown.inc:111-115`,
    /// [`select_system`]), то есть к ветке протяжки флаг всегда уже снят.
    /// Разъехаться это может только вместе с той веткой.
    pub fn any(&self) -> bool {
        self.attack || self.guard || self.attack_point
    }

    /// Режимы, в которых ЛКМ-нажатие НЕ выделяет: охрана, патруль и точка
    /// атаки (`onmousedown.inc:144-145`). Режим атаки по земле в этот список
    /// не входит — он сам гаснет на нажатии, и клик выделяет как обычно
    /// (`:111-115`).
    pub fn blocks_click(&self) -> bool {
        self.guard || self.attack_point
    }

    /// Режимы, которые гасит НАЖАТИЕ ПКМ со звуком отмены: ровно те три, что
    /// перечислены в условии `'RButton'` — охрана, патруль, обстрел точки
    /// (`onmousedown.inc:446`). `goinattackmode` в это условие не входит: он
    /// живёт до конца ПКМ-жеста и гаснет уже после приказа (`:863-867`).
    pub fn rmb_cancels(&self) -> bool {
        self.guard || self.attack_point
    }
}

/// Эти клавиши есть у движка, но экран назначения содержит только LAYOUT_KEYS.
const BUILTIN_KEYS: [(KeyCode, hotkeys::Key); 22] = [
    (KeyCode::Minus, hotkeys::Key::Minus),
    (KeyCode::Equal, hotkeys::Key::Equal),
    (KeyCode::NumpadSubtract, hotkeys::Key::Sub),
    (KeyCode::NumpadAdd, hotkeys::Key::Add),
    (KeyCode::Pause, hotkeys::Key::Pause),
    (KeyCode::Escape, hotkeys::Key::Escape),
    (KeyCode::F10, hotkeys::Key::F10),
    (KeyCode::Space, hotkeys::Key::Space),
    (KeyCode::Delete, hotkeys::Key::Delete),
    (KeyCode::Home, hotkeys::Key::Home),
    (KeyCode::PageUp, hotkeys::Key::PageUp),
    (KeyCode::PageDown, hotkeys::Key::PageDown),
    (KeyCode::Digit0, hotkeys::Key::Digit0),
    (KeyCode::Digit1, hotkeys::Key::Digit1),
    (KeyCode::Digit2, hotkeys::Key::Digit2),
    (KeyCode::Digit3, hotkeys::Key::Digit3),
    (KeyCode::Digit4, hotkeys::Key::Digit4),
    (KeyCode::Digit5, hotkeys::Key::Digit5),
    (KeyCode::Digit6, hotkeys::Key::Digit6),
    (KeyCode::Digit7, hotkeys::Key::Digit7),
    (KeyCode::Digit8, hotkeys::Key::Digit8),
    (KeyCode::Digit9, hotkeys::Key::Digit9),
];

/// Текущее выделение, группы и незавершённая рамка.
///
/// Юниты и здания — взаимоисключающие: панель оригинала показывает либо
/// войска, либо постройки (`ShowUnitControl` ветвится по `bunitexists` /
/// `bbuildingexists` и логирует ошибку, если оба, showunitcontrol.inc:582-583).
/// А вот ЗДАНИЙ в выделении бывает сколько угодно: `onselection.inc:162-169`
/// добавляет в `gSelectedObjects` каждое подходящее без ограничения, и на
/// этом держатся «открыть десять ворот одним кликом»
/// (`eventunitcontrol.inc:428-438`), найм сразу в нескольких казармах
/// (`_unit_ProduceUnit(plHnd, gSelectedObjects, ...)`, `:532`) и флажок точки
/// сбора у КАЖДОГО выделенного (`showrallypoints.inc:18-31`).
#[derive(Resource, Default)]
pub struct SelRes {
    pub current: Vec<UnitId>,
    /// Сохранённые чужие отметки picked. Влияют на выбор категории,
    /// но не дают золотого кольца или права отдавать приказы (N-C87).
    highlight_only: Vec<UnitId>,
    highlight_only_buildings: Vec<sim::BuildingId>,
    /// Выделенные СВОИ здания в порядке набора (панель производства и точка
    /// сбора). Порядок важен: по нему выбирается представитель левого блока
    /// панели и по нему ядро раскладывает найм.
    pub buildings: Vec<sim::BuildingId>,
    pub groups: Groups,
    pub drag: Option<Drag>,
    /// Кнопки, чей жест приказа начался в мире и не был прерван UI.
    order_press: [bool; 2],
    /// Поколение жестов мыши. Меняется при потере фокуса главного окна,
    /// даже если система-потребитель ввода пропустила этот кадр.
    pub(crate) pointer_focus_epoch: u64,
    /// Заявка `_control_SelectOnlySquad` после пополнения отряда
    /// (`onshortcut.inc:473-474`) — живёт до прихода новобранцев из ядра,
    /// разбор — [`orders::FillSelect`].
    pub fill_select: Option<orders::FillSelect>,
    /// Та же заявка после СБОРКИ отряда (`writesquadnew.inc:62-63`): ждёт,
    /// пока офицер не получит номер отряда — [`orders::AssembleSelect`].
    pub assemble_select: Option<orders::AssembleSelect>,
    /// Заявка на звук выделения — `gbool_gui_requestsoundonunitcontrol`.
    ///
    /// Взводится ТОЛЬКО на отпускании ЛКМ, в двух местах ветки `'LButtonUp'`
    /// (`gui/menu.inc/onmousedown.inc:389` — шла рамка, `:440-441` — чистый
    /// клик без Shift/Ctrl), и гаснет в конце кадра
    /// (`gui/menu.inc/doprogress.inc:215`), а также сразу после того, как
    /// панель войск её отыграла (`showunitcontrol.inc:2025`). У нас гашение —
    /// в начале [`select_system`] каждый кадр, а читает заявку
    /// [`crate::sound::selection`], поставленная `after` этой системы.
    ///
    /// Смена состава выделения заявку НЕ взводит: у оригинала звук идёт от
    /// действия мышью, а не от набора, поэтому живой пересчёт рамки во время
    /// протяжки (`onselection.inc`) молчит, и потеря выделенного здания —
    /// тоже.
    pub sound_request: bool,
    /// Предыдущая цель и время мирового нажатия ЛКМ.
    last_click: Option<(select::ClickTarget, f32)>,
    /// Последняя вызванная группа и время (двойное нажатие → камера на центр).
    last_group: Option<(usize, f32)>,
    /// Последняя выборка с веткой `bDouble` и время: `Ctrl+P` и `Ctrl+M`
    /// вторым нажатием подряд ведут камеру в центр уже выбранного
    /// (`onshortcut.inc:533-536, 545-548`). Тег — [`TAG_IDLE_PEASANTS`] или
    /// [`TAG_IDLE_MINES`]: пары «крестьяне» и «шахты» считаются раздельно.
    last_select: Option<(u8, f32)>,
}

/// Отпускание за пределами окна может не прийти. Сбрасываем кнопки без
/// искусственного just_released, иначе незаконченная протяжка отправит приказ.
#[allow(clippy::too_many_arguments)] // очистка всех источников мышиного ввода перед UI
pub fn cancel_pointer_on_blur(
    mut changes: MessageReader<bevy::window::WindowFocused>,
    mut windows: Query<(Entity, &mut Window), With<bevy::window::PrimaryWindow>>,
    mut pointer: Option<ResMut<crate::pointer::PointerAvailability>>,
    mut wheel: Option<ResMut<bevy::ecs::message::Messages<bevy::input::mouse::MouseWheel>>>,
    mut blocked_last_frame: Local<bool>,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    selection: Option<ResMut<SelRes>>,
    brush: Option<ResMut<crate::order_feedback::OrderBrush>>,
    mut interactions: Query<(&mut Interaction, Option<&bevy::ui::ComputedUiTargetCamera>)>,
    targets: Query<&bevy::camera::RenderTarget>,
) {
    let Ok((primary, mut window)) = windows.single_mut() else {
        changes.clear();
        return;
    };
    // При быстром переключении оба события могут попасть в один кадр.
    let lost = changes.read().any(|e| e.window == primary && !e.focused);
    changes.clear();
    if !lost && window.focused && pointer.as_ref().is_none_or(|p| p.allowed()) {
        *blocked_last_frame = false;
        return;
    }
    let entered = !*blocked_last_frame;
    *blocked_last_frame = true;
    if let Some(pointer) = pointer.as_mut() {
        if lost || !window.focused {
            pointer.invalidate();
        }
        // None не перемещает системный указатель (bevy_winit system.rs:433–439).
        window.set_cursor_position(None);
    }
    // Все потребители колеса читают сообщения после этого этапа.
    if let Some(wheel) = wheel.as_mut() {
        wheel.clear();
    }
    // Без just_released система UI может оставить кнопку нажатой, если
    // при Alt+Tab курсор остался внутри неё. Не затрагиваем другие окна.
    if entered
        || lost
        || buttons.pressed(MouseButton::Left)
        || buttons.just_released(MouseButton::Left)
    {
        for (mut interaction, camera) in &mut interactions {
            if *interaction != Interaction::Pressed {
                continue;
            }
            if let Some(target) = camera
                .and_then(|c| c.get())
                .and_then(|c| targets.get(c).ok())
            {
                if !matches!(
                    target.normalize(Some(primary)),
                    Some(bevy::camera::NormalizedRenderTarget::Window(w)) if w.entity() == primary
                ) {
                    continue;
                }
            }
            *interaction = Interaction::None;
        }
    }
    buttons.reset_all();
    if let Some(mut sel) = selection {
        sel.pointer_focus_epoch = sel.pointer_focus_epoch.wrapping_add(1);
        sel.drag = None;
        sel.last_click = None;
        sel.order_press = [false; 2];
    }
    if let Some(mut brush) = brush.filter(|brush| brush.is_active()) {
        brush.cancel();
    }
}

/// Тег ветки двойного нажатия: `select|idlepeasants`.
const TAG_IDLE_PEASANTS: u8 = 0;
/// Тег ветки двойного нажатия: `select|idlemines`.
const TAG_IDLE_MINES: u8 = 1;

/// Центр масс выделенных ЗДАНИЙ — `_control_MoveCameraToUnitsListCenter` для
/// `gSelectedObjects`, набранного шахтами (`onshortcut.inc:547`). Здание в
/// этом списке представлено своей серединой футпринта, как и при пике кликом.
fn buildings_center(
    sel: &[sim::BuildingId],
    buildings: &[client::logic::BuildingView],
) -> Option<(f32, f32)> {
    let mut n = 0.0;
    let (mut sx, mut sy) = (0.0, 0.0);
    for id in sel {
        let Some(b) = buildings.get(id.index as usize) else {
            continue;
        };
        if !b.alive || b.id != *id {
            continue;
        }
        sx += (b.min_x + b.max_x) * 0.5;
        sy += (b.min_y + b.max_y) * 0.5;
        n += 1.0;
    }
    (n > 0.0).then(|| (sx / n, sy / n))
}

impl SelRes {
    /// Клик передан режиму строительства; мировой жест не начинается.
    pub(crate) fn consume_left_click(&mut self) {
        self.drag = None;
        self.last_click = None;
        self.order_press[0] = false;
    }

    /// Keep the order recipients valid even when ownership changes in a snapshot.
    fn prune(&mut self, game: &Game) {
        let Some(side) = game.play_side() else {
            self.current.clear();
            self.buildings.clear();
            self.clear_extra_highlights();
            self.drag = None;
            self.fill_select = None;
            self.assemble_select = None;
            return;
        };
        select::cleanup(&mut self.current, &game.units);
        select::drop_hidden(&mut self.current, &game.units);
        select::cleanup_buildings(&mut self.buildings, &game.buildings);
        select::cleanup(&mut self.highlight_only, &game.units);
        select::drop_hidden(&mut self.highlight_only, &game.units);
        select::cleanup_buildings(&mut self.highlight_only_buildings, &game.buildings);
        self.highlight_only
            .retain(|id| game.units[id.index as usize].owner != side);
        self.highlight_only_buildings
            .retain(|id| game.buildings[id.index as usize].owner != side);
        self.current.retain(|id| {
            if game.units[id.index as usize].owner == side {
                true
            } else {
                self.highlight_only.push(*id);
                false
            }
        });
        self.buildings.retain(|id| {
            if game.buildings[id.index as usize].owner == side {
                true
            } else {
                self.highlight_only_buildings.push(*id);
                false
            }
        });
        if let Some(drag) = &mut self.drag {
            drag.rubber.prune_base(&game.units, side);
        }
    }

    pub fn highlighted_units(&self) -> impl Iterator<Item = UnitId> + '_ {
        self.current.iter().chain(&self.highlight_only).copied()
    }

    pub(crate) fn clear_extra_highlights(&mut self) {
        self.highlight_only.clear();
        self.highlight_only_buildings.clear();
    }

    // Ctrl+A, Ctrl+Alt+A и Ctrl+B очищают список команд целиком, но меняют
    // picked только у своих объектов (control.script:36–60). Например,
    // захваченный объект остаётся отмеченным до обычного перевыбора.
    fn keep_foreign_highlights(&mut self, game: &Game, side: u8) {
        let foreign = |id: &UnitId| {
            game.units
                .get(id.index as usize)
                .is_some_and(|u| u.id == *id && u.alive && !u.hidden && u.owner != side)
        };
        self.highlight_only.retain(foreign);
        self.highlight_only
            .extend(self.current.drain(..).filter(foreign));
        let foreign_building = |id: &sim::BuildingId| {
            game.buildings
                .get(id.index as usize)
                .is_some_and(|b| b.id == *id && b.alive && b.owner != side)
        };
        self.highlight_only_buildings.retain(foreign_building);
        self.highlight_only_buildings
            .extend(self.buildings.drain(..).filter(foreign_building));
    }

    fn select_all(&mut self, game: &Game, side: u8, military: bool) {
        self.keep_foreign_highlights(game, side);
        let picked: Vec<UnitId> = game
            .units
            .iter()
            .filter(|u| u.alive && u.owner == side && !u.hidden)
            // Исключение крестьян предшествует развороту отрядов
            // (control.script:48–56,72, onselection.inc:64–98).
            .filter(|u| !military || !is_peasant(game, u.class))
            .map(|u| u.id)
            .chain(self.highlight_only.iter().copied())
            .collect();
        // Категория определяется по всем отметкам до проверки владельца
        // (control.script:363–404, onselection.inc:12–16,43).
        let info = select::info_of(&game.units, &picked, self.highlight_only_buildings.len());
        let kept = select::drop_filtered(&game.units, side, &picked, info);
        self.current = select::expand_squads(&game.units, &kept);
    }

    fn select_buildings(&mut self, game: &Game, side: u8) {
        self.keep_foreign_highlights(game, side);
        let picked = select::all_buildings(&game.buildings, side);
        let info = select::info_of(
            &game.units,
            &self.highlight_only,
            picked.len() + self.highlight_only_buildings.len(),
        );
        if select::sel_mode(info) == select::SelMode::Buildings {
            self.buildings = picked;
        }
    }

    fn select_peasants(&mut self, game: &Game, side: u8, idle: bool) {
        self.clear_extra_highlights();
        self.current = select::peasants(&game.units, side, idle, |c| is_peasant(game, c));
        self.buildings.clear();
    }

    /// Выделено ли это здание (подсветка в мире и на миникарте).
    pub fn has_building(&self, id: sim::BuildingId) -> bool {
        self.buildings.contains(&id) || self.highlight_only_buildings.contains(&id)
    }
}

pub struct Drag {
    /// Экранная точка НАЖАТИЯ — якорь прямоугольника. `GameManagerBeginSelection`
    /// координат не принимает, движок помнит начальную точку сам (§15 п. 15);
    /// принято допущение «якорь — точка нажатия».
    pub from: Vec2,
    /// Порог старта рамки, режим набора (`spmRunTime`/`spmAdd`) и снимок
    /// выделения на старте — всё в чистой [`select::Rubber`].
    pub rubber: select::Rubber,
    /// Нажатие было ВТОРЫМ в двойном клике (`bDouble`, `onmousedown.inc:76`).
    /// Нужен отпусканию: вся ветка `LButtonUp`, где взводится заявка на звук
    /// выделения, стоит под `if (not bDouble)` (`:375-442`), поэтому второй
    /// клик пары звука не даёт — его дал первый.
    pub double: bool,
}

/// Выделение и взведённые режимы курсора одним параметром — то, из чего
/// панель считает свой кадр.
///
/// Пачка не для красоты: у `unitpanel::update` ровно предел Bevy в 16
/// параметров, а рамка «нажато» кнопок `unit|attack` и `unit|guard` читает
/// защёлки `gbool_gui_goinattackmode` / `gbool_gui_guardmode`
/// (`showunitcontrol.inc:1493`, `:1497`), то есть [`OrderModes`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct SelectionState<'w> {
    pub sel: Res<'w, SelRes>,
    pub modes: Res<'w, OrderModes>,
    /// Счётчики простоя `gPlayer[plInd].counter.idle*`: их читает не только
    /// лента ресурсов, но и панель РАТУШИ
    /// (`showunitcontrol.inc:1759`, `:1777`).
    pub idle: Res<'w, crate::resbar::IdleRes>,
}

/// Рамка выделения — жёлтый контур в 1 px, без заливки (UI-нода в логических
/// пикселях; о пространстве рамки см. [`overlay_system`]).
#[derive(Component)]
pub struct RectOverlay;

pub fn setup_overlay(mut commands: Commands) {
    commands.spawn((
        RectOverlay,
        GameEnt,
        Node {
            position_type: PositionType::Absolute,
            border: UiRect::all(Val::Px(RECT_LINE_PX)),
            ..default()
        },
        BorderColor::all(RECT_LINE),
        Visibility::Hidden,
    ));
}

/// onshortcut.inc:668–806. Только голая цифра меняет выделение.
fn control_group(
    sel: &mut SelRes,
    game: &Game,
    side: u8,
    n: usize,
    op: hotkeys::GroupOp,
    now: f32,
    rig: &mut CamRig,
) {
    use hotkeys::GroupOp;
    if op != GroupOp::Recall {
        // В снимке отряды уже раскрыты в current, члены идут по индексу.
        // От последнего отряда к первому, затем отдельные объекты с конца.
        let mut cur = selected_valid(&sel.current, &game.units);
        cur.reverse();
        cur.sort_by_key(|id| std::cmp::Reverse(game.units[id.index as usize].squad));
        if op == GroupOp::Replace {
            sel.groups.store(n, &[]);
        }
        sel.groups.append(n, &cur, &sel.buildings);
        return;
    }
    let g = sel.groups.recall(n, &game.units);
    sel.clear_extra_highlights();
    sel.current = select::filter_selection(&game.units, side, &g);
    sel.buildings = sel.groups.recall_buildings(n, &game.buildings, side);
    // onshortcut.inc:698–701, control.script:669–685. Камера следует за
    // сохранённым списком до вытеснения зданий и раскрытия новых бойцов.
    if sel
        .last_group
        .is_some_and(|(pn, pt)| pn == n && select::is_double(Some(pt), now))
    {
        // recall уже исключил мёртвых, устаревшие поколения и скрытых.
        let units = g.iter().rev().filter_map(|id| {
            let u = &game.units[id.index as usize];
            (u.owner == side && !u.birth).then_some(Vec2::new(u.x, u.y))
        });
        // recall_buildings вернул обратный порядок и проверил владельца.
        let buildings = sel.buildings.iter().map(|id| {
            let b = &game.buildings[id.index as usize];
            Vec2::new(b.x, b.y)
        });
        let mut sum = Vec2::ZERO;
        let mut count = 0;
        for pos in units.chain(buildings) {
            sum += pos;
            count += 1;
        }
        if count > 0 {
            rig.cancel_glide();
            rig.focus = sum / count as f32;
        }
    }
    if !sel.current.is_empty() {
        sel.buildings.clear();
    }
    sel.last_group = Some((n, now));
}

fn center_selection(sel: &SelRes, game: &Game, rig: &mut CamRig) {
    if let Some((x, y)) = select::center_of_mass(&sel.current, &game.units) {
        rig.focus = Vec2::new(x, y);
    } else {
        let ids = buildings_valid(&sel.buildings, &game.buildings);
        if !ids.is_empty() {
            rig.focus = ids
                .iter()
                .map(|id| {
                    let b = &game.buildings[id.index as usize];
                    Vec2::new(b.min_x + b.max_x, b.min_y + b.max_y) * 0.5
                })
                .sum::<Vec2>()
                / ids.len() as f32;
        }
    }
}

/// Уходит ли МЫШЬ системы выделения интерфейсу, а не миру.
///
/// Все четыре причины собраны в одну функцию не для красоты: три из них
/// раньше стояли ранними `return`ами в начале [`select_system`] и съедали
/// заодно КЛАВИАТУРУ — стоило взять здание в призрак или ткнуть в палитру
/// редактора, как переставали работать хоткеи групп 0-9, Space и Z.
///
/// У оригинала так не бывает: барьер доставки шортката
/// (`onshortcut.inc:157-191`) ловит только ВИДИМЫЙ GUI-элемент с `PressState`,
/// то есть модальный экран. Призрак постройки и режим стены — это состояние
/// курсора мира (`gint_gui_pickedbldhnd + _player_CreateConstructionDummyBySID (eventunitcontrol.inc:490); стена — gWallCluster.SetWallBuildMode (:496)`), никакого элемента с `PressState` они
/// не поднимают, поэтому вызов группы при взятом призраке в оригинале
/// работает. Клавиатура гейтится модальностью (`hover.modal`), мышь — этой
/// функцией.
///
/// - `hover_over` — курсор над панелью HUD или под маской меню
///   (`GetGUIElementUnderMouse<>0`, onmousemove.inc:71);
/// - `rubber_active` — рамка УЖЕ натянута: `OnMouseMove` при активном наборе
///   работает над любым элементом и сам рассылает enter/leave
///   (onmousemove.inc:5-30), поэтому тянуть её за край экрана и над панелью
///   можно (не стартует она над HUD по другой причине — гейт доставки
///   шортката, спека input-cursors.md §13.9);
/// - `placing` — призрак постройки или режим стены: ЛКМ по земле закладывает
///   фундамент/вершину ломаной (`unitpanel::place`, `unitpanel::wall_input`),
///   выделение при этом не трогается;
/// - `editor_blocks` — [`crate::editor::EditorRes::blocks_selection`]: выбран
///   юнит палитры (ЛКМ ставит юнитов) ИЛИ курсор над панелями редактора. Обе
///   половины — про МЫШЬ, поэтому вся проверка и уехала сюда: сам режим
///   редактора выделение и группы не отменяет (войска в песочнице выделяются
///   и водятся ровно как в матче).
fn mouse_goes_to_ui(
    hover_over: bool,
    rubber_active: bool,
    placing: bool,
    editor_blocks: bool,
) -> bool {
    placing || editor_blocks || (hover_over && !rubber_active)
}

/// Уходит ли МЫШЬ системы приказов интерфейсу, а не миру.
///
/// Близнец [`mouse_goes_to_ui`] для [`orders_system`] и заведён по той же
/// причине: три этих проверки стояли ранними `return`ами в голове системы и
/// съедали заодно КЛАВИАТУРУ — при взятом призраке постройки, в режиме стены
/// и при выбранном юните палитры редактора переставали работать S (стоп),
/// G (стойка), Q/E (поворот строя) и модификатор A.
///
/// У оригинала эти четыре — ПОЛЬЗОВАТЕЛЬСКИЕ хоткеи из `hotkeys.cfg`
/// (`unit|standground` = S, `unit|guard` = G, `unit|stop` = Ctrl+S,
/// `unit|attack` = A; hotkeys.cfg:84-139), а пользовательские регистрируются с
/// `tag = -1` (`registershortcuts.inc:214-219`). Барьер видимого элемента с
/// `PressState` (`onshortcut.inc:157-191`) стоит под условием `tag <> -1` и до
/// них не добирается вовсе — ровно как до Z (см. [`select_system`]). Их
/// единственный гейт — `bProcess` (`onshortcut.inc:195`: не наблюдатель и
/// матч запущен), у нас это `Game::play_side`. Ни призрака
/// (`gint_gui_pickedbldhnd`), ни курсора над панелью ветка `'unit'`
/// (`onshortcut.inc:306-404`) не проверяет: соседняя ветка `'build'` призрак
/// даже гасит сама (`_misc_GUICancelBuilding`, :272-273), то есть шорткаты
/// при поднятом призраке заведомо доставляются.
///
/// - `hover_over` — курсор над панелью HUD или под маской модального меню
///   (`GetGUIElementUnderMouse<>0`, onmousemove.inc:71);
/// - `editor_blocks` — ПКМ, уже съеденный сбросом выбора палитры, курсор над
///   панелями редактора или выбранный юнит палитры (ЛКМ ставит юнитов);
/// - `placing` — призрак постройки или режим стены: ПКМ там отменяет режим и
///   откатывает вершину, а не раздаёт приказы.
///
/// Рамке выделения тут послабления нет (в отличие от близнеца): протяжка ПКМ
/// живёт в `brush`, а её гасит вызывающий.
fn orders_mouse_to_ui(hover_over: bool, editor_blocks: bool, placing: bool) -> bool {
    hover_over || editor_blocks || placing
}

/// Всё, что сличение шорткатов подняло НА ЭТОМ КАДРЕ, в порядке движка —
/// один список на всех потребителей.
///
/// Почему ресурс, а не `Local` у каждой системы: у оригинала машинка ОДНА
/// (`FUN_007704c8` крутит единственный список менеджера, `param_1 + 0x280`),
/// и состояние сличения у неё общее для всех экранов. Копия состояния в
/// каждой системе разъезжалась бы ровно там, где система кадр не работала, —
/// на переходе «меню ↔ партия» зажатая клавиша дала бы ложный восходящий
/// фронт.
#[derive(Resource, Default)]
pub struct FiredShortcuts {
    fired: Vec<Action>,
    pub page_up: bool,
    pub page_down: bool,
    chat_typing: bool,
    chat_keys: Vec<KeyCode>,
}

impl FiredShortcuts {
    /// Ввод чата принадлежит редактору до физического отпускания клавиш.
    pub(crate) fn chat_consumes(&self, key: KeyCode) -> bool {
        self.chat_typing || self.chat_keys.contains(&key)
    }

    pub(crate) fn chat_typing(&self) -> bool {
        self.chat_typing
    }

    /// Действия этого кадра в том же порядке, в каком их отдала машинка:
    /// сперва ветка отпускания, потом ветка нажатия, внутри каждой — с
    /// хвоста файла.
    pub fn iter(&self) -> impl Iterator<Item = Action> + '_ {
        self.fired.iter().copied()
    }

    /// `EmulateGUIShortcut(name)` (`cossacks.c:335839` → `:440617`): найти
    /// шорткат по ИМЕНИ и поднять его так же, как это делает сличение клавиш
    /// (`FUN_0076d678`, `cossacks.c:439231` — тот же вызов обработчика,
    /// `Status = 'shortcut'`). Ни клавиша записи, ни её тип нажатия
    /// (`spiDown`/`spiUp`) роли не играют: поиск идёт по имени, поэтому
    /// эмуляция поднимает и запись без клавиши — `squad|disband`.
    ///
    /// Единственный вызывающий у нас — кнопка ряда управления панели: её
    /// обработчик состоит ровно из этой строки
    /// (`eventunitcontrol.inc:377-381`). Заявка живёт до конца кадра: список
    /// целиком переписывает [`shortcuts`] в следующем `PreUpdate`, а
    /// `unitpanel::click` стои́т ПЕРЕД [`orders_system`] в одной цепочке —
    /// значит действие разбирается в том же кадре, в каком нажата кнопка.
    pub fn emulate(&mut self, action: Action) {
        self.fired.push(action);
    }
}

/// Клавиатура системы приказов одним параметром: уровень клавиш (Shift/Ctrl
/// самого приказа) и готовый список сработавших шорткатов кадра. Пачка — не
/// украшение: у системы приказов ровно предел Bevy в 16 параметров, и
/// семнадцатый её не собирает.
#[derive(bevy::ecs::system::SystemParam)]
pub struct KeyInput<'w> {
    keys: Res<'w, ButtonInput<KeyCode>>,
    fired: Res<'w, FiredShortcuts>,
}

/// Такт сличения раскладки — ровно `FUN_007704c8` (`cossacks.c:440696-440747`),
/// разбор — в [`hotkeys::Shortcuts::tick`].
///
/// Стоит в `PreUpdate` и БЕЗ условия состояния: у движка эта машинка крутится
/// всегда, а «на каком мы экране» и «открыто ли модальное окно» — условия
/// внутри обработчика `OnShortcut` (`onshortcut.inc:157-191`), то есть гейт
/// ДЕЙСТВИЯ, а не сличения. Поэтому все потребители ([`select_system`],
/// [`orders_system`], [`crate::unitpanel::build_hotkey`], [`crate::menu`],
/// [`crate::fow::update`], [`crate::editor::palette_hotkey`]) только читают
/// готовый список и фильтруют его своими гейтами.
///
/// Гейт САМОЙ машинки для обычных полей ввода — фокус на поле
/// (`FUN_00867f24()->[0x170] & 2`, `cossacks.c:440725-440726`): пока курсор
/// ввода стоит в [`crate::ui::TextField`], ветка нажатия молчит, ветка
/// отпускания живёт — разбор в [`hotkeys::Shortcuts::tick`].
/// Чат потребляет обе ветки, а его удержанные клавиши — до физического
/// отпускания, даже если поле уже потеряло фокус.
pub fn shortcuts(
    keys: Res<ButtonInput<KeyCode>>,
    mut focus_lost: Option<MessageReader<bevy::input::keyboard::KeyboardFocusLost>>,
    fields: Query<(&crate::ui::TextField, Option<Ref<Interaction>>)>,
    settings: Res<crate::settings::SettingsStore>,
    mut state: Local<hotkeys::Shortcuts>,
    mut fired: ResMut<FiredShortcuts>,
) {
    // Bevy отпускает все клавиши при уходе из окна. Это отмена ввода:
    // обычный переход вниз → вверх здесь вызвал бы, например, выход по X.
    if let Some(loss) = focus_lost.as_mut().filter(|events| !events.is_empty()) {
        loss.clear();
        *state = default();
        *fired = default();
        return;
    }
    // Клик по полю получен в UiSystems::Focus, а field_click применит
    // его в Update. Уже в этом кадре клавиатура принадлежит чату.
    fired.chat_typing = fields.iter().any(|(f, interaction)| {
        f.id == crate::ui::FieldId::Chat
            && (f.focused
                || interaction.is_some_and(|i| i.is_changed() && *i == Interaction::Pressed))
    });
    // Release→Press за один кадр тоже завершает удержание из чата.
    fired
        .chat_keys
        .retain(|key| keys.pressed(*key) && !keys.just_released(*key));
    if fired.chat_typing {
        *state = default();
        fired.chat_keys = keys.get_pressed().copied().collect();
        fired.fired.clear();
        fired.page_up = false;
        fired.page_down = false;
        return;
    }
    let pressed = |key| keys.pressed(key) && !fired.chat_consumes(key);
    let ctrl = pressed(KeyCode::ControlLeft) || pressed(KeyCode::ControlRight);
    let shift = pressed(KeyCode::ShiftLeft) || pressed(KeyCode::ShiftRight);
    let alt = pressed(KeyCode::AltLeft) || pressed(KeyCode::AltRight);
    let mods = hotkeys::Mods::new(ctrl, shift, alt);
    // УРОВЕНЬ клавиши, а не фронт: движок читает таблицу «клавиша зажата»
    // (`FUN_005a22a4`, `cossacks.c:261195`), фронты считает сама машинка по
    // своему байту состояния.
    let down = |k: hotkeys::Key| {
        LAYOUT_KEYS
            .iter()
            .chain(&BUILTIN_KEYS)
            .any(|(code, key)| *key == k && pressed(*code))
    };
    let typing = fields.iter().any(|(f, _)| f.focused);
    // Переназначения вкладки «Горячие клавиши» (N-C20d) — та же таблица,
    // что и записи `hotkeys.cfg`, только поверх умолчания поставки.
    fired.fired = state.tick_with_overrides(&down, mods, typing, &settings.hotkeys);
    fired.page_up = !typing && state.builtin_held(Action::PageUp);
    fired.page_down = !typing && state.builtin_held(Action::PageDown);
}

/// Крестьянин ли класс (`usage = peasant`): по нему
/// `select|militaryunits` отсекает рабочих (`bExcludePeasants`,
/// control.script:26-74).
pub(crate) fn is_peasant(game: &Game, class: u16) -> bool {
    let index = class as usize;
    game.peasants.get(index).copied().unwrap_or_else(|| {
        // Для снимка без таблицы usage остаётся прежняя проверка по имени.
        game.class_sids
            .get(index)
            .is_some_and(|sid| sid.starts_with("pea"))
    })
}

/// Валидные (живые, то же поколение) юниты выделения.
fn selected_valid(sel: &[UnitId], units: &[UnitView]) -> Vec<UnitId> {
    let mut v = sel.to_vec();
    select::cleanup(&mut v, units);
    v
}

/// То же для ПОСТРОЕК выделения.
///
/// Нужно всем командам со списком зданий: хост проверяет список ЦЕЛИКОМ
/// (`Command::StopBuildings`, `Command::Demolish` — `crates/net/src/host.rs`),
/// поэтому один снесённый идентификатор отменил бы приказ и живым.
pub(crate) fn buildings_valid(
    sel: &[sim::BuildingId],
    buildings: &[client::logic::BuildingView],
) -> Vec<sim::BuildingId> {
    let mut v = sel.to_vec();
    select::cleanup_buildings(&mut v, buildings);
    v
}

/// Run before UI commands and after the snapshot pump, before rendering.
pub fn prune_selection(game: Res<Game>, mut sel: ResMut<SelRes>) {
    sel.prune(&game);
}

/// После переключения меню и до мирового ввода. На кадре закрытия
/// сохраняем захват, установленный предыдущим расчётом UiHover.
pub fn modal_world_gate(
    pause: Res<crate::pause::PauseRes>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut hover: ResMut<crate::resbar::UiHover>,
    mut sel: ResMut<SelRes>,
    mut brush: ResMut<crate::order_feedback::OrderBrush>,
) {
    hover.modal |= pause.open;
    hover.over |= hover.modal;
    // Жест, пересёкший модальный экран, принадлежит интерфейсу вплоть
    // до отпускания. В том числе отпускание после закрытия меню.
    let captured = hover.captures_mouse(&buttons);
    // Пока общий захват действует, любой новый жест также принадлежит UI.
    for (was, button) in hover
        .modal_held
        .iter_mut()
        .zip([MouseButton::Left, MouseButton::Right])
    {
        *was = captured && buttons.pressed(button);
    }
    hover.modal_mouse = captured;
    if captured {
        hover.over = true;
        sel.drag = None;
        sel.last_click = None;
        sel.order_press = [false; 2];
        brush.cancel();
    }
}

#[allow(clippy::too_many_arguments)] // системе ввода нужны все эти ресурсы
pub fn select_system(
    time: Res<Time>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    // Готовый список сработавших шорткатов кадра — фронты считает [`shortcuts`].
    fired: Res<FiredShortcuts>,
    windows: Query<&Window>,
    cam: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    (game, fow): (Res<Game>, Res<crate::fow::FowRes>),
    hover: Res<crate::resbar::UiHover>,
    mut editor: Option<ResMut<crate::editor::EditorRes>>,
    panel: Res<crate::unitpanel::PanelRes>,
    // «Игровые настройки» профиля: отсюда берётся `bselectallunitsonz`.
    options: Res<crate::settings::GameOptions>,
    // Мир нужен ровно одной ветке — `select|idlemines`: занятость шахты
    // ([`select::idle_mines`]) в плоский снимок не приезжает.
    net: Res<NetRes>,
    mut sel_res: ResMut<SelRes>,
    mut cam_rig: ResMut<CamRig>,
    mut brush: ResMut<crate::order_feedback::OrderBrush>,
    mut modes: ResMut<OrderModes>,
) {
    let _s = crate::perfprobe::span("  input: выделение");
    let sel = &mut *sel_res;
    // Заявка на звук живёт РОВНО кадр: `doprogress.inc:215` гасит её у
    // оригинала в каждом прогрессе, до всякого ввода.
    sel.sound_request = false;
    sel.prune(&game);
    // ВСЕ гейты мыши считаются здесь, а СРАБАТЫВАЮТ ниже — после клавиатуры
    // (см. [`mouse_goes_to_ui`]): призрак постройки, режим стены и палитра
    // редактора у оригинала клавиатуру не глушат.
    let mouse_to_ui = mouse_goes_to_ui(
        hover.over,
        sel.drag.as_ref().is_some_and(|d| d.rubber.active()),
        panel.placing.is_some() || panel.wall.is_some(),
        editor.as_ref().is_some_and(|e| e.blocks_selection()),
    );

    let Some(side) = game.play_side() else {
        sel.drag = None;
        return; // наблюдатель (и клиент без слота) не выделяет
    };
    // Хвост пополнения отряда: `_control_SelectOnlySquad` (onshortcut.inc:474)
    // у оригинала стоит сразу за исполненным `_player_FillSquad` (`:473`) —
    // привязка к ФАКТУ пополнения, а не ко времени. У нас команду исполняет
    // ядро на несколько кадров позже, поэтому заявка ждёт ровно тот же факт:
    // изменившийся состав отряда. Ни таймера, ни окна ожидания у неё нет —
    // разбор в [`orders::FillSelect`].
    if let Some(req) = sel.fill_select.take() {
        let (picked, next) = orders::fill_select_step(req, &sel.current, &game.units);
        if let Some(members) = picked {
            sel.clear_extra_highlights();
            sel.current = select::filter_selection(&game.units, side, &members);
        }
        sel.fill_select = next;
    }
    // Хвост СБОРКИ отряда — то же самое, но повод другой: офицер получил
    // номер отряда (`writesquadnew.inc:62-63`, спека `squad-assembly.md`
    // §10 п. 8). Кирпич N-C48.
    if let Some(req) = sel.assemble_select.take() {
        let (picked, next) = orders::assemble_select_step(req, &sel.current, &game.units);
        if let Some(members) = picked {
            sel.clear_extra_highlights();
            sel.current = select::filter_selection(&game.units, side, &members);
        }
        sel.assemble_select = next;
    }
    let Ok(window) = windows.single() else {
        return;
    };
    let (camera, cam_tf) = match cam.single() {
        Ok(v) => v,
        Err(_) => return,
    };
    let now = time.elapsed_secs();
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);

    // «В кадре»: центр юнита проецируется внутрь вьюпорта. По нему Z/Ctrl+ЛКМ
    // отсекают «всех того же типа НА ЭКРАНЕ» (`GetGameObjectIsVolumeClipped`).
    let (win_w, win_h) = (window.width(), window.height());
    let in_view = |x: f32, y: f32| {
        camera
            .world_to_viewport(cam_tf, Vec3::new(x, game.terrain.height(x, y), y))
            .map(|p| p.x >= 0.0 && p.x <= win_w && p.y >= 0.0 && p.y <= win_h)
            .unwrap_or(false)
    };

    // ВСТРОЕННЫЕ шорткаты (цифры групп и Space — `tag = 0`): гейт только
    // модальный (см. выше), наведение на HUD их не глушит. Барьер
    // `onshortcut.inc:157-191` ловит именно их: он стоит под условием
    // `tag <> -1`.
    if !hover.modal {
        for action in fired.iter() {
            match action {
                Action::Group(n, op) => control_group(sel, &game, side, n, op, now, &mut cam_rig),
                Action::CenterSelection | Action::ReleaseSpace => {
                    // Палитра поглощает и нажатие, и отпускание (onshortcut.inc:837–847).
                    let cleared = editor.as_mut().is_some_and(|e| e.selected.take().is_some());
                    if !cleared && action == Action::CenterSelection {
                        center_selection(sel, &game, &mut cam_rig);
                    }
                }
                // Ветка Ctrl+Del доступна только разработчику, в партии
                // работает обычный Del (onshortcut.inc:1106–1139).
                Action::Demolish if !net.is_replay() => {
                    let units = selected_valid(&sel.current, &game.units);
                    let buildings = buildings_valid(&sel.buildings, &game.buildings);
                    if !units.is_empty() || !buildings.is_empty() {
                        net.send_commands(vec![Command::Demolish {
                            owner: side,
                            units,
                            buildings,
                        }]);
                    }
                }
                _ => {}
            }
        }
    }

    // Категория `select|*` — ПОЛЬЗОВАТЕЛЬСКИЕ хоткеи
    // (`registershortcuts.inc:217`), а у пользовательских `tag = -1`, и барьер
    // видимого элемента (`onshortcut.inc:157-191`) их не ловит вовсе: он под
    // условием `tag <> -1`. Значит модальность их тоже не глушит — они стоят
    // ВНЕ гейта, в отличие от цифр и Space. Второй общий признак категории:
    // `bProcess` её не закрывает (`onshortcut.inc:517`) — выборки работают и у
    // наблюдателя.
    //
    // Записей у клавиши может быть несколько (`S` — конюшня, стойка и
    // «Настройки» меню): поднимаются ВСЕ, отсекает лишнее гейт ветки.
    for act in fired.iter() {
        match act {
            // Z — все того же типа НА ЭКРАНЕ, Ctrl+Z — по всей карте, Shift —
            // добавлением. Каких именно типов — решает опция профиля
            // «Клавиша Z выбирает юнитов всех типов» (`bselectallunitsonz`,
            // onshortcut.inc:562-596): выключена — тип ПЕРВОГО выделенного,
            // включена — все типы выделения.
            Action::SelectSameType { all_map, add } => {
                let in_scope = |x, y| all_map || in_view(x, y);
                if sel.current.is_empty() {
                    let classes = select::same_type_building_classes(
                        &game.buildings,
                        &sel.buildings,
                        options.select_all_units_on_z,
                    );
                    if classes.is_empty() {
                        continue;
                    }
                    let picked =
                        select::same_type_pick_buildings(&game.buildings, side, &classes, in_scope);
                    if !picked.is_empty() {
                        sel.buildings = if add {
                            select::merge_buildings(&sel.buildings, &picked)
                        } else {
                            sel.clear_extra_highlights();
                            picked
                        };
                    }
                    continue;
                }
                let classes = select::same_type_classes(
                    &game.units,
                    &sel.current,
                    options.select_all_units_on_z,
                );
                if classes.is_empty() {
                    continue;
                }
                let picked = select::same_type_pick_any(&game.units, side, &classes, in_scope);
                if !picked.is_empty() {
                    sel.current = if add {
                        // При Shift оригинал сохраняет прежнее выделение
                        // (`misc.script:6506-6507`) и в хвосте зовёт
                        // `_misc_AddUnitsToSelection` (`:6600-6601`), а та —
                        // `_misc_UpdateSelection` (`:6469`). Значит фильтр
                        // видит ОБЪЕДИНЕНИЕ, и охраняющие из старого
                        // выделения вылетают наравне с новыми. Отсев без
                        // разворота отрядов — как и у `same_type_pick_any`
                        // (разворот на этом пути не делается, долг записан
                        // в шапке `same_type_pick`).
                        let both = select::merge(&sel.current, &picked);
                        let info = select::info_of(&game.units, &both, 0);
                        select::drop_filtered(&game.units, side, &both, info)
                    } else {
                        sel.clear_extra_highlights();
                        picked
                    };
                    sel.buildings.clear();
                }
            }
            // Ctrl+A — все юниты игрока по всей карте, Ctrl+Alt+A (и
            // альтернативный Ctrl+Shift+A) — только войска
            // (`_control_SelectAllUnits`, control.script:26-74): не здания,
            // видимые, `bExcludePeasants` для военных.
            Action::SelectAll { military } => {
                sel.select_all(&game, side, military);
            }
            Action::SelectShips => {
                sel.keep_foreign_highlights(&game, side);
                let ships: Vec<_> = game
                    .units
                    .iter()
                    .filter(|u| {
                        u.alive && !u.hidden && !u.birth && u.owner == side && u.naval.is_water()
                    })
                    .map(|u| u.id)
                    .collect();
                sel.current = select::filter_selection(&game.units, side, &ships);
            }
            // Ctrl+B — все свои здания (`_control_SelectAllUnits(True,
            // False)`, onshortcut.inc:527-530). Здания и войска у оригинала
            // взаимоисключающи: та же процедура снимает пометку со ВСЕХ
            // юнитов (control.script:57), поэтому список юнитов чистится
            // безусловно — даже когда зданий не нашлось.
            Action::SelectBuildings => {
                sel.select_buildings(&game, side);
            }
            // Ctrl+` — все крестьяне, Ctrl+P (и альтернативный `` ` ``) —
            // только простаивающие (`onshortcut.inc:531-543`). Оба действия
            // ЗАЯВЛЯЮТ звук выделения (`:532`, `:540`) — единственные две
            // выборки, которые это делают. Второе нажатие Ctrl+P подряд не
            // выбирает заново, а ведёт камеру в центр уже выбранного
            // (`bDouble`, `:533-536`); у «всех крестьян» такой ветки нет.
            Action::SelectPeasants { idle } => {
                sel.sound_request = true;
                let double = idle && {
                    let d = sel.last_select.is_some_and(|(t, at)| {
                        t == TAG_IDLE_PEASANTS && select::is_double(Some(at), now)
                    });
                    sel.last_select = Some((TAG_IDLE_PEASANTS, now));
                    d
                };
                if double {
                    if let Some((cx, cy)) = select::center_of_mass(&sel.current, &game.units) {
                        cam_rig.focus = Vec2::new(cx, cy);
                    }
                    continue;
                }
                // `_control_DeselectAllUnits(False)` на входе (:106, :425):
                // выделение сменяется даже если крестьян не нашлось ни одного.
                sel.select_peasants(&game, side, idle);
            }
            // Ctrl+M — свои шахты с недобором рабочих (`onshortcut.inc:
            // 544-550`), с той же веткой двойного нажатия. Считается по МИРУ,
            // а не по снимку: нужны `inside` и резерв идущих внутрь.
            Action::SelectIdleMines => {
                let double = {
                    let d = sel.last_select.is_some_and(|(t, at)| {
                        t == TAG_IDLE_MINES && select::is_double(Some(at), now)
                    });
                    sel.last_select = Some((TAG_IDLE_MINES, now));
                    d
                };
                if double {
                    if let Some(p) = buildings_center(&sel.buildings, &game.buildings) {
                        cam_rig.focus = Vec2::new(p.0, p.1);
                    }
                    continue;
                }
                sel.clear_extra_highlights();
                sel.buildings = net
                    .world()
                    .map(|w| select::idle_mines(w, side))
                    .unwrap_or_default();
                sel.current.clear();
            }
            _ => {}
        }
    }

    // Мышь ушла интерфейсу — мировой части системы делать нечего.
    if mouse_to_ui {
        if buttons.just_pressed(MouseButton::Left) {
            sel.last_click = None;
        }
        sel.drag = None;
        return;
    }

    let cursor = window.cursor_position();
    // ЛКМ ВНИЗ — выделение решается ЗДЕСЬ (`'LButton'`, onmousedown.inc:110,
    // ветка :280-357), а не на отпускании: нажал на юните и держишь — он уже
    // выделен; нажал на пустом — выделение уже снято.
    if buttons.just_pressed(MouseButton::Left) {
        // Первое, что делает ветка `'LButton'` оригинала, — гасит режим атаки
        // по земле (`onmousedown.inc:111-115`), и дальше клик выделяет как
        // обычно. Режим охраны, наоборот, ЖИВЁТ и выделение отменяет целиком
        // (`:144-145`) — приказ выдаётся на отпускании.
        modes.attack = false;
        if let Some(c) = cursor {
            let world = (!modes.blocks_click())
                .then(|| game.terrain.ray(camera, cam_tf, c))
                .flatten();
            let target = world
                .filter(|_| !ctrl)
                .and_then(|ray| select::click_target(&game.units, &game.buildings, side, ray));
            let double = select::world_double(&mut sel.last_click, target, now);
            if let Some(ray) = world {
                let res = select::click_select(
                    &game.units,
                    &game.buildings,
                    side,
                    ray,
                    shift,
                    ctrl,
                    double,
                    brush.is_active(),
                    &sel.current,
                    &sel.buildings,
                    in_view,
                );
                // Единственная ветка, которой нужна не панель, а кисть:
                // `GameManagerCancelBrush` вместо снятия выделения.
                if res == select::ClickResult::CancelBrush {
                    brush.cancel();
                }
                apply_click(sel, res);
            }
            sel.drag = Some(Drag {
                from: c,
                rubber: select::Rubber::default(),
                double,
            });
        }
    }
    // Движение с зажатой ЛКМ: порог (0.005 мировых покоординатно от ПЕРВОЙ
    // пробы после нажатия) и — как только рамка натянута — ЖИВОЙ пересчёт
    // выделения каждый кадр, как `OnSelection` у оригинала.
    if buttons.pressed(MouseButton::Left) && !buttons.just_pressed(MouseButton::Left) {
        if let (Some(drag), Some(c)) = (sel.drag.as_mut(), cursor) {
            let world = game.terrain.cursor(camera, cam_tf, c);
            // Рамка не стартует, пока идёт протяжка ПКМ
            // (`not GameManagerIsBrushMode`, onmousemove.inc:150) — как не
            // стартует она при взятом призраке здания и режиме стены (выше).
            if !brush.is_active() {
                // Порог рамки в режимах охраны и точки атаки — 0.25 тайла
                // вместо 0.005 (`onmousemove.inc:32-34`): там мышь возят по
                // цели, и рамку случайным дрожанием начинать нельзя.
                let eps = if modes.any() {
                    select::DRAG_EPS_MODE
                } else {
                    select::DRAG_EPS_WORLD
                };
                drag.rubber
                    .motion((c.x, c.y), world, eps, shift, &sel.current);
            }
            if let Some(mode) = drag.rubber.mode() {
                // Углы экранной рамки — на землю: при наклонной камере это
                // трапеция, и логика честно работает с выпуклым
                // четырёхугольником.
                let (min, max) = (drag.from.min(c), drag.from.max(c));
                let corners = [
                    Vec2::new(min.x, min.y),
                    Vec2::new(max.x, min.y),
                    Vec2::new(max.x, max.y),
                    Vec2::new(min.x, max.y),
                ];
                let mut quad = [(0.0f32, 0.0f32); 4];
                let mut ok = true;
                for (i, sc) in corners.iter().enumerate() {
                    // Вне карты рамку можно растянуть на фон. Приказ туда
                    // посылать нельзя, но внешний угол рамки нужен для набора.
                    match game
                        .terrain
                        .cursor(camera, cam_tf, *sc)
                        .or_else(|| cursor_ground(camera, cam_tf, *sc))
                    {
                        Some(p) => quad[i] = p,
                        None => ok = false,
                    }
                }
                if ok {
                    let base = drag.rubber.base();
                    // Признаки набранного считаются ОДИН раз и по всему, что
                    // видимо и попало в рамку, — свои, союзные, вражеские
                    // (`_control_GetSelectionInfo`, control.script:363-407).
                    // Отсюда приоритет ветки и выброс охраняющих
                    // ([`select::PickedInfo`]).
                    // При Shift-рамке (`spmAdd`) в набранном лежит и прежнее
                    // выделение — признаки считаются вместе с ним.
                    let also: &[UnitId] = match mode {
                        select::PickMode::Add => base,
                        select::PickMode::Replace => &[],
                    };
                    let info = select::selection_info(
                        &game.units,
                        &game.buildings,
                        &quad,
                        also,
                        |owner, x, y| owner == side || fow.shows(owner, x, y),
                    );
                    sel.current = select::rubber_pick(&game.units, side, &quad, mode, base, info);
                    sel.clear_extra_highlights();
                    // `selBuild = (not bUnitExists) and (not bWaterUnitExists)`
                    // (`onselection.inc:14-16`): юниты вытесняют корабли,
                    // корабли — здания, и ЗДАНИЯ набираются только в своей
                    // ветке (`:161-162`) — все, что попали в рамку (`:166-167`),
                    // без ограничения на число. Гейт теперь по режиму, а не по
                    // «наш список юнитов пуст»: вражеский солдат в рамке тоже
                    // поднимает `lUnit` и вытесняет мои постройки, хотя сам в
                    // выделение не попадает (`:43`).
                    if select::sel_mode(info) == select::SelMode::Buildings {
                        let picked = select::rect_pick_buildings(&game.buildings, side, &quad);
                        sel.buildings = match mode {
                            select::PickMode::Replace => picked,
                            select::PickMode::Add => {
                                select::merge_buildings(&sel.buildings, &picked)
                            }
                        };
                    } else {
                        sel.buildings.clear();
                    }
                }
            }
        }
    }
    // ЛКМ ВВЕРХ — только закрытие набора (`GameManagerCancelSelection`,
    // onmousedown.inc:377-390). Новых объектов отпускание не набирает.
    //
    // Ветка «шёл набор» стоит ПЕРВОЙ и перебивает ветки режимов (`:377`
    // против `:392, 404, 413`): протянул рамку в режиме охраны — приказа не
    // будет, режим погаснет, выделение заменится пойманным рамкой. Приказ
    // охраны выдаёт [`orders_system`], и он видит уже погашенный режим.
    if buttons.just_released(MouseButton::Left) {
        let by_rubber = sel.drag.as_ref().is_some_and(|d| d.rubber.active());
        if by_rubber {
            sel.last_click = None;
            modes.cancel();
        }
        // Заявка на звук выделения — здесь и только здесь: `:389` (шла рамка,
        // модификаторы не спрашиваются) и `:440-441` (клик без Shift/Ctrl).
        // Флаг читается на этом же кадре ([`SelRes::sound_request`]), поэтому
        // набор, который отыграет звук, — уже пойманный этой протяжкой.
        // Оба места стоят под `if (not bDouble)` (`:375`): второй клик пары
        // молчит, звук уже дал первый.
        let double = sel.drag.as_ref().is_some_and(|d| d.double);
        sel.sound_request =
            !double && crate::sound::requests_selection_sound(by_rubber, shift, ctrl);
        sel.drag = None;
    }
}

/// Применение решения [`select::click_select`] к состоянию панели: войска и
/// здание у нас взаимоисключающие (`showunitcontrol.inc:582-583`).
fn apply_click(sel: &mut SelRes, res: select::ClickResult) {
    match res {
        select::ClickResult::Keep => {}
        select::ClickResult::Units(v) => {
            sel.clear_extra_highlights();
            sel.current = v;
            sel.buildings.clear();
        }
        select::ClickResult::Buildings(v) => {
            sel.clear_extra_highlights();
            sel.current.clear();
            sel.buildings = v;
        }
        select::ClickResult::Clear => {
            sel.clear_extra_highlights();
            sel.current.clear();
            sel.buildings.clear();
        }
        // Кисть уже снята вызывающим — выделение при этом ЦЕЛО (`:351-354`).
        select::ClickResult::CancelBrush => {}
    }
}

/// Рисование рамки выделения: жёлтый контур `#FFFF00` толщиной 1 px, сплошной
/// и без заливки — `data/brushes/selection.cfg:1` (`LineColor = (1,1,0,1)`,
/// `LineWidth = 1`, `LinePattern = 65535`, `AntiAliased = False`; поля заливки
/// в конфиге нет вовсе, в отличие от соседнего `stretch.cfg`).
///
/// ДОЛГ (спека §13.2, §15 п. 12): у оригинала рамка, судя по четырём косвенным
/// признакам (`LineStep = 1`, `SetGameManagerSelectionUseStep`, мировой порог
/// старта, брат-конфиги стрелки и растяжки строя), лежит НА ЗЕМЛЕ, то есть на
/// экране при наклоне 32° выглядит параллелограммом, прогнутым рельефом. У нас
/// — осевой прямоугольник в экранных пикселях. Прямого утверждения в скриптах
/// нет, проверка требует эталонного кадра с натянутой рамкой — до неё цвет,
/// толщина и отсутствие заливки приведены к оригиналу, пространство осталось
/// экранным.
///
/// Координаты округляются до целого пикселя: `AntiAliased = False`, а дробная
/// позиция UI-ноды дала бы размытую линию.
pub fn overlay_system(
    sel: Res<SelRes>,
    windows: Query<&Window>,
    mut overlay: Query<(&mut Node, &mut Visibility), With<RectOverlay>>,
) {
    let Ok((mut node, mut vis)) = overlay.single_mut() else {
        return;
    };
    let cursor = windows.single().ok().and_then(|w| w.cursor_position());
    match (&sel.drag, cursor) {
        (Some(drag), Some(c)) if drag.rubber.active() => {
            let (min, max) = (drag.from.min(c).round(), drag.from.max(c).round());
            node.left = Val::Px(min.x);
            node.top = Val::Px(min.y);
            node.width = Val::Px((max.x - min.x).max(2.0 * RECT_LINE_PX));
            node.height = Val::Px((max.y - min.y).max(2.0 * RECT_LINE_PX));
            *vis = Visibility::Visible;
        }
        _ => *vis = Visibility::Hidden,
    }
}

#[allow(clippy::too_many_arguments)] // системе приказов нужны все эти ресурсы
pub fn orders_system(
    buttons: Res<ButtonInput<MouseButton>>,
    // Клавиши и сработавшие шорткаты кадра — фронты считает [`shortcuts`].
    kb: KeyInput,
    windows: Query<&Window>,
    cam: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    mut game: ResMut<Game>,
    net: Res<NetRes>,
    hover: Res<crate::resbar::UiHover>,
    editor: Option<Res<crate::editor::EditorRes>>,
    // ResMut: клавиши строя J/K/L кладут выбранный строй в
    // `formation_selected` (`onshortcut.inc:421-423`), как и кнопка панели.
    mut panel: ResMut<crate::unitpanel::PanelRes>,
    // ResMut, а не Res: приказ охраны СНИМАЕТ выделение с получивших его
    // юнитов (`SetGameObjectPickedByHandle(goHnd, False)`,
    // player.script:2435-2441) — единственная ветка системы приказов, которая
    // пишет в выделение.
    mut sel: ResMut<SelRes>,
    fow: Res<crate::fow::FowRes>,
    mut markers: ResMut<crate::marker::MarkerRes>,
    mut brush: ResMut<crate::order_feedback::OrderBrush>,
    mut uisnd: ResMut<crate::sound::UiSoundQueue>,
    mut modes: ResMut<OrderModes>,
    picks: crate::cursors::ScenePicks,
) {
    let _s = crate::perfprobe::span("  input: приказы");
    let (keys, fired) = (&kb.keys, &kb.fired);
    // ВСЕ гейты МЫШИ считаются здесь, а СРАБАТЫВАЮТ ниже — после клавиатуры
    // (см. [`orders_mouse_to_ui`]): наведение на HUD, призрак постройки, режим
    // стены и палитра редактора у оригинала клавиатуру не глушат.
    let mouse_to_ui = orders_mouse_to_ui(
        hover.over,
        editor
            .as_ref()
            .is_some_and(|e| e.rmb_consumed || e.ui_hover || e.selected.is_some()),
        panel.placing.is_some() || panel.wall.is_some(),
    );
    // А это `bProcess` (`onshortcut.inc:195`) — гейт и мыши, и клавиатуры:
    // наблюдатель (и клиент без слота) приказов не отдаёт вовсе.
    let Some(side) = game.play_side() else {
        brush.cancel();
        sel.order_press = [false; 2];
        return;
    };
    let selected = selected_valid(&sel.current, &game.units);

    // ---- КЛАВИАТУРА (гейт выше — только `bProcess`) ----
    //
    // Вся раскладка `hotkeys.cfg` стоит ДО гейта мыши намеренно: у оригинала
    // это пользовательские хоткеи с `tag = -1`, которых барьер видимого
    // элемента не ловит (разбор — в [`orders_mouse_to_ui`]).
    //
    // Второй гейт — ВИДИМАЯ КНОПКА ПАНЕЛИ: ветки `unit` и `squad` работают
    // только тогда, когда соответствующая кнопка нарисована
    // (`onshortcut.inc:349-350, 367-370, 410-412`), а её видимость считается по
    // составу выделения (`showunitcontrol.inc:1413-1421`). Раньше гейта не было
    // вовсе — стойка и охрана срабатывали на любом выделении, включая то, где
    // кнопки в оригинале нет.
    let shift_down = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    // `bcansearchvictim` — «есть чем стрелять» (`weapon[0..1].enabled`): берём
    // у ядра по классу. Без мира (сетевой клиент до снимка) считаем, что
    // оружие есть — иначе хоткеи молчали бы без объяснения.
    //
    // Вторым столбцом — `objprop.bartprepare` (`sim::UnitClass::bartprepare`,
    // class.rs:262): по нему `UnitsListCanAttackPoint` решает, взводится ли
    // режим `R` (player.script:2456). Здесь умолчание ОБРАТНОЕ, `false`:
    // «оружие есть у всех» безопасно, а «артиллерия все» открыло бы режим
    // всему выделению.
    let (armed, artillery): (Vec<bool>, Vec<bool>) = net
        .world()
        .map(|w| {
            w.classes
                .iter()
                .map(|c| (!c.weapons.is_empty() || c.weapon.is_some(), c.bartprepare))
                .unzip()
        })
        .unwrap_or_default();
    // Тот же `bartprepare`, но по классам ПОСТРОЕК: `UnitsListCanAttackPoint`
    // перебирает `gSelectedObjects`, где здания лежат наравне с войсками
    // (`onshortcut.inc:100-109`, `onselection.inc:162-169`).
    let artillery_b: Vec<bool> = net
        .world()
        .map(|w| w.building_classes.iter().map(|c| c.bartprepare).collect())
        .unwrap_or_default();
    let info = hotkeys::selection_info(&selected, &game.units, !sel.buildings.is_empty(), |c| {
        armed.get(c as usize).copied().unwrap_or(true)
    });
    // `bofficerexists` — sid ПОКАЗАННОГО юнита есть в списке офицеров нации
    // (`showunitcontrol.inc:506-512`); весь поиск лежит под `if (not
    // bmorethenonetype)` (`:504`), поэтому смешанное выделение офицера не
    // даёт. Представитель — первый тип выделения, как у панели (`:578`).
    let officer_branch =
        crate::unitpanel::officer_of_selection(&net, &game, &sel, &mut panel, false)
            .map(|(_, branch)| branch);
    let btns = hotkeys::buttons(&info, officer_branch.is_some());
    // Записей у клавиши несколько (`R` — арт. склад :28, обстрел точки :121
    // и «Случайная карта» меню :214): перебираем ВСЁ, что подняло сличение,
    // лишнее отсекает гейт ветки. Выбора «одной главной» у оригинала нет.
    for act in fired.iter() {
        match act {
            // A — ЗАЩЁЛКА режима атаки по земле (`gbool_gui_goinattackmode`,
            // onshortcut.inc:309-312), а не удержание клавиши: гаснет на
            // ЛКМ-нажатии, на ПКМ-приказе без Shift/Ctrl и на Escape/F10.
            // Гейта у ветки нет — кнопка `battack` в условии не участвует.
            Action::Attack => {
                modes.attack = true;
                game.push_log("attack mode".to_string());
            }
            // S / C — «стоять на месте» и снять её (`_unit_ListSetStandGround`,
            // onshortcut.inc:392-393); обе кнопки висят на `bcansearchvictim`.
            Action::StandGround(on) => {
                let visible = if on {
                    btns.standground
                } else {
                    btns.nostandground
                };
                if visible && !selected.is_empty() {
                    net.send_commands(vec![Command::StandGround {
                        units: selected.clone(),
                        on,
                    }]);
                    game.push_log(format!(
                        "standground {} x{}",
                        if on { "on" } else { "off" },
                        selected.len()
                    ));
                } else if !selected.is_empty() {
                    // Строка ленты — чтобы «клавиша молчит» читалось как
                    // ЗАКРЫТЫЙ ГЕЙТ, а не как «не реализовано». Оригинал молчит
                    // тоже, но у него кнопки видно глазом.
                    game.push_log("standground: кнопки нет".to_string());
                }
            }
            // E / D — разрешить и запретить искать цель самому
            // (`_unit_ListSetSearchEnemy`, onshortcut.inc:394-395).
            Action::SearchEnemy(on) => {
                let visible = if on {
                    btns.enableattack
                } else {
                    btns.disableattack
                };
                // Здания в `gSelectedObjects` лежат наравне с юнитами
                // (`onselection.inc:135`, `:166`), и `_unit_ListSetSearchEnemy`
                // пишет `bsearchenemy` всем (`unit.script:10545`); у нас они
                // в своём списке и своей команде (кирпич N-K112). Кнопки
                // башни — `bcansearchvictim` (`showunitcontrol.inc:1721`).
                let bsel = orders::search_enemy_buildings(&sel.buildings, net.world());
                if visible && !selected.is_empty() {
                    let mut cmds = vec![Command::SearchEnemy {
                        units: selected.clone(),
                        on,
                    }];
                    cmds.extend(orders::search_enemy_buildings_command(&bsel, on));
                    net.send_commands(cmds);
                    game.push_log(format!(
                        "search enemy {} x{}",
                        if on { "on" } else { "off" },
                        selected.len() + bsel.len()
                    ));
                } else if selected.is_empty() && !bsel.is_empty() {
                    net.send_commands(
                        orders::search_enemy_buildings_command(&bsel, on)
                            .into_iter()
                            .collect(),
                    );
                    game.push_log(format!(
                        "search enemy {} buildings x{}",
                        if on { "on" } else { "off" },
                        bsel.len()
                    ));
                } else if !selected.is_empty() {
                    game.push_log("search enemy: кнопки нет".to_string());
                }
            }
            // G — режим курсора для не охраняющих и ClearOrders для охраняющих
            // (`onshortcut.inc:349-365`); что именно — решает [`guard_press`].
            Action::Guard => {
                let Some(press) = hotkeys::guard_press(&selected, &game.units, &btns) else {
                    // Обе кнопки скрыты — клавиша не делает ничего (отряд,
                    // смешанное выделение, здание, корабли).
                    if !selected.is_empty() {
                        game.push_log("guard: кнопки нет".to_string());
                    }
                    continue;
                };
                if !press.clear.is_empty() {
                    // `_unit_ClearOrders(goHnd)` (`onshortcut.inc:362`) — ровно
                    // одна команда ядра `Command::ClearOrders` (кирпич N-K123):
                    // сносится очередь приказов, боевая цель и стойка не
                    // трогаются (в отличие от `_unit_Stop`, unit.script:4771).
                    //
                    // В списке ТОЛЬКО одиночки: отрядных отсеивает
                    // [`hotkeys::guard_press`] — ветка оригинала перебирает
                    // `gSelectedObjects` (:353), а туда члены отряда не
                    // попадают (кирпич N-C113).
                    let n = press.clear.len();
                    net.send_commands(vec![Command::ClearOrders { units: press.clear }]);
                    game.push_log(format!("guard off x{n}"));
                }
                if press.enter_mode {
                    modes.guard = true;
                    game.push_log("guard mode".to_string());
                }
            }
            // R — ЗАЩЁЛКА режима обстрела точки (`gbool_gui_attackpointmode`,
            // onshortcut.inc:316-322). Кнопки панели у ветки нет вовсе (в
            // отличие от S/E/D/G): её единственный гейт —
            // `UnitsListCanAttackPoint` (:317), то есть «есть одиночка с
            // `bartprepare`» ([`hotkeys::can_attack_point`]). Отказ у
            // оригинала МОЛЧАЛИВЫЙ (ни звука, ни сообщения) — строка ленты у
            // нас служебная, как у соседей, чтобы закрытый гейт не путали с
            // «не реализовано». Тумблера нет: повторное R снова взводит режим.
            //
            // Список гейта — `gSelectedObjects` целиком, а в нём и ПОСТРОЙКИ
            // (`onshortcut.inc:100-109` перебирает его без проверки «не
            // здание»): выделенная башня режим взводит и приказ по клику
            // получает. Без этой половины приказ обстрела точки постройке из
            // клиента недостижим, а с ним — и наблюдаемость «стопа» башне
            // (кирпич N-C110).
            Action::AttackPoint => {
                let bsel = buildings_valid(&sel.buildings, &game.buildings);
                let can = hotkeys::can_attack_point(&selected, &game.units, |c| {
                    artillery.get(c as usize).copied().unwrap_or(false)
                }) || hotkeys::can_attack_point_buildings(&bsel, &game.buildings, |c| {
                    artillery_b.get(c as usize).copied().unwrap_or(false)
                });
                if can {
                    modes.attack_point = true;
                    game.push_log("attack point mode".to_string());
                } else if !selected.is_empty() || !bsel.is_empty() {
                    game.push_log("attack point: не артиллерия".to_string());
                }
            }
            // Ctrl+S — стоп (`_player_StopSelectedUnits`, onshortcut.inc:314):
            // ветка гейта кнопки не имеет вовсе.
            //
            // Список у оригинала ОДИН — `gSelectedObjects`, и постройки в нём
            // лежат наравне с войсками (`onselection.inc:162-169`); цикл
            // `player.script:566-571` гоняет по нему `_unit_Stop` с фильтром
            // «не здание ИЛИ башня» (`:569-570`). У нас выделение и команда
            // разведены на юнитов и постройки, поэтому одному нажатию отвечают
            // ДВЕ команды — в одном `send_commands`, значит в одном такте и в
            // постоянном порядке (детерминизм). Фильтра «только башня» здесь
            // нет намеренно: он живёт в ядре (`sim::building_combat::stop`).
            Action::UnloadAll => {
                if let Some(cmd) = client::logic::naval::unload(&selected, &game.units) {
                    net.send_commands(vec![cmd]);
                }
            }
            Action::Stop => {
                let bsel = buildings_valid(&sel.buildings, &game.buildings);
                let cmds: Vec<Command> = orders::stop_command(&selected)
                    .into_iter()
                    .chain(orders::stop_buildings_command(&bsel))
                    .collect();
                if !cmds.is_empty() {
                    net.send_commands(cmds);
                    game.push_log(format!("stop x{}", selected.len() + bsel.len()));
                }
            }
            // J / K / L — ВЫБОР строя (`squad|rank/column/square`), гейт —
            // видимая кнопка строя (`onshortcut.inc:410-412`).
            //
            // Отряд клавиша не собирает: без собранного отряда
            // (`psquad = nil`) вся ветка — это
            // `gint_gui_officer_selectedformation := 0|1|2`
            // (`onshortcut.inc:414-425`). Кнопка панели и клавиша у оригинала
            // ФИЗИЧЕСКИ один шорткат (`EmulateGUIShortcut`,
            // `eventunitcontrol.inc:378-381`), поэтому делают ровно одно и то
            // же — см. `unitpanel::systems`, ветку `SlotAction::Form`.
            // Собирает отряд клетка полосы состава, кирпич N-C140.
            Action::Form(kind) => {
                let branch = officer_branch.or_else(|| {
                    crate::unitpanel::squad_form_branch(net.world()?, &game, &selected)
                });
                if branch.is_some_and(|branch| btns.formation_visible(kind, branch)) {
                    // Ветка `psquad <> nil` (`onshortcut.inc:426-451`, кирпич
                    // N-C145): выделенному отряду строй меняется сразу —
                    // командой ядра по всему выделению; иначе — ветка
                    // `psquad = nil` (`:418-425`), только номер строя.
                    match orders::set_formation_command(&selected, &game.units, kind) {
                        Some(cmd) => {
                            net.send_commands(vec![cmd]);
                            game.push_log(format!("formation {kind:?}: отряд"));
                        }
                        None => {
                            panel.formation_selected = Some(kind);
                            game.push_log(format!("formation {kind:?}"));
                        }
                    }
                } else if !selected.is_empty() {
                    game.push_log(format!("formation {kind:?}: нельзя"));
                }
            }
            // F — ПОПОЛНИТЬ отряд (`squad|fill`, onshortcut.inc:467-477).
            // Гейт ветки — видимая кнопка `bsquadfill` (`:468`) и
            // «выделенный отряд есть» (`:471`); ни боевых, ни маршевых
            // условий у неё нет. Команда несёт всё выделение — отряд из
            // него выбирает ядро (`World::first_selected_squad`), как
            // оригинал выбирает его `_player_GetFirstSelectedSquad`.
            //
            // Сразу за командой идёт `_control_SelectOnlySquad(pSquad)`
            // (`:474`, control.script:730-764): выделение сбрасывается и
            // выделяется этот отряд целиком. При закрытом гейте оригинал
            // молчит совсем (§8.8 спеки) — строка ленты у нас служебная,
            // как у соседних веток.
            Action::Fill => {
                let cmd = btns
                    .squadfill
                    .then(|| orders::fill_command(&selected, &game.units))
                    .flatten();
                match cmd {
                    Some(cmd) => {
                        net.send_commands(vec![cmd]);
                        // Отряд тот же, что выберет ядро, — минимальный слот.
                        if let Some(s) = orders::first_selected_squad(&selected, &game.units) {
                            let seen = orders::squad_members(&game.units, s);
                            let members = select::filter_selection(&game.units, side, &seen);
                            sel.clear_extra_highlights();
                            sel.current = members.clone();
                            sel.fill_select = Some(orders::FillSelect {
                                squad: s,
                                seen,
                                applied: members,
                            });
                        }
                        game.push_log("fill squad".to_string());
                    }
                    None if !selected.is_empty() => {
                        game.push_log("fill: кнопки нет".to_string());
                    }
                    None => {}
                }
            }
            // РАСПУСТИТЬ отряд (`squad|disband`, onshortcut.inc:478-497).
            // Клавиши у записи нет (hotkeys.cfg:101), поднимает ветку только
            // кнопка панели через [`FiredShortcuts::emulate`]. Гейт — та же
            // видимая кнопка `bsquaddisband` (`:480`); второе условие ветки
            // (`bProcess` и «это не обучающая миссия tutcam/tutmis2», `:479`)
            // у нас сводится к `bProcess` — обучения нет вовсе.
            //
            // Хвост ветки — `_misc_AddUnitsToSelection(gIntegerList)` (`:494`,
            // misc.script:6452-6471): состав ДОБАВЛЯЕТСЯ к выделению, а не
            // заменяет его. Список собран ДО роспуска (`:487-492`), поэтому
            // выделенными остаются ровно те же люди — но уже поштучно.
            // Ждать исполнения команды, как это делает `Fill`, тут не нужно:
            // список известен заранее, ядру он не принадлежит.
            Action::Disband => {
                let cmd = btns
                    .squaddisband
                    .then(|| orders::disband_command(&selected, &game.units))
                    .flatten();
                match cmd {
                    Some(cmd) => {
                        let members = orders::first_selected_squad(&selected, &game.units)
                            .map(|s| orders::squad_members(&game.units, s))
                            .unwrap_or_default();
                        net.send_commands(vec![cmd]);
                        let mut current = sel.current.clone();
                        orders::add_units_to_selection(&mut current, &members);
                        // `_misc_AddUnitsToSelection` заканчивается
                        // `_misc_UpdateSelection` (misc.script:6469), то есть
                        // набор проходит фильтр `OnSelection`: среди бывших
                        // членов отряда охраняющие вылетят, если рядом есть
                        // хоть один не охраняющий.
                        sel.current = select::filter_selection(&game.units, side, &current);
                        // Заявка пополнения на распущенный отряд смысла не
                        // имеет: следить больше не за чем.
                        sel.fill_select = None;
                        game.push_log(format!("disband squad x{}", members.len()));
                    }
                    None if !selected.is_empty() => {
                        game.push_log("disband: кнопки нет".to_string());
                    }
                    None => {}
                }
            }
            // Выборки, миникарта, стройка, кнопки меню, туман и палитра
            // редактора — не приказы, их разбирают другие системы
            // ([`select_system`], `minimap::toggle_hotkey`,
            // `unitpanel::systems::build_hotkey`, `menu::hotkeys`,
            // `fow::update`, `editor::palette_hotkey`).
            Action::SelectSameType { .. }
            | Action::SelectAll { .. }
            | Action::SelectShips
            | Action::SelectBuildings
            | Action::SelectPeasants { .. }
            | Action::SelectIdleMines
            | Action::Minimap
            | Action::Build(_)
            | Action::MainMenu(_)
            | Action::FogOfWar
            | Action::PlaceUnitsMaximize
            | Action::Group(..)
            | Action::CenterSelection
            | Action::ReleaseSpace
            | Action::Pause
            | Action::Speed(_)
            | Action::Escape
            | Action::F10
            | Action::Demolish
            | Action::Home { .. }
            | Action::PageUp
            | Action::PageDown
            | Action::FocusUp
            | Action::FocusDown => {}
        }
    }

    // Режим атаки по земле — источник правды для кисти приказа и курсора.
    let attack_mod = modes.attack;
    brush.set_attack(attack_mod);

    // ---- МЫШЬ ----
    if mouse_to_ui {
        brush.cancel(); // курсор ушёл в панель/призрак — кисть гаснет без приказа
        sel.order_press = [false; 2];
        return;
    }
    // Ветки приказов на отпускании требуют начала жеста в мире, как и кисть.
    // Уход над HUD аннулирует жест; новый клик после выхода работает штатно.
    let mut world_release = [false; 2];
    for (i, button) in [MouseButton::Left, MouseButton::Right]
        .into_iter()
        .enumerate()
    {
        if buttons.just_pressed(button) {
            sel.order_press[i] = true;
        }
        world_release[i] = buttons.just_released(button) && sel.order_press[i];
        if !buttons.pressed(button) {
            sel.order_press[i] = false;
        }
    }
    // ПКМ в режиме охраны/патруля/точки атаки — ОТМЕНА режима со звуком
    // `gc_snd_ind_cancel` и без приказа (`'RButton'`, onmousedown.inc:446-452).
    // Стоит выше всех ПКМ-веток, потому что у оригинала это первое, что делает
    // ветка нажатия правой кнопки.
    if buttons.just_pressed(MouseButton::Right) && modes.rmb_cancels() {
        sel.order_press[1] = false;
        modes.cancel();
        uisnd.cancel();
        return;
    }
    // ЛКМ ВВЕРХ в режиме охраны — приказ по цели (`onmousedown.inc:392-402`):
    // цель берётся под курсором и обязана быть НЕ врагом (маски
    // `myplmask and enemyplmask`), иначе приказа нет; режим гаснет в любом
    // случае. Рамка, если её тянули, уже погасила режим в [`select_system`].
    if modes.guard && buttons.just_released(MouseButton::Left) && world_release[0] {
        modes.guard = false;
        // Цель ищется РОВНО тем же путём, что курсор `crGuard`/`crNotGuard`:
        // одна функция [`crate::cursors::guard_target`] и один пик по мешам
        // сцены. Расхождение курсора и приказа — ошибка по построению
        // (`controls.md` §3.1: у оригинала это дословно один и тот же код).
        let target = cursor_ray(&windows, &cam, &game).and_then(|ray| {
            let pick = picks.along(ray, &fow.fow, &game.buildings, |owner, x, y| {
                fow.shows(owner, x, y)
            });
            crate::cursors::guard_target(&game, ray, &fow, &pick)
        });
        // Гейт цели: «не враг» (`(myplmask and enemyplmask) = 0`,
        // onmousedown.inc:398). Он же гасит курсор в `crNotGuard` ДО клика,
        // поэтому отказ игрок видит заранее и молча (звука у отказа нет).
        if let Some((target, owner)) = target {
            if !orders::hostile(&game.teams, side, owner) && !selected.is_empty() {
                // КТО получит приказ — считает ЯДРО, чистой
                // `sim::guard::recipients` (`_player_OrderUnitsToGuard`,
                // player.script:2405-2431: сортировка по дистанции, гейты
                // `bcapture`/играбельности, лимит `gc_MaxGuardOrderCount = 2`).
                // Своей копии алгоритма в клиенте быть не должно: выделение
                // разошлось бы с симуляцией. Список считается по СНИМКУ мира
                // этого кадра — команда исполнится тиком-двумя позже, и если
                // юниты успеют переставиться, ядро может выбрать других, и
                // выделение на кадр разойдётся с симуляцией (у оригинала GUI
                // и логика в одном такте). Десинки нет: выделение клиентское
                // и в `state_hash` не входит. Вопрос владельцу — в
                // `docs/port/questions.md` (запись N-C22 от 2026-08-20).
                let got: Vec<UnitId> = net
                    .world()
                    .map(|w| sim::guard::recipients(w, &selected, target))
                    .unwrap_or_default();
                let Some(cmd) = orders::guard_target_command(&selected, target) else {
                    return;
                };
                // Shift — приказ в ХВОСТ очереди (`bClearOrders := not Shift`,
                // onmousedown.inc:399).
                let cmd = if shift_down { orders::queued(cmd) } else { cmd };
                let queued = matches!(cmd, Command::Enqueue { .. });
                net.send_commands(vec![cmd]);
                // Видимый отклик приказа ровно один: получившие ИСЧЕЗАЮТ из
                // выделения (`SetGameObjectPickedByHandle(goHnd, False)`,
                // player.script:2435-2441) — звука и сообщения у охраны нет
                // (`order-feedback.md:249`). Снятие — обязанность клиента:
                // выделение в детерминированный поток не входит.
                orders::drop_guards(&mut sel.current, &got);
                game.push_log(format!(
                    "{}guard x{} -> {:?}",
                    if queued { "queue " } else { "" },
                    got.len(),
                    target
                ));
            }
        }
        return;
    }

    // ЛКМ ВВЕРХ в режиме обстрела точки (`onmousedown.inc:413-433`) — ветка
    // стоит НИЖЕ охраны (`:392`) и патруля (`:404`) ровно как в оригинале:
    // взвести два режима подряд можно (`R` не гасит `guardmode`), и тогда
    // выигрывает тот, что проверяется первым.
    //
    // Точка — мировая координата курсора В МОМЕНТ ОТПУСКАНИЯ
    // (`GetCurrentMouseWorldCoord`, :415), приказ уходит всему выделению
    // (отбор по `bartprepare` — в ядре), Shift кладёт его в хвост очереди
    // (`bClearOrders := not Shift`, :417). Режим гаснет в любом случае — даже
    // если приказа не вышло (:431).
    if modes.attack_point && buttons.just_released(MouseButton::Left) && world_release[0] {
        modes.attack_point = false;
        if let Some(at) = cursor_world(&windows, &cam, &game) {
            // Одному вызову оригинала (`gSelectedObjects`, :417) у нас отвечают
            // две команды — юнитам и постройкам; уходят одним `send_commands`,
            // то есть одним тактом и в постоянном порядке.
            let bsel = buildings_valid(&sel.buildings, &game.buildings);
            let unit_cmd = orders::attack_point_command(&selected, at).map(|cmd| {
                if shift_down {
                    orders::queued(cmd)
                } else {
                    cmd
                }
            });
            let queued = matches!(unit_cmd, Some(Command::Enqueue { .. }));
            let cmds: Vec<Command> = unit_cmd
                .into_iter()
                .chain(orders::attack_point_buildings_command(&bsel, at))
                .collect();
            if !cmds.is_empty() {
                net.send_commands(cmds);
                game.push_log(format!(
                    "{}attack point x{} -> ({:.0},{:.0})",
                    if queued { "queue " } else { "" },
                    selected.len() + bsel.len(),
                    at.0,
                    at.1
                ));
            }
        }
        return;
    }

    // Выделено здание: единственный ПКМ-приказ — точка сбора. Ставится на
    // ОТПУСКАНИИ и в точке отпускания (`'RButtonUp'`, onmousedown.inc:889-893:
    // `GetCurrentMouseWorldCoord` → `SelectedUnitsSetRallyPoint`), поэтому
    // протяжка из A в B кладёт флажок в B.
    if selected.is_empty() {
        if sel.buildings.is_empty() {
            return;
        }
        if !world_release[1] {
            return;
        }
        let Some(at) = cursor_world(&windows, &cam, &game) else {
            return;
        };
        // `SelectedUnitsSetRallyPoint` — движковая и работает по ВСЕМУ
        // выделению (`onmousedown.inc:893`; условие `:889` лишь проверяет, что
        // первый выделенный — здание). Значит точка сбора ставится всем
        // выделенным зданиям разом.
        net.send_commands(vec![orders::rally_command(&sel.buildings, at)]);
        game.push_log(format!("rally -> ({:.0},{:.0})", at.0, at.1));
        return;
    }

    // ПКМ — не клик, а ЖЕСТ (`docs/spec/order-feedback.md` §3.1): нажатие
    // открывает кисть протяжки (`GameManagerStartBrush`, onmousedown.inc:572),
    // отпускание отдаёт приказ (`'RButtonUp'`, :638). Для движения запоминаем
    // точку нажатия, для приказа по цели заново ищем объект на отпускании.
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    if buttons.just_pressed(MouseButton::Right) {
        let Some(ray) = cursor_ray(&windows, &cam, &game) else {
            return;
        };
        let at = (ray.ground.0, ray.ground.2);
        // Атака по цели выдаётся ПРЯМО НА НАЖАТИИ, кисть при этом не
        // стартует (onmousedown.inc:494-499).
        let pick = picks.along(ray, &fow.fow, &game.buildings, |owner, x, y| {
            fow.shows(owner, x, y)
        });
        if let Some(target) =
            crate::cursors::attack_target(&game, side, ray, &fow, &pick).filter(|t| {
                // Ранить цель нечем — приказа атаки не будет вовсе
                // (`_unit_SelectedUnitsCanAttack`, onmousedown.inc:494): ПКМ
                // уходит в общую ветку ниже и станет обычным Move. Так игрок
                // ведёт пехоту ЗАХВАТЫВАТЬ вражескую пушку.
                orders::selection_can_attack(
                    &selected,
                    &game.units,
                    &game.buildings,
                    *t,
                    &game.kill,
                )
            })
        {
            let cmd = Command::Attack {
                units: selected.clone(),
                target,
            };
            let cmd = if shift { orders::queued(cmd) } else { cmd };
            let queued = matches!(cmd, Command::Enqueue { .. });
            net.send_commands(vec![cmd]);
            game.push_log(format!(
                "{}attack x{} -> ({:.0},{:.0})",
                if queued { "queue " } else { "" },
                selected.len(),
                at.0,
                at.1
            ));
            modes.attack = false;
            brush.cancel();
            sel.order_press[1] = false;
            return;
        }
        let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
        let locked_front = if ctrl {
            orders::current_front(&selected, &game.units, &game.squad_yaws)
        } else {
            None
        };
        // Барабан/волынка/офицер — В МОМЕНТ ОТКРЫТИЯ кисти строя, а не на
        // отпускании: вызовы стоят в ветке `RButton`, там же, где запоминаются
        // координаты стрелки (`onmousedown.inc:617-631`). Кто именно звучит —
        // считает каталог по SID выделенных (`soundcat::formation_sounds`).
        // Пара «SID, в отряде ли»: офицерский звук от барабанщика — правило
        // ТОЛЬКО отряда (`onselection.inc:116-117`), одиночка его не даёт.
        let units = selected.iter().filter_map(|id| {
            let u = game.units.get(id.index as usize)?;
            let sid = game.class_sids.get(u.class as usize)?;
            Some((sid.as_str(), u.squad.is_some()))
        });
        for name in client::logic::soundcat::formation_sounds(units) {
            uisnd.play(name);
        }
        let use_stretch_radius = !modes.attack
            && orders::board_target(&selected, &game.units, side, ray, &*fow).is_some()
            || orders::selection_has_peasant(&selected, &game.units, &game.peasants) && {
                let hover = orders::hover_target(
                    &game.nodes,
                    &game.buildings,
                    pick.node(),
                    pick.building(),
                    ray,
                    &*fow,
                );
                orders::begin_peasant_gesture(&game.buildings, hover, side, &mut modes.attack)
            };
        brush.start(crate::order_feedback::Press {
            at,
            ray,
            map_size: (game.map_w, game.map_h),
            use_stretch_radius,
            attack: modes.attack,
            dir_lock: ctrl,
            locked_front,
        });
        return;
    }
    if !buttons.just_released(MouseButton::Right) {
        return;
    }
    let Some(press) = brush.finish() else {
        return; // кисть не стартовала (ПКМ ушёл в панель или в атаку по цели)
    };
    let at = press.at;
    let Some(release) = cursor_ray(&windows, &cam, &game) else {
        return;
    };
    let release_at = (release.ground.0, release.ground.2);
    let stretched = client::logic::order_feedback::dragged(at, release_at);
    let cmd = orders::release_brush(
        &selected,
        at,
        press.attack,
        press.use_stretch_radius,
        stretched,
        || {
            // Цель ПКМ ищется ТЕМ ЖЕ лучом, что и цель курсора: сперва меши сцены
            // (`GameObjectRayCastMouseRay`), и только если луч не взял ничего —
            // круг по точке на земле. Иначе приказ видел бы дерево ЗА зданием,
            // тогда как курсор видит здание (точка на земле для мыши на крыше
            // лежит в 1.6·h тайла за ним).
            let pick = picks.along(release, &fow.fow, &game.buildings, |owner, x, y| {
                fow.shows(owner, x, y)
            });
            orders::rmb_world_command(
                &selected,
                &game.units,
                &game.buildings,
                &game.nodes,
                &game.teams,
                side,
                release,
                false,
                &*fow,
                &game.kill,
                &game.peasants,
                pick.node(),
                pick.building(),
            )
        },
    );
    if let Some(cmd) = cmd {
        let cmd = if let Some(world) = net.world() {
            client::logic::naval::water_order(&world.map, &game.units, cmd)
        } else {
            cmd
        };
        let goal_at = if matches!(cmd, Command::Move { .. } | Command::Landing { .. }) {
            at
        } else {
            release_at
        };
        let verb = rmb_verb(&cmd);
        // Маркер «идти сюда» — только за приказом по ЗЕМЛЕ и без Shift
        // (onmousedown.inc:863-871). Точка — ТОЧКА НАЖАТИЯ, а не место, где
        // встанут юниты: оригинал запоминает её на `RButton` (:617-624) и
        // ставит стрелку туда же на `RButtonUp` (:869).
        //
        // Протяжка дальше радиуса — это ветка `res > 0` целиком, даже если под
        // точкой нажатия был объект: приказ стал «идти на землю», значит и
        // стрелка есть.
        let ground = stretched
            || orders::spawns_move_arrow(
                &cmd,
                &game.units,
                &game.buildings,
                &game.nodes,
                press.ray,
                shift,
                &*fow,
            );
        let arrow = ground && !shift && matches!(cmd, Command::Move { .. });
        // Shift — приказ в ХВОСТ очереди (`Command::Enqueue`, 12 слотов).
        let commands = press.commands(cmd, &game.units, &game.squads, release_at, shift);
        if commands.is_empty() {
            return; // Отказ кисти: без отправки, стрелки и смены режима.
        }
        if arrow {
            markers.move_arrow(at);
        }
        let queued = matches!(commands.first(), Some(Command::Enqueue { .. }));
        net.send_commands(commands);
        let line = format!(
            "{}{verb} x{} -> ({:.0},{:.0})",
            if queued { "queue " } else { "" },
            selected.len(),
            goal_at.0,
            goal_at.1
        );
        // В редакторе диагностическая строка HUD скрыта.
        debug!(target: "orders", "{line}");
        game.push_log(line);
    }
    // Режим атаки по земле гаснет ПОСЛЕ приказа, и только если не зажаты Shift
    // или Ctrl (`onmousedown.inc:863-867`): с ними можно раздать несколько
    // attack-move подряд, не нажимая `A` заново.
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    if !shift && !ctrl {
        modes.attack = false;
    }
}

fn rmb_verb(cmd: &Command) -> &'static str {
    match cmd {
        Command::Move { attack: true, .. } => "attack-move",
        Command::Gather { .. } => "gather",
        Command::Build { .. } => "build",
        Command::Repair { .. } => "repair",
        Command::GoInside { .. } => "goinside",
        Command::Board { .. } => "board",
        Command::Landing { .. } => "landing",
        Command::Attack {
            target: sim::Target::Building(_),
            ..
        } => "attack building",
        Command::Attack { .. } => "attack",
        _ => "move",
    }
}

/// Луч мыши: глаз камеры плюс точка на земле — то, чем стреляет
/// `_control_GetUnitUnderCursor` (`control.script:170-172`). Пик юнита идёт
/// против КОРОБКИ (`:184`), поэтому одной точки на земле ему мало.
pub(crate) fn cursor_ray(
    windows: &Query<&Window>,
    cam: &Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    game: &Game,
) -> Option<client::logic::pick::Ray> {
    let c = windows.single().ok()?.cursor_position()?;
    let (camera, cam_tf) = cam.single().ok()?;
    game.terrain.ray(camera, cam_tf, c)
}

pub(crate) fn cursor_world(
    windows: &Query<&Window>,
    cam: &Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    game: &Game,
) -> Option<(f32, f32)> {
    let ray = cursor_ray(windows, cam, game)?;
    Some((ray.ground.0, ray.ground.2))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modal_input_app() -> App {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<crate::settings::SettingsStore>()
            .init_resource::<crate::settings::SettingsScreen>()
            .init_resource::<crate::pause::trade::Dialog>()
            .init_resource::<crate::pause::PauseRes>()
            .init_resource::<crate::stats_flow::StatsFlow>()
            .init_resource::<crate::hud::BannerRes>()
            .init_resource::<crate::minimap::MinimapRes>()
            .init_resource::<crate::resbar::UiHover>()
            .init_resource::<crate::unitpanel::PanelRes>()
            .init_resource::<OrderModes>()
            .init_resource::<SelRes>()
            .init_resource::<FiredShortcuts>()
            .init_resource::<crate::order_feedback::OrderBrush>()
            .insert_resource(Game::new())
            .add_systems(PreUpdate, shortcuts)
            .add_systems(
                Update,
                (
                    crate::game_input_gate(),
                    crate::pause::toggle,
                    crate::game_modal_input_gate(),
                )
                    .chain(),
            );
        app
    }

    fn start_modal_test_gestures(app: &mut App) {
        let world = app.world_mut();
        let mut rubber = select::Rubber::default();
        rubber.motion((0.0, 0.0), Some((0.0, 0.0)), 0.005, false, &[]);
        rubber.motion((30.0, 30.0), Some((1.0, 1.0)), 0.005, false, &[]);
        assert!(rubber.active());
        world.resource_mut::<SelRes>().drag = Some(Drag {
            from: Vec2::ZERO,
            rubber,
            double: false,
        });
        world
            .resource_mut::<crate::order_feedback::OrderBrush>()
            .start(crate::order_feedback::Press {
                at: (1.0, 1.0),
                ray: client::logic::pick::Ray::vertical((1.0, 1.0)),
                map_size: (64.0, 64.0),
                use_stretch_radius: false,
                attack: false,
                dir_lock: false,
                locked_front: None,
            });
        let mut buttons = world.resource_mut::<ButtonInput<MouseButton>>();
        buttons.press(MouseButton::Left);
        buttons.press(MouseButton::Right);
    }

    fn assert_modal_gestures_cancelled(app: &App) {
        assert!(app.world().resource::<SelRes>().drag.is_none());
        assert!(!app
            .world()
            .resource::<crate::order_feedback::OrderBrush>()
            .is_active());
        assert!(app.world().resource::<crate::resbar::UiHover>().over);
    }

    #[test]
    fn modal_minimap_hotkey_respects_open_and_close_frames() {
        for key in [KeyCode::Escape, KeyCode::F10] {
            let mut app = modal_input_app();
            let visible = app.world().resource::<crate::minimap::MinimapRes>().visible;
            for open in [true, false] {
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .press(key);
                app.update();
                {
                    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                    keys.clear();
                    keys.release(key);
                    keys.press(KeyCode::AltLeft);
                    keys.press(KeyCode::KeyM);
                }
                app.update();
                assert_eq!(app.world().resource::<crate::pause::PauseRes>().open, open);
                assert!(app
                    .world()
                    .resource::<FiredShortcuts>()
                    .iter()
                    .any(|a| a == hotkeys::Action::Minimap));
                assert_eq!(
                    app.world().resource::<crate::minimap::MinimapRes>().visible,
                    visible
                );
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .reset_all();
                app.update();
            }
            {
                let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                keys.press(KeyCode::AltLeft);
                keys.press(KeyCode::KeyM);
            }
            app.update();
            assert_ne!(
                app.world().resource::<crate::minimap::MinimapRes>().visible,
                visible
            );
        }
    }

    #[test]
    fn modal_simultaneous_menu_keys_transition_once() {
        for active in [false, true] {
            let mut app = modal_input_app();
            for open in [true, false] {
                if active && open {
                    app.world_mut().resource_mut::<OrderModes>().guard = true;
                }
                {
                    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                    keys.press(KeyCode::Escape);
                    keys.press(KeyCode::F10);
                }
                app.update();
                start_modal_test_gestures(&mut app);
                {
                    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                    keys.clear();
                    keys.release(KeyCode::Escape);
                    keys.release(KeyCode::F10);
                    keys.press(KeyCode::AltLeft);
                    keys.press(KeyCode::KeyM);
                }
                app.update();
                assert_eq!(app.world().resource::<crate::pause::PauseRes>().open, open);
                assert!(!app.world().resource::<OrderModes>().any());
                assert_modal_gestures_cancelled(&app);
                assert!(app.world().resource::<crate::resbar::UiHover>().modal);
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .reset_all();
                app.update();
            }
        }
    }

    #[test]
    fn modal_escape_consumes_one_entry_but_preserves_pause_action() {
        for active in [false, true] {
            let mut app = modal_input_app();
            let world = app.world_mut();
            world.init_resource::<crate::replay_menu::Watching>();
            world.resource_mut::<crate::replay_menu::Watching>().manual = !active;
            world.resource_mut::<OrderModes>().guard = active;
            world
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::Escape);
            app.update();
            // A duplicate menu entry must be consumed even when the first
            // Escape only cancels a mode or clears manual pause.
            app.add_systems(
                PreUpdate,
                (|mut fired: ResMut<FiredShortcuts>| {
                    if fired.iter().any(|a| a == Action::Escape) {
                        fired.emulate(Action::Escape);
                    }
                })
                .after(shortcuts),
            );
            {
                let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                keys.clear();
                keys.release(KeyCode::Escape);
                keys.press(KeyCode::Pause);
            }
            app.update();
            let world = app.world();
            assert!(world
                .resource::<FiredShortcuts>()
                .iter()
                .any(|a| a == Action::Pause));
            assert_eq!(
                world
                    .resource::<FiredShortcuts>()
                    .iter()
                    .filter(|&a| a == Action::Escape)
                    .count(),
                2
            );
            assert!(!world.resource::<OrderModes>().any());
            assert!(!world.resource::<crate::pause::PauseRes>().open);
            assert!(world.resource::<crate::replay_menu::Watching>().manual);
        }
    }

    #[test]
    fn modal_minimap_hotkey_preserves_outcome_and_other_masks() {
        use bevy::ecs::system::RunSystemOnce;

        let press_minimap = |app: &mut App| {
            {
                let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                keys.press(KeyCode::AltLeft);
                keys.press(KeyCode::KeyM);
            }
            app.update();
            assert!(app
                .world()
                .resource::<FiredShortcuts>()
                .iter()
                .any(|a| a == Action::Minimap));
            assert!(app.world().resource::<crate::resbar::UiHover>().modal);
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .reset_all();
            app.update();
        };
        for mask in 0..3 {
            let mut app = modal_input_app();
            let world = app.world_mut();
            match mask {
                0 => world.resource_mut::<crate::settings::SettingsScreen>().open = true,
                1 => world.resource_mut::<crate::stats_flow::StatsFlow>().open = true,
                2 => world
                    .resource_mut::<crate::pause::trade::Dialog>()
                    .set_open_for_test(true),
                _ => unreachable!(),
            }
            let visible = world.resource::<crate::minimap::MinimapRes>().visible;
            press_minimap(&mut app);
            assert_eq!(
                app.world().resource::<crate::minimap::MinimapRes>().visible,
                visible
            );
        }

        let mut app = modal_input_app();
        {
            let mut game = app.world_mut().resource_mut::<Game>();
            game.side = Some(2);
            game.stage = sim::MatchStage::Running;
            game.victory = sim::Victory::Lose;
        }
        app.world_mut()
            .run_system_once(crate::hud::outcome_pause)
            .unwrap();
        let visible = app.world().resource::<crate::minimap::MinimapRes>().visible;
        press_minimap(&mut app);
        assert_ne!(
            app.world().resource::<crate::minimap::MinimapRes>().visible,
            visible
        );
        press_minimap(&mut app);
        assert_eq!(
            app.world().resource::<crate::minimap::MinimapRes>().visible,
            visible
        );
    }

    #[test]
    fn modal_world_gate_captures_open_close_and_held_mouse() {
        for key in [KeyCode::Escape, KeyCode::F10] {
            let mut app = modal_input_app();
            start_modal_test_gestures(&mut app);
            for open in [true, false] {
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .press(key);
                app.update();
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .release(key);
                app.update();
                assert_eq!(app.world().resource::<crate::pause::PauseRes>().open, open);
                assert!(app.world().resource::<crate::resbar::UiHover>().modal);
                assert_modal_gestures_cancelled(&app);
            }
            app.update();
            assert!(!app.world().resource::<crate::resbar::UiHover>().modal);
            assert_modal_gestures_cancelled(&app);
            for button in [MouseButton::Left, MouseButton::Right] {
                let mut buttons = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
                buttons.clear();
                buttons.release(button);
                app.update();
                assert_modal_gestures_cancelled(&app);
            }
            app.world_mut()
                .resource_mut::<ButtonInput<MouseButton>>()
                .clear();
            app.update();
            assert!(!app.world().resource::<crate::resbar::UiHover>().over);
        }
    }

    #[test]
    fn modal_world_gate_captures_crossed_mouse_gestures() {
        for (first, second) in [
            (MouseButton::Left, MouseButton::Right),
            (MouseButton::Right, MouseButton::Left),
        ] {
            for simultaneous in [false, true] {
                let mut app = modal_input_app();
                app.world_mut()
                    .resource_mut::<crate::pause::PauseRes>()
                    .open = true;
                app.world_mut()
                    .resource_mut::<ButtonInput<MouseButton>>()
                    .press(first);
                app.update();
                app.world_mut()
                    .resource_mut::<crate::pause::PauseRes>()
                    .open = false;
                app.world_mut()
                    .resource_mut::<ButtonInput<MouseButton>>()
                    .clear();
                app.update();
                assert!(!app.world().resource::<crate::resbar::UiHover>().modal);
                assert_modal_gestures_cancelled(&app);

                {
                    let mut buttons = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
                    buttons.press(second);
                    if simultaneous {
                        buttons.release(first);
                    }
                }
                app.update();
                assert_modal_gestures_cancelled(&app);
                if !simultaneous {
                    let mut buttons = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
                    buttons.clear();
                    buttons.release(first);
                    app.update();
                    assert_modal_gestures_cancelled(&app);
                }

                app.world_mut()
                    .resource_mut::<ButtonInput<MouseButton>>()
                    .clear();
                app.update();
                assert_modal_gestures_cancelled(&app);
                app.world_mut()
                    .resource_mut::<ButtonInput<MouseButton>>()
                    .release(second);
                app.update();
                assert_modal_gestures_cancelled(&app);
                app.world_mut()
                    .resource_mut::<ButtonInput<MouseButton>>()
                    .clear();
                app.update();
                assert!(!app.world().resource::<crate::resbar::UiHover>().over);
            }
        }
    }

    #[test]
    fn modal_world_gate_cancels_brush_when_statistics_owns_input() {
        let mut app = modal_input_app();
        start_modal_test_gestures(&mut app);
        app.world_mut()
            .resource_mut::<crate::stats_flow::StatsFlow>()
            .open = true;
        app.update();
        assert!(app.world().resource::<crate::resbar::UiHover>().modal);
        assert_modal_gestures_cancelled(&app);
    }

    #[test]
    fn modal_world_gate_cancels_brush_when_outcome_owns_input() {
        use bevy::ecs::system::RunSystemOnce;

        let mut app = modal_input_app();
        {
            let mut game = app.world_mut().resource_mut::<Game>();
            game.side = Some(2);
            game.stage = sim::MatchStage::Running;
            game.victory = sim::Victory::Lose;
        }
        app.world_mut()
            .run_system_once(crate::hud::outcome_pause)
            .unwrap();
        start_modal_test_gestures(&mut app);
        app.update();
        assert!(app.world().resource::<crate::resbar::UiHover>().modal);
        assert_modal_gestures_cancelled(&app);
    }

    fn id(index: u32) -> UnitId {
        UnitId {
            index,
            generation: 0,
        }
    }

    #[test]
    fn rmb_log_distinguishes_move_and_entry() {
        let cmd = Command::Move {
            units: vec![id(0)],
            goal: sim::V2::ZERO,
            attack: false,
            dir: sim::V2::ZERO,
        };
        assert_eq!(rmb_verb(&cmd), "move");
        let enter = Command::GoInside {
            units: vec![id(0)],
            target: sim::BuildingId {
                index: 0,
                generation: 0,
            },
        };
        assert_eq!(rmb_verb(&enter), "goinside");
    }

    #[test]
    fn bulk_selection_expands_a_squad_after_filtering_candidates() {
        let mut w = sim::World::new(1, sim::Map::open(64, 64), sim::scenario::m1_classes());
        let [free, member, busy] = [10, 11, 12].map(|x| {
            w.spawn(
                0,
                0,
                sim::V2::new(sim::Fx::from_num(x), sim::Fx::from_num(10)),
            )
        });
        let mut game = Game::new();
        game.class_sids = vec!["peasant".into()];
        game.units = client::logic::view_units(&w);
        game.units[0].idle = true;
        game.units[1].idle = true;
        game.units[1].squad = Some(0);
        game.units[2].idle = false;
        game.units[2].squad = Some(0);

        let mut sel = SelRes::default();
        sel.select_peasants(&game, 0, false);
        assert_eq!(sel.current, [free, member, busy]);
        assert_eq!(
            sel.highlighted_units().collect::<Vec<_>>(),
            [free, member, busy]
        );
        sel.select_peasants(&game, 0, true);
        assert_eq!(
            selected_valid(&sel.current, &game.units),
            [free, member, busy]
        );
        assert_eq!(
            sel.highlighted_units().collect::<Vec<_>>(),
            [free, member, busy]
        );
        sel.select_all(&game, 0, true);
        assert!(sel.current.is_empty());
        assert_eq!(sel.highlighted_units().count(), 0);
        // Смешанный отряд раскрывается через одного прошедшего военного.
        game.units[2].class = 1;
        sel.select_all(&game, 0, true);
        assert_eq!(sel.current, [member, busy]);
        sel.select_all(&game, 0, false);
        assert_eq!(sel.current, [free, member, busy]);
        assert_eq!(sel.highlighted_units().count(), 3);
        sel.select_peasants(&game, 0, false);
        apply_click(&mut sel, select::ClickResult::Clear);
        assert_eq!(sel.highlighted_units().count(), 0);
    }

    #[test]
    fn empty_select_all_clears_orders_but_keeps_foreign_highlights() {
        let mut w = sim::World::new(1, sim::Map::open(64, 64), sim::scenario::m1_classes());
        let captured = w.spawn(
            1,
            0,
            sim::V2::new(sim::Fx::from_num(10), sim::Fx::from_num(10)),
        );
        let mut game = Game::new();
        game.units = client::logic::view_units(&w);
        let mut sel = SelRes::default();
        sel.current.push(captured);
        sel.buildings.push(sim::BuildingId {
            index: 0,
            generation: 0,
        });
        for military in [false, true] {
            sel.select_all(&game, 0, military);
            assert!(sel.current.is_empty() && sel.buildings.is_empty());
            assert_eq!(sel.highlighted_units().collect::<Vec<_>>(), [captured]);
        }
        // Чужой неохраняющий участвует в определении категории до проверки
        // владельца (control.script:382–400, onselection.inc:12–16,43–53).
        let guard = w.spawn(
            0,
            0,
            sim::V2::new(sim::Fx::from_num(11), sim::Fx::from_num(10)),
        );
        game.units = client::logic::view_units(&w);
        game.units[guard.index as usize].guarding = true;
        sel.select_all(&game, 0, false);
        assert!(sel.current.is_empty());
        assert_eq!(sel.highlighted_units().collect::<Vec<_>>(), [captured]);
        sel.select_peasants(&game, 0, false);
        assert_eq!(sel.highlighted_units().count(), 0);
        sel.select_all(&game, 0, false);
        assert_eq!(sel.current, [guard]);
    }

    #[test]
    fn builtin_keys_reach_the_game_from_physical_keys() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<FiredShortcuts>()
            .init_resource::<crate::settings::SettingsStore>()
            .add_systems(Update, shortcuts);
        let codes = [
            KeyCode::Space,
            KeyCode::Delete,
            KeyCode::Home,
            KeyCode::PageUp,
            KeyCode::PageDown,
            KeyCode::Digit0,
            KeyCode::Digit1,
            KeyCode::Digit2,
            KeyCode::Digit3,
            KeyCode::Digit4,
            KeyCode::Digit5,
            KeyCode::Digit6,
            KeyCode::Digit7,
            KeyCode::Digit8,
            KeyCode::Digit9,
        ];
        for (index, code) in codes.into_iter().enumerate() {
            for mask in 0..8 {
                let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                for (bit, modifier) in [
                    (1, KeyCode::ControlRight),
                    (2, KeyCode::ShiftLeft),
                    (4, KeyCode::AltRight),
                ] {
                    if mask & bit != 0 {
                        keys.press(modifier);
                    }
                }
                keys.press(code);
                app.update();
                let fired = app.world().resource::<FiredShortcuts>();
                use hotkeys::GroupOp;
                let expected = match (index, mask) {
                    (0, 0) => Some(Action::CenterSelection),
                    (1, 0) => Some(Action::Demolish),
                    (2, 0 | 1) => Some(Action::Home { instant: mask == 1 }),
                    (3, 0) => Some(Action::PageUp),
                    (3, 1) => Some(Action::FocusUp),
                    (4, 0) => Some(Action::PageDown),
                    (4, 1) => Some(Action::FocusDown),
                    (5.., 0) => Some(Action::Group(index - 5, GroupOp::Recall)),
                    (5.., 1) => Some(Action::Group(index - 5, GroupOp::Replace)),
                    (5.., 2) => Some(Action::Group(index - 5, GroupOp::Append)),
                    _ => None,
                };
                assert!(fired.iter().eq(expected), "{code:?} mask={mask}");
                assert_eq!(fired.page_up, expected == Some(Action::PageUp));
                assert_eq!(fired.page_down, expected == Some(Action::PageDown));
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .reset_all();
                app.update();
                assert!(app.world().resource::<FiredShortcuts>().iter().eq((expected
                    == Some(Action::CenterSelection))
                .then_some(Action::ReleaseSpace)));
            }
        }
    }

    #[test]
    fn shift_appends_to_group_without_changing_selection() {
        let mut w = sim::World::new(1, sim::Map::open(64, 64), sim::scenario::m1_classes());
        let [a, b] = [10, 11].map(|x| {
            w.spawn(
                0,
                0,
                sim::V2::new(sim::Fx::from_num(x), sim::Fx::from_num(10)),
            )
        });
        let mut game = Game::new();
        game.units = client::logic::view_units(&w);
        let mut sel = SelRes::default();
        let mut rig = CamRig::default();
        let mut sc = hotkeys::Shortcuts::default();
        let mut press = |sel: &mut SelRes, ctrl, shift| {
            let mods = hotkeys::Mods::new(ctrl, shift, false);
            for action in sc.tick(&|k| k == hotkeys::Key::Digit3, mods, false) {
                if let Action::Group(n, op) = action {
                    control_group(sel, &game, 0, n, op, 1.0, &mut rig);
                }
            }
            sc.tick(&|_| false, mods, false);
        };
        sel.current = vec![a];
        press(&mut sel, true, false);
        sel.current = vec![b];
        press(&mut sel, false, true);
        press(&mut sel, false, true);
        assert_eq!(sel.current, [b]);
        assert_eq!(sel.groups.recall(3, &game.units), [a, b]);
        press(&mut sel, false, false);
        assert_eq!(sel.current, [a, b]);
        sel.current.clear();
        press(&mut sel, true, false);
        sel.current.push(a);
        sel.buildings.push(sim::BuildingId {
            index: 0,
            generation: 0,
        });
        press(&mut sel, false, false);
        assert!(sel.current.is_empty() && sel.buildings.is_empty());
    }

    fn group_scene() -> Game {
        use sim::building::{BuildingClass, Footprint};
        let mut w = sim::World::new(1, sim::Map::open(64, 64), sim::scenario::m1_classes())
            .with_building_classes(vec![BuildingClass::simple(
                "house",
                100,
                Footprint::rect(3, 4),
            )]);
        let at = |x: i32, y: i32| sim::V2::new(sim::Fx::from_num(x), sim::Fx::from_num(y));
        w.spawn(0, 0, at(9, 12));
        w.spawn(0, 0, at(12, 15));
        w.place_building_forced(0, 0, at(42, 36)).unwrap();
        let mut game = Game::new();
        game.units = client::logic::view_units(&w);
        game.buildings = client::logic::view_buildings(&w);
        // Точные средние как для двух, так и для трёх объектов, независимо
        // от привязки постройки к сетке. Центр маски смещён от якоря.
        game.buildings[0].x = 42.0;
        game.buildings[0].y = 36.0;
        game.buildings[0].max_x += 4.0;
        game
    }

    #[test]
    fn double_group_centers_on_saved_objects_before_selection_filter() {
        use hotkeys::GroupOp::{Append, Recall, Replace};
        let game = group_scene();
        let mut sel = SelRes::default();
        let mut rig = CamRig::default();
        rig.height = 40.0;
        rig.glide_to_timed(Vec2::ONE, 1.5);
        sel.current.push(game.units[0].id);
        control_group(&mut sel, &game, 0, 3, Replace, 0.0, &mut rig);
        sel.current.clear();
        sel.buildings.push(game.buildings[0].id);
        for t in [0.1, 0.2] {
            control_group(&mut sel, &game, 0, 3, Append, t, &mut rig);
        }
        control_group(&mut sel, &game, 0, 3, Recall, 1.0, &mut rig);
        assert_eq!(sel.current, [game.units[0].id]);
        assert!(sel.buildings.is_empty());
        assert_eq!(rig.focus, Vec2::ZERO);
        assert_eq!(rig.glide, Some(Vec2::ONE));
        control_group(&mut sel, &game, 0, 3, Recall, 1.25, &mut rig);
        assert_eq!(rig.focus, Vec2::new(25.5, 24.0));
        assert_eq!(rig.height, 40.0);
        assert_eq!((rig.glide, rig.glide_left), (None, None));

        // Обычная команда центра следует за видимым выделением.
        center_selection(&sel, &game, &mut rig);
        assert_eq!(rig.focus, Vec2::new(9.0, 12.0));
        sel.groups.append(3, &[game.units[1].id], &[]);
        control_group(&mut sel, &game, 0, 3, Recall, 2.0, &mut rig);
        control_group(&mut sel, &game, 0, 3, Recall, 2.25, &mut rig);
        assert_eq!(rig.focus, Vec2::new(21.0, 21.0));
    }

    #[test]
    fn double_group_excludes_inaccessible_objects_and_new_squad_members() {
        use hotkeys::GroupOp::Recall;
        let mut game = group_scene();
        let mut sel = SelRes::default();
        let mut rig = CamRig::default();
        let [a, b] = [game.units[0].id, game.units[1].id];
        let house = game.buildings[0].id;
        sel.groups.store(1, &[a]);
        sel.groups.append(2, &[a, b], &[house]);
        game.units[0].squad = Some(1);
        game.units[1].squad = Some(1);
        control_group(&mut sel, &game, 0, 2, Recall, 0.0, &mut rig);
        control_group(&mut sel, &game, 0, 1, Recall, 0.1, &mut rig);
        assert_eq!(rig.focus, Vec2::ZERO);
        control_group(&mut sel, &game, 0, 1, Recall, 0.2, &mut rig);
        assert_eq!(sel.current, [a, b]);
        assert_eq!(rig.focus, Vec2::new(9.0, 12.0));

        game.units[0].hidden = true;
        game.units[1].owner = 1;
        control_group(&mut sel, &game, 0, 2, Recall, 0.3, &mut rig);
        control_group(&mut sel, &game, 0, 2, Recall, 0.4, &mut rig);
        assert_eq!(rig.focus, Vec2::new(42.0, 36.0));
        game.units[0].alive = false;
        game.units[1].id.generation += 1;
        game.buildings[0].id.generation += 1;
        rig.focus = Vec2::ONE;
        control_group(&mut sel, &game, 0, 2, Recall, 0.5, &mut rig);
        assert!(sel.current.is_empty() && sel.buildings.is_empty());
        assert_eq!(rig.focus, Vec2::ONE);
    }

    /// Клавиатурные хоткеи выделения гейтятся МОДАЛЬНОСТЬЮ, а не наведением на
    /// HUD: у оригинала шорткат перехватывает только видимый элемент с
    /// `PressState` (`onshortcut.inc:157-191`), курсор в этом решении не
    /// участвует вовсе. Мышь при этом по-прежнему гасится `hover.over`.
    ///
    /// Z — исключение даже из модальности: это ПОЛЬЗОВАТЕЛЬСКИЙ хоткей
    /// (`registershortcuts.inc:217`, `tag = -1`), а барьер стоит под условием
    /// `tag <> -1` и до него не добирается. Поэтому Z обязан лежать ВНЕ
    /// `if !hover.modal`, но всё ещё ДО гейта мыши.
    #[test]
    fn hotkeys_are_gated_by_modality_not_by_hover() {
        // CRLF: в рабочем дереве файл лежит с \r\n (`core.autocrlf = true`,
        // `.gitattributes` нет), а образцы разбора ниже писаны через \n —
        // без нормализации `split` вернул бы весь файл одним куском, и
        // сторож молча перестал бы сторожить.
        let src = include_str!("input.rs").replace("\r\n", "\n");
        let body = src
            .split("pub fn select_system(")
            .nth(1)
            .expect("система выделения на месте");
        let keys = body.find("if !hover.modal {").expect("гейт клавиатуры");
        let digits = body.find("Action::Group(n, op)").expect("хоткеи групп");
        let space = body.find("Action::CenterSelection").expect("Space");
        let z = body.find("for act in fired.iter()").expect("раскладка");
        let mouse = body.find("if mouse_to_ui {").expect("гейт мыши");
        assert!(keys < digits && keys < space, "гейт до цифр и Space");
        assert!(
            digits < mouse && space < mouse && z < mouse,
            "хоткеи обязаны отработать ДО гейта мыши"
        );
        // Раскладка вне модального блока: он начинается на `if !hover.modal` и
        // заканчивается ПЕРЕД ней — между ними только цифры и Space.
        let modal_block = &body[keys..z];
        assert!(
            modal_block.contains("Action::CenterSelection")
                && modal_block.contains("Action::Group")
                && modal_block.contains("Action::Demolish"),
            "цифры и Space обязаны остаться под модальным гейтом"
        );
        assert!(
            modal_block.contains("\n    }\n"),
            "модальный блок обязан ЗАКРЫТЬСЯ до Z (`tag = -1` барьер не ловит)"
        );
    }

    /// Призрак постройки, режим стены и палитра редактора — гейт МЫШИ, а не
    /// клавиатуры: у оригинала барьер шортката ловит только видимый элемент с
    /// `PressState` (`onshortcut.inc:157-191`), а призрак — кисть курсора, не
    /// элемент. Значит вызов группы при взятом призраке обязан работать.
    #[test]
    fn ghost_and_editor_gate_the_mouse_only() {
        // Ничего не мешает — мир получает и мышь, и клавиатуру.
        assert!(!mouse_goes_to_ui(false, false, false, false));
        // Курсор над HUD — мышь интерфейсу...
        assert!(mouse_goes_to_ui(true, false, false, false));
        // ...но УЖЕ натянутая рамка тянется и над панелью (onmousemove.inc:5-30).
        assert!(!mouse_goes_to_ui(true, true, false, false));
        // Призрак/стена и палитра редактора — мышь их, и рамку они не щадят.
        assert!(mouse_goes_to_ui(false, false, true, false), "призрак");
        assert!(
            mouse_goes_to_ui(false, true, true, false),
            "призрак > рамки"
        );
        assert!(mouse_goes_to_ui(false, false, false, true), "палитра");
        assert!(
            mouse_goes_to_ui(false, true, false, true),
            "палитра > рамки"
        );

        // И порядок в системе: единственное упоминание призрака и редактора —
        // вычисление флага ВЫШЕ хоткеев, а сам гейт — НИЖЕ них. Ранних
        // `return` по этим причинам в системе больше нет.
        // CRLF: в рабочем дереве файл лежит с \r\n (`core.autocrlf = true`,
        // `.gitattributes` нет), а образцы разбора ниже писаны через \n —
        // без нормализации `split` вернул бы весь файл одним куском, и
        // сторож молча перестал бы сторожить.
        let src = include_str!("input.rs").replace("\r\n", "\n");
        // Тело ровно одной системы: от заголовка до её закрывающей скобки в
        // нулевой колонке (у соседки `orders_system` гейты свои).
        let body = src
            .split("pub fn select_system(")
            .nth(1)
            .expect("система выделения на месте")
            .split("\n}\n")
            .next()
            .expect("система закрыта");
        assert_eq!(
            body.matches("panel.placing").count(),
            1,
            "призрак упоминается только в флаге мыши"
        );
        assert_eq!(
            body.matches("e.blocks_selection()").count(),
            1,
            "редактор упоминается только в флаге мыши"
        );
        let flag = body.find("let mouse_to_ui =").expect("флаг мыши");
        let digits = body.find("Action::Group(n, op)").expect("цифры");
        let gate = body.find("if mouse_to_ui {").expect("гейт мыши");
        let placing = body.find("panel.placing").expect("призрак");
        let editor = body.find("e.blocks_selection()").expect("редактор");
        assert!(flag < digits && digits < gate, "гейт мыши — после хоткеев");
        assert!(
            flag < placing && placing < digits && flag < editor && editor < digits,
            "призрак и редактор живут ВНУТРИ вычисления флага"
        );
    }

    /// Тот же класс у системы ПРИКАЗОВ: наведение на HUD, призрак постройки,
    /// режим стены и палитра редактора — гейт МЫШИ. Клавиатуру они не глушат,
    /// потому что S/G/A у оригинала — пользовательские хоткеи `hotkeys.cfg`
    /// (`unit|standground`, `unit|guard`, `unit|attack`), а те регистрируются с
    /// `tag = -1` (`registershortcuts.inc:214-219`) и барьер видимого элемента
    /// (`onshortcut.inc:157-191`, условие `tag <> -1`) до них не доходит.
    #[test]
    fn ghost_and_panel_gate_the_orders_mouse_only() {
        // Ничего не мешает — мир получает и мышь, и клавиатуру.
        assert!(!orders_mouse_to_ui(false, false, false));
        // Каждая из трёх причин по отдельности уводит МЫШЬ интерфейсу.
        assert!(orders_mouse_to_ui(true, false, false), "курсор над HUD");
        assert!(orders_mouse_to_ui(false, true, false), "палитра редактора");
        assert!(orders_mouse_to_ui(false, false, true), "призрак/стена");
    }

    /// Порядок гейтов внутри [`orders_system`]: флаг мыши считается в голове,
    /// вся раскладка `hotkeys.cfg` отрабатывает ДО него, а сам гейт и мышиная
    /// часть — после. Ранних `return` по наведению, призраку и редактору в
    /// системе больше нет (они и съедали клавиатуру).
    #[test]
    fn orders_keyboard_runs_before_the_mouse_gate() {
        // CRLF: в рабочем дереве файл лежит с \r\n (`core.autocrlf = true`,
        // `.gitattributes` нет), а образцы разбора ниже писаны через \n —
        // без нормализации `split` вернул бы весь файл одним куском, и
        // сторож молча перестал бы сторожить.
        let src = include_str!("input.rs").replace("\r\n", "\n");
        let body = src
            .split("pub fn orders_system(")
            .nth(1)
            .expect("система приказов на месте")
            .split("\n}\n")
            .next()
            .expect("система закрыта");
        for needle in ["hover.over", "panel.placing", "rmb_consumed"] {
            assert_eq!(
                body.matches(needle).count(),
                1,
                "`{needle}` упоминается только в флаге мыши"
            );
        }
        let flag = body.find("let mouse_to_ui =").expect("флаг мыши");
        let gate = body.find("if mouse_to_ui {").expect("гейт мыши");
        let layout = body
            .find("for act in fired.iter()")
            .expect("разбор раскладки");
        let btns = body.find("hotkeys::buttons(").expect("гейт кнопок панели");
        let rally = body.find("rally_command").expect("точка сбора");
        let rmb = body
            .find("buttons.just_pressed(MouseButton::Right)")
            .expect("ПКМ");
        for (name, at) in [
            ("раскладка", layout),
            ("гейт кнопок", btns),
            ("hover.over", body.find("hover.over").expect("наведение")),
            (
                "panel.placing",
                body.find("panel.placing").expect("призрак"),
            ),
        ] {
            assert!(flag < at, "`{name}` обязан быть ниже вычисления флага");
        }
        assert!(
            btns < layout,
            "видимость кнопок считается ДО разбора клавиш — это её гейт"
        );
        assert!(layout < gate, "клавиатура обязана отработать ДО гейта мыши");
        assert!(
            gate < rally && gate < rmb,
            "точка сбора и ПКМ — мышь, им место ПОСЛЕ гейта"
        );
        // Единственный ранний выход выше клавиатуры — `bProcess` оригинала
        // (`onshortcut.inc:195`): наблюдатель не отдаёт приказов ни мышью, ни
        // клавиатурой.
        let head = &body[..layout];
        assert_eq!(
            head.matches("return;").count(),
            1,
            "выше клавиатуры остаётся ровно один return — гейт наблюдателя"
        );
        assert!(
            head.contains("game.play_side()"),
            "и это именно play_side (`bProcess`)"
        );
    }

    /// Кирпич N-C22: тракт `R` целиком — клавиша в раскладке, вход в режим
    /// ВЫШЕ гейта мыши (то есть призрак постройки и палитра редактора его не
    /// съедают), ЛКМ-приказ ниже охраны, отмена по ПКМ и по Escape.
    ///
    /// Проверка структурная по той же причине, что у соседей: ветки живут
    /// внутри систем Bevy, а собрать `World` + окно + камеру в юнит-тесте
    /// дороже, чем польза. Содержательные половины проверены чисто:
    /// [`client::logic::hotkeys::can_attack_point`] (гейт артиллерии),
    /// [`client::logic::orders::attack_point_command`] (точка и Shift),
    /// [`OrderModes`] (что гаснет).
    #[test]
    fn attack_point_mode_is_wired_from_key_to_order() {
        // Клавиша есть в переводе `KeyCode` → раскладка (hotkeys.cfg:120-123).
        assert!(
            LAYOUT_KEYS.contains(&(KeyCode::KeyR, hotkeys::Key::R)),
            "R обязана попасть в LAYOUT_KEYS, иначе хоткей не доедет"
        );
        assert!(hotkeys::actions(hotkeys::Key::R, hotkeys::Mods::default())
            .contains(&Action::AttackPoint));

        let src = include_str!("input.rs").replace("\r\n", "\n");
        let ord = src
            .split("pub fn orders_system(")
            .nth(1)
            .expect("система приказов")
            .split("\n}\n")
            .next()
            .expect("система закрыта");
        let key = ord
            .find("Action::AttackPoint => {")
            .expect("ветка клавиши R");
        let gate = ord.find("if mouse_to_ui {").expect("гейт мыши");
        // ГЛАВНОЕ: вход в режим — ДО гейта мыши. Иначе взятый призрак
        // постройки или палитра редактора съели бы клавишу (приём кирпичей
        // N-C10c/N-C10d), а у оригинала `unit|attackpoint` — пользовательский
        // хоткей с `tag = -1`, которого барьер `onshortcut.inc:157-191` не
        // ловит вовсе.
        assert!(key < gate, "R обязана отработать ДО гейта мыши");
        // И ни `panel.placing`, ни `hover.over` не стоят между флагом и
        // клавишей ранним `return`ом: единственный ранний выход выше — гейт
        // наблюдателя, это проверяет соседний тест.
        let order = ord
            .find("modes.attack_point && buttons.just_released(MouseButton::Left)")
            .expect("ЛКМ-приказ режима");
        let guard = ord
            .find("modes.guard && buttons.just_released(MouseButton::Left)")
            .expect("ЛКМ-приказ охраны");
        assert!(gate < order, "приказ — мышь, ему место ПОСЛЕ гейта");
        assert!(
            guard < order,
            "порядок веток оригинала: guard (:392) выше attackpoint (:413)"
        );
        let rally = ord.find("rally_command").expect("точка сбора");
        assert!(order < rally, "и выше веток ПКМ (точка сбора, жест)");
        // Приказ строится общей чистой функцией и уважает Shift. Проверка
        // разбита на три куска (была одна строка): с кирпича N-C110 в ветке две
        // команды — юнитам и постройкам, — и rustfmt разложил `if shift_down`
        // в блок. НАПРАВЛЕНИЕ условия при этом сохранено: `if shift_down {`,
        // а не «где-то рядом упомянут shift_down».
        let branch = &ord[order..rally];
        assert!(
            branch.contains("orders::attack_point_command(")
                && branch.contains("if shift_down {")
                && branch.contains("orders::queued(cmd)"),
            "точка и Shift — через logic::orders"
        );
        assert!(
            branch.contains("modes.attack_point = false;"),
            "режим гаснет на клике в любом случае (:431)"
        );
        // Курсор режима — `crArtillery` (doupdatecursor.inc:27-28).
        let cur = include_str!("cursors.rs").replace("\r\n", "\n");
        assert!(
            cur.contains("if modes.attack_point {") && cur.contains("break 'pick CR_ARTILLERY;"),
            "у режима обязан быть свой курсор"
        );
        // Escape/F10 гасят режим (`onshortcut.inc:870-872, 905-907`): у обоих
        // один писатель — `pause::cancel_modes`, и он зовёт `modes.cancel()`.
        let pause = include_str!("pause.rs").replace("\r\n", "\n");
        assert!(
            pause.contains("modes.cancel();"),
            "Escape/F10 гасят режимы через общий cancel_modes"
        );
    }

    /// Кирпич N-C110: `Ctrl+S` шлёт вторую команду — по выделенным ПОСТРОЙКАМ,
    /// и парный ей приказ обстрела точки постройке из клиента достижим.
    ///
    /// Наблюдаемое (башня перестаёт стрелять) проверено на живом мире в
    /// `client::logic::orders::stop_built_by_the_client_puts_out_the_towers_fire`;
    /// здесь — только проводка: что обе команды уходят ОДНИМ `send_commands`
    /// (значит одним тактом и в постоянном порядке — детерминизм) и что
    /// фильтра «только башня» на клиенте нет.
    #[test]
    fn stop_and_shelling_reach_the_buildings_of_the_selection() {
        let src = include_str!("input.rs").replace("\r\n", "\n");
        let ord = src
            .split("pub fn orders_system(")
            .nth(1)
            .expect("система приказов")
            .split("\n}\n")
            .next()
            .expect("система закрыта");

        // ---- Ctrl+S ----
        let at = ord.find("Action::Stop => {").expect("ветка Ctrl+S");
        let end = ord[at..]
            .find("\n            // J / K / L")
            .expect("конец ветки")
            + at;
        let branch = &ord[at..end];
        assert!(
            branch.contains("orders::stop_command(&selected)")
                && branch.contains("orders::stop_buildings_command(&bsel)"),
            "одному нажатию — две команды (player.script:566-571 гоняет один список)"
        );
        assert_eq!(
            branch.matches("net.send_commands(").count(),
            1,
            "обе команды уходят одним вызовом: один такт, постоянный порядок"
        );
        assert!(
            !branch.contains("USAGE_TOWER") && !branch.contains("usage"),
            "отбор «стоп слушает только башня» живёт в ядре (player.script:569)"
        );
        assert!(
            branch.contains("buildings_valid(&sel.buildings, &game.buildings)"),
            "мёртвые постройки отсеиваются: хост валидирует список целиком"
        );

        // ---- R + ЛКМ по земле ----
        let at = ord
            .find("modes.attack_point && buttons.just_released(MouseButton::Left)")
            .expect("ЛКМ-приказ обстрела точки");
        let branch = &ord[at..];
        assert!(
            branch.contains("orders::attack_point_buildings_command(&bsel, at)"),
            "`_player_OrderUnitsToAttackPoint(…, gSelectedObjects, …)` (onmousedown.inc:417) достаёт и постройки"
        );
        // Гейт входа в режим тоже смотрит на постройки (onshortcut.inc:100-109).
        let gate = ord.find("Action::AttackPoint => {").expect("ветка R");
        let gate_end = ord[gate..].find("Action::Stop => {").expect("конец ветки") + gate;
        assert!(
            ord[gate..gate_end].contains("hotkeys::can_attack_point_buildings("),
            "выделенная башня взводит режим R, как `UnitsListCanAttackPoint`"
        );
    }

    /// Кирпич N-C22 ч. 2: цель охраны доезжает до симуляции.
    ///
    /// До этой правки ветка слала `Command::SetStance { stance: Guard }` —
    /// цель клика в приказ не попадала вовсе (долг записи `client.hotkeys`).
    /// Теперь уходит `Command::Guard { units, target }` (N-K19), а получателей
    /// считает ядро.
    ///
    /// Содержательные половины — чистые и проверены отдельно:
    /// [`client::logic::orders::guard_target_command`] и
    /// [`client::logic::orders::drop_guards`] против настоящей
    /// `sim::guard::recipients` (тест
    /// `guard_recipients_come_from_the_core_and_leave_the_selection`).
    #[test]
    fn guard_click_sends_the_target_and_deselects_by_core_list() {
        let src = include_str!("input.rs").replace("\r\n", "\n");
        let ord = src
            .split("pub fn orders_system(")
            .nth(1)
            .expect("система приказов")
            .split("\n}\n")
            .next()
            .expect("система закрыта");
        let branch_at = ord
            .find("modes.guard && buttons.just_released(MouseButton::Left)")
            .expect("ЛКМ-приказ охраны");
        let branch_end = ord
            .find("// ЛКМ ВВЕРХ в режиме обстрела точки")
            .expect("следующая ветка");
        let branch = &ord[branch_at..branch_end];

        // Цель и её владелец берутся ТЕМ ЖЕ путём, что курсор режима.
        assert!(
            branch.contains("crate::cursors::guard_target(&game, ray, &fow, &pick)"),
            "цель клика — та же функция, что у курсора crGuard/crNotGuard"
        );
        // Гейт «не враг» стоит ДО приказа (курсор гаснет заранее).
        let gate = branch
            .find("orders::hostile(&game.teams, side, owner)")
            .expect("гейт «цель не враг»");
        let list = branch
            .find("sim::guard::recipients(w, &selected, target)")
            .expect("получателей считает ядро");
        let send = branch.find("send_commands").expect("отправка команды");
        assert!(
            gate < list && list < send,
            "порядок: гейт → список → приказ"
        );
        // Команда — приказ с целью, а не стойка.
        assert!(
            branch.contains("orders::guard_target_command(&selected, target)"),
            "уходит Command::Guard с целью"
        );
        assert!(
            !branch.contains("Stance::Guard"),
            "стойки Guard в ветке больше нет — это и был долг «цель не доезжает»"
        );
        // Shift — в хвост очереди.
        assert!(
            branch.contains("if shift_down { orders::queued(cmd) }"),
            "Shift обязан класть приказ в очередь (:399)"
        );
        // Снятие выделения — ровно по списку ядра.
        assert!(
            branch.contains("orders::drop_guards(&mut sel.current, &got)"),
            "получившие приказ исчезают из выделения (player.script:2435-2441)"
        );
        // И своей копии отбора в клиенте нет: ни лимита, ни сортировки.
        // Имена собираются на лету, иначе тест найдёт собственные литералы.
        let limit = format!("MAX_{}", "GUARDS");
        let sort = format!("sort_{}", "by");
        let sort_unstable = format!("sort_unstable_{}", "by");
        assert!(
            !ord.contains(&limit) && !ord.contains(&sort) && !ord.contains(&sort_unstable),
            "лимит и сортировка живут в ядре (sim::guard::recipients)"
        );

        // Курсор отсекает врага ДО клика теми же данными
        // (`doupdatecursor.inc:30-44`).
        let cur = include_str!("cursors.rs").replace("\r\n", "\n");
        let guard_cur = cur
            .split("fn guard_cursor(")
            .nth(1)
            .expect("курсор режима охраны")
            .split("\n}\n")
            .next()
            .expect("функция закрыта");
        assert!(
            guard_cur.contains("guard_target(game, ray, fow, pick)")
                && guard_cur.contains("orders::hostile(&game.teams, side, o)")
                && guard_cur.contains("CR_NOT_GUARD"),
            "враг и пустое место под курсором дают crNotGuard"
        );
    }

    /// Режимы-защёлки: гасятся ровно там, где их гасит оригинал.
    ///
    /// Пять точек (`onmousedown.inc:111-115, 384-388, 446-453, 863-867`,
    /// `onshortcut.inc:870`) — три из них проверяются структурно, потому что
    /// живут внутри систем Bevy, а две (Escape/F10 и ПКМ) — в тестах соседей.
    #[test]
    fn modes_are_cancelled_where_the_original_cancels_them() {
        let mut m = OrderModes {
            attack: true,
            guard: true,
            attack_point: true,
        };
        assert!(m.any() && m.blocks_click());
        assert!(m.cancel(), "гашение сообщает, что что-то погасло");
        assert_eq!(m, OrderModes::default());
        assert!(!m.cancel(), "на пустом — ничего");
        // Режим атаки клик НЕ блокирует (он гаснет на нажатии и выделение
        // работает), режимы охраны и обстрела точки — блокируют
        // (`onmousedown.inc:144-145`).
        assert!(!OrderModes {
            attack: true,
            ..OrderModes::default()
        }
        .blocks_click());
        assert!(OrderModes {
            guard: true,
            ..OrderModes::default()
        }
        .blocks_click());
        let ap = OrderModes {
            attack_point: true,
            ..OrderModes::default()
        };
        assert!(ap.blocks_click(), "в режиме R ЛКМ не выделяет");
        assert!(ap.any(), "и порог рамки вырастает до 0.25 (:33-34)");
        // ПКМ гасит охрану и точку, но НЕ режим атаки по земле (`:446`).
        assert!(ap.rmb_cancels());
        assert!(OrderModes {
            guard: true,
            ..OrderModes::default()
        }
        .rmb_cancels());
        assert!(!OrderModes {
            attack: true,
            ..OrderModes::default()
        }
        .rmb_cancels());

        // CRLF: в рабочем дереве файл лежит с \r\n (`core.autocrlf = true`,
        // `.gitattributes` нет), а образцы разбора ниже писаны через \n —
        // без нормализации `split` вернул бы весь файл одним куском, и
        // сторож молча перестал бы сторожить.
        let src = include_str!("input.rs").replace("\r\n", "\n");
        let sel = src
            .split("pub fn select_system(")
            .nth(1)
            .expect("система выделения")
            .split("\n}\n")
            .next()
            .expect("система закрыта");
        // ЛКМ-нажатие гасит режим атаки (`:111-115`).
        let press = sel
            .find("\n    if buttons.just_pressed(MouseButton::Left)")
            .expect("ЛКМ вниз");
        let clear = sel.find("modes.attack = false;").expect("гашение атаки");
        assert!(press < clear, "гашение атаки — внутри ветки ЛКМ-нажатия");
        assert!(
            !sel[press + 1..clear].contains("\n    if buttons."),
            "и не уехало в следующую ветку мыши"
        );
        // Отпускание после рамки гасит ВСЕ режимы (`:384-388`).
        let release = sel
            .find("buttons.just_released(MouseButton::Left)")
            .expect("ЛКМ вверх");
        assert!(
            sel[release..].contains("modes.cancel()"),
            "рамка обязана гасить режимы на отпускании"
        );

        let ord = src
            .split("pub fn orders_system(")
            .nth(1)
            .expect("система приказов")
            .split("\n}\n")
            .next()
            .expect("система закрыта");
        // ПКМ в режиме — отмена со звуком и БЕЗ приказа (`:446-453`).
        let rmb_cancel = ord
            .find("if buttons.just_pressed(MouseButton::Right) && modes.rmb_cancels()")
            .expect("ПКМ гасит режим");
        let rmb_order = ord
            .find("// ПКМ — не клик, а ЖЕСТ")
            .expect("обычная ветка ПКМ");
        assert!(rmb_cancel < rmb_order, "отмена режима — ПЕРВОЙ веткой ПКМ");
        assert!(
            ord[rmb_cancel..rmb_order].contains("uisnd.cancel()"),
            "у отмены есть звук gc_snd_ind_cancel"
        );
    }

    /// ГЛАВНЫЙ инвариант тракта: у каждой записи раскладки, которую мы
    /// взялись исполнять, клавиша переведена в `KeyCode`. Иначе получается
    /// то, на чём стоял кирпич N-C40: в таблице действие есть, `actions` его
    /// отдаёт, а нажать нечем — `B`, `H`, `I`, `O`, `P`, `T` и `` ` `` не
    /// были в `LAYOUT_KEYS` вовсе.
    #[test]
    fn every_implemented_entry_has_its_key_translated() {
        for e in hotkeys::HOTKEYS_CFG.iter().filter(|e| e.ours.is_some()) {
            for name in [e.key, e.alt] {
                if name.is_empty() {
                    continue;
                }
                let bare = name.rsplit('+').next().expect("имя клавиши");
                assert!(
                    LAYOUT_KEYS.iter().any(|(_, k)| k.name() == bare),
                    "{}: клавиша {name} не переведена в KeyCode",
                    e.action
                );
            }
        }
        // И обратно: перевод без единой записи в таблице — мусор.
        for (_, k) in LAYOUT_KEYS {
            assert!(
                hotkeys::HOTKEYS_CFG
                    .iter()
                    .any(|e| e.key.ends_with(k.name()) || e.alt.ends_with(k.name())),
                "клавиша {} не встречается в hotkeys.cfg",
                k.name()
            );
        }
    }

    /// Ветки выборок доехали до системы выделения: клавиша из таблицы —
    /// `match` в [`select_system`]. Данные («какая клавиша какую выборку»)
    /// пиннятся в `client::logic::hotkeys`, здесь — что ветка существует и
    /// стоит ДО гейта мыши (выборки у оригинала — пользовательские шорткаты,
    /// наведение на HUD их не глушит).
    #[test]
    fn select_branches_are_wired_before_the_mouse_gate() {
        let src = include_str!("input.rs").replace("\r\n", "\n");
        let sel = src
            .split("pub fn select_system(")
            .nth(1)
            .expect("система выделения")
            .split("\n}\n")
            .next()
            .expect("система закрыта");
        let gate = sel.find("if mouse_to_ui {").expect("гейт мыши");
        for branch in [
            "Action::SelectBuildings => {",
            "Action::SelectPeasants { idle } => {",
            "Action::SelectIdleMines => {",
            "Action::SelectAll { military } => {",
            "Action::SelectSameType { all_map, add } => {",
        ] {
            let at = sel
                .find(branch)
                .unwrap_or_else(|| panic!("нет ветки {branch}"));
            assert!(at < gate, "{branch} обязана стоять до гейта мыши");
        }
    }

    /// Заявка на звук выделения взводится в трёх местах и только в них:
    /// фронт отпускания ЛКМ (`onmousedown.inc:389` — шла рамка, `:440-441` —
    /// клик без Shift/Ctrl) и ДВЕ выборки категории `select|*`, которые
    /// заявляют звук у оригинала явно — `idlepeasants` (`onshortcut.inc:532`)
    /// и `allpeasants` (`:540`); у нас они одна ветка
    /// [`Action::SelectPeasants`]. Гаснет заявка в начале кадра
    /// (`doprogress.inc:215`). Ни нажатие ЛКМ, ни живой пересчёт рамки, ни
    /// остальные выборки (`allunits`, `allbuildings`, `idlemines`,
    /// `unitsofsametype`) её не ставят.
    #[test]
    fn selection_sound_request_is_raised_only_on_the_release_edge() {
        let src = include_str!("input.rs").replace("\r\n", "\n");
        let sel = src
            .split("pub fn select_system(")
            .nth(1)
            .expect("система выделения")
            .split("\n}\n")
            .next()
            .expect("система закрыта");
        // Ровно три касания флага: гашение кадра, взвод клавиатурной ветки
        // крестьян и взвод на отпускании ЛКМ.
        assert_eq!(
            sel.matches("sel.sound_request").count(),
            3,
            "заявка трогается только в трёх местах"
        );
        // Клавиатурный взвод стоит ВНУТРИ ветки крестьян и больше нигде:
        // остальные выборки у оригинала звука не заявляют.
        let peasants = sel
            .find("Action::SelectPeasants { idle } => {")
            .expect("ветка крестьян");
        let raise_kbd = sel
            .find("sel.sound_request = true;")
            .expect("взвод клавиатурой");
        assert!(peasants < raise_kbd, "взвод — внутри ветки крестьян");
        assert!(
            sel[peasants..raise_kbd].matches("=> {").count() == 1,
            "и не уехал в соседнюю ветку выборки (единственный `=> {{` — своя)"
        );
        let reset = sel
            .find("sel.sound_request = false;")
            .expect("гашение заявки");
        let press = sel
            .find("if buttons.just_pressed(MouseButton::Left)")
            .expect("ЛКМ вниз");
        let release = sel
            .find("if buttons.just_released(MouseButton::Left)")
            .expect("ЛКМ вверх");
        let raise = sel
            .find("!double && crate::sound::requests_selection_sound(")
            .expect("взвод заявки");
        assert!(reset < press, "гашение — раньше всякого ввода мыши");
        assert!(release < raise, "взвод — внутри ветки отпускания");
        assert!(
            !sel[release..raise].contains("\n    if "),
            "и не уехал в следующую ветку"
        );
        // Живой пересчёт рамки (ветка удержания) заявку не трогает.
        let hold = sel
            .find("if buttons.pressed(MouseButton::Left) && !buttons.just_pressed")
            .expect("ветка удержания ЛКМ");
        assert!(
            !sel[hold..release].contains("sound_request"),
            "протяжка звука не заявляет — только её отпускание"
        );
    }

    #[test]
    fn foreign_unit_mark_takes_priority_over_buildings_until_cleared() {
        use sim::building::{BuildingClass, Footprint};
        let mut world = sim::World::new(1, sim::Map::open(64, 64), sim::scenario::m1_classes())
            .with_building_classes(vec![BuildingClass::simple(
                "house",
                100,
                Footprint::rect(2, 2),
            )]);
        let at = |x: i32| sim::V2::new(sim::Fx::from_num(x), sim::Fx::from_num(10));
        let foreign = world.spawn(1, 0, at(10));
        let own = world.place_building_forced(0, 0, at(20)).unwrap();
        let mut game = Game::new();
        game.units = client::logic::view_units(&world);
        game.buildings = client::logic::view_buildings(&world);
        let mut sel = SelRes::default();
        sel.current.push(foreign);
        sel.select_buildings(&game, 0);
        assert!(sel.buildings.is_empty() && sel.current.is_empty());
        assert_eq!(sel.highlighted_units().collect::<Vec<_>>(), [foreign]);
        sel.select_peasants(&game, 0, false);
        sel.select_buildings(&game, 0);
        assert_eq!(sel.buildings, [own]);
    }

    /// Сторож класса, который дважды ловил судья N-C28: новый путь выделения,
    /// собранный руками в обход фильтра `OnSelection`.
    ///
    /// Оригинал зовёт фильтр из `_misc_UpdateSelection` (`misc.script:6372`), а
    /// ею ЗАКАНЧИВАЮТСЯ все процедуры, кладущие состав в выделение: рамка,
    /// клик, Ctrl+ЛКМ, вызов группы цифрой, крестьяне, Ctrl+A, иконка типа в
    /// панели. Поэтому каждое присвоение `sel.current` обязано брать список
    /// либо из отсева (`filter_selection`/`drop_filtered`), либо из функции,
    /// которая отсев делает внутри (`rubber_pick`, `click_select`).
    #[test]
    fn every_selection_path_goes_through_the_filter() {
        let mut unguarded = Vec::new();
        // Оба файла, где выделение присваивается: панель — такой же путь
        // (`eventunitcontrol.inc:217`), и сторож, читающий только себя, её
        // проглядит.
        for (name, whole) in [
            ("input.rs", include_str!("input.rs")),
            ("camera.rs", include_str!("camera.rs")),
            ("unitpanel/systems.rs", include_str!("unitpanel/systems.rs")),
        ] {
            // CRLF: в рабочем дереве файлы лежат с CR LF, образцы — через LF.
            let src = whole.replace("\r\n", "\n");
            let code = src.split("#[cfg(test)]").next().expect("код до тестов");
            let lines: Vec<&str> = code.lines().collect();
            for (i, line) in lines.iter().enumerate() {
                if !line.contains("sel.current = ") && !line.contains("self.current = ") {
                    continue;
                }
                // Отсев может стоять на этой же строке, выше (список готовили
                // заранее) или ниже (ветка `if add { ... }`), поэтому окно
                // смотрит в обе стороны. `ClickResult` — маркер того, что
                // список пришёл из `click_select`, а он отсев делает внутри;
                // `select::peasants` тоже фильтрует внутри.
                let from = i.saturating_sub(14);
                let to = (i + 14).min(lines.len() - 1);
                let window = lines[from..=to].join("\n");
                let filtered = [
                    "filter_selection(",
                    "drop_filtered(",
                    "rubber_pick(",
                    "select::peasants(",
                    "ClickResult",
                ]
                .iter()
                .any(|n| window.contains(n));
                if !filtered {
                    unguarded.push(format!("{name}:{}", i + 1));
                }
            }
        }
        assert!(
            unguarded.is_empty(),
            "выделение присваивается в обход фильтра OnSelection: {unguarded:?} \
             (misc.script:6372 — фильтр зовётся хвостом всех путей)"
        );
    }

    /// Кирпич N-C82: раскладка `hotkeys.cfg` доезжает до веток ТОЛЬКО через
    /// машинку сличения. Ни фронтов клавиш раскладки, ни второго перевода
    /// `KeyCode` → клавиша игры: `LAYOUT_KEYS` разбирает одна функция
    /// [`shortcuts`], а `hotkeys::actions` в рабочем коде не зовётся вовсе —
    /// у неё нет состояния, значит нет и фронта сличения, и ветка, вызвавшая
    /// её по нажатию, потеряла бы половину поведения движка (повтор без
    /// повторного нажатия, отпускание запрещённым модификатором).
    #[test]
    fn the_whole_layout_goes_through_the_matching_machine() {
        for (name, whole) in [
            ("input.rs", include_str!("input.rs")),
            ("camera.rs", include_str!("camera.rs")),
            ("menu.rs", include_str!("menu.rs")),
            ("minimap.rs", include_str!("minimap.rs")),
            ("unitpanel/systems.rs", include_str!("unitpanel/systems.rs")),
            // Зашитые шорткаты `Ctrl+F` и `P` (кирпич N-C84).
            ("fow.rs", include_str!("fow.rs")),
            ("editor.rs", include_str!("editor.rs")),
        ] {
            let src = whole.replace("\r\n", "\n");
            let code = src.split("#[cfg(test)]").next().expect("код до тестов");
            assert!(
                !code.contains("hotkeys::actions("),
                "{name}: таблица читается в обход машинки сличения"
            );
            for edge in [
                "just_pressed(KeyCode::Key",
                "just_released(KeyCode::Key",
                "just_pressed(KeyCode::Backquote",
                "just_pressed(KeyCode::Space",
                "just_pressed(KeyCode::Home",
                "just_pressed(KeyCode::Digit",
                "just_pressed(KeyCode::Delete",
                "pressed(KeyCode::Page",
            ] {
                assert!(!code.contains(edge), "{name}: фронт клавиши раскладки");
            }
            for chunk in code
                .split(
                    "
pub fn ",
                )
                .skip(1)
            {
                let fname = chunk.split('(').next().unwrap_or_default();
                assert!(
                    !chunk.contains("LAYOUT_KEYS") || fname == "shortcuts",
                    "{name}: `{fname}` переводит раскладку сама"
                );
            }
        }
    }

    /// Кирпич N-C80: у клавиши `F` тот же гейт, что у кнопки панели.
    ///
    /// У оригинала это один обработчик: ветка `'fill'` работает только под
    /// `gInterface.buttons.bsquadfill` (`onshortcut.inc:468`), а видимость
    /// самой кнопки считается по составу выделения
    /// (`showunitcontrol.inc:1420`). Сразу за командой идёт
    /// `_control_SelectOnlySquad` (`:474`) — выделение схлопывается на этот
    /// отряд, поэтому ветка обязана трогать и выделение.
    ///
    /// Роспуску клавиши не выдумывать: `Key` записи `squad|disband` пуст
    /// (`hotkeys.cfg:101`), нажать её нельзя и в оригинале — ветку зовёт
    /// только кнопка панели (кирпич N-C46).
    #[test]
    fn fill_hotkey_asks_the_panel_button_gate() {
        let src = include_str!("input.rs").replace("\r\n", "\n");
        let branch = src
            .split("Action::Fill => {")
            .nth(1)
            .expect("ветка пополнения")
            .split("\n                }\n")
            .next()
            .expect("ветка закрыта");
        assert!(
            branch.contains("btns") && branch.contains(".squadfill"),
            "пополнение обязано спрашивать гейт кнопки `bsquadfill`"
        );
        assert!(
            branch.contains("orders::fill_command("),
            "команду пополнения собирает `orders`"
        );
        assert!(
            branch.contains("sel.current = members") && branch.contains("sel.fill_select = Some("),
            "за командой обязан идти `_control_SelectOnlySquad`"
        );
    }

    /// Роспуск — ветка ЕСТЬ, но поднимает её только кнопка панели: у записи
    /// `squad|disband` клавиша пуста (hotkeys.cfg:101), и обработчик кнопки
    /// зовёт `EmulateGUIShortcut(action)` (`eventunitcontrol.inc:378`).
    ///
    /// Сторож держит три нити ветки `onshortcut.inc:478-497`: гейт видимой
    /// кнопки (`:480`), сбор состава ДО роспуска (`:487-492` — после команды
    /// отряда уже нет) и хвост `_misc_AddUnitsToSelection` (`:494`), который
    /// ДОБАВЛЯЕТ бывших членов к выделению.
    #[test]
    fn disband_comes_from_the_panel_button_and_keeps_the_members_selected() {
        let src = include_str!("input.rs").replace("\r\n", "\n");
        let branch = src
            .split("Action::Disband => {")
            .nth(1)
            .expect("ветка роспуска")
            .split("\n            }\n")
            .next()
            .expect("ветка закрыта");
        assert!(
            branch.contains("btns") && branch.contains(".squaddisband"),
            "роспуск обязан спрашивать гейт кнопки `bsquaddisband`"
        );
        assert!(
            branch.contains("orders::disband_command("),
            "команду роспуска собирает `orders`"
        );
        assert!(
            branch.contains("orders::add_units_to_selection("),
            "хвост ветки — `_misc_AddUnitsToSelection` (onshortcut.inc:494)"
        );
        // Состав снимается ДО отправки команды: после неё отряда не станет.
        let members = branch.find("squad_members(").expect("состав отряда");
        let send = branch.find("send_commands(").expect("отправка команды");
        assert!(members < send, "состав снят после роспуска — он уже пуст");
        // Клавиатурой ветка недостижима: у записи файла клавиши нет.
        assert!(
            hotkeys::HOTKEYS_CFG
                .iter()
                .any(|e| e.action == "squad|disband" && e.key.is_empty()),
            "у записи роспуска появилась клавиша — это не hotkeys.cfg:101"
        );
        // Единственный отправитель — клик по клетке ряда управления.
        let panel = include_str!("unitpanel/systems.rs").replace("\r\n", "\n");
        assert!(
            panel.contains("fired.emulate(action)"),
            "кнопка ряда управления обязана эмулировать шорткат"
        );
    }
}
