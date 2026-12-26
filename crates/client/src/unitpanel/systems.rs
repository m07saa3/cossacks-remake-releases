//! Системы панели: кадр (`update`), клик по клетке (`click`), постановка
//! здания (`place`) и режим ломаной стены (`wall_input`).

use super::*;

/// Кадр панели: модель из мира → пересборка при смене раскладки → обновление
/// изменчивого (hp, очередь, затемнение) на месте.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // панель читает мир, выделение и UI
pub fn update(
    mut commands: Commands,
    net: Option<Res<NetRes>>,
    game: Res<Game>,
    // Выделение и защёлки режимов курсора одной пачкой: у системы ровно
    // предел Bevy в 16 параметров ([`crate::input::SelectionState`]).
    state: crate::input::SelectionState,
    mut res: ResMut<PanelRes>,
    mut atlas: ResMut<HudAtlasRes>,
    mut images: ResMut<Assets<Image>>,
    (ui_font, bit_fonts): (Res<UiFont>, Option<Res<BitFonts>>),
    ui_serif: Res<UiSerif>,
    windows: Query<&Window>,
    // У простоя и бесконечного найма растровый текст на самом узле.
    mut slot_counts: Query<(Entity, &SlotCount, Option<&Children>, Option<&mut BitText>)>,
    hp_text: Query<Entity, With<HpText>>,
    kills_text: Query<Entity, With<KillsText>>,
    count_text: Query<&Children, With<CountText>>,
    mut info_text: Query<(Entity, &InfoTextBox, Option<&mut BitText>), Without<SlotCount>>,
    mut parts: ParamSet<(
        Query<(Entity, &mut Node, &mut Visibility), With<UnitPanelRoot>>,
        Query<(&mut GridSlot, &mut ImageNode)>,
        Query<(&SlotOverlay, &mut Visibility)>,
        Query<(&SlotMeter, &mut Node, &mut Visibility, &mut ImageNode)>,
        Query<(&mut Node, &mut BackgroundColor), With<HpMeter>>,
        Query<&mut Text>,
        Query<&mut Node, With<ReloadMeter>>,
        Query<(&mut Node, &mut Visibility), With<HoldMeter>>,
    )>,
) {
    let Ok(root) = parts.p0().single().map(|(e, _, _)| e) else {
        return;
    };
    let world = net.as_deref().and_then(|n| n.world());
    // `GetViewerWidth`/`GetViewerHeight` — область вывода: ширина решает,
    // сколько клеток влезает в ряд (`cMaxControlBtnCount`, `:53`), высота —
    // где стоит корень панели (`:586`).
    let win = windows.single().map(|w| (w.width(), w.height())).ok();
    let view_width = win.map(|(w, _)| w).unwrap_or(0.0);
    let model = match world {
        Some(w) => build_model(
            w,
            &game,
            &state.sel,
            &mut res,
            &atlas,
            view_width,
            state.modes.attack,
            state.modes.guard,
            &state.idle,
        ),
        None => PanelModel::default(),
    };
    // Корень постоянно привязан к низу окна, включая кадр пересборки.
    if let Ok((_, _, mut vis)) = parts.p0().single_mut() {
        let want_vis = visible(!model.is_empty());
        if *vis != want_vis {
            *vis = want_vis;
        }
    }
    if model.is_empty() {
        if res.built.is_some() {
            res.built = None;
            commands.entity(root).despawn_related::<Children>();
        }
        return;
    }
    let key = model.key();
    let bit_fonts = bit_fonts.as_deref().filter(|fonts| fonts.is_ready());
    if res.built.as_ref() != Some(&key) {
        res.built = Some(key);
        let serif13 = ui::serif(&ui_font, &ui_serif, FONT_SERIF_13);
        let serif12 = ui::serif(&ui_font, &ui_serif, FONT_SERIF_12);
        let sans14 = ui::font(&ui_font, FONT_SANS_14);
        rebuild(
            &mut commands,
            root,
            &model,
            &mut atlas,
            &mut images,
            &serif13,
            &serif12,
            &sans14,
            bit_fonts,
        );
        return; // узлы появятся на следующем кадре — обновлять пока нечего
    }

    // ---- изменчивое (`bGetUpdate = True` оригинала) ----
    for (mut slot, mut image) in &mut parts.p1() {
        if let Some(s) = model.slots.get(slot.index) {
            // `UserBlend` меняется без пересборки, но вмешивается в спрайт
            // заранее и в sRGB (N-C109): смена альфы — смена картинки, а не
            // цвета узла. Кэш атласа делает повторную выдачу дешёвой.
            if slot.blend != s.blend {
                slot.blend = s.blend;
                if let Some(h) = super::tree::slot_image(&mut atlas, s, &mut images) {
                    image.image = h;
                }
            }
            // `Enabled` живёт вместе с `UserBlend`: у оригинала это соседние
            // строки одного `if` (`:1506-1509`, `:1516-1519`, `:1531-1535`),
            // и оба меняются БЕЗ пересборки — цена апгрейда становится по
            // карману посреди кадра, раскладка при этом та же. Значит флаг
            // правится здесь, как и цвет, а не только при постройке дерева.
            if slot.enabled != s.enabled {
                slot.enabled = s.enabled;
            }
        }
    }
    for (ov, mut v) in &mut parts.p2() {
        let want = visible(model.slots.get(ov.index).is_some_and(|s| match ov.kind {
            OverlayKind::Picked => s.picked,
            OverlayKind::Progress => s.queue.0.is_some(),
            // Знак виден при ЛЮБОМ числе бесконечных приказов (`:1339`), а
            // число рядом с ним уточняет, сколько зданий из группы нанимают.
            OverlayKind::Infinity => s.queue.2 > 0,
        }));
        if *v != want {
            *v = want;
        }
    }
    for (meter, mut n, mut v, mut image) in &mut parts.p3() {
        let Some(s) = model.slots.get(meter.0) else {
            continue;
        };
        let w = meter_width(s.queue.0);
        let want = Val::Px(w);
        if n.width != want {
            n.width = want;
        }
        let want_vis = visible(w > 0.0);
        if *v != want_vis {
            *v = want_vis;
        }
        let r = Some(Rect::new(0.0, 0.0, w.clamp(1.0, 40.0), 4.0));
        if image.rect != r {
            image.rect = r;
        }
    }
    // Полоски левого блока.
    if let Some(left) = model.left.as_ref() {
        for (mut n, mut bg) in &mut parts.p4() {
            let (want_w, want_color) =
                (hp_width(left.hp, left.maxhp), hp_color(left.hp, left.maxhp));
            let want = Val::Px(want_w);
            if n.width != want {
                n.width = want;
            }
            if bg.0 != want_color {
                bg.0 = want_color;
            }
        }
    }
    // Столбик перезарядки: высота и якорь снизу. Оригинал пересоздаёт его
    // каждым проходом панели с `bupdate` (`:849`), то есть правит на месте, —
    // и обязан, потому что в высоту входит доля тика (`:848`).
    if let Some(h) = model.left.as_ref().and_then(|l| l.reload) {
        for mut n in &mut parts.p6() {
            let (top, height) = (Val::Px(PARAMS_TOP + RELOAD_BOTTOM - h), Val::Px(h));
            if n.top != top {
                n.top = top;
            }
            if n.height != height {
                n.height = height;
            }
        }
    }
    // Полоска удержания: ширина `RoundUp(46 * fHoldModeProgress)` и
    // видимость (`:1482-1491`). Оригинал пересоздаёт её каждым проходом
    // панели с `bupdate` (`:1490`) — то есть правит на месте, как и столбик
    // перезарядки; прогресс растёт каждый тик.
    {
        let want = hold_bar_width(model.hold);
        for (mut n, mut v) in &mut parts.p7() {
            let want_vis = visible(want.is_some());
            if *v != want_vis {
                *v = want_vis;
            }
            let width = Val::Px(want.unwrap_or(0.0));
            if n.width != width {
                n.width = width;
            }
        }
    }
    // Тексты: счётчики клеток (дети узла-счётчика), hp и число выделенных.
    let mut want_texts: Vec<(Entity, String)> = Vec::new();
    for (entity, count, children, bit) in &mut slot_counts {
        let s = model
            .slots
            .get(count.index)
            .map(|s| {
                if count.number {
                    // Номер отряда: позиция в списке отрядов игрока
                    // сдвигается роспуском отряда с меньшим номером,
                    // раскладку не меняя.
                    s.number.to_string()
                } else if count.infinite {
                    slot_count_text(0, 0, s.queue.2, true)
                } else {
                    slot_count_text(s.count, s.queue.1, s.queue.2, false)
                }
            })
            .unwrap_or_default();
        // Растровое число правится на самом узле; сравнение обязательно —
        // запись через `&mut` поднимает `Changed<BitText>` и пересобирает
        // глифы (`bitfont::rebuild`).
        if let Some(mut bt) = bit {
            if bt.text != s {
                if let Some(fonts) = bit_fonts.filter(|_| count.infinite) {
                    commands
                        .entity(entity)
                        .insert(infinite_count_node(fonts, &s));
                }
                bt.text = s;
            }
            continue;
        }
        // Текст счётчика — первый ребёнок узла.
        if let Some(&text) = children.and_then(|ch| ch.first()) {
            want_texts.push((text, s));
        }
    }
    if let Some(left) = model.left.as_ref() {
        for e in &hp_text {
            want_texts.push((e, left.hp.to_string()));
        }
        // Фраги растут по ходу боя, раскладку не меняя — правим на месте.
        for e in &kills_text {
            want_texts.push((e, left.kills.to_string()));
        }
        for children in &count_text {
            for c in children.iter() {
                want_texts.push((c, left.count.to_string()));
            }
        }
        // «Внутри: N» и счёт орудий депо: у оригинала оба текста
        // переписываются на КАЖДОМ проходе панели (`bupdate` на `:893` и
        // `:1806`, разбор — [`InfoTextBox`]), поэтому и здесь они изменчивое,
        // а не раскладка. Число СТРОК в блоке при этом постоянно: оно задано
        // классом здания, а класс входит в [`PanelKey`], — так что правка
        // идёт целым текстом.
        for (e, tag, bit) in &mut info_text {
            if let Some(t) = left.texts.get(tag.0) {
                let text = t.lines.join("\n");
                if let Some(mut bit) = bit {
                    if bit.text != text {
                        bit.text = text;
                    }
                } else {
                    want_texts.push((e, text));
                }
            }
        }
    }
    set_texts(&mut parts.p5(), &want_texts);
}

