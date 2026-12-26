//! Превью постановки: призрак под курсором (только игровая стройка) —
//! мигание, вердикт ядра, довески и наземная декаль призрака.

use super::*;

/// Полупериод мигания призрака: `totalTime := 0.525*1.25` — интервал между
/// соседними ключами эффекта `blink` (`_unit_DoConstructionBlinkGameObject`,
/// `lib/unit.script:6678-6681`). Ключей три (max→min→max), поэтому полный
/// цикл — вдвое длиннее.
///
/// ДОПУЩЕНИЕ (`docs/spec/build-ghost.md` §10.1): семантика третьего ключа в
/// скриптах не задана — период может быть и `2·totalTime` (третий ключ
/// замыкающий), и `3·totalTime` (третий отрезок — полка). Берём первую
/// версию: в ветке `bUseColor = True` явно стоит `Time[2] := 0`
/// (`unit.script:6778`), а покадровое обновление переписывает только
/// `Time[0..1]` (`:6726-6727`). Интерполяция между ключами линейная — тоже
/// допущение §10.2, из скриптов не выводится.
pub(super) const BLINK_HALF_SECS: f32 = 0.525 * 1.25;

/// Сущность призрака постановки — фильтр запроса.
#[derive(Component)]
pub struct BuildPreviewEnt;

/// Ключ материала призрака: то же, что у построенного здания
/// ([`TintKey`] — диффузка, цвет владельца, маска и свет), плюс вердикт: «нельзя»
/// отличается только альфой и красным свечением, но это отдельный uniform,
/// значит и отдельный материал.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct GhostKey {
    pub(super) texture: Option<AssetId<Image>>,
    pub(super) color: u8,
    pub(super) surface: BuildingSurface,
    pub(super) deny: bool,
}

/// Пул сущностей и ассетов превью. Живёт внутри [`BuildingRes`], поэтому
/// сбрасывается вместе с ним на входе в матч и выходе в меню.
#[derive(Default)]
pub(super) struct Preview {
    /// (класс, сущность) призрака; класс сменился — призрак пересоздаётся.
    pub(super) ghost: Option<(u16, Entity)>,
    /// Вердикт, под который у призрака сейчас стоит материал: «нельзя»
    /// отличается только uniform'ом, но это отдельный хэндл — переставляем его
    /// на СМЕНЕ вердикта, а не каждый кадр.
    pub(super) ghost_deny: Option<bool>,
    /// Материалы призраков (альфа и «свет запрета» переписываются покадрово
    /// у всех сразу — их единицы).
    pub(super) ghost_mats: HashMap<GhostKey, Handle<TintedMaterial>>,
    /// Клетки «резинки» стены: сущность + (вариация, вердикт) — меш и материал
    /// переставляем только на смене.
    pub(super) wall_cells: Vec<(Entity, (u8, bool))>,
}

/// Что рисовать в этом кадре.
pub struct PreviewPlan {
    /// Класс здания, которое ЗАЛОЖИТ клик. У ШАХТЫ он подменяется по типу
    /// залежи под курсором (`onmousedown.inc:229-231`), поэтому это не
    /// обязательно класс кнопки.
    pub class: u16,
    /// Класс, которым РИСУЕТСЯ призрак, — всегда класс кнопки панели: объект
    /// призрака создаётся один раз, по её `sid` (`eventunitcontrol.inc:490`), и
    /// покадровая ветка шахты его только двигает (`miscext2.script:1098-1133`).
    /// Над железной залежью в оригинале висит модель ЗОЛОТОЙ шахты, а строится
    /// `euriro` — см. [`buildplace::PlacePlan::ghost_class`].
    pub ghost_class: u16,
    /// Точка, которая уйдёт в [`sim::Command::Construct`] при клике.
    pub pos: V2,
    /// Мировая точка, где рисуется призрак: центр подобранной полуклетки, а в
    /// безнадёжном случае — сырой курсор ([`buildplace::PlacePlan::draw`]).
    pub(super) anchor_pos: Vec3,
    /// Место под всем футпринтом свободно.
    pub ok: bool,
}

