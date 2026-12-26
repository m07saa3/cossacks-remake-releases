use super::{storage, Action, Form, ROWS};
use crate::{bitfont::BitFonts, hudatlas::HudAtlasRes, resbar::HudUi, ui, widgets, GameEnt};
use bevy::{ecs::system::SystemParam, prelude::*, ui::FocusPolicy};

#[derive(Component)]
pub(crate) struct Screen(pub(super) Entity);

#[derive(SystemParam)]
pub(crate) struct View<'w, 's> {
    atlas: ResMut<'w, HudAtlasRes>,
    images: ResMut<'w, Assets<Image>>,
    fonts: Res<'w, BitFonts>,
    font: Res<'w, ui::UiFont>,
    windows: Query<'w, 's, &'static Window>,
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: px(x),
        top: px(y),
        width: px(w),
        height: px(h),
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        ..default()
    }
}

const W: f32 = 846.;
const H: f32 = 561.;

// showloadgame.inc:118–130. Метка файловой системы в UTC, дд.мм.гг чч:мм.
pub(super) fn timestamp(time: std::time::SystemTime) -> String {
    let Ok(elapsed) = time.duration_since(std::time::UNIX_EPOCH) else {
        return String::new();
    };
    let minutes = elapsed.as_secs() / 60;
    // Григорианский календарь повторяется каждые 400 лет.
    let mut days = minutes / 1440;
    let mut year = 1970 + (days / 146_097) * 400;
    days %= 146_097;
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let feb = 28 + u64::from(leap(year));
    let mut month = 1;
    for n in [31, feb, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < n {
            break;
        }
        days -= n;
        month += 1;
    }
    format!(
        "{:02}.{month:02}.{:02} {:02}:{:02}",
        days + 1,
        year % 100,
        minutes / 60 % 24,
        minutes % 60
    )
}

impl View<'_, '_> {
    pub(crate) fn scale(&self) -> f32 {
        self.windows.single().map_or(1., |w| {
            widgets::dpi_scale(w.height())
                .min(w.width() / W)
                .min(w.height() / (H + 46.))
        })
    }