/// `showunitcontrol.inc:1318-1319`. У нескольких зданий сумма прибавок
/// 0.001 может вывести прогресс за пределы ширины спрайта.
pub(super) fn meter_width(progress: Option<f32>) -> f32 {
    (progress.unwrap_or_default() * 41.0)
        .floor()
        .clamp(0.0, 41.0)
}

pub(super) fn visible(on: bool) -> Visibility {
    if on {
        Visibility::Visible
    } else {
        Visibility::Hidden
    }
}

/// Переписать тексты по списку (на месте — как `bGetUpdate = True` оригинала).
pub(super) fn set_texts(q: &mut Query<&mut Text>, want: &[(Entity, String)]) {
    for (e, s) in want {
        if let Ok(mut t) = q.get_mut(*e) {
            if t.0 != *s {
                t.0.clone_from(s);
            }
        }
    }
}

/// Имя кнопки определяет действие даже при пустой клавише (роспуск).
/// У конницы теги крайних кнопок меняются местами между отрядом и
/// офицером (`showunitcontrol.inc:1558-1560,1612-1614`), имена совпадают.
pub(super) fn emulate_control(slot: SlotAction, fired: &mut crate::input::FiredShortcuts) {
    let name = match slot {
        SlotAction::Control(btn) => btn.action_name(),
        SlotAction::Form(kind, _) => form_action_name(kind),
        _ => return,
    };
    if let Some(action) = hotkeys::HOTKEYS_CFG
        .iter()
        .find(|entry| entry.action == name)
        .and_then(|entry| entry.ours)
    {
        fired.emulate(action);
    }
}

