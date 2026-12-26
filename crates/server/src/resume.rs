//! Один атомарный файл: обычный сейв ядра и продолжение для нового хоста.
//! В конце — длина сейва, метка формата и контрольная сумма всего перед ней.
//! Старые снимки доступны через load_world, но не выдают себя за историю.
use super::{saves::SaveDir, HostArgs, MatchLobby, Scenario};
use anyhow::{ensure, Context};
use net::HostSession;
use sim::{saveload, scenario::MatchSlot, snapshot, MatchStage, Replay};
use std::path::PathBuf;
use xxhash_rust::xxh3::xxh3_64;

const LEGACY_MAGIC: &[u8; 8] = b"CRSOLO01";
const MAGIC: &[u8; 8] = b"CRSOLO02";
const FOOTER: usize = 8 + MAGIC.len() + 8;

/// Путь записи, порт и настройки профиля всегда от текущего клиента.
pub struct SoloResume {
    args: HostArgs,
    history: Replay,
}

impl SoloResume {
    pub fn args(&self) -> &HostArgs {
        &self.args
    }

    pub fn set_record_dir(&mut self, dir: PathBuf) {
        self.args.record = dir;
    }

    pub(super) fn into_parts(self) -> (HostArgs, Replay) {
        (self.args, self.history)
    }
}

// args.lan определяет адрес bind. «Своя игра» даже с ботами слушает все интерфейсы.
pub(super) fn is_solo(args: &HostArgs) -> bool {
    args.scenario == Scenario::Match
        && args
            .lobby
            .slots
            .iter()
            .filter(|s| s.bot.is_none())
            .map(|s| s.owner)
            .eq([0])
}

impl SaveDir {
    pub fn save_solo(
        &self,
        name: &str,
        args: &HostArgs,
        host: &HostSession,
    ) -> anyhow::Result<PathBuf> {
        ensure!(
            is_solo(args) && host.world().stage() == MatchStage::Running,
            "ожидался одиночный матч в игре"
        );
        let history = host.replay();
        ensure!(
            history.seed == args.seed && slots(&history)? == args.lobby.slots,
            "сохранение от другой партии"
        );
        let mut bytes = saveload::save(host.world())?;
        let size = bytes.len() as u64;
        bincode::serde::encode_into_std_write(
            (&args.lobby, &history),
            &mut bytes,
            bincode::config::standard(),
        )?;
        // Темп реальных часов остаётся вне снимка и журнала симуляции.
        let speed = if usize::from(args.game_speed) < super::GAME_SPEED_FACTORS.len() {
            args.game_speed
        } else {
            super::DEFAULT_MATCH_SPEED
        };
        bytes.push(speed);
        bytes.extend_from_slice(&size.to_le_bytes());
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&xxh3_64(&bytes).to_le_bytes());
        self.write_bytes(name, &bytes)
    }

    pub fn load_solo(&self, name: &str, port: u16, autosave: bool) -> anyhow::Result<SoloResume> {
        let bytes = self.read_bytes(name)?;
        saveload::preview(&bytes)?;
        let end = bytes
            .len()
            .checked_sub(FOOTER)
            .context("неполное сохранение")?;
        let (data, footer) = bytes.split_at(end);
        let magic = &footer[8..16];
        ensure!(
            magic == MAGIC || magic == LEGACY_MAGIC,
            "в сохранении нет истории одиночного матча"
        );
        ensure!(
            xxh3_64(&bytes[..end + 16]).to_le_bytes() == footer[16..],
            "повреждено сохранение"
        );
        let size = usize::try_from(u64::from_le_bytes(footer[..8].try_into()?))?;
        let (save, payload) = data.split_at_checked(size).context("неполный снимок")?;
        let (tick, hash) = {
            let world = saveload::load(save)?;
            ensure!(world.stage() == MatchStage::Running, "партия не в игре");
            (world.tick, snapshot::state_hash(&world))
        };
        let config = bincode::config::standard().with_limit::<{ 512 * 1024 * 1024 }>();
        let (mut lobby, n): (MatchLobby, _) = bincode::serde::decode_from_slice(payload, config)?;
        let payload = &payload[n..];
        let (version, _): (u32, _) = bincode::serde::decode_from_slice(payload, config)?;
        ensure!(
            version == sim::replay::REPLAY_VERSION,
            "несовместимая версия повтора {version}"
        );
        let (history, n): (Replay, _) = bincode::serde::decode_from_slice(payload, config)?;
        let game_speed = match (magic, &payload[n..]) {
            (m, []) if m == LEGACY_MAGIC => super::DEFAULT_MATCH_SPEED,
            (m, [speed]) if m == MAGIC && usize::from(*speed) < super::GAME_SPEED_FACTORS.len() => {
                *speed
            }
            _ => anyhow::bail!("неверный темп сохранения"),
        };
        ensure!(
            tick == history.ticks && hash == history.expected_hash,
            "снимок и история партии расходятся"
        );
        lobby.slots = slots(&history)?;
        let args = HostArgs {
            scenario: Scenario::Match,
            seed: history.seed,
            set: history.start.as_ref().context("нет расстановки")?.setting,
            lobby,
            port,
            game_speed,
            lan: false,
            saves: autosave.then(|| self.root().to_owned()),
            ..HostArgs::default()
        };
        ensure!(is_solo(&args), "это не одиночный матч");
        Ok(SoloResume { args, history })
    }
}

// В журнале цвета и команды лобби идут по месту в составе. Нации — по стороне.
fn slots(history: &Replay) -> anyhow::Result<Vec<MatchSlot>> {
    let start = history.start.as_ref().context("нет расстановки")?;
    ensure!(
        !start.sandbox
            && start.slots.len() <= sim::MAX_PLAYERS
            && start.slots.windows(2).all(|w| w[0] < w[1]),
        "неверный состав партии"
    );
    start
        .slots
        .iter()
        .enumerate()
        .map(|(i, &owner)| {
            ensure!((owner as usize) < sim::MAX_PLAYERS, "неверная сторона");
            Ok(MatchSlot {
                owner,
                cid: *history.nations.get(owner as usize).context("нет нации")?,
                team: *start.teams.get(i).context("нет команды")?,
                bot: *start.bots.get(i).context("нет типа игрока")?,
                color: *start.colors.get(i).context("нет цвета")?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