/// Диапазон альфы мигания: `minalpha`/`maxalpha` режимов
/// `gc_gui_blinkmode_canbuild` и `..._cannotbuild`
/// (`lib/unit.script:6694-6695`, `:6705-6706`).
///
/// Тонов `cr/cg/cb` (серый 0.7 и красный 0.9/0.2/0.1) здесь НЕТ намеренно: их
/// читает только ветка `bUseColor = True` (`unit.script:6718-6720, 6769-6777`),
/// а все три вызова из GUI передают `False` (`eventunitcontrol.inc:493`,
/// `onshortcut.inc:286`, `eventaiassistantadvices.inc:128`). Эффект `blink` в
/// этой ветке не трогает цвет вовсе (`UseColor = False`, `UseAmbient =
/// UseDiffuse = False`, `:6738-6739, 6783`) — меняются ровно альфа и эмиссия,
/// а текстура, масть, свет и тень у призрака те же, что у построенного здания
/// (`docs/spec/build-ghost.md` §4.4).
pub(super) fn blink_range(ok: bool) -> (f32, f32) {
    if ok {
        (0.35, 0.5)
    } else {
        (0.45, 0.5)
    }
}

/// «Свет запрета»: ключи `Emission` (0.8,0,0) → (0.6,0,0) → (0.8,0,0) с тем же
/// полупериодом, что альфа (`unit.script:6793-6795`). В режиме «можно»
/// `UseEmission = False` (`:6696, 6740`) — свечения нет вовсе.
///
/// Значение уходит в uniform `ghost.yzw` и в шейдере УМНОЖАЕТСЯ на текстуру,
/// как в оригинале (`build.frag:15, 22`, спека §4.6). Прежней подгонки под
/// аддитивную эмиссию Bevy (`EMISSIVE_EXPOSURE = 40`) больше нет — она была
/// свойством нашего рендера, а не оригинала.
pub(super) fn ghost_emissive(ok: bool, t: f32) -> Vec3 {
    if ok {
        return Vec3::ZERO;
    }
    Vec3::new(blink_alpha(t, 0.6, 0.8), 0.0, 0.0)
}

/// Треугольная развёртка ключей альфы: max → min → max за `2*BLINK_HALF_SECS`.
pub(super) fn blink_alpha(t: f32, min: f32, max: f32) -> f32 {
    let p = (t / BLINK_HALF_SECS).rem_euclid(2.0);
    let k = if p < 1.0 { p } else { 2.0 - p };
    max + (min - max) * k
}

pub(super) fn preview_anchor(p: V2, terrain: &crate::camera::Terrain) -> Vec3 {
    terrain.anchor(p.x.to_num(), p.y.to_num(), 0.0)
}

/// Можно ли поставить здание В ЭТОЙ ТОЧКЕ — вердикт цвета призрака. Правило
/// целиком лежит в [`buildplace::place_ok`] (оно же нужно подтяжке призрака и
/// клику панели), здесь только имя покороче.
pub(super) fn place_ok(world: &sim::World, side: u8, class: u16, pos: V2) -> bool {
    buildplace::place_ok(world, side, class, pos)
}

/// Разбор кадра: где стоит призрак, что за здание и можно ли там строить.
///
/// Считает [`buildplace::plan`] — та же функция, которой пользуется клик
/// панели ([`crate::unitpanel::place`]): в оригинале позиция и класс здания
/// берутся С ПРИЗРАКА (`onmousedown.inc:154-155`, `:229-231`), поэтому две
/// копии правила разошлись бы на первой же подтянутой клетке.
///
/// Курсор берётся СЫРЫМ (`snap_half = false`): дискретизацию в полуклетку
/// (`miscext2.script:1030-1031`) делает сам план, а сырая точка нужна ему для
/// случая «не подошла ни одна из 25 клеток» (`:1139`).
pub fn preview_plan(
    class: u16,
    game: &Game,
    world: &sim::World,
    camera: (&Camera, &GlobalTransform),
    cursor: Vec2,
) -> Option<PreviewPlan> {
    let (x, y) = crate::editor::place_pos(camera.0, camera.1, cursor, game, false)?;
    let raw = V2::new(Fx::from_num(x), Fx::from_num(y));
    let side = game.play_side()?;
    let plan = buildplace::plan(world, side, class, raw)?;
    Some(PreviewPlan {
        class: plan.class,
        ghost_class: plan.ghost_class,
        pos: plan.pos,
        anchor_pos: preview_anchor(plan.draw, &game.terrain),
        ok: plan.ok,
    })
}