/// Клик по клетке сетки. Проверка ГЕОМЕТРИЧЕСКАЯ (`ComputedNode`): `Interaction`
/// не различает кнопки мыши, а ПКМ по иконке — это отмена найма
/// (`bLeftButton = False`, eventunitcontrol.inc:531-532).
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // клику нужны ввод, мир и выделение
pub fn click(
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    windows: Query<&Window>,
    hover: Res<crate::resbar::UiHover>,
    game: Res<Game>,
    net: Res<NetRes>,
    options: Res<crate::settings::GameOptions>,
    mut res: ResMut<PanelRes>,
    mut sel: ResMut<SelRes>,
    mut uisnd: ResMut<crate::sound::UiSoundQueue>,
    mut log: ResMut<LogRes>,
    // Кнопка ряда управления не отдаёт команду сама: её обработчик — одна
    // строка `EmulateGUIShortcut(action)` (`eventunitcontrol.inc:378`).
    mut fired: ResMut<crate::input::FiredShortcuts>,
    slots: Query<(
        &GridSlot,
        &ComputedNode,
        &UiGlobalTransform,
        &InheritedVisibility,
    )>,
) {
    let _s = crate::perfprobe::span("  панель: клик");
    if hover.modal_mouse {
        return;
    }
    let lmb = buttons.just_pressed(MouseButton::Left);
    let rmb = buttons.just_pressed(MouseButton::Right);
    // Ctrl по иконке типа — «убрать этот тип из выделения»
    // (`eventunitcontrol.inc:164-201`).
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    // Shift по иконке «внутри» — выпустить пятерых (`eventunitcontrol.inc:259`).
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    // Alt участвует только в найме: Ctrl+Alt — сотня (`:518-519`).
    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    if !lmb && !rmb {
        return;
    }
    let Some(cursor) = windows
        .single()
        .ok()
        .and_then(|w| w.physical_cursor_position())
    else {
        return;
    };
    // Клетку берёт [`super::slot_under_cursor`]: на ОБЩЕЙ клетке (их три —
    // `(1,1)`, `(0,1)`, `(0,2)`, — плюс ряд 1 списка типов) выигрывает
    // созданная ПОЗЖЕ, потому что оригинал обходит детей от последнего к
    // первому (`FUN_0086a67c`, cossacks.c:580008).
    let Some(slot) = slot_under_cursor(slots.iter(), cursor) else {
        return;
    };
    // ВЫКЛЮЧЕННАЯ клетка (`SetGUIElementEnabled(btnHnd, False)`: апгрейд не по
    // деньгам `:1939-1940`, исчерпанный размер строя `:1509`/`:1519`, пустой
    // паром `:1534`) мышь забирает, но не делает ничего: `if Enabled` стоит
    // ПЕРЕД вызовом обработчика (`FUN_0057ea68`, cossacks.c:242291), а
    // `EventUnitControl` вместе со звуком (`eventunitcontrol.inc:228`) живёт
    // ВНУТРИ него. Значит ни щелчка, ни команды, ни строки ленты — и проверка
    // стоит ДО звука, единственным исключением из «звук первым» ниже.
    if !slot.enabled {
        return;
    }
    // Звук нажатия — ПЕРВЫМ и БЕЗУСЛОВНО, до всех проверок доступности и до
    // любой команды (`eventunitcontrol.inc:228`; спека
    // `build-panel-availability.md` §3.4 п. 1, §9.8). Отдельного «звука
    // отказа» в оригинале нет: недоступная клетка щёлкает так же, как
    // доступная. Глобальный хук кнопок (`sound::ui_click`) сюда не достаёт —
    // клетка сделана на материале `blank`, который хук пропускает
    // (`onmousehook.inc:25-26`).
    uisnd.click();
    let Some(side) = game.play_side() else {
        return;
    };
    match slot.action {
        // Обе клетки постройки идут через один гейт оригинала: призрак
        // недоступного здания (или здания не по деньгам) не создаётся вовсе —
        // см. [`pick_building`]. Стена отличается только тем, ЧТО берётся в
        // руку: ломаная вместо одного здания.
        SlotAction::Construct(class) | SlotAction::Wall(class) => {
            let Some(w) = net.world() else {
                return;
            };
            let gate = pick_gate(w, side, class);
            let wall = matches!(slot.action, SlotAction::Wall(_));
            // Отказ по деньгам — строка ленты (`:501-507`). Только по ЛКМ: ПКМ
            // выходит из обработчика раньше проверки цены (`:481`).
            let nocost = (gate == PickGate::NoCost && lmb).then(|| {
                (
                    w.resources(side),
                    sim::construction::building_cost(w, side, class),
                )
            });
            pick_building(&mut res, gate, class, wall, lmb, false);
            if let Some((have, cost)) = nocost {
                log.not_enough_res(&have, &cost);
            }
        }
        SlotAction::UpgradeUnit(upgrade) => {
            // eventunitcontrol.inc:535–553. Ядро выбирает один подходящий
            // объект из списка, сохраняя порядок выделения для отмены.
            let Some(w) = net.world() else {
                return;
            };
            let units = sel.current.clone();
            let command = if lmb {
                if !sim::upgrade::access(w, side, upgrade).is_ok() {
                    return;
                }
                Command::UpgradeUnit { units, upgrade }
            } else {
                if !units.iter().any(|id| {
                    w.unit(*id)
                        .and_then(|u| u.upgrade())
                        .is_some_and(|o| o.def == upgrade)
                }) {
                    return;
                }
                Command::CancelUnitUpgrade { units, upgrade }
            };
            net.send_commands(vec![command]);
        }
        SlotAction::Upgrade(def) => {
            // `_unit_MakeUpgrade(plHnd, gSelectedObjects, upgid, ...)`
            // (`eventunitcontrol.inc:549`) получает ВЕСЬ список выделенных
            // построек и сам выбирает, куда встанет апгрейд; проверка доступа
            // читает `gSelectedObjects.Get(0)` (`:538`).
            let buildings = sel.buildings.clone();
            if lmb {
                // ЛКМ пропускается только при вердикте `ok`
                // (`eventunitcontrol.inc:546`): недоступный апгрейд молчит —
                // ни команды, ни строки ленты.
                //
                // Про строку «не хватает ресурсов». Панельный клик ВЫЗЫВАЕТ
                // `_unit_MakeUpgrade` (`eventunitcontrol.inc:549`), а её ветка
                // (unit.script:10328-10335) закрыта условием
                // `plHnd = GetPlayerHandleInterfaceIO`, то есть это ровно
                // локальный интерфейсный путь — не сетевой и не ИИ. Не бывает
                // её потому, что кнопка к этому моменту ВЫКЛЮЧЕНА
                // (`showunitcontrol.inc:1939-1940`) и события нет. Строго
                // говоря, запрет не абсолютен: панель перестраивается раз в
                // прогресс-тик (`:32-35` — выход, пока `progresstick` тот же;
                // более частый троттл `:37-44` закомментирован), поэтому у
                // оригинала остаётся гонка шириной
                // в один перерисовочный тик — кнопка ещё живая, а денег уже
                // нет, и тогда строка появляется. Эту гонку мы не
                // воспроизводим: у нас сетка считается по текущему состоянию
                // мира в тот же кадр.
                let ok = net
                    .world()
                    .is_some_and(|w| sim::upgrade::access(w, side, def).is_ok());
                if !ok {
                    return;
                }
                net.send_commands(vec![Command::Upgrade {
                    buildings,
                    upgrade: def,
                }]);
                return;
            }
            // ПКМ — отмена (`bLeftButton = False` уходит в `_unit_MakeUpgrade`
            // аргументом `bState`, unit.script:10271 → ветка
            // `_unit_CancelUpgradePerform`, unit.script:10318-10321). Отменяется
            // ТОЛЬКО тот апгрейд, что реально идёт: оригинал ищет в выделении
            // постройку с этим `upgradeid` (unit.script:10279-10287), а наша
            // команда снимает у постройки любой.
            let target = buildings.into_iter().find(|id| {
                net.world()
                    .and_then(|w| w.building(*id))
                    .and_then(|b| b.upgrade)
                    .is_some_and(|o| o.def == def)
            });
            if let Some(id) = target {
                net.send_commands(vec![Command::CancelUpgrade {
                    buildings: vec![id],
                }]);
            }
        }
        // Клетка ПОЛОСЫ СОСТАВА (тег `cTagControlSquadFormationUnit` = 317) —
        // единственная кнопка, которая собирает отряд: обработчик разбирает
        // тег `'<unitsid>|<maskSID>'` и зовёт `WriteSquadNew` с офицером
        // панели (`eventunitcontrol.inc:391-418`). Состав НЕ едет: его
        // набирает мир радиусом 30 вокруг офицера (кирпич N-K88).
        //
        // ЛКМ и ПКМ здесь неразличимы: `bLeftButton`/`bRightButton` в этой
        // ветке не участвуют вовсе (`:245-246` против `:391-422`), а весь
        // диспетчер тегов 300…322 лежит под `press = 'd'` (`:226`), то есть
        // работает на НАЖАТИИ; парная ветка `press = 'c'` закомментирована
        // (`:225`).
        SlotAction::FormUnit(kind, sid) => {
            let cmd = super::officer_of_selection(&net, &game, &sel, &mut res, true)
                .and_then(|(p, _)| orders::assemble_command(&p, kind, sid, res.formation_decrease));
            if let Some(cmd) = cmd {
                let officer = match cmd {
                    Command::AssembleSquad { officer, .. } => officer,
                    _ => unreachable!("клетка полосы шлёт только AssembleSquad"),
                };
                net.send_commands(vec![cmd]);
                // `_control_SelectOnlySquad(pSquad)` (`writesquadnew.inc:62-63`,
                // control.script:730-764) у оригинала стои́т сразу за
                // созданием отряда; у нас отряд родится в ядре позже, поэтому
                // заявка ждёт того же факта — офицер получил номер отряда
                // ([`orders::AssembleSelect`]).
                sel.assemble_select = Some(orders::AssembleSelect {
                    officer,
                    applied: sel.current.clone(),
                });
            }
        }
        // Кнопки «уменьшить/увеличить строй»: своей команды у них нет вовсе —
        // они правят ОДИН счётчик (`eventunitcontrol.inc:453-466`), а видно
        // его на числе клетки полосы состава (`showunitcontrol.inc:1696`) и в
        // размере собранного отряда. Кнопки ПКМ не различают по той же
        // причине, что и клетка полосы (`:453`, `:459` — ни `bLeftButton`, ни
        // `bRightButton`). Потолок берётся у текущего набора — оригинал
        // переписывает его показом панели (`:1701`) и зажимает счётчик в
        // момент нажатия (`:454-456`, `:460-462`).
        SlotAction::FormSize(smaller) => {
            let max = super::officer_of_selection(&net, &game, &sel, &mut res, true)
                .map(|(p, branch)| size_decrease_max(&p, branch))
                .unwrap_or(0);
            // Исчерпанная кнопка у оригинала ВЫКЛЮЧЕНА
            // (`SetGUIElementEnabled(False)`, `:1509`, `:1519`), то есть
            // события от неё нет вовсе.
            if orders::size_button_enabled(res.formation_decrease, max, smaller) {
                res.formation_decrease =
                    orders::form_size_step(res.formation_decrease, max, smaller);
            }
        }
        SlotAction::Produce(class) => {
            // `_unit_ProduceUnit(plHnd, gSelectedObjects, cid, id, amount, ...)`
            // (`eventunitcontrol.inc:532`) раскладывает заказ по ВСЕМУ списку
            // выделенных построек: каждая единица уходит в здание с самой
            // короткой очередью (`unit.script:10369-10425`). Наше ядро делает
            // ровно это же — оно уже принимает список (`Command::Produce`).
            let buildings: Vec<BuildingId> = sel.buildings.clone();
            if buildings.is_empty() {
                return;
            }
            // Модификаторы количества (`:517-529`) считаются ДО разбора
            // кнопки: у оригинала одно и то же число уходит и в заказ, и в
            // отмену ([`produce_amount`]).
            let amount = produce_amount(ctrl, shift, alt, options.infinite_on_left_click);
            let cmd = if lmb {
                // Звука тут больше нет: заказ юнита в оригинале щёлкает только
                // `btnclick` (`eventunitcontrol.inc:110,219,228` — других
                // вызовов в файле нет), а `construct` играет ПОСТАНОВКА здания
                // (`onmousedown.inc:197,252`) и выделение недостроя
                // (`showunitcontrol.inc:725`). `music.md` §5.1.
                // `_unit_OrderProduce` при нехватке денег приказа не ставит и
                // пишет строку ленты (unit.script:10450-10457). Наше ядро
                // отвергает такой заказ тем же условием
                // (`production::produce` → `can_afford_at`), поэтому команду
                // по-прежнему шлём, а отказ объясняем строкой.
                let nocost = buildings.first().copied().and_then(|id| {
                    let w = net.world()?;
                    let b = w.building(id)?;
                    (sim::access::produce_access(w, id, class).allows_order()
                        && !sim::production::can_afford_at(w, b, class))
                    .then(|| {
                        (
                            w.resources(side),
                            sim::production::unit_cost_at(w, b, class),
                        )
                    })
                });
                if let Some((have, cost)) = nocost {
                    log.not_enough_res(&have, &cost);
                }
                Command::Produce {
                    buildings,
                    class,
                    amount,
                }
            } else {
                // ПКМ по клетке найма — тоже только `btnclick` (см. выше);
                // `cancel` в оригинале живёт на ПКМ по МИРУ, а не по панели
                // (`onmousedown.inc:452,472,644,883`).
                Command::CancelProduce {
                    buildings,
                    class,
                    amount,
                }
            };
            net.send_commands(vec![cmd]);
        }
        SlotAction::SeedField => {
            // Событие приходит на НАЖАТИИ (`eventunitcontrol.inc:78` —
            // `if (press='d')`) — так же, как у остальных клеток сетки, и
            // уходит в `_unit_ProduceUnit(..., bLeftButton, ...)` (`:533`).
            // ПКМ (`bLeftButton = False` → `bState = False`) снимал бы приказ,
            // но он живёт меньше кадра, снимать нечего (спека §6.2).
            if sel.buildings.is_empty() {
                return;
            }
            if lmb {
                // Спека §5 п. 1: без 5 золота приказ НЕ ставится вовсе —
                // `_unit_OrderProduce` выходит по `notenoughres`
                // (`unit.script:10450-10457`, дубль
                // `eventunitcontrol.inc:502-506`). Отказ объясняет лента
                // (`docs/spec/log-messages.md`): цена посева — 5 золота, и
                // именно она попадает в список, а не размер недостачи.
                let have = net
                    .world()
                    .map(|w| w.resources(side))
                    .unwrap_or([0; sim::NUM_RESOURCES]);
                if have[sim::economy::RES_GOLD as usize] < sim::field::CELL_PRICE_GOLD {
                    let mut cost = [0i64; sim::NUM_RESOURCES];
                    cost[sim::economy::RES_GOLD as usize] = sim::field::CELL_PRICE_GOLD;
                    log.not_enough_res(&have, &cost);
                    return;
                }
                // Звука нет: посев молчит целиком (спека §6.8 — ни
                // `_sound_PlaySound`, ни лога в `_unit_DoSeedWheat`).
                // ДОПУЩЕНИЕ: общий `btnclick` панели у нас к клеткам сетки не
                // подключён вовсе, поэтому кнопка молчит вместе с посевом.
                // Посев тоже идёт через `_unit_ProduceUnit` (`:533` — та же
                // клетка сетки), то есть по всему списку выделенных мельниц.
                net.send_commands(vec![Command::SeedField {
                    buildings: sel.buildings.clone(),
                }]);
            }
        }
        // Иконка типа в списке: ЛКМ оставляет в выделении ТОЛЬКО этот тип
        // (`_misc_SetUnitsToSelection`, `eventunitcontrol.inc:204-217`),
        // Ctrl+ЛКМ наоборот — выбрасывает его (`:164-201`). Только ЛКМ
        // (`:80-81`), поэтому ПКМ по иконке не делает ничего.
        SlotAction::SelectType(class) => {
            if lmb {
                let keep: Vec<UnitId> = sel
                    .current
                    .iter()
                    .copied()
                    .filter(|id| {
                        game.units
                            .get(id.index as usize)
                            .is_some_and(|u| u.alive && u.id == *id && (u.class == class) != ctrl)
                    })
                    .collect();
                // Обе ветки сходятся на `_misc_SetUnitsToSelection`
                // (`eventunitcontrol.inc:217`), а та заканчивается
                // `_misc_UpdateSelection` (`misc.script:6447` -> `:6372`) —
                // то есть уцелевший набор проходит фильтр `OnSelection`:
                // среди оставленных мушкетёров охраняющие вылетят, если есть
                // хоть один не охраняющий.
                let keep = client::logic::select::filter_selection(&game.units, side, &keep);
                if !keep.is_empty() {
                    sel.clear_extra_highlights();
                    sel.current = keep;
                }
            }
        }
        // Клетка выделенного ОТРЯДА (`cBaseTagSelectSquad`,
        // `eventunitcontrol.inc:84-113`), только ЛКМ (`:80-81`):
        // без модификаторов — `_control_SelectOnlySquad(pSquad)` (`:110`):
        // снять всё и выделить членов отряда (control.script:730-737);
        // Ctrl — выбросить членов ЭТОГО отряда из выделения и отдать остаток в
        // `_misc_SetUnitsToSelection` (`:96-106`) — пустой остаток СНИМАЕТ
        // выделение (misc.script: `ClearGameManagerPickedObjects` до проверки
        // `count>0`). Shift — пометка `bshiftsel` (`:89-93`) не перенесена
        // (долг N-C78); порядок проверок оригинала — Shift раньше Ctrl,
        // поэтому Shift+Ctrl не делает ничего.
        SlotAction::SelectSquad(squad) => {
            if lmb && !shift {
                sel.clear_extra_highlights();
                let in_squad = |id: &UnitId| {
                    game.units
                        .get(id.index as usize)
                        .is_some_and(|u| u.alive && u.id == *id && u.squad == Some(squad))
                };
                if ctrl {
                    let keep: Vec<UnitId> = sel
                        .current
                        .iter()
                        .copied()
                        .filter(|id| !in_squad(id))
                        .collect();
                    sel.current = client::logic::select::filter_selection(&game.units, side, &keep);
                } else {
                    sel.current = game
                        .units
                        .iter()
                        .filter(|u| in_squad(&u.id))
                        .map(|u| u.id)
                        .collect();
                }
            }
        }
        // Ворота: `_unit_SetTagStates` в цикле по ВСЕМУ `gSelectedObjects`
        // (`eventunitcontrol.inc:428-438`) — десять выделенных ворот
        // открываются одним кликом. ПКМ по кнопке оригинал не отличает от ЛКМ
        // (ветка `cTagControlOpenGate` не смотрит `bLeftButton`), но событие
        // приходит только на ЛКМ (`:80-81`), поэтому у нас так же.
        SlotAction::Gate(open) => {
            if lmb {
                net.send_commands(vec![Command::Gate {
                    buildings: sel.buildings.clone(),
                    open,
                }]);
            }
        }
        // Выпустить сидящих наружу (`cBaseTagGoOutside`,
        // `eventunitcontrol.inc:248-320`). Сколько за клик: Ctrl — 100,
        // Shift — 5, иначе 1 (`:256-262`); модификаторы у оригинала
        // проверяются именно в этом порядке, Ctrl побеждает Shift.
        //
        // Число — ОБЩЕЕ на выделение, а не на постройку: список набирается
        // одним циклом с `break(MAIN)` по исчерпании `amount` (`:265-286`),
        // и обход идёт от ПОСЛЕДНЕЙ выделенной постройки к первой
        // (`for i := gSelectedObjects.GetCount-1 downto 0`, `:266`). Команда
        // ядра берёт одно число на список зданий, поэтому доля каждой
        // постройки уходит своей командой.
        //
        // ЛКМ И ПКМ: ветка тега лежит ВНЕ развилки `if (bLeftButton)` —
        // кнопки объявлены на `:246-247`, а сама развилка живёт ниже, у
        // клеток найма (`:481`). Правая кнопка выпускает ровно так же.
        SlotAction::GoOutside(class) => {
            let Some(w) = net.world() else {
                return;
            };
            let plan = exit_plan(w, &sel.buildings, class, exit_click_amount(ctrl, shift));
            if !plan.is_empty() {
                net.send_commands(
                    plan.into_iter()
                        .map(|(id, amount)| Command::ExitUnits {
                            buildings: vec![id],
                            amount,
                        })
                        .collect(),
                );
            }
        }
        // Ряд управления: клик = нажатие одноимённого шортката
        // (`eventunitcontrol.inc:377-381`), разбирает его [`crate::input`] в
        // этом же кадре — `unitpanel::click` стои́т перед `orders_system` в
        // одной цепочке.
        //
        // Ветка 300…322 не различает ЛКМ и ПКМ. Доступность строя проверяет
        // общий обработчик J/K/L (`onshortcut.inc:409-451`). Он выбирает
        // номер у офицера или отправляет команду уже собранному отряду.
        SlotAction::Control(_) | SlotAction::Form(..) => {
            emulate_control(slot.action, &mut fired);
        }
        // Кнопки простоя ратуши: своей команды нет, как и у ряда управления,
        // — обработчик тегов 60/61 это один `EmulateGUIShortcut`
        // (`eventunitcontrol.inc:562-567`). Значит камера по второму нажатию
        // (`bDouble`, `onshortcut.inc:532-536`, `:545-548`) и звук отзыва
        // только у крестьян (`:532`) достаются кнопке даром — их делает ветка
        // шортката, [`crate::input::select_system`].
        SlotAction::Idle(kind) => fired.emulate(kind.shortcut()),
        SlotAction::SelectBuildingType(key) => {
            if let Some(w) = net.world().filter(|_| lmb) {
                select_building_type(w, &mut sel, key, ctrl);
            }
        }
    }
}

