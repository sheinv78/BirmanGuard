use crate::{
    Result,
    layouts::{self, System},
    native::Windows,
};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
    sync::{
        Mutex,
        mpsc::{Receiver, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

pub enum Command {
    Pause(bool),
    Check,
    Stop,
}
#[derive(Default, Clone, PartialEq)]
pub struct Report {
    pub color: u16,
    pub notify: bool,
    pub tip: String,
    pub title: String,
    pub rows: String,
    pub detail: String,
}
pub static REPORT: Mutex<Option<Report>> = Mutex::new(None);

fn log(path: &Path, s: &str) {
    if fs::metadata(path).is_ok_and(|m| m.len() > 256 * 1024) {
        let _ = fs::rename(path, path.with_extension("old"));
    }
    if let Ok(mut f) = OpenOptions::new().append(true).create(true).open(path) {
        let mut now = Default::default();
        unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut now) };
        let _ = writeln!(
            f,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}  {s}",
            now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
        );
    }
}
pub(crate) fn indicator(s: &layouts::Snapshot, paused: bool) -> u16 {
    if paused {
        4
    } else if layouts::LANGS.into_iter().any(|l| s.extra(l)) {
        3
    } else if s.only_birman() {
        2
    } else {
        4
    }
}
fn retry_delay(failures: u32) -> Duration {
    if failures < 2 {
        Duration::from_secs(5)
    } else {
        Duration::from_secs(60)
    }
}

#[test]
fn transient_failure_retries_before_warning() {
    assert_eq!(retry_delay(1).as_secs(), 5);
    assert_eq!(retry_delay(2).as_secs(), 60);
    assert_eq!(retry_delay(45).as_secs(), 60);
}

pub fn run(rx: Receiver<Command>, path: &Path) {
    let mut paused = false;
    let mut retry = Instant::now();
    let mut failures = 0u32;
    let mut last_error = String::new();
    let mut last = String::new();
    log(path, "Мониторинг запущен");
    loop {
        let mut stop = false;
        let mut poll = || -> Result<Report> {
            let sys = Windows::open()?;
            let mut state = sys.read()?;
            if !state.needs_fix() || paused {
                failures = 0;
                last_error.clear();
                retry = Instant::now();
            }
            let mut detail = last_error.clone();
            let duplicates = |s: &layouts::Snapshot| {
                layouts::LANGS
                    .into_iter()
                    .filter(|&l| s.extra(l))
                    .map(|l| l.name())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            if !paused && state.needs_fix() && Instant::now() >= retry {
                *REPORT.lock().unwrap() = Some(Report {
                    color: 3,
                    notify: false,
                    tip: format!("Найдены дубли · {}", duplicates(&state)),
                    title: "Убираю стандартные раскладки".into(),
                    rows: state.summary(),
                    detail: "Проверяю, что типографские раскладки доступны.".into(),
                });
                std::thread::sleep(Duration::from_millis(900));
                match rx.try_recv() {
                    Ok(Command::Pause(true)) => {
                        paused = true;
                    }
                    Ok(Command::Stop) => {
                        stop = true;
                        return Err("Остановка".into());
                    }
                    _ => (),
                }
            }
            if !paused && state.needs_fix() && Instant::now() >= retry {
                log(path, &format!("До исправления\n{}", state.details()));
                match layouts::fix(&sys) {
                    Ok(s) => {
                        state = s;
                        failures = 0;
                        last_error.clear();
                        detail.clear();
                        log(path, &format!("После исправления\n{}", state.details()));
                    }
                    Err(e) => {
                        failures = failures.saturating_add(1);
                        retry = Instant::now() + retry_delay(failures);
                        detail = if failures == 1 {
                            format!("{e} Повтор через 5 секунд.")
                        } else {
                            format!("{e} Переключитесь на Бирмана и нажмите «Проверить сейчас».")
                        };
                        last_error.clone_from(&detail);
                        state = sys.read()?;
                    }
                }
            }
            let title = if paused {
                "Мониторинг приостановлен"
            } else if state.needs_fix() {
                "Ожидание повторной проверки"
            } else {
                "Мониторинг включён"
            };
            if detail.is_empty() {
                detail = if paused {
                    "Автоисправление выключено. Состояние обновляется каждые 5 секунд."
                } else if state.needs_fix() {
                    "Переключитесь на Бирмана. Повторная попытка в течение минуты."
                } else if layouts::LANGS.iter().any(|l| !state.ready(*l)) {
                    "Без подтверждённой замены стандартная раскладка сохраняется."
                } else if !state.only_birman() {
                    "Есть дополнительные раскладки. Неизвестные варианты оставлены без изменений."
                } else {
                    "Проверка каждые 5 секунд. Закрытие окна сворачивает программу в трей."
                }
                .into();
            }
            let extra = duplicates(&state);
            let color = indicator(&state, paused);
            let tip = match color {
                2 => "Обе раскладки Бирмана активны".into(),
                3 => format!("Остались стандартные · {extra}"),
                _ if paused => "Пауза".into(),
                _ if layouts::LANGS.into_iter().all(|l| state.ready(l)) => {
                    "Есть дополнительные раскладки".into()
                }
                _ => "Проверьте установку раскладок Бирмана".into(),
            };
            Ok(Report {
                color,
                notify: color == 3 && (failures >= 2 || !state.needs_fix()),
                tip,
                title: title.into(),
                rows: state.summary(),
                detail,
            })
        };
        let report = poll().unwrap_or_else(|e| Report {
            color: 4,
            notify: false,
            tip: "Ошибка проверки".into(),
            title: "Проверка недоступна".into(),
            rows: "Настройки ввода будут проверены повторно.".into(),
            detail: e.to_string(),
        });
        if stop {
            break;
        }
        let line = format!("{} / {} / {}", report.title, report.rows, report.detail);
        if last != line {
            log(path, &line);
            last = line;
        }
        *REPORT.lock().unwrap() = Some(report);
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(Command::Pause(p)) => {
                paused = p;
                retry = Instant::now();
            }
            Ok(Command::Check) => retry = Instant::now(),
            Err(RecvTimeoutError::Timeout) => (),
        }
    }
    log(path, "Мониторинг остановлен");
}
