//! Файловый слой сохранения партии (`game.save-load`, спека
//! `docs/spec/save-load.md`).
//!
//! Разделение обязанностей — из железных правил (CLAUDE.md): ядро файлов не
//! пишет, оно кодирует байты (`sim::saveload`: магия, версия, превью,
//! снапшот). Здесь — всё, что в оригинале делает движок за скриптами: папка
//! профиля, расширение, список с датами, перезапись, удаление и ротация
//! сценарных автосейвов. Скрипты оригинала пути не строят вовсе, они зовут
//! `UserProfileSaveMap/LoadMap/DeleteMap` голым именем (спека §5) — здесь тот
//! же контракт: наружу ходит ИМЯ, папку и расширение подставляет [`SaveDir`].
//!
//! Что перенесено из оригинала дословно:
//!
//! * имена `autosave` и `quicksave`, каждый раз ПЕРЕЗАПИСЫВАЕМЫЕ
//!   (`doautosave.inc:24-29`, спека §8.2);
//! * ротация сценарных сейвов глубиной 5: `<имя>.autosave.5` удаляется,
//!   остальные съезжают на единицу, новый пишется в `.1`
//!   (`misc.script:3152-3168`, спека §8.3);
//! * условия автосейва (`doprogress.inc:524-537`) — [`AutosaveGate`];
//! * список новыми сверху (`showloadgame.inc:106-233`, спека §4.3);
//! * сейв = ВЕСЬ мир, а не «прогресс»; отказ на чужой версии — единственная
//!   линия несовместимости (спека §7.1, §12).
//!
//! Чего здесь нет и почему: экрана «Сохранить/Загрузить» (§4) — это клиент;
//! сетевой схемы «сервер шлёт команду, каждый пишет свой файл» (§9.2) — она
//! ждёт записи `network-save-enabled` в `coverage/improvements.ron`
//! (состояние `planned`), и до неё гейт автосейва, как в оригинале, требует
//! офлайна.

use crate::atomic_file::Pending;
use anyhow::{anyhow, Context};
use sim::World;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Расширение файла сейва. У оригинала это `.map` — сейв там буквально карта
/// (спека §1); у нас сейв — снапшот `World`, поэтому расширение своё.
pub const SAVE_EXT: &str = "save";

/// Имя файла автосейва по таймеру (`doautosave.inc:28`).
pub const AUTOSAVE_NAME: &str = "autosave";

/// Имя файла быстрого сохранения по F5 (`doautosave.inc:26`).
pub const QUICKSAVE_NAME: &str = "quicksave";

/// Глубина ротации СЦЕНАРНЫХ автосейвов (`misc.script:3152`).
pub const ROTATION_DEPTH: u32 = 5;

/// Запись списка сейвов: ровно то, что показывает экран оригинала, — имя и
/// дата (`showloadgame.inc:97-100`). Ни размера, ни карты, ни времени партии
/// экран не показывает (спека §4.2), поэтому и в записи их нет.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveEntry {
    /// Имя без папки и без расширения — как в поле ввода экрана.
    pub name: String,
    /// Время записи файла (в оригинале дата берётся у файловой системы —
    /// `UserGetProfileSaveDateByIndex`, внутрь файла она не пишется).
    pub modified: SystemTime,
}

/// Папка сейвов профиля (`…\<профиль>\saves\` оригинала, спека §5).
#[derive(Clone, Debug)]
pub struct SaveDir {
    root: PathBuf,
}

/// Публикация готового файла профиля. В случае ошибки записи прежний
/// файл остаётся на месте. Временный файл создаётся на том же томе.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("создание {}", dir.display()))?;
    }
    Pending::write(path, bytes)?.publish()
}

/// Перенести готовый временный файл на свободное имя в том же каталоге.
/// На Windows это работает и на томах без поддержки жёстких ссылок.
#[cfg(windows)]
pub fn publish_new(temp: &Path, target: &Path) -> std::io::Result<()> {
    if temp.parent() != target.parent() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    crate::room_archive::publish(temp, target)
}