/// eventunitcontrol.inc:196–197, 209–213. Одинаковый sid может принадлежать
/// разным странам. Ctrl исключает только выбранную пару.
pub(super) fn select_building_type(w: &sim::World, sel: &mut SelRes, key: (u8, u16), ctrl: bool) {
    let keep: Vec<_> = sel
        .buildings
        .iter()
        .copied()
        .filter(|id| {
            w.building(*id)
                .is_some_and(|b| ((b.cid, b.class) == key) != ctrl)
        })
        .collect();
    if !keep.is_empty() {
        sel.clear_extra_highlights();
        sel.buildings = keep;
    }
}

/// Клавиатурный вход в постройку — 18 записей `build|<маска>` раскладки
/// (`hotkeys.cfg:3-74`, ветка `onshortcut.inc:236-305`).
///
/// Порядок оригинала, шаг в шаг:
///
/// 1. `bProcess` — наблюдатель не строит (`:237`); у нас это
///    [`Game::play_side`].
/// 2. Маска → sid нации (`_country_GetUnitSIDBySIDMask`, `:248`) →
///    [`client::logic::hotkeys::build_sid`], дальше sid → класс
///    ([`building_class`], `_unit_ConvertObjSIDToID`, `:251`).
/// 3. `bshowproduce` + «выбранный объект умеет это строить» (`:237, 255-270`)
///    — одна проверка [`PanelRes::build_slot`]: клетка в сетке есть.
/// 4. Гашение УЖЕ взятого призрака (`_misc_GUICancelBuilding`, `:272-273`) —
///    ДО проверки доступа; это и есть `from_hotkey` у [`pick_building`].
/// 5. Доступ (`_player_CheckAccessControlRequirements`, `:274`) и цена
///    (`_unit_CanApplyCostByID`, `:276`); отказ по цене — строка ленты со
///    списком нехватки (`:293-297`), отказ по доступу молчит.
///
/// Три записи шахт висят на одной `N` (`:55-66`) и разрешаются в разные sid
/// (`eurgol`/`euriro`/`eurcoa`), но результат один: у оригинала каждая
/// следующая гасит призрак предыдущей (`:272-273`), а тип шахты решает
/// ЗАЛЕЖЬ ПОД КУРСОРОМ при постановке (`_unit_FindMinePositionAndType`,
/// onmousedown.inc:211-235, у нас [`client::logic::buildplace::plan`]).
pub fn build_hotkey(
    // Сработавшие шорткаты кадра: фронты считает машинка сличения
    // [`crate::input::shortcuts`], здесь только ветка `build|…`.
    fired: Res<crate::input::FiredShortcuts>,
    hover: Res<crate::resbar::UiHover>,
    game: Res<Game>,
    net: Res<NetRes>,
    mut res: ResMut<PanelRes>,
    mut log: ResMut<LogRes>,
) {
    let _s = crate::perfprobe::span("  панель: клик");
    if hover.modal {
        return;
    }
    let Some(side) = game.play_side() else {
        return; // `bProcess` (onshortcut.inc:237)
    };
    let Some(w) = net.world() else {
        return;
    };
    // Нация, чью таблицу построек читать. У оригинала это `TObj.cid`
    // ВЫБРАННОГО объекта (`:245`), у нас — нация игрока: она же попадает в
    // сетку в обычной партии ([`producer_nation`]). Разойтись они могут
    // только в редакторе с чужим крестьянином — тогда клавиша молчит, потому
    // что класс по маске не совпадёт с классом клетки.
    let cid = w.player(side).nation;
    for act in fired.iter() {
        let client::logic::hotkeys::Action::Build(mask) = act else {
            continue; // остальные ветки клавиши — не наше дело
        };
        // Всё тело ветки — в [`build_press`]: ему же принадлежат гейт
        // клетки, гашение призрака и вердикт цены.
        let Some((class, gate)) = build_press(w, side, cid, mask, &mut res) else {
            continue;
        };
        // Отказ по цене — строка ленты со списком нехватки (`:293-297`).
        if gate == PickGate::NoCost {
            let have = w.resources(side);
            let cost = sim::construction::building_cost(w, side, class);
            log.not_enough_res(&have, &cost);
        }
    }
}

