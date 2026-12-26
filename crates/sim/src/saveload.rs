//! Формат файла сохранения/загрузки партии (`game.save-load`).
//!
//! В lockstep-модели «сохранить игру» — это снять снапшот [`World`]: механика
//! уже есть ([`crate::snapshot`] сериализует мир в bincode и сверяется
//! `state_hash`-инвариантом). Файл сейва добавляет к снапшоту ЗАГОЛОВОК —
//! магию и версию формата, — чтобы сейв со старой раскладкой состояния не
//! загрузился молча в несовместимое ядро. Роль та же, что у `Replay::version`
//! для сетевого формата (replay.rs:414): одна явная линия несовместимости.
//!
//! Здесь только ФОРМАТ и его инвариант round-trip. UI (меню «Сохранить/
//! Загрузить», выбор файла, слоты) — забота клиента: ядро файлов не пишет
//! (`no I/O in sim`, CLAUDE.md), оно лишь кодирует и декодирует байты. Папки,
//! имена, ротация и список — `server::saves` (там же живёт I/O).
//!
//! Раскладка файла:
//!
//! ```text
//! [0..4)   magic       = b"CR3S"            (Cossacks-Remake-3 Save)
//! [4..8)   version     = SAVE_VERSION (LE)   = REPLAY_VERSION
//! [8..12)  preview_len = длина превью (LE), 0 = превью нет
//! [12..12+preview_len) превью — байты кадра момента сохранения, ядро в них
//!                      не смотрит (оно не знает о рендере)
//! [далее)  снапшот мира (bincode, crate::snapshot::save)
//! ```
//!
//! Блок превью — это `GameMapSnapShotBegin`/`End` оригинала: в контейнере
//! `.map` перед миром лежит int32-длина картинки и сама картинка, у карт
//! кампании длина = 0, и тогда панель экрана загрузки остаётся пустой
//! (спека `save-load.md` §6.4, §4.2; `showloadgame.inc:286`,
//! `doautosave.inc:21`). У нас ровно то же: `preview_len = 0` — превью нет.

use crate::replay::REPLAY_VERSION;
use crate::snapshot::{self, SnapshotError};
use crate::world::World;

/// Магия файла сейва: `CR3S` — Cossacks-Remake-3 Save. Отличает сейв от реплея
/// и от случайного файла ДО попытки декода bincode.
pub const SAVE_MAGIC: [u8; 4] = *b"CR3S";

/// Версия формата сейва. Совпадает с [`REPLAY_VERSION`]: и сейв, и реплей —
/// это одно и то же состояние мира, поэтому у формата состояния ОДНА версия.
/// Любая смена раскладки `World` двигает обе.
pub const SAVE_VERSION: u32 = REPLAY_VERSION;

/// Длина заголовка в байтах (`magic` + `version` + длина превью).
pub const HEADER_LEN: usize = 12;

/// Ошибки кодека сейва.
#[derive(Debug)]
pub enum SaveError {
    /// Ошибка внутреннего снапшота (bincode).
    Snapshot(SnapshotError),
    /// Файл короче заголовка или обрывается внутри объявленного превью.
    Truncated,
    /// Не наш файл: магия не совпала.
    BadMagic,
    /// Версия формата состояния не та — грузить нельзя (несовместимая раскладка).
    Version { file: u32, expected: u32 },
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SaveError::Snapshot(e) => write!(f, "снапшот сейва: {e}"),
            SaveError::Truncated => write!(f, "файл сейва короче заголовка ({HEADER_LEN} байт)"),
            SaveError::BadMagic => write!(f, "не файл сейва: неверная магия"),
            SaveError::Version { file, expected } => {
                write!(f, "версия сейва {file}, ядро ждёт {expected}")
            }
        }
    }
}

impl std::error::Error for SaveError {}

/// Закодировать мир в байты файла сейва БЕЗ превью (`preview_len = 0`).
pub fn save(world: &World) -> Result<Vec<u8>, SaveError> {
    save_with_preview(world, &[])
}