impl SaveDir {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        SaveDir { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Путь файла по имени. Расширение дописывается, если его нет, и НЕ
    /// дублируется, если уже есть (правило оригинала, спека §5: `_misc_SaveMap`
    /// передаёт имя с расширением, экран — без).
    ///
    /// Имя проверяется: пустое имя и имя с разделителями пути отвергаются —
    /// оно приходит из текстового поля, а папка сейвов не должна становиться
    /// точкой записи в произвольное место.
    pub fn path(&self, name: &str) -> anyhow::Result<PathBuf> {
        let name = name.trim();
        if name.is_empty() {
            return Err(anyhow!("пустое имя сейва"));
        }
        if name.contains(['/', '\\', ':']) || name.starts_with('.') {
            return Err(anyhow!("недопустимое имя сейва: {name}"));
        }
        let dot_ext = format!(".{SAVE_EXT}");
        let file = if name.ends_with(&dot_ext) {
            name.to_string()
        } else {
            format!("{name}{dot_ext}")
        };
        Ok(self.root.join(file))
    }

    /// Есть ли такой сейв (экран спрашивает перезапись только для
    /// существующего имени, `eventloadgame.inc:155-162`).
    pub fn exists(&self, name: &str) -> bool {
        self.path(name).map(|p| p.is_file()).unwrap_or(false)
    }

    /// Записать готовые байты сейва. Запись атомарная (tmp рядом + rename),
    /// как у реплея: оборванная запись не должна оставлять полусейв вместо
    /// прежнего целого.
    pub fn write_bytes(&self, name: &str, bytes: &[u8]) -> anyhow::Result<PathBuf> {
        let path = self.path(name)?;
        write_atomic(&path, bytes)?;
        Ok(path)
    }

    /// Прочитать байты сейва.
    pub fn read_bytes(&self, name: &str) -> anyhow::Result<Vec<u8>> {
        let path = self.path(name)?;
        std::fs::read(&path).with_context(|| format!("чтение {}", path.display()))
    }

    /// Сохранить мир: снапшот + заголовок ядра (`sim::saveload`) + файл.
    /// `preview` — байты кадра момента сохранения (пусто = без превью, как у
    /// карт кампании оригинала).
    pub fn save_world(&self, name: &str, world: &World, preview: &[u8]) -> anyhow::Result<PathBuf> {
        let bytes = sim::saveload::save_with_preview(world, preview)
            .map_err(|e| anyhow!("кодек сейва: {e}"))?;
        self.write_bytes(name, &bytes)
    }

    /// Загрузить мир. Чужая магия и чужая версия отвергаются ЯДРОМ — здесь
    /// ошибка только оборачивается путём файла.
    pub fn load_world(&self, name: &str) -> anyhow::Result<World> {
        let bytes = self.read_bytes(name)?;
        sim::saveload::load(&bytes).map_err(|e| anyhow!("сейв {name}: {e}"))
    }

    /// Превью сейва без декода мира — для списка на экране загрузки
    /// (`showloadgame.inc:286`). Пусто = превью нет, панель остаётся пустой.
    pub fn preview(&self, name: &str) -> anyhow::Result<Vec<u8>> {
        let bytes = self.read_bytes(name)?;
        sim::saveload::preview(&bytes)
            .map(|p| p.to_vec())
            .map_err(|e| anyhow!("сейв {name}: {e}"))
    }

    /// Удалить сейв (`UserProfileDeleteMap`, `eventmodalmessage.inc:130-133`).
    pub fn delete(&self, name: &str) -> anyhow::Result<()> {
        let path = self.path(name)?;
        std::fs::remove_file(&path).with_context(|| format!("удаление {}", path.display()))
    }