/// Пока держим ПКМ, призрак блокирует кисть (onmousedown.inc:474).
/// Отмена на RButtonUp исключает выдачу приказа (:638–649). У быстрого
/// клика оба фронта могут прийти за кадр, поглощаем нажатие до orders_system.
fn cancel_on_release(buttons: &mut ButtonInput<MouseButton>) -> bool {
    if !buttons.just_released(MouseButton::Right) {
        return false;
    }
    buttons.clear_just_pressed(MouseButton::Right);
    true
}

/// Постановка здания из сетки крестьянина: ЛКМ по земле — `Construct`
/// (крестьяне выделения идут строить), ПКМ — отмена режима.
///
/// С зажатым Shift режим НЕ гаснет и фундаменты кладутся цепочкой, а приказы
/// крестьянам копятся в очереди ([`placing_ends`], `onmousedown.inc:253-256`).
#[allow(clippy::too_many_arguments)] // системе постановки нужен весь ввод
pub fn place(
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    windows: Query<&Window>,
    cam: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    pause: Res<PauseRes>,
    hover: Res<crate::resbar::UiHover>,
    mut game: ResMut<Game>,
    net: Res<NetRes>,
    mut res: ResMut<PanelRes>,
    mut uisnd: ResMut<crate::sound::UiSoundQueue>,
    mut sel: ResMut<SelRes>,
) {
    let _s = crate::perfprobe::span("  панель: клик");
    if pause.open {
        return;
    }
    let Some(class) = res.placing else {
        return;
    };
    // Выделение потеряно (крестьяне погибли или сняты) — режим гаснет.
    if sel.current.is_empty() {
        res.placing = None;
        return;
    }
    if hover.over {
        return; // клик по панели разбирает [`click`]
    }
    if cancel_on_release(&mut buttons) {
        res.cancel_building(); // `_misc_GUICancelBuilding(False, False)`
        uisnd.cancel();
        return;
    }
    if !buttons.just_pressed(MouseButton::Left) {
        return;
    }
    let Some(side) = game.play_side() else {
        return;
    };
    let Some(c) = windows.single().ok().and_then(|w| w.cursor_position()) else {
        return;
    };
    let Ok((camera, cam_tf)) = cam.single() else {
        return;
    };
    // Позиция и класс берутся С ПРИЗРАКА (`onmousedown.inc:154-155`), а не с
    // курсора: подтянутая на соседнюю полуклетку точка — именно та, куда
    // здание и встанет (`build-ghost.md` §6.2), а на залежи класс шахты
    // подменён по её типу (`:229-231`).
    let Some(world) = net.world() else {
        return;
    };
    let Some(plan) = crate::buildings::preview_plan(class, &game, world, (camera, cam_tf), c)
    else {
        return;
    };
    // `if (bavailable) then` (`onmousedown.inc:250-253`): по красному призраку
    // клик не делает НИЧЕГО — ни звука, ни команды. Для шахты это ещё и
    // единственный гейт «есть залежь»: `_misc_CanPlaceBuilding` с `mineRad =
    // -1` пустое место шахте разрешает, отказ даёт `bBadPosition` GUI.
    if !plan.ok {
        return;
    }
    let (px, py) = (plan.pos.x.to_num::<f32>(), plan.pos.y.to_num::<f32>());
    // `(not GetGUIShiftStateShift)` уезжает в `bClearOrders` закладки
    // (`_player_ConstructBuildingList(..., (not Shift), True)`,
    // onmousedown.inc:253 → player.script:1562): с Shift приказ ложится
    // крестьянам В ХВОСТ очереди, без Shift сносит её.
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    // Хост принимает список только если каждый ID жив и принадлежит игроку.
    let builders: Vec<_> = sel
        .current
        .iter()
        .copied()
        .filter(|id| world.unit(*id).is_some_and(|u| u.owner == side))
        .collect();
    if builders.is_empty() {
        return;
    }
    let cmd = Command::Construct {
        owner: side,
        class: plan.class,
        pos: plan.pos,
        builders,
    };
    let cmd = if shift { orders::queued(cmd) } else { cmd };
    net.send_commands(vec![cmd]);
    // После снятия призрака этот же ЛКМ не должен начинать выделение
    // или приказ на отпускании (onmousedown.inc:250-256).
    buttons.reset(MouseButton::Left);
    sel.consume_left_click();
    // Звук закладки — на каждом УСПЕШНОМ клике, до гашения режима
    // (`_sound_PlaySound(gc_sndlib_ind_interface, gc_snd_ind_construct)`,
    // onmousedown.inc:252).
    uisnd.construct();
    game.push_log(format!("construct -> ({px:.0},{py:.0})"));
    if placing_ends(world, side, plan.class, shift) {
        res.placing = None;
    }
}

