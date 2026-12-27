//! Внутренний протокол одного задания. Путь передаётся по каналу вместе
//! с данными. Публикуется только полностью прочитанная запись.
use crate::atomic_file::Pending;
use anyhow::{anyhow, ensure, Context};
use serde::{Deserialize, Serialize};
use sim::Replay;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use xxhash_rust::xxh3::xxh3_64;

const ARG: &str = "--replay-writer";
const TEST: &str = "CR_REPLAY_WRITER_TEST";
const RESPONSE: &[u8] = b"CR_REPLAY_RESULT\0";

#[derive(Serialize, Deserialize)]
pub(super) struct Published {
    pub path: PathBuf,
    hash: u64,
}

#[derive(Serialize, Deserialize)]
enum Request {
    Auto(PathBuf, Option<Published>),
    Manual(PathBuf),
}

pub(super) fn executable(path: &Path) -> Command {
    let mut command = pipe_command(path);
    command.arg(ARG);
    command
}

fn pipe_command(path: &Path) -> Command {
    let mut command = Command::new(path);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}

pub(super) fn command(test: Option<&str>) -> anyhow::Result<Command> {
    let path = std::env::current_exe()?;
    let Some(test) = test else {
        return Ok(executable(&path));
    };
    let mut command = pipe_command(&path);
    command
        .args(["--exact", test, "--nocapture"])
        .env(TEST, "1");
    Ok(command)
}

pub(super) fn automatic(
    command: &mut Command,
    path: &Path,
    previous: Option<&Published>,
    replay: &Replay,
) -> anyhow::Result<Published> {
    let request = Request::Auto(
        path.to_owned(),
        previous.map(|p| Published {
            path: p.path.clone(),
            hash: p.hash,
        }),
    );
    exchange(command, request, replay)?.context("писатель не сообщил путь записи")
}

pub(super) fn manual(command: &mut Command, path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    exchange(command, Request::Manual(path.to_owned()), bytes)?;
    Ok(())
}

fn exchange(
    command: &mut Command,
    request: Request,
    body: &(impl Serialize + ?Sized),
) -> anyhow::Result<Option<Published>> {
    let mut child = command.spawn().context("запуск процесса записи повтора")?;
    let sent = (|| -> anyhow::Result<()> {
        let mut pipe = BufWriter::new(child.stdin.take().unwrap());
        let config = bincode::config::standard();
        bincode::serde::encode_into_std_write(request, &mut pipe, config)?;
        bincode::serde::encode_into_std_write(body, &mut pipe, config)?;
        pipe.flush()?;
        Ok(())
    })();
    // Даже после обрыва stdin забираем статус и освобождаем процесс.
    let output = child.wait_with_output()?;
    let Some(start) = output
        .stdout
        .windows(RESPONSE.len())
        .position(|s| s == RESPONSE)
    else {
        sent.context("передача данных процессу записи")?;
        anyhow::bail!(
            "писатель завершился без ответа ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let reply = &output.stdout[start + RESPONSE.len()..];
    let (result, _): (Result<Option<Published>, String>, _) =
        bincode::serde::decode_from_slice(reply, bincode::config::standard())?;
    let result = result.map_err(anyhow::Error::msg)?;
    sent?;
    ensure!(
        output.status.success(),
        "писатель завершился с ошибкой: {}",
        output.status
    );
    Ok(result)
}

/// Вызвать до инициализации GUI. Ручное сохранение использует клиентские
/// проверки имени, каталога и канонического содержимого.
pub fn replay_writer_main(
    manual: impl FnOnce(&Path, &[u8]) -> Result<(), String>,
) -> anyhow::Result<bool> {
    let arg = std::env::args_os().nth(1);
    let test = arg.as_deref() == Some("--exact".as_ref()) && std::env::var_os(TEST).is_some();
    if arg.as_deref() != Some(ARG.as_ref()) && !test {
        return Ok(false);
    }
    let mut input = BufReader::new(io::stdin().lock());
    let result = receive(&mut input, manual).map_err(|err| format!("{err:#}"));
    let mut output = io::stdout().lock();
    output.write_all(RESPONSE)?;
    bincode::serde::encode_into_std_write(&result, &mut output, bincode::config::standard())?;
    output.flush()?;
    result.map_err(anyhow::Error::msg)?;
    Ok(true)
}

fn receive(
    input: &mut impl Read,
    manual: impl FnOnce(&Path, &[u8]) -> Result<(), String>,
) -> anyhow::Result<Option<Published>> {
    let config = bincode::config::standard();
    let request = bincode::serde::decode_from_std_read(input, config)?;
    let end = |input: &mut dyn Read| -> anyhow::Result<()> {
        ensure!(input.read(&mut [0])? == 0, "лишние данные после повтора");
        Ok(())
    };
    match request {
        Request::Auto(path, previous) => {
            let replay: Replay = bincode::serde::decode_from_std_read(input, config)?;
            end(input)?;
            ensure!(
                replay.version == sim::replay::REPLAY_VERSION,
                "неверная версия повтора"
            );
            publish(&path, previous.as_ref(), &replay).map(Some)
        }
        Request::Manual(path) => {
            let bytes: Vec<u8> = bincode::serde::decode_from_std_read(input, config)?;
            end(input)?;
            manual(&path, &bytes).map_err(anyhow::Error::msg)?;
            Ok(None)
        }
    }
}

pub(super) fn publish(
    path: &Path,
    previous: Option<&Published>,
    replay: &Replay,
) -> anyhow::Result<Published> {
    let bytes = replay
        .encode()
        .map_err(|err| anyhow!("кодек повтора: {err}"))?;
    let path = match previous {
        Some(old) => {
            let pending = Pending::write(&old.path, &bytes)?;
            ensure!(
                xxh3_64(&std::fs::read(&old.path)?) == old.hash,
                "контрольная точка заменена другим файлом"
            );
            pending.publish()?;
            old.path.clone()
        }
        None => Pending::write(path, &bytes)?.publish_replay(replay.seed)?,
    };
    Ok(Published {
        path,
        hash: xxh3_64(&bytes),
    })
}