    /// Список сейвов, НОВЫЕ СВЕРХУ (спека §4.3: ключ сортировки — дата,
    /// `ArraySort` + `ArrayPopValue`). Файлы чужих расширений и подпапки
    /// пропускаются; отсутствующая папка = пустой список, а не ошибка (её
    /// создаёт первая запись).
    pub fn list(&self) -> anyhow::Result<Vec<SaveEntry>> {
        let dir = match std::fs::read_dir(&self.root) {
            Ok(d) => d,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e).with_context(|| format!("чтение {}", self.root.display())),
        };
        let mut out = Vec::new();
        for entry in dir {
            let entry = entry.with_context(|| format!("обход {}", self.root.display()))?;
            let path = entry.path();
            if !path.is_file() || path.extension().and_then(|e| e.to_str()) != Some(SAVE_EXT) {
                continue;
            }
            let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let modified = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            out.push(SaveEntry {
                name: name.to_string(),
                modified,
            });
        }
        sort_newest_first(&mut out);
        Ok(out)
    }

    /// Ротация сценарных автосейвов (`misc.script:3152-3168`): `.autosave.5`
    /// удаляется как самый старый, `.autosave.N` переезжает в `.autosave.N+1`.
    /// После неё место `.autosave.1` свободно.
    pub fn rotate(&self, base: &str) -> anyhow::Result<()> {
        self.rotate_from(base, 1, || Ok(()))
    }

    // Один писатель. Откат при ошибке ввода-вывода, пока процесс жив.
    fn rotate_from(
        &self,
        base: &str,
        first: u32,
        publish: impl FnOnce() -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        use std::fs;
        let mut moved = Vec::new();
        let mut expired = None;
        let result = (|| {
            for n in (first..=ROTATION_DEPTH).rev() {
                let path = self.path(&rotated_name(base, n))?;
                match fs::symlink_metadata(&path) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(e).with_context(|| format!("чтение {}", path.display())),
                    Ok(meta) => anyhow::ensure!(meta.is_file(), "не файл: {}", path.display()),
                }
                let next = if n == ROTATION_DEPTH {
                    let backup = Pending::park(&path)?;
                    expired = Some(backup.clone());
                    backup
                } else {
                    let next = self.path(&rotated_name(base, n + 1))?;
                    fs::rename(&path, &next)
                        .with_context(|| format!("rename в {}", next.display()))?;
                    next
                };
                moved.push((path, next));
            }
            publish()
        })();
        if let Err(error) = result {
            // При двойной ошибке не продолжать: следующая операция
            // перезаписала бы единственную уцелевшую копию.
            for (original, current) in moved.into_iter().rev() {
                fs::rename(&current, &original).with_context(|| {
                    format!(
                        "{error:#}; не удалось вернуть {} из {}",
                        original.display(),
                        current.display()
                    )
                })?;
            }
            return Err(error);
        }
        if let Some(path) = expired {
            // Новый набор уже опубликован. Повторять ротацию из-за
            // неудалённого резерва нельзя.
            if let Err(e) = fs::remove_file(&path) {
                eprintln!("не удалось удалить резерв {}: {e}", path.display());
            }
        }
        Ok(())
    }

    /// Сценарное сохранение: ротация плюс запись в `<base>.autosave.1`
    /// (`misc.script:3168`; сценарная загрузка всегда берёт `.1`,
    /// `scenario.script:3108`).
    pub fn save_scenario_world(
        &self,
        base: &str,
        world: &World,
        preview: &[u8],
    ) -> anyhow::Result<PathBuf> {
        let latest = self.path(&rotated_name(base, 1))?;
        let second = self.path(&rotated_name(base, 2))?;
        let bytes = sim::saveload::save_with_preview(world, preview)
            .map_err(|e| anyhow!("кодек сейва: {e}"))?;
        std::fs::create_dir_all(&self.root)
            .with_context(|| format!("создание {}", self.root.display()))?;
        let new = Pending::write(&latest, &bytes)?;
        // Подготовить оба файла до ротации. Даже если публикация оборвётся
        // после сдвига архива, .1 остаётся доступным до последнего rename.
        let previous = match std::fs::File::open(&latest) {
            Ok(mut file) => Some(Pending::prepare(&second, |out| {
                std::io::copy(&mut file, out)?;
                out.set_modified(file.metadata()?.modified()?)
            })?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e).with_context(|| format!("чтение {}", latest.display())),
        };
        self.rotate_from(base, 2, || {
            let Some(previous) = previous else {
                return new.publish();
            };
            previous.publish()?;
            new.publish().inspect_err(|_| {
                // Это копия прежнего .1. При неудаче .1 ещё на месте.
                let _ = std::fs::remove_file(&second);
            })
        })?;
        Ok(latest)
    }
}