/// `usage = gc_obj_usage_dipcenter` (dmscript.global:339).
pub(super) const USAGE_DIPCENTER: i64 = 32;

/// Гаснет ли режим постановки после УСПЕШНОГО клика — условие оригинала
/// целиком (`onmousedown.inc:255-256`):
///
/// ```text
/// if (not Shift) {or (not _unit_CanApplyCostByID(cid, id, myPlInd))}
///    or (_player_CheckAccessControlRequirements(...) <> ok)
///    or ((_net_IsClient) and (gObjProp[cid][id].usage = gc_obj_usage_dipcenter)) then
/// ```
///
/// Три вещи, которые легко переврать:
///
/// * **проверка цены ЗАКОММЕНТИРОВАНА** — фигурные скобки в Pascal-скрипте
///   игры это комментарий. Кончились деньги — цепочка НЕ рвётся: призрак
///   висит дальше, а клики просто не доходят до закладки (гейт `bavailable`
///   и цена — player.script:1484);
/// * `CheckAccessControlRequirements` — это [`sim::access::construct_access`],
///   и он меняется ПО ХОДУ цепочки: заложив дипцентр или упершись в
///   `unitlock`, следующий клик режим гасит;
/// * ветка `_net_IsClient` у нас истинна всегда — клиент играет только через
///   хост-процесс (см. тот же выбор в `logic::select::peasants`). Наблюдаемо
///   она ничего не меняет: у дипцентра `unitlock = 1`, поэтому первый же
///   фундамент рвёт цепочку и через `construct_access`.
pub(super) fn placing_ends(w: &sim::World, owner: u8, class: u16, shift: bool) -> bool {
    !shift
        || !sim::access::construct_access(w, owner, class).is_ok()
        || w.building_classes
            .get(class as usize)
            .is_some_and(|bc| bc.usage == USAGE_DIPCENTER)
}