    pub(crate) fn draw(&mut self, commands: &mut Commands, form: &Form) -> Entity {
        let mask = commands
            .spawn((
                HudUi,
                FocusPolicy::Block,
                GlobalZIndex(120),
                Node {
                    position_type: PositionType::Absolute,
                    width: percent(100),
                    height: percent(100),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                BackgroundColor(Color::srgba(0., 0., 0., 0.65)),
            ))
            .id();
        if form.load.is_some() {
            commands
                .entity(mask)
                .insert((crate::menu::MenuEnt, crate::menu::ScreenRoot));
        } else {
            commands.entity(mask).insert(GameEnt);
        }
        let root = commands
            .spawn((
                ChildOf(mask),
                Node {
                    width: px(W),
                    height: px(H),
                    flex_shrink: 0.,
                    top: px(11.),
                    ..default()
                },
                UiTransform::from_scale(Vec2::splat(form.scale)),
                BackgroundColor(ui::BTN_BG),
            ))
            .id();
        let (x, y, w, h) = widgets::spawn_frame(
            commands,
            root,
            &mut self.atlas,
            &mut self.images,
            (0., 0.),
            (W, H),
        )
        .unwrap_or((0., 0., W, 45.));
        commands.entity(root).with_children(|p| {
            let title = if form.loads_game() {
                self.atlas.misc_text("loadgame.loadgame", "Загрузка игры")
            } else if form.load.is_some() {
                self.atlas
                    .misc_text("loadgame.loadreplayhead", "Загрузка повтора")
            } else {
                self.atlas
                    .misc_text("loadgame.savereplay", "Сохранение повтора")
            };
            p.spawn(rect(x + 9., y + 3., w, h)).with_children(|t| {
                if self.fonts.is_ready() {
                    t.spawn(widgets::bit_label(
                        &self.fonts,
                        widgets::TITLE_FONT,
                        &title,
                        widgets::TITLE_COLOR,
                    ));
                } else {
                    t.spawn((
                        Text::new(title),
                        ui::font(&self.font, 22.),
                        TextColor(widgets::TITLE_COLOR),
                    ));
                }
            });
        });
        let content = commands.spawn((ChildOf(root), rect(0., 0., W, H))).id();
        commands.entity(mask).insert(Screen(content));
        self.buttons(commands, root, form);
        content
    }

    pub(crate) fn populate(
        &mut self,
        commands: &mut Commands,
        content: Entity,
        form: &Form,
        status: &str,
    ) {
        commands.entity(content).with_children(|p| {
            self.entries(p, form);
            let header = |s: &str| {
                (
                    Text::new(s),
                    ui::font(&self.font, 18.),
                    TextColor(widgets::TITLE_COLOR),
                )
            };
            let label = |s: &str| {
                (
                    Text::new(s),
                    ui::font(&self.font, 16.),
                    TextColor(ui::TEXT_MAIN),
                )
            };
            p.spawn(rect(488., 69., 292., 32.)).with_children(|t| {
                t.spawn(header(if form.loads_game() {
                    "Папка сохранений"
                } else {
                    "Папка повторов"
                }));
            });
            let path = if form.loads_game() {
                crate::settings::settings_path()
                    .with_file_name("saves")
                    .display()
                    .to_string()
            } else if let Some(load) = &form.load {
                load.selected
                    .and_then(|i| form.entries[i].path.parent())
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "Профиль · replays\nАвтозаписи · matches".into())
            } else {
                storage::directory().display().to_string()
            };
            p.spawn((
                rect(488., 111., 292., 98.),
                BackgroundColor(Color::BLACK.with_alpha(0.28)),
            ))
            .with_children(|t| {
                t.spawn((
                    label(&path),
                    TextLayout::new(Justify::Center, LineBreak::AnyCharacter),
                    Node {
                        max_width: px(270.),
                        ..default()
                    },
                ));
            });
            p.spawn(rect(489., 215., 290., 94.)).with_children(|t| {
                let msg = if status.is_empty() && form.loads_game() {
                    "Выберите сохранение одиночной игры и нажмите Enter. Esc — в главное меню."
                } else if status.is_empty() && form.load.is_some() {
                    "Выберите запись и нажмите Enter. Esc — в главное меню."
                } else if status.is_empty() {
                    "Введите имя. Расширение .replay добавится автоматически."
                } else {
                    status
                };
                t.spawn((
                    Text::new(msg),
                    ui::font(&self.font, 16.),
                    TextColor(if form.error {
                        ui::TEXT_ERROR
                    } else {
                        ui::TEXT_MAIN
                    }),
                    TextLayout::new(Justify::Center, LineBreak::WordOrCharacter),
                ));
            });
            p.spawn(rect(52., 412., 424., 26.)).with_children(|t| {
                t.spawn(header(if form.loads_game() {
                    "Имя сохранения"
                } else {
                    "Имя повтора"
                }));
            });
            let mut field = rect(52., 445., 424., 40.);
            field.overflow = Overflow::clip();
            field.justify_content = JustifyContent::End;
            p.spawn((field, BackgroundColor(Color::BLACK.with_alpha(0.62))))
                .with_children(|t| {
                    let caret = if form.pending.is_none() && form.load.is_none() {
                        "|"
                    } else {
                        ""
                    };
                    t.spawn((
                        label(&format!("{}{caret}", form.name)),
                        TextLayout::no_wrap(),
                        Node {
                            min_width: px(402.),
                            flex_shrink: 0.,
                            margin: UiRect::right(px(10.)),
                            ..default()
                        },
                    ));
                });
        });
    }

    fn buttons(&mut self, commands: &mut Commands, root: Entity, form: &Form) {
        let [save, close] = form.buttons_enabled();
        let primary = if form.loads_game() {
            (333., "loadgame.load", "Загрузить", Action::Load, save)
        } else if form.load.is_some() {
            (
                333.,
                "loadgame.loadreplay",
                "Загрузить повтор",
                Action::Load,
                save,
            )
        } else {
            (333., "loadgame.save", "Сохранить", Action::Save, save)
        };
        commands.entity(root).with_children(|p| {
            for (y, key, text, action, enabled) in [
                primary,
                (413., "loadgame.close", "Закрыть", Action::Close, close),
            ] {
                let text = self.atlas.misc_text(key, text);
                p.spawn(rect(479., y, 310., 50.)).with_children(|t| {
                    if self.fonts.is_ready() && self.atlas.is_ready() && enabled {
                        widgets::spawn_button(
                            t,
                            &mut self.atlas,
                            &mut self.images,
                            &self.fonts,
                            "btn.medium",
                            &widgets::ButtonLabel::new(&text),
                            action,
                        );
                    } else {
                        let mut btn =
                            t.spawn((rect(35., 2., 240., 45.), BackgroundColor(ui::BTN_BG)));
                        if enabled {
                            btn.insert((Button, action, ui::UiButton));
                        }
                        btn.with_children(|t| {
                            t.spawn((
                                Text::new(text),
                                ui::font(&self.font, 18.),
                                TextColor(if enabled { ui::TEXT_MAIN } else { ui::TEXT_DIM }),
                            ));
                        });
                    }
                });
            }
        });
    }