/// Имя слота ротации: `<база>.autosave.<N>` (`misc.script:3133`).
pub fn rotated_name(base: &str, enumber: u32) -> String {
    let base = base.strip_suffix(&format!(".{SAVE_EXT}")).unwrap_or(base);
    format!("{base}.autosave.{enumber}")
}

/// Порядок списка: новые сверху, при равной дате — по имени (у оригинала
/// ключ сортировки огрублён до минуты и одинаковые даты разводятся вручную,
/// `showloadgame.inc:136, 176-183`; нам достаточно устойчивого порядка).
pub fn sort_newest_first(entries: &mut [SaveEntry]) {
    entries.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.name.cmp(&b.name)));
}

/// Условия автосейва по таймеру — построчный перенос `doprogress.inc:524-537`.
/// Часы (450 игровых секунд, порог 10 с) живут в ядре: `sim::saveload::autosave`.
#[derive(Clone, Copy, Debug)]
pub struct AutosaveGate {
    /// `gProfile.bautosave` — чекбокс «Автосохранение», умолчание включено
    /// (`profile.script:27`). Настройка профиля, в сейв не попадает.
    pub enabled: bool,
    /// `gInterface.gamemode = game` и `gMap.gamestage = started`: партия идёт.
    pub match_running: bool,
    /// `_net_IsReplay` — в повторе автосейва нет.
    pub replay: bool,
    /// `GetProgressingPauseMode` — на паузе автосейва нет.
    pub paused: bool,
    /// `GetTimeSpeedFactor` — при ускорении от 100 автосейва нет.
    pub speed_factor: u32,
    /// `_net_IsOffline` — в сетевой партии автосейв не срабатывает (спека
    /// §8.1; ветка для сети в оригинале закомментирована). Снятие запрета
    /// ждёт записи `network-save-enabled` (`improvements.ron`, `planned`).
    pub offline: bool,
}

impl Default for AutosaveGate {
    fn default() -> Self {
        AutosaveGate {
            enabled: true,
            match_running: true,
            replay: false,
            paused: false,
            // Нормальная скорость = 10 (init.script:100 SetTimeSpeedFactor(10)).
            speed_factor: 10,
            offline: true,
        }
    }
}

impl AutosaveGate {
    /// Все условия оригинала, КРОМЕ часов. Условие `not GetUseZLib` не
    /// переносится: сжатия у нас нет вовсе (у оригинала оно тоже выключено —
    /// `SetUseZLib(False)`, `init.script:237`).
    pub fn allows(&self) -> bool {
        self.enabled
            && self.match_running
            && !self.replay
            && !self.paused
            && self.offline
            && self.speed_factor < sim::saveload::autosave::MAX_SPEED_FACTOR
    }

    /// Пора ли писать `autosave` РОВНО на этом тике.
    pub fn due(&self, tick: u64) -> bool {
        self.allows() && sim::saveload::autosave::due(tick)
    }