/// Порог двойного клика, с. У оригинала это `bDouble` оконного события
/// (`onmousedown.inc:163`), то есть системная настройка Windows —
/// `GetDoubleClickTime`, по умолчанию 500 мс. Читать её из системы клиенту
/// пока нечем (Bevy двойных кликов не отдаёт), поэтому держим умолчание
/// константой.
pub(super) const DOUBLE_CLICK_SECS: f32 = 0.5;

/// Ввод режима стены (`onmousedown.inc:161-207`).
///
/// * ЛКМ — добавить вершину ломаной (`KeepSegment` + `ConnectToPoint`);
/// * двойной ЛКМ — отправить [`Command::BuildWall`] с накопленными вершинами
///   (`WriteWall`); строителями идут ВЫДЕЛЕННЫЕ юниты — ядро само отсеет тех,
///   кто не крестьянин;
/// * ПКМ — откатить последнюю вершину, а на пустой ломаной выйти из режима
///   (`_misc_GUICancelBuilding`, miscext2.script:3900-3945).
///
/// Раскладку по клеткам не считает: её считает ядро, а предпросмотр рисуется
/// теми же чистыми функциями (`buildings::sync_wall_preview`).
#[allow(clippy::too_many_arguments)] // режиму стены нужен весь ввод и мир
pub fn wall_input(
    time: Res<Time>,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    cam: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    pause: Res<PauseRes>,
    hover: Res<crate::resbar::UiHover>,
    mut game: ResMut<Game>,
    net: Res<NetRes>,
    mut res: ResMut<PanelRes>,
    mut uisnd: ResMut<crate::sound::UiSoundQueue>,
    sel: Res<SelRes>,
) {
    let _s = crate::perfprobe::span("  панель: клик");
    if pause.open || res.wall.is_none() {
        return;
    }
    // Выделение потеряно — строить некому, режим гаснет (как у постройки).
    if sel.current.is_empty() {
        res.wall = None;
        return;
    }
    if hover.over {
        return; // клик по панели разбирает [`click`]
    }
    if cancel_on_release(&mut buttons) {
        res.cancel_building(); // та же `_misc_GUICancelBuilding`: откат сегмента
        uisnd.cancel();
        return;
    }
    if !buttons.just_pressed(MouseButton::Left) {
        return;
    }
    let Some(side) = game.play_side() else {
        return;
    };
    let Some((x, y)) = cursor_ground_pos(&windows, &cam, &game) else {
        return;
    };
    let tile = walls::cursor_tile((x, y));
    let now = time.elapsed_secs();
    // Двойной клик — не просто «быстро дважды», а дважды В ТУ ЖЕ КЛЕТКУ:
    // системный `bDouble` тоже требует, чтобы курсор остался в маленьком
    // прямоугольнике (`SM_CXDOUBLECLK`). Без этого условия игрок, быстро
    // ставящий вершины ломаной, случайно отправлял бы стену на второй же.
    let double = now - res.wall_click.0 <= DOUBLE_CLICK_SECS && res.wall_click.1 == tile;
    res.wall_click = (now, tile);
    if !double {
        if let Some(d) = res.wall.as_mut() {
            d.push(tile);
        }
        return;
    }
    // Двойной клик: уходит ровно та ломаная, что нарисована.
    let Some(draft) = res.wall.take() else {
        return;
    };
    let n = draft.vertices.len();
    net.send_commands(vec![Command::BuildWall {
        owner: side,
        class: draft.class,
        vertices: draft.vertices,
        builders: sel.current.clone(),
    }]);
    uisnd.construct();
    game.push_log(format!("wall x{n} -> ({x:.0},{y:.0})"));
}

