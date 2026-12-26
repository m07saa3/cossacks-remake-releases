//! Права возврата принадлежат меню текущего процесса. Секреты остаются в net.
use super::*;
use net::udp::MatchReturn;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub(in crate::menu) struct Returns {
    temporary: Vec<MatchReturn>,
    active: Option<MatchReturn>,
    entries: Vec<MatchReturn>,
    index: usize,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Returns {
    pub(in crate::menu) fn remember(&mut self, entry: MatchReturn) {
        self.temporary.retain(|old| !old.same_match(&entry));
        self.temporary.push(entry);
    }

    pub(in crate::menu) fn finish(&mut self, outcome: crate::simthread::ReturnOutcome) {
        use crate::simthread::ReturnOutcome;
        if let Some(active) = self.active.take() {
            if !matches!(outcome, ReturnOutcome::Keep) {
                self.temporary.retain(|old| !old.same_match(&active));
            }
        }
        if let ReturnOutcome::Redirected(entry) = outcome {
            self.remember(*entry);
        }
        self.entries.clear();
    }

    pub(in crate::menu) fn refresh(&mut self) -> Option<String> {
        self.index = 0;
        let now = now();
        self.temporary.retain(|entry| entry.expires_at() > now);
        let (mut entries, error) = match net::udp::saved_matches() {
            Ok(entries) => (entries, None),
            Err(_) => (
                Vec::new(),
                Some("Не удалось прочитать сохранённые матчи".into()),
            ),
        };
        self.temporary
            .retain(|entry| !entries.iter().any(|saved| saved.same_match(entry)));
        entries.extend(self.temporary.iter().cloned());
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.expires_at()));
        self.entries = entries;
        error
    }

    pub(super) fn order(&self) -> &'static [Focus] {
        use Focus::Button;
        use MenuButton::*;
        match self.entries.len() {
            0 => &[Button(Back)],
            1 => &[Button(ReturnToMatch), Button(Back)],
            _ => &[Button(NextMatch), Button(ReturnToMatch), Button(Back)],
        }
    }

    pub(in crate::menu) fn advance(&mut self) {
        if !self.entries.is_empty() {
            self.index = (self.index + 1) % self.entries.len();
        }
    }

    pub(in crate::menu) fn connect(
        &mut self,
        commands: &mut Commands,
        next: &mut NextState<AppState>,
    ) -> io::Result<()> {
        let entry = self
            .entries
            .get(self.index)
            .ok_or_else(|| io::Error::other("Выберите матч"))?;
        let socket = entry.connect()?;
        self.active = Some(entry.clone());
        let addr = entry.address();
        commands.insert_resource(PendingSession {
            addr,
            label: addr.to_string(),
            name: entry.name().to_owned(),
            side: Some(entry.side()),
            editor: false,
            colors: client::logic::playercolor::default_colors(),
        });
        commands.insert_resource(crate::lobby::RoomLink(Some(socket)));
        next.set(AppState::Game);
        Ok(())
    }
}

pub(in crate::menu) fn build(commands: &mut Commands, font: &UiFont, returns: &Returns) {
    let root = screen_root(commands);
    commands.entity(root).with_children(|p| {
        p.spawn((
            Text::new("Вернуться в матч"),
            ui::font(font, 30.),
            TextColor(ui::TEXT_ACCENT),
        ));
        if let Some(entry) = returns.entries.get(returns.index) {
            let name = entry.name();
            p.spawn((
                Text::new(name),
                ui::font(font, 18.),
                TextColor(ui::TEXT_MAIN),
                Node {
                    max_width: px(440.),
                    ..default()
                },
            ));
            label(p, font, &entry.address().to_string());
            let seconds = entry.expires_at().saturating_sub(now());
            let status = if returns.temporary.iter().any(|e| e.same_match(entry)) {
                "До закрытия игры"
            } else {
                "Сохранено на этом ПК"
            };
            label(
                p,
                font,
                &format!(
                    "{status} · Осталось {:02}:{:02}:{:02}",
                    seconds / 3600,
                    seconds / 60 % 60,
                    seconds % 60
                ),
            );
            if returns.entries.len() > 1 {
                ui::spawn_button(
                    p,
                    ui::font(font, 17.),
                    &format!(
                        "Следующий матч · {} / {}",
                        returns.index + 1,
                        returns.entries.len()
                    ),
                    340.,
                    MenuButton::NextMatch,
                );
            }
            ui::spawn_button(
                p,
                ui::font(font, 19.),
                "Подключиться",
                340.,
                MenuButton::ReturnToMatch,
            );
        } else {
            label(p, font, "Нет доступных матчей");
        }
        ui::spawn_button(p, ui::font(font, 17.), "Назад", 340., MenuButton::Back);
        status_line(p, font);
    });
}