    /// То же для цикла, который точный тик может проскочить: хост тикает
    /// пачкой, когда догоняет расписание. Отдаёт последнее наступившее окно,
    /// если оно новее уже записанного (`last_saved`), иначе `None`.
    pub fn due_window(&self, head: u64, last_saved: u64) -> Option<u64> {
        use sim::saveload::autosave::{MIN_TICK, PERIOD_TICKS};
        if !self.allows() {
            return None;
        }
        let window = head - head % PERIOD_TICKS;
        (window > MIN_TICK && window > last_saved).then_some(window)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::snapshot::state_hash;

    fn tmp_dir(tag: &str) -> SaveDir {
        let dir = std::env::temp_dir().join(format!("cr3-saves-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        SaveDir::new(dir)
    }

    /// Небольшая живая партия: rng прокручен, юниты подвигались.
    fn sample_world(seed: u64) -> World {
        let mut w = World::new(seed, sim::Map::open(48, 48), sim::scenario::m1_classes());
        for k in 0..6 {
            w.spawn(0, 0, sim::Map::tile_center(10 + k, 12));
            w.spawn(1, 0, sim::Map::tile_center(10 + k, 16));
        }
        for _ in 0..23 {
            w.step(&[]);
        }
        w
    }

    /// Круг сохранения через ФАЙЛ: сохранил → загрузил → state-hash совпал
    /// (спека §14.1).
    #[test]
    fn file_round_trip_preserves_state_hash() {
        let dir = tmp_dir("roundtrip");
        let w = sample_world(11);
        dir.save_world("mysave", &w, &[]).unwrap();
        let restored = dir.load_world("mysave").unwrap();
        assert_eq!(state_hash(&w), state_hash(&restored));
    }

    /// «Свежий процесс»: мир, поднятый из файла, ничего не знает об исходном и
    /// дальше шагает бит-в-бит так же (у нас это строже оригинала — запись
    /// `save-bitexact-no-timer-reseed` в improvements.ron).
    #[test]
    fn loaded_in_fresh_world_steps_identically() {
        let dir = tmp_dir("fresh");
        let mut w = sample_world(12);
        dir.save_world("mysave", &w, &[]).unwrap();
        drop(sample_world(99)); // посторонняя партия между сохранением и загрузкой
        let mut restored = dir.load_world("mysave").unwrap();
        assert_eq!(state_hash(&w), state_hash(&restored));
        for _ in 0..30 {
            w.step(&[]);
            restored.step(&[]);
            assert_eq!(state_hash(&w), state_hash(&restored));
        }
    }

    /// Чужая версия формата не грузится молча (спека §14.2).
    #[test]
    fn foreign_version_is_refused() {
        let dir = tmp_dir("version");
        let w = sample_world(13);
        let mut bytes = sim::saveload::save(&w).unwrap();
        let bad = (sim::saveload::SAVE_VERSION + 1).to_le_bytes();
        bytes[4..8].copy_from_slice(&bad);
        dir.write_bytes("fromfuture", &bytes).unwrap();
        let err = dir.load_world("fromfuture").unwrap_err().to_string();
        assert!(err.contains("версия сейва"), "{err}");
        // Чужой файл вовсе (не сейв) — тоже отказ.
        dir.write_bytes("garbage", b"not a save at all").unwrap();
        assert!(dir.load_world("garbage").is_err());
    }

    /// Превью читается без декода мира; его отсутствие — не ошибка.
    #[test]
    fn preview_is_readable_without_loading_the_world() {
        let dir = tmp_dir("preview");
        let w = sample_world(14);
        dir.save_world("withshot", &w, &[1, 2, 3, 4, 5]).unwrap();
        dir.save_world("noshot", &w, &[]).unwrap();
        assert_eq!(dir.preview("withshot").unwrap(), vec![1, 2, 3, 4, 5]);
        assert!(dir.preview("noshot").unwrap().is_empty());
    }

    /// Имя: расширение дописывается и не дублируется, путь наружу не ведёт.
    #[test]
    fn name_gets_extension_once_and_never_escapes_the_folder() {
        let dir = tmp_dir("names");
        let a = dir.path("autosave").unwrap();
        let b = dir.path("autosave.save").unwrap();
        assert_eq!(a, b);
        assert_eq!(a.file_name().unwrap().to_str().unwrap(), "autosave.save");
        assert!(dir.path("..\\..\\evil").is_err());
        assert!(dir.path("sub/dir").is_err());
        assert!(dir.path("   ").is_err());
    }

    /// Автосейв и быстрый сейв ПЕРЕЗАПИСЫВАЮТ свой файл: сколько раз ни
    /// сохраняй, файлов остаётся по одному (спека §14.5).
    #[test]
    fn autosave_and_quicksave_overwrite_themselves() {
        let dir = tmp_dir("overwrite");
        for tickish in 0..3u64 {
            dir.save_world(AUTOSAVE_NAME, &sample_world(20 + tickish), &[])
                .unwrap();
            dir.save_world(QUICKSAVE_NAME, &sample_world(30 + tickish), &[])
                .unwrap();
        }
        let mut names: Vec<String> = dir.list().unwrap().into_iter().map(|e| e.name).collect();
        names.sort();
        assert_eq!(names, vec!["autosave".to_string(), "quicksave".to_string()]);
        // Содержимое — от ПОСЛЕДНЕГО сохранения.
        assert_eq!(
            state_hash(&dir.load_world(AUTOSAVE_NAME).unwrap()),
            state_hash(&sample_world(22))
        );
    }

    #[test]
    fn autosave_does_not_reuse_an_unfinished_write() {
        let dir = tmp_dir("unfinished");
        let path = dir.path(AUTOSAVE_NAME).unwrap();
        let pending = path.with_extension("save.tmp");
        std::fs::write(&pending, b"unfinished").unwrap();
        dir.write_bytes(AUTOSAVE_NAME, b"new").unwrap();
        assert_eq!(std::fs::read(pending).unwrap(), b"unfinished");
        assert_eq!(dir.read_bytes(AUTOSAVE_NAME).unwrap(), b"new");
        assert_eq!(dir.list().unwrap().len(), 1);
    }

    #[test]
    fn failed_publication_leaves_no_partial_save() {
        let dir = tmp_dir("blocked");
        let path = dir.path(AUTOSAVE_NAME).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(dir.write_bytes(AUTOSAVE_NAME, b"new").is_err());
        assert!(path.is_dir());
        assert_eq!(std::fs::read_dir(dir.root()).unwrap().count(), 1);
    }

    #[test]
    fn scenario_write_failure_keeps_all_five_slots_and_allows_retry() {
        let dir = tmp_dir("rotation-error");
        for seed in 1..=5 {
            dir.save_scenario_world("mission", &sample_world(seed), &[])
                .unwrap();
        }
        let slot = |n| rotated_name("mission", n);
        let obstacle = dir.path(&slot(1)).unwrap().with_extension("save.tmp");
        std::fs::create_dir(&obstacle).unwrap();
        let next = sample_world(6);
        assert!(dir.save_scenario_world("mission", &next, &[]).is_err());
        for n in 1..=5 {
            assert_eq!(
                state_hash(&dir.load_world(&slot(n)).unwrap()),
                state_hash(&sample_world(u64::from(6 - n)))
            );
        }
        std::fs::remove_dir(obstacle).unwrap();
        dir.save_scenario_world("mission", &next, &[]).unwrap();
        assert_eq!(
            state_hash(&dir.load_world(&slot(1)).unwrap()),
            state_hash(&next)
        );
        assert_eq!(
            state_hash(&dir.load_world(&slot(2)).unwrap()),
            state_hash(&sample_world(5))
        );
    }

    #[test]
    fn sparse_rotation_rolls_back_without_touching_foreign_temp() {
        use std::fs;
        let dir = tmp_dir("rotation-gaps");
        let slot = |n| dir.path(&rotated_name("mission", n)).unwrap();
        let temp = slot(5).with_extension("save.tmp");
        fs::write(&temp, b"other writer").unwrap();
        fs::write(slot(1), b"latest").unwrap();
        fs::write(slot(3), b"third").unwrap();
        fs::write(slot(5), b"oldest").unwrap();
        let result = dir.rotate_from("mission", 2, || {
            assert_eq!(fs::read(slot(4))?, b"third");
            assert!(!slot(5).exists());
            anyhow::bail!("interrupted before publication")
        });
        assert!(result.unwrap_err().to_string().contains("interrupted"));
        assert_eq!(fs::read(slot(1)).unwrap(), b"latest");
        assert_eq!(fs::read(slot(3)).unwrap(), b"third");
        assert_eq!(fs::read(slot(5)).unwrap(), b"oldest");
        assert_eq!(fs::read(&temp).unwrap(), b"other writer");
        assert_eq!(fs::read_dir(dir.root()).unwrap().count(), 4);
        dir.rotate("mission").unwrap();
        assert_eq!(fs::read(slot(2)).unwrap(), b"latest");
        assert_eq!(fs::read(slot(4)).unwrap(), b"third");
        assert_eq!(fs::read(temp).unwrap(), b"other writer");
        assert_eq!(fs::read_dir(dir.root()).unwrap().count(), 3);
    }

    #[cfg(windows)]
    #[test]
    fn locked_latest_slot_survives_failed_final_rename() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tmp_dir("rotation-lock");
        let previous = sample_world(11);
        let next = sample_world(12);
        let path = dir.save_scenario_world("mission", &previous, &[]).unwrap();
        // Разрешить чтение для архива, запретить удаление и замену файла.
        let lock = std::fs::File::options()
            .read(true)
            .share_mode(1) // FILE_SHARE_READ
            .open(&path)
            .unwrap();
        assert!(dir.save_scenario_world("mission", &next, &[]).is_err());
        let saved = dir.load_world(&rotated_name("mission", 1)).unwrap();
        assert_eq!(state_hash(&saved), state_hash(&previous));
        assert_eq!(std::fs::read_dir(dir.root()).unwrap().count(), 1);
        drop(lock);
        dir.save_scenario_world("mission", &next, &[]).unwrap();
        let saved = dir.load_world(&rotated_name("mission", 1)).unwrap();
        assert_eq!(state_hash(&saved), state_hash(&next));
    }

    #[cfg(windows)]
    #[test]
    fn failed_rotation_preserves_all_slots_and_timestamps() {
        use std::fs::{self, File};
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tmp_dir("rotation-all-locks");
        let slot = |n| dir.path(&rotated_name("mission", n)).unwrap();
        for n in 1..=ROTATION_DEPTH {
            let path = slot(n);
            dir.save_world(
                &rotated_name("mission", n),
                &sample_world(u64::from(n)),
                &[],
            )
            .unwrap();
            File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(
                    SystemTime::UNIX_EPOCH
                        + std::time::Duration::from_secs(1_700_000_000 + 2 * u64::from(n)),
                )
                .unwrap();
        }
        let read = |n| {
            let path = slot(n);
            (
                fs::read(&path).unwrap(),
                fs::metadata(path).unwrap().modified().unwrap(),
            )
        };
        let originals: Vec<_> = (1..=ROTATION_DEPTH).map(read).collect();
        let next = sample_world(100);
        for blocked in [1, 1, 2, 3, 4, 5] {
            let _lock = File::options()
                .read(true)
                .share_mode(1)
                .open(slot(blocked))
                .unwrap();
            assert!(dir.save_scenario_world("mission", &next, &[]).is_err());
            for n in 1..=ROTATION_DEPTH {
                assert!(
                    read(n) == originals[n as usize - 1],
                    "blocked={blocked}, slot={n}"
                );
            }
            assert_eq!(
                fs::read_dir(dir.root()).unwrap().count(),
                ROTATION_DEPTH as usize
            );
        }
        dir.save_scenario_world("mission", &next, &[]).unwrap();
        assert_eq!(
            state_hash(&dir.load_world(&rotated_name("mission", 1)).unwrap()),
            state_hash(&next)
        );
        for n in 2..=ROTATION_DEPTH {
            assert!(read(n) == originals[n as usize - 2], "slot={n}");
        }
    }

    /// Ротация сценарных сейвов: не больше пяти, `.1` — самый свежий,
    /// шестое сохранение выбрасывает самый старый (спека §8.3, §14.5).
    #[test]
    fn scenario_rotation_keeps_five_newest() {
        let dir = tmp_dir("rotation");
        for i in 0..7u64 {
            dir.save_scenario_world("mission1", &sample_world(40 + i), &[])
                .unwrap();
        }
        let mut names: Vec<String> = dir.list().unwrap().into_iter().map(|e| e.name).collect();
        names.sort();
        assert_eq!(
            names,
            (1..=5)
                .map(|n| format!("mission1.autosave.{n}"))
                .collect::<Vec<_>>()
        );
        // `.1` — последнее сохранение, `.5` — то, что было пятым с конца.
        assert_eq!(
            state_hash(&dir.load_world("mission1.autosave.1").unwrap()),
            state_hash(&sample_world(46))
        );
        assert_eq!(
            state_hash(&dir.load_world("mission1.autosave.5").unwrap()),
            state_hash(&sample_world(42))
        );
    }

    /// Удаление и `exists` — то, что нужно экрану (кнопка «Удалить», вопрос о
    /// перезаписи).
    #[test]
    fn delete_removes_the_file() {
        let dir = tmp_dir("delete");
        dir.save_world("doomed", &sample_world(50), &[]).unwrap();
        assert!(dir.exists("doomed"));
        dir.delete("doomed").unwrap();
        assert!(!dir.exists("doomed"));
        assert!(dir.list().unwrap().is_empty());
        assert!(dir.delete("doomed").is_err());
    }

    /// Список — новыми сверху (порядок ключа спеки §4.3).
    #[test]
    fn list_is_sorted_newest_first() {
        let t = |secs: u64| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs);
        let mut v = vec![
            SaveEntry {
                name: "old".into(),
                modified: t(100),
            },
            SaveEntry {
                name: "new".into(),
                modified: t(300),
            },
            SaveEntry {
                name: "b-same".into(),
                modified: t(200),
            },
            SaveEntry {
                name: "a-same".into(),
                modified: t(200),
            },
        ];
        sort_newest_first(&mut v);
        let names: Vec<&str> = v.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["new", "a-same", "b-same", "old"]);
    }