/// Точка под курсором для стены, как при отрисовке превью.
pub(super) fn cursor_ground_pos(
    windows: &Query<&Window>,
    cam: &Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    game: &Game,
) -> Option<(f32, f32)> {
    let c = windows.single().ok().and_then(|w| w.cursor_position())?;
    let (camera, tf) = cam.single().ok()?;
    game.terrain
        .wall_cursor(camera, tf, c, (game.map_w, game.map_h))
}

/// Что показывает счётчик клетки (`showunitcontrol.inc:1340-1352`).
///
/// У оригинала это ДВА текста поверх иконки, и решают их видимость разные
/// условия:
///
/// * `_t_i` (`infinite = true`) — число бесконечных приказов; видно
///   только со ВТОРОГО (`arrProduceInfinite[i] > 1`, `:1346-1347`), потому
///   что при одном здании всё сказано самим знаком `sign.infinity`;
/// * `_t_p` (`infinite = false`) — сумма заказанных единиц; гаснет, как
///   только у клетки появился хоть один бесконечный приказ
///   (`(arrProduceCount[i]>0) and (arrProduceInfinite[i]=0)`, `:1349-1350`).
///
/// Счётчик выделенных этого типа (`selected`) — ветка списка типов, у
/// оригинала это отдельная клетка, поэтому он идёт первым и не пересекается
/// с очередью.
pub(crate) fn slot_count_text(
    selected: i64,
    queued: i64,
    infinite: i64,
    box_infinite: bool,
) -> String {
    if box_infinite {
        return if infinite > 1 {
            infinite.to_string()
        } else {
            String::new()
        };
    }
    if selected > 0 {
        return selected.to_string();
    }
    if infinite > 0 || queued <= 0 {
        return String::new();
    }
    queued.to_string()
}

/// Сколько сидящих выпускает ОДИН клик по иконке «внутри»
/// (`eventunitcontrol.inc:256-262`): Ctrl — 100, Shift — 5, иначе 1.
/// Порядок проверок оригинала, поэтому Ctrl+Shift даёт 100, а не 5, и Alt
/// здесь не участвует вовсе (он живёт только в найме, `:518`).
pub(crate) fn exit_click_amount(ctrl: bool, shift: bool) -> u16 {
    if ctrl {
        100
    } else if shift {
        5
    } else {
        1
    }
}

/// Разнарядка клика по иконке «внутри»: сколько юнитов выпускает каждая
/// выделенная постройка.
///
/// Число `amount` — ОБЩЕЕ на выделение, а не на постройку: оригинал набирает
/// один список `gIntegerList` и рвёт цикл, как только набрал столько
/// (`amount := amount-1; if amount <= 0 then break(MAIN)`,
/// `eventunitcontrol.inc:280-282`). Обход идёт от ПОСЛЕДНЕЙ выделенной
/// постройки к первой (`for [MAIN]i := gSelectedObjects.GetCount-1 downto 0`,
/// `:266`), берутся только юниты кликнутого типа и только не уходящие
/// (`:277`) — тот же счёт, что рисует клетку ([`build::inside_free`]).
///
/// Долг: команда ядра [`Command::ExitUnits`] типа не знает и выпускает с
/// начала списка, так что при СМЕШАННОМ содержимом наружу выйдет не тот
/// класс. У постройки такого содержимого не бывает (внутрь пускают только
/// крестьян), а транспорт до панели ещё не доехал — разбор в
/// `docs/port/bricks/N-C49.md`.
pub(crate) fn exit_plan(
    w: &sim::World,
    buildings: &[BuildingId],
    class: u16,
    amount: u16,
) -> Vec<(BuildingId, u16)> {
    let mut left = amount;
    let mut plan = Vec::new();
    for id in buildings.iter().rev() {
        if left == 0 {
            break;
        }
        let take = build::inside_free(w, *id, class).min(i64::from(left)) as u16;
        if take == 0 {
            continue;
        }
        left -= take;
        plan.push((*id, take));
    }
    plan
}

/// Сколько единиц заказывает один клик по клетке найма
/// (`eventunitcontrol.inc:517-529`), в единицах команды ядра: положительное
/// число — столько единиц, `amount <= -1` — бесконечный приказ в `|amount|`
/// зданий (`gc_obj_order_produce_infinite = -1`, dmscript.global:660).
///
/// Порядок проверок — оригинала, шаг в шаг; он же задаёт старшинство
/// модификаторов:
///
/// | Клавиши | `amount` | что выходит |
/// |---|---|---|
/// | Ctrl+Alt | 100 | сто единиц в очередь |
/// | Ctrl+Shift | −5 | бесконечный приказ в пяти зданиях |
/// | Shift | 5 | пять единиц |
/// | Ctrl ≠ `binfiniteonleftclick` | −1 | бесконечный приказ в одном здании |
/// | иначе | 1 | одна единица |
///
/// Опция профиля «бесконечный найм по левой кнопке» инвертирует последнюю
/// строку: с ней бесконечен ПРОСТОЙ клик, а Ctrl даёт одну единицу
/// (`GetGUIShiftStateCtrl <> gProfile.binfiniteonleftclick`, `:527`).
///
/// То же число уходит и в отмену (ПКМ): оригинал зовёт `_unit_ProduceUnit` с
/// одним и тем же `amount`, а `bLeftButton` идёт отдельным аргументом
/// (`:532`), и в ветке отмены знак снимается (`round(Abs(amount))`,
/// unit.script:10362-10366) — Ctrl+Shift отменяет пять приказов.
pub(crate) fn produce_amount(ctrl: bool, shift: bool, alt: bool, infinite_on_click: bool) -> i32 {
    if ctrl && alt {
        100
    } else if ctrl && shift {
        sim::production::INFINITE * 5
    } else if shift {
        5
    } else if ctrl != infinite_on_click {
        sim::production::INFINITE
    } else {
        1
    }
}

/// Переназначения игрока → слой подсказок панели (кирпич N-C114).
///
/// Оригинал читает файл игрока раньше поставочного
/// (`registershortcuts.inc:188-192`), и подсказка кнопки показывает
/// переназначенную клавишу. У нас переназначения живут в `SettingsStore`
/// ([`client::logic::hotkeys::Overrides`]); сюда они кладутся поверх
/// поставочного `hotkeys.cfg` атласа, а сменившийся слой сбрасывает
/// собранное дерево панели — подсказки собираются заново из [`HudAtlasRes`].
pub fn sync_hotkey_hints(
    store: Res<crate::settings::SettingsStore>,
    mut atlas: ResMut<HudAtlasRes>,
    mut res: ResMut<PanelRes>,
) {
    // Хранилище не менялось — сверять карты незачем (первый кадр после
    // вставки ресурса `is_changed` тоже считает изменением).
    if !store.is_changed() {
        return;
    }
    if atlas.sync_hotkey_overrides(&store.hotkeys) {
        res.built = None;
    }
}