/// Материал призрака: ТОТ ЖЕ материал здания (диффузка класса + масть
/// владельца), но с прозрачностью и «светом запрета» из эффекта `blink`.
///
/// Оригинал берёт для призрака буквально объект здания
/// (`_player_CreateConstructionDummyBySID`, `player.script:202-207`), поэтому
/// расходиться с построенным зданием картинке негде: тот же `.prop`, меш,
/// текстура, масть, декаль и тень. Единственная разница — `BlendingMode = 1`
/// (`bmTransparency`, `unit.script:6760`) и гоняемая альфа МАТЕРИАЛА;
/// альфа-канал .dds в прозрачность по-прежнему не попадает, его туда не
/// пускает шейдер (`build.frag:24` — разбор в `render/team_tint.wgsl`).
pub(super) fn ghost_material(
    res: &mut BuildingRes,
    materials: &mut Assets<TintedMaterial>,
    texture: Option<Handle<Image>>,
    surface: BuildingSurface,
    color: u8,
    deny: bool,
) -> Handle<TintedMaterial> {
    let key = GhostKey {
        texture: texture.as_ref().map(|h| h.id()),
        color,
        surface,
        deny,
    };
    if let Some(h) = res.preview.ghost_mats.get(&key) {
        return h.clone();
    }
    let mut base = building_material(texture);
    // `BlendingMode = 1` (`bmTransparency`, `unit.script:6760`) — обычное
    // альфа-смешение. Режим Bevy взят ПРЕМУЛЬТИПЛИЦИРОВАННЫЙ, и вот почему:
    // формула смешения у него та же (`src.rgb + (1-src.a)·dst`, шейдер сам
    // множит цвет на альфу), а вот ТЕНЬ у `AlphaMode::Blend` пропадает —
    // теневой проход Bevy отбрасывает фрагмент по `base_color.a·tex.a`
    // (`pbr_prepass_functions.wgsl:73-77`), а `tex.a` у нас маска масти и
    // почти везде ноль. Замер (`_p30.h6.*`): у призрака с Blend тени под ним
    // не было вовсе — трава слева от него 78.2/85.0/35.2 против 78.5/85.4/35.4
    // без призрака. У `Premultiplied` порог смотрит на ВСЕ каналы сразу
    // (`:79-81`), силуэт тени полный — как у объекта оригинала (§10.5).
    base.alpha_mode = AlphaMode::Premultiplied;
    // §10.3 спеки оставляет выбор между `FaceCulling = 0` как `fcCull`
    // (отсекать) и как `fcBufferDefault` (не отсекать), и велит решать
    // ЗАМЕРОМ. Замер (стенд `_p30.ghost.ps1`, кадры `_p30.h4.*`): с
    // отсечением задних граней у призрака ПРОПАДАЕТ КРОВЛЯ — тон в её
    // области (87.6,88.5,42.3) против травы (84.1,91.4,38.3) даёт вклад
    // здания всего 0.09..0.14 вместо 0.35..0.5. Меши GSC на отсечение не
    // рассчитаны (обмотка граней у них произвольная — потому и построенное
    // здание рисуется `cull_mode: None`, `building_material`), так что
    // читаем `FaceCulling = 0` как `fcBufferDefault` и оставляем как у
    // построенного: силуэт призрака обязан совпадать с ним.
    // Изнанку, которая при этом блендится поверх лицевой стороны, гасит
    // запись глубины `ZWrite = True` (`unit.script:6756`, см.
    // `TeamTint::specialize`).
    let h = materials.add(TintedMaterial {
        base,
        extension: surface.ghost(color),
    });
    res.preview.ghost_mats.insert(key, h.clone());
    h
}

/// Переписать альфу и «свет запрета» у всех живых материалов призраков —
/// ветка `bJustUpdate = True` эффекта (`unit.script:6711-6733`), которую
/// оригинал зовёт каждый кадр GUI (`doprogress.inc:256`).
///
/// Фаза мигания при смене вердикта НЕ перезапускается (`CurrIndex` не
/// сбрасывается, `:6711-6733`), поэтому время здесь — общие часы клиента.
pub(super) fn refresh_ghost_mats(
    res: &BuildingRes,
    materials: &mut Assets<TintedMaterial>,
    t: f32,
) {
    for (key, handle) in &res.preview.ghost_mats {
        let ok = !key.deny;
        let (amin, amax) = blink_range(ok);
        let e = ghost_emissive(ok, t);
        if let Some(mut m) = materials.get_mut(handle) {
            m.extension.ghost = Vec4::new(blink_alpha(t, amin, amax), e.x, e.y, e.z);
        }
    }
}