    /// Гейт автосейва: 450 игровых секунд, не раньше 10-й, и каждое условие
    /// оригинала гасит его в одиночку (спека §14.4).
    #[test]
    fn autosave_gate_repeats_the_original_conditions() {
        let g = AutosaveGate::default();
        assert!(!g.due(0), "тик 0 — партия ещё не началась");
        assert!(!g.due(199));
        assert!(!g.due(8_999));
        assert!(g.due(9_000), "450 игровых секунд");
        assert!(g.due(18_000));
        assert!(!g.due(9_001), "срабатывает ровно один тик из 9000");

        let off = |f: fn(&mut AutosaveGate)| {
            let mut g = AutosaveGate::default();
            f(&mut g);
            g.due(9_000)
        };
        assert!(!off(|g| g.enabled = false), "чекбокс выключен");
        assert!(!off(|g| g.paused = true), "пауза");
        assert!(!off(|g| g.replay = true), "повтор");
        assert!(!off(|g| g.match_running = false), "партия не идёт");
        assert!(!off(|g| g.offline = false), "сетевая партия");
        assert!(!off(|g| g.speed_factor = 100), "ускорение ≥ 100");
        assert!(off(|g| g.speed_factor = 99), "ускорение 99 — можно");
    }

    /// Окно автосейва для цикла, тикающего пачкой: точный тик можно
    /// проскочить, но пропустить автосейв — нельзя, и лишнего он не пишет.
    #[test]
    fn autosave_window_survives_a_skipped_tick() {
        let g = AutosaveGate::default();
        assert_eq!(g.due_window(9_003, 0), Some(9_000), "точный тик проскочен");
        assert_eq!(g.due_window(9_003, 9_000), None, "окно уже записано");
        assert_eq!(g.due_window(8_999, 0), None, "окно ещё не наступило");
        assert_eq!(g.due_window(18_010, 9_000), Some(18_000));
        assert_eq!(g.due_window(150, 0), None, "порог 200 тиков");
        let paused = AutosaveGate {
            paused: true,
            ..AutosaveGate::default()
        };
        assert_eq!(paused.due_window(9_003, 0), None);
    }
}