    fn entries(&mut self, p: &mut ChildSpawnerCommands, form: &Form) {
        let label = |s: &str| {
            (
                Text::new(s),
                ui::font(&self.font, 15.),
                TextColor(ui::TEXT_MAIN),
            )
        };
        let title = if form.loads_game() {
            self.atlas.misc_text("loadgame.saves", "Сохранённые игры")
        } else {
            self.atlas
                .misc_text("loadgame.replays", "Сохранённые повторы")
        };
        p.spawn(rect(62., 69., 384., 32.)).with_children(|t| {
            t.spawn((
                Text::new(title),
                ui::font(&self.font, 18.),
                TextColor(widgets::TITLE_COLOR),
            ));
        });
        p.spawn((
            rect(62., 111., 384., 286.),
            BackgroundColor(Color::BLACK.with_alpha(0.36)),
        ))
        .with_children(|t| {
            if form.entries.is_empty() {
                t.spawn(label(
                    if form.listing.is_some() || form.load.as_ref().is_some_and(|l| l.busy) {
                        "Чтение списка…"
                    } else if form.loads_game() {
                        "Пока нет сохранённых игр"
                    } else {
                        "Пока нет сохранённых повторов"
                    },
                ));
            }
            for (i, e) in form.entries.iter().enumerate().skip(form.offset).take(ROWS) {
                let y = ((i - form.offset) * 26) as f32;
                let selected = form
                    .load
                    .as_ref()
                    .map_or_else(|| e.stem == form.name, |l| l.selected == Some(i));
                t.spawn((
                    Button,
                    Action::Select(i),
                    rect(0., y, 384., 26.),
                    BackgroundColor(Color::WHITE.with_alpha(if selected { 0.15 } else { 0.03 })),
                ))
                .with_children(|t| {
                    let mut left = rect(7., 0., 245., 26.);
                    left.justify_content = JustifyContent::Start;
                    left.overflow = Overflow::clip();
                    t.spawn(left).with_children(|t| {
                        let mut name = e.stem.clone();
                        if form.load.is_some() && self.fonts.is_ready() {
                            // showloadgame.inc:207–223. Сокращается только подпись в списке.
                            if self.fonts.text_width("serif12", &name) > 230. {
                                while self.fonts.text_width("serif12", &name)
                                    + self.fonts.text_width("serif12", " ...")
                                    > 230.
                                {
                                    if name.pop().is_none() {
                                        break;
                                    }
                                }
                                name.push_str(" ...");
                            }
                        }
                        t.spawn((label(&name), TextLayout::no_wrap()));
                    });
                    t.spawn(rect(259., 0., 125., 26.)).with_children(|t| {
                        t.spawn(label(&timestamp(e.modified)));
                    });
                });
            }
        });
        for (y, dir, mat, enabled) in [
            (111., -1, widgets::SCROLLER_BTN_UP, form.offset > 0),
            (
                371.,
                1,
                widgets::SCROLLER_BTN_DOWN,
                form.offset + ROWS < form.entries.len(),
            ),
        ] {
            if enabled {
                let mut arrow = p.spawn((Button, Action::Scroll(dir), rect(450., y, 22., 26.)));
                if let Some(image) = self.atlas.image(mat, &mut self.images) {
                    arrow.insert(ImageNode::new(image));
                } else {
                    arrow
                        .insert(BackgroundColor(ui::BTN_BG))
                        .with_children(|t| {
                            t.spawn(label(if dir < 0 { "^" } else { "v" }));
                        });
                }
            }
        }
    }
}