/// То же с превью — байтами кадра момента сохранения. Ядро в них не смотрит:
/// формат картинки выбирает тот, кто рисует (оригинал кладёт сюда результат
/// `ViewerBufferRender`, `misc.script:3176-3177`).
pub fn save_with_preview(world: &World, preview: &[u8]) -> Result<Vec<u8>, SaveError> {
    let body = snapshot::save(world).map_err(SaveError::Snapshot)?;
    let mut out = Vec::with_capacity(HEADER_LEN + preview.len() + body.len());
    out.extend_from_slice(&SAVE_MAGIC);
    out.extend_from_slice(&SAVE_VERSION.to_le_bytes());
    out.extend_from_slice(&(preview.len() as u32).to_le_bytes());
    out.extend_from_slice(preview);
    out.extend_from_slice(&body);
    Ok(out)
}

/// Декодировать мир из байтов файла сейва; проверяет магию и версию ДО декода
/// снапшота, превью пропускает.
pub fn load(bytes: &[u8]) -> Result<World, SaveError> {
    let body_at = HEADER_LEN + preview(bytes)?.len();
    snapshot::load(&bytes[body_at..]).map_err(SaveError::Snapshot)
}

/// Версия формата, записанная в файле сейва, без декода тела — чтобы клиент мог
/// показать «сейв от несовместимой версии» в списке, не роняя декодер.
pub fn peek_version(bytes: &[u8]) -> Result<u32, SaveError> {
    if bytes.len() < HEADER_LEN {
        return Err(SaveError::Truncated);
    }
    if bytes[..4] != SAVE_MAGIC {
        return Err(SaveError::BadMagic);
    }
    Ok(u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]))
}

/// Превью из файла сейва — без декода мира (экран загрузки читает картинку
/// раньше, чем игрок нажал «Загрузить»). Пустой срез = превью нет, панель
/// остаётся пустой (`showloadgame.inc:286-295`).
pub fn preview(bytes: &[u8]) -> Result<&[u8], SaveError> {
    let ver = peek_version(bytes)?;
    if ver != SAVE_VERSION {
        return Err(SaveError::Version {
            file: ver,
            expected: SAVE_VERSION,
        });
    }
    let len = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    bytes
        .get(HEADER_LEN..HEADER_LEN + len)
        .ok_or(SaveError::Truncated)
}

/// Расписание автосохранения (`doprogress.inc:524-537`). Здесь только ЧАСЫ —
/// «пора ли», — потому что игровое время лежит в [`World::tick`]. Остальные
/// условия оригинала (чекбокс профиля, пауза, повтор, ускорение, онлайн) ядру
/// не видны: их проверяет тот, кто владеет файлами, — `server::saves`.
pub mod autosave {
    /// Период автосейва: `(floor(GetGameTime) mod 450) = 0` — 450 игровых
    /// секунд = 7.5 минуты (`doprogress.inc:524`), при 20 Гц ровно 9000 тиков.
    pub const PERIOD_TICKS: u64 = 450 * crate::TICK_RATE as u64;

    /// Порог начала: `GetGameTime > 10` (`doprogress.inc:524`) — 200 тиков.
    pub const MIN_TICK: u64 = 10 * crate::TICK_RATE as u64;

    /// Потолок ускорения: `GetTimeSpeedFactor < 100` (`doprogress.inc:524`).
    pub const MAX_SPEED_FACTOR: u32 = 100;

