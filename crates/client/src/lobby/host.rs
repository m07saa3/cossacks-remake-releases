//! Переход в матч: сборка [`server::HostArgs`] из состояния экрана и
//! распаковка наборов расстановки из копии игрока.

use super::*;

/// Применяем подтверждённые настройки на старте партии. В «Своей игре»
/// UDP слушает все интерфейсы даже при игре с ботами. Для автосохранения
/// важен режим партии, а не адрес сокета (save-load.md §8.1).
pub fn start_args(
    lobby: &LobbyState,
    port: u16,
    seed: u64,
    settings: &crate::settings::SettingsStore,
    settings_file: &Path,
) -> server::HostArgs {
    use crate::hostctl::HostMode;
    let mut args = to_host_args(lobby, port, seed);
    if settings.game.autosave && HostMode::from_menu(&args) == HostMode::Solo {
        args.saves = Some(settings_file.with_file_name("saves"));
    }
    args
}

/// Параметры хоста для «Начать игру»: настоящая партия со слотами и опциями
/// экрана. Наша сторона — слот 0.
///
/// Опции генератора («Сезон», «Тип карты», «Вид рельефа», «Ресурсы») уезжают
/// СЫРЫМИ ТЕГАМИ, вместе с «Случайно»: розыгрыш делает ядро по сиду партии
/// ([`sim::start::MapOptions::resolve`], задача П23). Иначе бросок остался бы
/// на экране — вне снапшота и state-hash, — и два узла собрали бы разные
/// карты, ничего друг другу не сказав. Ровно та же схема была заведена для
/// «Стартовых ресурсов» ([`sim::start::resolve_resource_start`]).
///
/// **Слот с ИИ теперь ДЕЙСТВИТЕЛЬНО ВОДИТСЯ ботом** — это следствие задачи
/// П23, и оно шире, чем формулировка решения владельца 13.08 «закрыть без
/// бота». Цепочка: `MatchSlot::bot = Some(уровень)` →
/// [`sim::MatchStart::bots`] → `World::set_bot` в `start::deploy` (первый в
/// истории вызывающий: до П23 у метода не было ни одного) → гейт захода ИИ
/// `is_bot() && in_game()` при `stage == Running` (`sim::ai`), а `ai::run`
/// стоит фазой в `World::step`. Партия из лобби объявляется настоящей
/// (`sandbox = false`), значит слот-бот нанимает юнитов и собирает армии.
/// Заодно уровень становится сложностью слота (`gPlayer[i].difficulty`,
/// initmapgen.inc:131-133) — от неё зависят пороги голода и бунта.
///
/// Оставлять ли включённого скирмишного бота в лобби — вопрос владельцу
/// (`docs/port/questions.md`, оборот П23). Выключается он ОДНОЙ строкой: если
/// ответ будет «бота не включать», здесь ставится `bot: None`, и вся остальная
/// дорога уровня до партии остаётся рабочей.
pub fn to_host_args(lobby: &LobbyState, port: u16, seed: u64) -> server::HostArgs {
    let nations = resolve_random_nations(&lobby.slots, lobby.dlcs, seed);
    let slots: Vec<sim::scenario::MatchSlot> = lobby
        .slots
        .iter()
        .zip(nations)
        .enumerate()
        .take(lobby.rows())
        .filter_map(|(i, (s, cid))| {
            cid.map(|cid| sim::scenario::MatchSlot {
                owner: i as u8,
                cid,
                team: s.team,
                // `bai` (classes.script:107) + `aidifficulty` (:105).
                bot: s.ai.then_some(s.ai_difficulty),
                // Цвет из строки лобби едет в ЗАПИСЬ матча (`MatchStart::colors`).
                color: s.color,
            })
        })
        .collect();
    server::HostArgs {
        port,
        saves: None,
        scenario: server::Scenario::Match,
        game_speed: u8::try_from(lobby.add.gamespeed)
            .ok()
            .filter(|&s| s <= 2)
            .unwrap_or(server::DEFAULT_MATCH_SPEED),
        per_side: 0, // партии не нужен: состав задаёт набор расстановки
        set: lobby.add.starting_units,
        ticks: 0,
        seed,
        auto: false,
        record: std::path::PathBuf::from("matches"),
        lan: true, // 0.0.0.0 — друг заходит по IP хоста
        lobby: server::MatchLobby {
            slots,
            // Сырые теги: «Случайно» (ресурсы 4, тип карты 9, рельеф 5,
            // залежи 3, сезон -1) разыгрывает ядро внутри партии.
            resource_start: lobby.gen.resource_start,
            resource_mines: lobby.gen.resource_mines,
            terrain_type: lobby.gen.terrain_type,
            relief_type: lobby.gen.relief_type,
            season: lobby.gen.season as i8,
            dlcs: lobby.dlcs,
            century18: sim::start::Century18::from_tag(lobby.add.century18),
            peacetime: lobby.add.peacetime,
            population_limit: lobby.add.limit,
            balloon: lobby.add.balloon,
            cannons: lobby.add.cannons,
            capture: lobby.add.capture,
            marketdip: lobby.add.marketdip,
            // «Союзники: как есть / рядом» (`additional.teams`,
            // dmscript.global:1086-1087 → `dogenerate.inc:1131`): выбор
            // экрана доезжает до генератора (кирпич N-C126, долг N-K87).
            spawn_allies: lobby.add.teams,
            // Размер карты — единственная опция генератора, у которой
            // «Случайно» нет вовсе: тег переводится в тайлы здесь.
            map_size: map_size_tiles(lobby.gen.map_size),
            // Цвета комнаты для ВОШЕДШИХ по адресу: хост раздаст эту таблицу
            // в `Welcome` (аналог рассылки состава комнаты,
            // `miscext2.script:2346`). Своей копии лобби у гостя нет, и без
            // таблицы он красил бы все стороны по индексу.
            colors: match_colors(lobby),
            ..server::MatchLobby::default()
        },
    }
}

/// Наборы расстановки 1..13 читаются хостом из `extracted/starting.ron`; без
/// файла партия молча стартует «18 крестьянами».
pub fn ensure_starting(game_dir: &Option<std::path::PathBuf>) {
    let Some(dir) = game_dir else {
        return;
    };
    let out = Path::new("extracted/starting.ron");
    if out.is_file() {
        return;
    }
    let db = spec_extractor::starting::read(dir);
    let res = std::fs::create_dir_all("extracted").and_then(|()| {
        db.save(out)
            .map_err(|e| std::io::Error::other(e.to_string()))
    });
    match res {
        Ok(()) => info!("партия: starting.ron извлечён из {}", dir.display()),
        Err(e) => warn!("партия: наборы расстановки не извлеклись ({e}) — 18 крестьян"),
    }
}
