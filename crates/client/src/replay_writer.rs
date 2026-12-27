//! Общая очередь на сессию. Для каждого итога и ручного сохранения
//! запускается отдельный процесс. Контрольные точки пишет поток очереди.
//! Хосты, в том числе мигрировавшие, стартуют из разных потоков.
use crate::save_replay::storage;
use bevy::prelude::*;
use server::ReplayWriter;
use std::{
    path::Path,
    sync::{mpsc, Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

static WRITER: OnceLock<ReplayWriter> = OnceLock::new();
type Reply = mpsc::Receiver<Result<(), String>>;
static UNREAD: Mutex<Vec<Reply>> = Mutex::new(Vec::new());

/// Ответ живёт до показа в форме или до передачи общему обработчику.
/// Форма может исчезнуть и после отправки ответа, но до следующего кадра.
pub struct Manual(Option<Reply>);

impl Manual {
    pub fn poll(&mut self) -> Option<Result<(), String>> {
        let result = match self.0.as_ref()?.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err("Процесс записи повтора прерван".into()),
        };
        self.0 = None;
        Some(result)
    }
}

impl Drop for Manual {
    fn drop(&mut self) {
        if let Some(reply) = self.0.take() {
            UNREAD.lock().unwrap().push(reply);
        }
    }
}

fn unread_errors() -> Vec<String> {
    let mut errors = Vec::new();
    UNREAD
        .lock()
        .unwrap()
        .retain(|reply| match reply.try_recv() {
            Err(mpsc::TryRecvError::Empty) => true,
            Ok(Err(error)) => {
                errors.push(error);
                false
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                errors.push("Процесс записи повтора прерван".into());
                false
            }
            Ok(Ok(())) => false,
        });
    errors
}

pub fn start(writer: ReplayWriter) -> anyhow::Result<()> {
    WRITER
        .set(writer)
        .map_err(|_| anyhow::anyhow!("Процесс записи повтора уже запущен"))
}

pub fn active() -> bool {
    WRITER.get().is_some()
}

pub fn run_host(run: impl FnOnce() -> anyhow::Result<()>) -> anyhow::Result<()> {
    match WRITER.get() {
        Some(writer) => writer.run(run),
        None => run(), // Изолированные тесты хоста без приложения.
    }
}

pub fn save_manual(input: &str, bytes: Arc<Vec<u8>>) -> Result<Manual, String> {
    let path = storage::directory().join(storage::filename(input)?);
    if let Some(writer) = WRITER.get() {
        return writer
            .save_manual(path, bytes)
            .map(|reply| Manual(Some(reply)));
    }
    #[cfg(test)]
    {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(write_manual(&path, &bytes));
        });
        Ok(Manual(Some(rx)))
    }
    #[cfg(not(test))]
    Err("Процесс записи повтора недоступен".into())
}

fn write_manual(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("Некорректное имя повтора")?;
    storage::save(path.parent().ok_or("Нет каталога повторов")?, name, bytes)
}

pub fn worker() -> anyhow::Result<bool> {
    server::replay_writer_main(write_manual)
}

#[cfg(test)]
pub fn test_start() {
    let writer = match std::env::var_os("CR_REPLAY_EXE") {
        Some(exe) => ReplayWriter::for_exe(Path::new(&exe)),
        None => ReplayWriter::for_test("replay_writer::test_worker"),
    };
    start(writer.unwrap()).unwrap();
}

#[cfg(test)]
pub fn wait_for_record(path: &Path) {
    let writer = WRITER.get().unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(result) = writer.try_result() {
            assert_eq!(result.unwrap(), path);
            return;
        }
        assert!(Instant::now() < deadline, "таймаут сохранения повтора");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn test_worker() {
    if std::env::var_os("CR_REPLAY_WRITER_TEST").is_none() {
        return;
    }
    assert!(server::replay_writer_main(|path, bytes| {
        if path
            .file_name()
            .is_some_and(|name| name == "barrier.replay")
        {
            let release = path.with_extension("release");
            std::fs::write(path.with_extension("started"), b"").unwrap();
            let deadline = Instant::now() + Duration::from_secs(20);
            while !release.exists() {
                assert!(Instant::now() < deadline, "таймаут записи");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        write_manual(path, bytes)
    })
    .unwrap());
}

#[test]
fn closed_form_keeps_error_already_sent() {
    let (tx, rx) = mpsc::channel();
    tx.send(Err("сбой записи".into())).unwrap();
    drop(Manual(Some(rx)));
    assert_eq!(unread_errors(), ["сбой записи"]);
}

pub fn shutdown() -> anyhow::Result<()> {
    let Some(writer) = WRITER.get() else {
        return Ok(());
    };
    let mut errors = Vec::new();
    if let Err(error) = writer.shutdown() {
        errors.push(format!("{error:#}"));
    }
    errors.extend(unread_errors());
    let result = if errors.is_empty() {
        Ok(())
    } else {
        Err(anyhow::anyhow!(errors.join("\n")))
    };
    #[cfg(all(windows, not(test)))]
    if let Err(error) = &result {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let message: Vec<_> = format!("Ошибка записи повтора: {error:#}")
            .encode_utf16()
            .chain([0])
            .collect();
        let title: Vec<_> = "Cossacks Remake".encode_utf16().chain([0]).collect();
        // При закрытии окна Bevy уже не может показать сообщение.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                message.as_ptr(),
                title.as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    }
    result
}

#[derive(Component)]
pub(crate) struct WriteError(Instant);

pub fn report_errors(
    mut commands: Commands,
    font: Res<crate::ui::UiFont>,
    notices: Query<(Entity, &WriteError)>,
) {
    let Some(writer) = WRITER.get() else { return };
    let mut errors = unread_errors();
    while let Some(result) = writer.try_result() {
        match result {
            Ok(path) => info!("Повтор сохранён: {}", path.display()),
            Err(error) => errors.push(error),
        }
    }
    for (entity, notice) in &notices {
        if notice.0.elapsed() >= Duration::from_secs(12) {
            commands.entity(entity).despawn();
        }
    }
    if !errors.is_empty() {
        let message = format!("Ошибка записи повтора\n{}", errors.join("\n"));
        error!("{message}");
        commands.spawn((
            WriteError(Instant::now()),
            Text::new(message),
            crate::ui::font(&font, 21.0),
            TextColor(crate::ui::TEXT_ERROR),
            BackgroundColor(Color::BLACK),
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(12.0),
                left: Val::Percent(10.0),
                width: Val::Percent(80.0),
                padding: UiRect::all(Val::Px(8.0)),
                ..default()
            },
            GlobalZIndex(i32::MAX),
            bevy::ui::FocusPolicy::Pass,
        ));
    }
}