    /// Пора ли автосейву на этом тике. Оригинал сравнивает СЕКУНДЫ и потому
    /// попадает в условие много кадров подряд, спасаясь отложенным вызовом
    /// `GUIDelayExecuteState('DoAutoSave', 3)`; у нас условие точное — ровно
    /// один тик из 9000, — и отложенный вызов не нужен.
    pub fn due(tick: u64) -> bool {
        tick > MIN_TICK && tick.is_multiple_of(PERIOD_TICKS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::state_hash;

    fn sample_world() -> World {
        // Небольшая партия: юниты обеих сторон, немного тиков — чтобы состояние
        // было непустым (rng прокручен, позиции сдвинуты боем).
        let mut w = World::new(
            9,
            crate::map::Map::open(48, 48),
            crate::scenario::m1_classes(),
        );
        for k in 0..6 {
            w.spawn(0, 0, crate::map::Map::tile_center(10 + k, 12));
            w.spawn(1, 0, crate::map::Map::tile_center(10 + k, 16));
        }
        for _ in 0..17 {
            w.step(&[]);
        }
        w
    }

    /// Round-trip: сохранил → загрузил → `state_hash` совпал бит в бит.
    #[test]
    fn round_trip_preserves_state_hash() {
        let w = sample_world();
        let bytes = save(&w).expect("сейв кодируется");
        let restored = load(&bytes).expect("сейв декодируется");
        assert_eq!(state_hash(&w), state_hash(&restored));
    }

    /// Загруженный мир шагает БИТ-В-БИТ так же, как исходный (тот же инвариант,
    /// что у снапшота, но через формат сейва с заголовком).
    #[test]
    fn loaded_world_steps_identically() {
        let mut w = sample_world();
        let mut restored = load(&save(&w).unwrap()).unwrap();
        for _ in 0..30 {
            w.step(&[]);
            restored.step(&[]);
            assert_eq!(state_hash(&w), state_hash(&restored));
        }
    }

    /// Заголовок на месте: магия, версия = `REPLAY_VERSION`, тело — снапшот.
    #[test]
    fn header_is_magic_then_version() {
        let bytes = save(&sample_world()).unwrap();
        assert_eq!(&bytes[..4], b"CR3S");
        assert_eq!(peek_version(&bytes).unwrap(), REPLAY_VERSION);
        // Превью нет — как у карт кампании (§6.4: длина блока = 0).
        assert!(preview(&bytes).unwrap().is_empty());
        // Тело после заголовка — ровно снапшот.
        let body = snapshot::save(&sample_world()).unwrap();
        // (сравниваем длины: сами байты зависят от того же мира)
        assert_eq!(bytes.len(), HEADER_LEN + body.len());
    }

    /// Превью едет В ФАЙЛЕ (как блок `GameMapSnapShot` оригинала) и читается
    /// без декода мира; мир при этом не портится.
    #[test]
    fn preview_travels_inside_the_file() {
        let w = sample_world();
        let shot: Vec<u8> = (0u8..=255).cycle().take(1000).collect();
        let bytes = save_with_preview(&w, &shot).unwrap();
        assert_eq!(preview(&bytes).unwrap(), &shot[..]);
        assert_eq!(state_hash(&load(&bytes).unwrap()), state_hash(&w));
        // Без превью тот же мир даёт файл ровно на длину картинки короче.
        assert_eq!(bytes.len(), save(&w).unwrap().len() + shot.len());
    }

    /// Обрыв внутри объявленного превью — ошибка, а не паника и не молчаливый
    /// разбор мира по смещению мимо тела.
    #[test]
    fn truncated_preview_is_rejected() {
        let mut bytes = save_with_preview(&sample_world(), &[7; 64]).unwrap();
        bytes.truncate(HEADER_LEN + 10);
        assert!(matches!(preview(&bytes), Err(SaveError::Truncated)));
        assert!(matches!(load(&bytes), Err(SaveError::Truncated)));
    }

    /// Часы автосейва: 450 игровых секунд = 9000 тиков, первый — не раньше
    /// 200-го тика (`doprogress.inc:524`).
    #[test]
    fn autosave_fires_every_450_game_seconds() {
        assert_eq!(autosave::PERIOD_TICKS, 9000);
        assert_eq!(autosave::MIN_TICK, 200);
        // Тик 0 кратен периоду, но партия ещё не началась — порог держит.
        assert!(!autosave::due(0));
        assert!(!autosave::due(8999));
        assert!(autosave::due(9000));
        assert!(!autosave::due(9001));
        assert!(autosave::due(18_000));
        // Ровно один тик из 9000 — за час игры (72_000 тиков) восемь срабатываний.
        let fired = (1..=72_000u64).filter(|&t| autosave::due(t)).count();
        assert_eq!(fired, 8);
    }

    /// Чужой/битый файл не декодится молча: неверная магия — ошибка.
    #[test]
    fn bad_magic_is_rejected() {
        let mut bytes = save(&sample_world()).unwrap();
        bytes[1] = b'X';
        assert!(matches!(load(&bytes), Err(SaveError::BadMagic)));
        assert!(matches!(load(&[0u8; 3]), Err(SaveError::Truncated)));
    }

    /// Несовместимая версия формата не грузится (как у реплея, replay.rs:414).
    #[test]
    fn wrong_version_is_rejected() {
        let mut bytes = save(&sample_world()).unwrap();
        let bad = (SAVE_VERSION + 1).to_le_bytes();
        bytes[4..8].copy_from_slice(&bad);
        match load(&bytes) {
            Err(SaveError::Version { file, expected }) => {
                assert_eq!(file, SAVE_VERSION + 1);
                assert_eq!(expected, SAVE_VERSION);
            }
            other => panic!("ожидалась ошибка версии, получено {other:?}"),
        }
    }
}