/// Довески призрака: наземная декаль и анимированные дети — ровно то, что
/// добавляет `Initial` объекта у misc-игрока (`b/initial.inc:118-135`).
/// Ребёнок 0 (леса у недостроя, `detail` у готового) наоборот СКРЫТ
/// (`player.script:208-212`) — мы его просто не рождаем.
///
/// Дети получают режим `canbuild` жёстко: рекурсия эффекта идёт с `mode := 0`
/// (`unit.script:6797-6798`), а покадровое обновление до детей не доходит
/// вовсе (`:6711-6733`, спека §4.5) — на «нельзя» краснеет только родитель.
#[allow(clippy::too_many_arguments)] // ассеты Bevy передаются по одному
pub(super) fn spawn_ghost_attachments(
    commands: &mut Commands,
    res: &mut BuildingRes,
    entity: Entity,
    class: u16,
    color: u8,
    world: &sim::World,
    game_dir: &GameDirRes,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<TintedMaterial>,
    std_materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) {
    // Декаль основания. ДОПУЩЕНИЕ (§10.4): эффект `blink` до неё не доходит
    // (декаль — не дочерний объект, а отдельная сущность движка,
    // `unit.script:7068`), и на кадре оригинала брусчатка непрозрачна
    // (§8.1 п. 3) — поэтому материал общий с построенным зданием.
    let _sp = crate::perfprobe::span("  призрак: декаль");
    if let Some(d) = decal_assets(res, class, world, game_dir, meshes, std_materials, images) {
        commands.spawn((
            GameEnt,
            BuildingDecalEnt,
            Mesh3d(d.mesh.clone()),
            MeshMaterial3d(d.material.clone()),
            Transform::from_xyz(d.offset.x, 0.0, d.offset.y)
                .with_rotation(Quat::from_rotation_y(d.angle)),
            Visibility::Inherited,
            NotShadowCaster,
            ChildOf(entity),
        ));
    }
    // ВНИМАНИЕ (расхождение спек, вынесено дирижёру): `build-ghost.md` §Р6
    // считает, что у призрака `anim`-дети ЕСТЬ (он принадлежит служебному
    // игроку `misc`, а `b/initial.inc:130-135` работает как раз для расы
    // `misc`), а `construction-visual.md` §11.8 — что их нет вовсе. Пока
    // держим старое поведение призрака: задача N-C5 про НЕДОСТРОЙ игрока, где
    // обе спеки согласны — детей нет.
    drop(_sp);
    let _sp = crate::perfprobe::span("  призрак: дети");
    for index in 0..detail::MAX_ANIM_CHILDREN {
        let Some(a) = anim_child(res, class, index, world, game_dir, meshes, images) else {
            continue;
        };
        let material = ghost_material(res, materials, a.texture.clone(), a.surface, color, false);
        commands.spawn((
            GameEnt,
            ScaffoldEnt,
            AnimDetail {
                frames: a.frames.clone(),
                clock: default(),
            },
            Mesh3d(a.frames[0].clone()),
            MeshMaterial3d(material),
            Transform::IDENTITY,
            Visibility::Inherited,
            ChildOf(entity),
        ));
    }
}

