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
    Changed,
    Pause(bool),
    Check(usize),
    Stop,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Update {
    Report,
    Checked(usize, bool),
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

pub(crate) fn log(path: &Path, s: &str) {
    static WRITER: Mutex<()> = Mutex::new(());
    let _writer = WRITER.lock().unwrap();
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

const QUICK: Duration = Duration::from_secs(5);
const FULL: Duration = Duration::from_secs(300);
const DEBOUNCE: Duration = Duration::from_millis(500);
const MAX_BURST: Duration = Duration::from_secs(2);

struct Schedule {
    quick: Instant,
    full: Instant,
    changes: Option<(Instant, Instant)>,
    loaded: Vec<usize>,
}
impl Schedule {
    fn new(now: Instant) -> Self {
        Self {
            quick: now,
            full: now,
            changes: None,
            loaded: vec![],
        }
    }
    fn changed(&mut self, now: Instant) {
        let limit = self.changes.map_or(now + MAX_BURST, |(_, limit)| limit);
        self.changes = Some(((now + DEBOUNCE).min(limit), limit));
    }
    fn deadline(&self) -> Instant {
        self.full
            .min(self.quick)
            .min(self.changes.map_or(self.full, |(due, _)| due))
    }
    fn completed(&mut self, now: Instant, retry: Option<Instant>) {
        self.quick = now + QUICK;
        self.full = retry.map_or(now + FULL, |when| when.min(now + FULL));
        self.changes = None;
    }
    fn due(&mut self, now: Instant, read: impl FnOnce() -> Result<Vec<usize>>) -> bool {
        if now >= self.full || self.changes.is_some_and(|(due, _)| now >= due) {
            return true;
        }
        if now < self.quick {
            return false;
        }
        self.quick = now + QUICK;
        let Ok(mut current) = read() else { return true };
        current.sort_unstable();
        current != self.loaded
    }
}

fn publish(report: Report, notify: &impl Fn(Update) -> bool) {
    let mut current = REPORT.lock().unwrap();
    if current.as_ref() != Some(&report) {
        *current = Some(report);
        drop(current);
        if !notify(Update::Report) {
            // Queue full: allow the next check to post the same result again.
            *REPORT.lock().unwrap() = None;
        }
    }
}

pub fn run(rx: Receiver<Command>, path: &Path, notify: impl Fn(Update) -> bool) {
    run_with(
        rx,
        path,
        notify,
        Windows::open,
        crate::native::loaded_layouts,
    )
}

pub(crate) fn run_with<S: System>(
    rx: Receiver<Command>,
    path: &Path,
    notify: impl Fn(Update) -> bool,
    open: impl Fn() -> Result<S>,
    read_loaded: impl Fn() -> Result<Vec<usize>>,
) {
    let mut schedule = Schedule::new(Instant::now());

    let mut paused = false;
    let mut manual = None;
    let mut retry: Option<Instant> = None;
    let mut failures = 0u32;
    let mut last_error = String::new();
    let mut last = String::new();
    log(path, "Мониторинг запущен");
    loop {
        if !schedule.due(Instant::now(), &read_loaded) {
            let timeout = schedule
                .deadline()
                .saturating_duration_since(Instant::now());
            match rx.recv_timeout(timeout) {
                Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(Command::Changed) => schedule.changed(Instant::now()),
                Ok(command) => {
                    match command {
                        Command::Pause(p) => paused = p,
                        Command::Check(id) => manual = Some(id),
                        _ => unreachable!(),
                    }
                    retry = None;
                    schedule.full = Instant::now();
                }
                Err(RecvTimeoutError::Timeout) => (),
            }
            continue;
        }
        let mut stop = false;
        let mut poll = || -> Result<Report> {
            let sys = open()?;
            let mut state = sys.read()?;
            if !state.needs_fix() || paused {
                failures = 0;
                last_error.clear();
                retry = None;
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
            if !paused && state.needs_fix() && retry.is_none_or(|t| Instant::now() >= t) {
                publish(
                    Report {
                        color: 3,
                        notify: false,
                        tip: format!("Найдены дубли · {}", duplicates(&state)),
                        title: "Убираю стандартные раскладки".into(),
                        rows: state.summary(),
                        detail: "Проверяю, что типографские раскладки доступны.".into(),
                    },
                    &notify,
                );
                let until = Instant::now() + Duration::from_millis(900);
                while Instant::now() < until {
                    match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                        Ok(Command::Pause(p)) => {
                            paused = p;
                            if paused {
                                failures = 0;
                                last_error.clear();
                                detail.clear();
                                retry = None;
                                break;
                            }
                        }
                        Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => {
                            stop = true;
                            return Err("Остановка".into());
                        }
                        // Исправление само читает свежий снимок. Подтверждаем проверку после него.
                        Ok(Command::Check(id)) => manual = Some(id),
                        Ok(Command::Changed) => (),
                        Err(RecvTimeoutError::Timeout) => break,
                    }
                }
            }
            if !paused && state.needs_fix() && retry.is_none_or(|t| Instant::now() >= t) {
                log(path, &format!("До исправления\n{}", state.details()));
                match layouts::fix(&sys) {
                    Ok(s) => {
                        state = s;
                        retry = None;
                        failures = 0;
                        last_error.clear();
                        detail.clear();
                        log(path, &format!("После исправления\n{}", state.details()));
                    }
                    Err(e) => {
                        failures = failures.saturating_add(1);
                        retry = Some(Instant::now() + retry_delay(failures));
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
                    "Автоисправление выключено. Контроль изменений продолжается."
                } else if state.needs_fix() {
                    "Переключитесь на Бирмана. Повторная попытка в течение минуты."
                } else if layouts::LANGS.iter().any(|l| !state.ready(*l)) {
                    "Без подтверждённой замены стандартная раскладка сохраняется."
                } else if !state.only_birman() {
                    "Есть дополнительные раскладки. Неизвестные варианты оставлены без изменений."
                } else {
                    "Контроль изменений включён. Полная проверка раз в 5 минут."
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
            let rows = state.summary();
            let warn = color == 3 && (failures >= 2 || !state.needs_fix());
            schedule.loaded = state.loaded;
            schedule.loaded.sort_unstable();
            Ok(Report {
                color,
                notify: warn,
                tip,
                title: title.into(),
                rows,
                detail,
            })
        };
        let result = poll();
        let now = Instant::now();
        // A failed read needs its own retry, independent of the fix backoff.
        schedule.completed(
            now,
            if result.is_err() {
                Some(now + QUICK)
            } else {
                retry
            },
        );
        let success = result.is_ok();
        let report = result.unwrap_or_else(|e| Report {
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
        publish(report, &notify);
        if let Some(id) = manual.take()
            && !notify(Update::Checked(id, success))
        {
            log(path, "Failed to deliver manual check completion");
        }
    }
    log(path, "Мониторинг остановлен");
}

#[cfg(test)]
mod tests {
    use super::*;
    fn stable(now: Instant) -> Schedule {
        let mut s = Schedule::new(now);
        assert!(s.due(now, || panic!("startup must read the full state")));
        s.loaded = vec![1, 2];
        s.completed(now, None);
        s
    }
    #[test]
    fn sixty_quick_ticks_need_one_full_check() {
        let t = Instant::now();
        let mut s = stable(t);
        for i in 1..60 {
            assert_eq!(s.deadline(), t + QUICK * i);
            assert!(!s.due(t + QUICK * i, || Ok(vec![2, 1])));
        }
        assert_eq!(s.deadline(), t + FULL);
        assert!(s.due(t + FULL, || panic!("full check includes HKL")));
    }
    #[test]
    fn hkl_fallback_detects_addition_removal_replacement_and_errors() {
        let t = Instant::now();
        for next in [vec![1, 2, 3], vec![1], vec![1, 3]] {
            assert!(stable(t).due(t + QUICK, || Ok(next)));
        }
        assert!(stable(t).due(t + QUICK, || Err("HKL unavailable".into())));
    }
    #[test]
    fn notification_burst_coalesces_and_cannot_starve_check() {
        let t = Instant::now();
        let mut s = stable(t);
        s.changed(t);
        s.changed(t + Duration::from_millis(350));
        assert_eq!(s.deadline(), t + Duration::from_millis(850));
        assert!(!s.due(t + DEBOUNCE, || unreachable!()));
        for i in 4..20 {
            s.changed(t + Duration::from_millis(i * 100));
        }
        assert_eq!(s.deadline(), t + MAX_BURST);
        assert!(s.due(t + MAX_BURST, || unreachable!()));
        s.completed(t + MAX_BURST, None);
        assert_eq!(s.deadline(), t + MAX_BURST + QUICK);
    }
    #[test]
    fn registry_events_do_not_postpone_retry() {
        let t = Instant::now();
        let mut s = stable(t);
        let retry = t + QUICK;
        s.completed(t, Some(retry));
        s.changed(t);
        assert!(s.due(t + DEBOUNCE, || unreachable!()));
        s.completed(t + DEBOUNCE, Some(retry));
        assert_eq!(s.deadline(), retry);
        assert!(s.due(retry, || unreachable!()));
    }
}