/// Превью «можно/нельзя» под курсором: призрак выбранного здания на
/// полутайловой сетке. Гаснет, когда выбор сброшен ПКМ или открыта пауза.
#[allow(clippy::too_many_arguments)] // превью читает ввод, мир и четыре Assets
pub fn sync_build_preview(
    mut commands: Commands,
    time: Res<Time>,
    panel: Res<crate::unitpanel::PanelRes>,
    pause: Res<crate::pause::PauseRes>,
    game: Res<Game>,
    net: Option<Res<NetRes>>,
    game_dir: Res<GameDirRes>,
    windows: Query<&Window>,
    cam: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    mut res: ResMut<BuildingRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<TintedMaterial>>,
    mut std_materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut q: Query<(&mut Transform, &mut Visibility), With<BuildPreviewEnt>>,
) {
    // Класс призрака — ТОЛЬКО сетка построек крестьянина
    // (`gint_gui_pickedbldhnd`). Палитра редактора призрака не создаёт вовсе
    // (`eventeditorcontrol.inc:33-50`, спека §7.1).
    let world = net.as_deref().and_then(|n| n.world());
    let class = panel.placing;
    // Курсор НАД ПАНЕЛЬЮ призрак не гасит (спека §10.7, решение владельца
    // 2026-08-28 по багу 3): `_misc_GUIProgressPickedBldUID`
    // (`miscext2.script:1023-1199`) про `GetGUIElementUnderMouse` ничего не
    // знает и ведёт объект в мировую точку под курсором с первого же кадра
    // после нажатия кнопки. В оригинале призрак там и появляется — просто его
    // закрывает сама панель и всплывающая подсказка. Гашение по `hover.over`
    // здесь стояло как наше отступление и снято.
    let plan = match (class, world) {
        (Some(class), Some(world)) if !pause.open => {
            let cursor = windows.single().ok().and_then(|w| w.cursor_position());
            match (cam.single().ok(), cursor) {
                (Some((camera, tf)), Some(c)) => preview_plan(class, &game, world, (camera, tf), c),
                _ => None,
            }
        }
        _ => None,
    };
    let (Some(plan), Some(world)) = (plan, world) else {
        hide_preview(&res.preview, &mut q);
        return;
    };

    // Призрак: тот же меш, что у поставленного здания, тот же разворот, та же
    // текстура и масть — отличается только материал (полупрозрачный).
    //
    // Меш берётся по классу КНОПКИ (`plan.ghost_class`), а не по тому, что
    // заложит клик: объект-призрак оригинал создаёт один раз, при нажатии
    // кнопки панели, по её `sid` (`eventunitcontrol.inc:472, 490`), и ветка
    // шахты (`miscext2.script:1098-1133`) его только двигает и красит. Значит
    // над железной залежью висит модель ЗОЛОТОЙ шахты, а строится `euriro`
    // (подмена `sid` живёт в `onmousedown.inc:229-231`, то есть уже после
    // нажатия мыши). Меши у трёх шахт разные, так что разница видна.
    let ghost_assets = model(
        &mut res,
        plan.ghost_class,
        0,
        world,
        &game_dir,
        &mut meshes,
        &mut images,
    );
    let color = game.play_side().map(|s| game.color_of(s)).unwrap_or(0);

    let Some(assets) = ghost_assets else {
        // Модель класса не загрузилась — показывать нечего.
        if let Some((_, e)) = res.preview.ghost {
            if let Ok((_, mut vis)) = q.get_mut(e) {
                *vis = Visibility::Hidden;
            }
        }
        return;
    };
    let _sp = crate::perfprobe::span("  призрак: материал");
    let ghost_mat = ghost_material(
        &mut res,
        &mut materials,
        assets.texture.clone(),
        assets.surface,
        color,
        !plan.ok,
    );
    drop(_sp);
    refresh_ghost_mats(&res, &mut materials, time.elapsed_secs());
    // Разворот — тот же `DefaultRollAngle`, что у построенного здания: призрак
    // в оригинале и есть здание, угол ему никто не переписывает
    // (`player.script:207-216`, `miscext2.script:1085-1140` — только
    // SetGameObjectPosition*). Спека §5.
    let rot = building_rotation(world, plan.ghost_class, 0);
    // Класс сменился — старого призрака сносим вместе с довесками (despawn в
    // Bevy рекурсивен): меш, декаль и дети у сущности свои.
    if let Some((class, e)) = res.preview.ghost {
        if class != plan.ghost_class {
            commands.entity(e).despawn();
            res.preview.ghost = None;
        }
    }
    match res.preview.ghost {
        Some((_, e)) => {
            if res.preview.ghost_deny != Some(!plan.ok) {
                res.preview.ghost_deny = Some(!plan.ok);
                commands.entity(e).insert(MeshMaterial3d(ghost_mat));
            }
            if let Ok((mut tf, mut vis)) = q.get_mut(e) {
                tf.translation = plan.anchor_pos;
                tf.rotation = rot;
                *vis = Visibility::Visible;
            }
        }
        None => {
            let e = commands
                .spawn((
                    GameEnt,
                    BuildPreviewEnt,
                    // ДОПУЩЕНИЕ (спека §10.5): призрак — обычный shadow
                    // caster. В скриптах ни включения, ни выключения тени нет
                    // (объект самый обычный, `ZWrite = True`), а на кадре
                    // оригинала тень под ратушей есть — трава в ней втрое
                    // темнее (§8.1 п. 4). Прежний `NotShadowCaster` снят.
                    Mesh3d(assets.mesh.clone()),
                    MeshMaterial3d(ghost_mat),
                    Transform::from_translation(plan.anchor_pos).with_rotation(rot),
                ))
                .id();
            spawn_ghost_attachments(
                &mut commands,
                &mut res,
                e,
                plan.ghost_class,
                color,
                world,
                &game_dir,
                &mut meshes,
                &mut materials,
                &mut std_materials,
                &mut images,
            );
            res.preview.ghost = Some((plan.ghost_class, e));
            res.preview.ghost_deny = Some(!plan.ok);
        }
    }
}
