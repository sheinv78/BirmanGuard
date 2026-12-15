//! Ожидание уведомлений реестра и проверка отклика окна в отдельном потоке.
use crate::monitor::{self, Command};
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    ptr::null_mut,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        mpsc::Sender,
    },
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::{
            Registry::*,
            RemoteDesktop::*,
            Threading::{CreateEventW, WaitForMultipleObjects},
        },
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

const KEYS: [*const u16; 2] = [
    w!("Control Panel\\International\\User Profile"),
    w!("Keyboard Layout"),
];

struct Watch {
    key: HKEY,
    event: HANDLE,
}
impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.key);
            if !self.event.is_null() {
                CloseHandle(self.event);
            }
        }
    }
}
impl Watch {
    fn open(path: *const u16) -> Option<Self> {
        let mut key = null_mut();
        unsafe {
            if RegOpenKeyExW(HKEY_CURRENT_USER, path, 0, KEY_NOTIFY, &mut key) != ERROR_SUCCESS {
                return None;
            }
            let watch = Self {
                key,
                event: CreateEventW(null_mut(), 0, 0, null_mut()),
            };
            if watch.event.is_null()
                || RegNotifyChangeKeyValue(
                    key,
                    1,
                    REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET,
                    watch.event,
                    1,
                ) != ERROR_SUCCESS
            {
                return None;
            }
            Some(watch)
        }
    }
}

struct Subscriptions {
    window: HWND,
    session: bool,
    keys: [Option<Watch>; KEYS.len()],
    retry: Instant,
}
impl Drop for Subscriptions {
    fn drop(&mut self) {
        if self.session {
            unsafe {
                WTSUnRegisterSessionNotification(self.window);
            }
        }
    }
}
impl Subscriptions {
    fn new(window: HWND) -> Self {
        let mut s = Self {
            window,
            session: false,
            keys: [None, None],
            retry: Instant::now(),
        };
        s.connect();
        s
    }

    fn connect(&mut self) -> bool {
        let before = self.keys.iter().flatten().count();
        if !self.session {
            self.session = unsafe {
                WTSRegisterSessionNotification(self.window, NOTIFY_FOR_THIS_SESSION) != 0
            };
        }
        for (slot, path) in self.keys.iter_mut().zip(KEYS) {
            if slot.is_none() {
                *slot = Watch::open(path);
            }
        }
        self.retry = Instant::now() + Duration::from_secs(60);
        self.keys.iter().flatten().count() > before
    }

    fn wait(&mut self, stop: &OwnedHandle, deadline: Instant) -> Signal {
        let mut handles = [null_mut(); KEYS.len() + 1];
        handles[0] = stop.as_raw_handle();
        let mut indices = [0; KEYS.len()];
        let mut count = 0;
        for (i, watch) in self.keys.iter().enumerate() {
            if let Some(w) = watch {
                handles[count + 1] = w.event;
                indices[count] = i;
                count += 1;
            }
        }
        let now = Instant::now();
        if (!self.session || count != KEYS.len()) && now >= self.retry && self.connect() {
            return Signal::Changed;
        }
        let timeout = deadline.saturating_duration_since(now).as_millis() as u32 + 1;
        let result =
            unsafe { WaitForMultipleObjects(count as u32 + 1, handles.as_ptr(), 0, timeout) };
        if result == WAIT_OBJECT_0 {
            return Signal::Stop;
        }
        if result == WAIT_FAILED {
            self.keys = [None, None];
            std::thread::sleep(Duration::from_millis(100));
            self.retry = Instant::now() + Duration::from_secs(60);
            return Signal::Changed;
        }
        if result <= count as u32 {
            let i = indices[result as usize - 1];
            // Подписка одноразовая. Раздел за это время могли удалить и создать заново.
            self.keys[i] = Watch::open(KEYS[i]);
            if self.keys[i].is_none() {
                self.retry = Instant::now() + Duration::from_secs(60);
            }
            return Signal::Changed;
        }
        Signal::Timeout
    }
}

#[derive(Debug, PartialEq)]
enum Signal {
    Stop,
    Changed,
    Timeout,
}

pub fn stop_event() -> io::Result<OwnedHandle> {
    let handle = unsafe { CreateEventW(null_mut(), 1, 0, null_mut()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

pub const PING: u32 = WM_APP + 17;
static LAST_MESSAGE: AtomicU32 = AtomicU32::new(0);

pub fn record_message(message: u32) {
    LAST_MESSAGE.store(message, Relaxed);
}

static PENDING: AtomicBool = AtomicBool::new(false);
pub fn acknowledge() {
    PENDING.store(false, Relaxed);
}

const INTERVAL: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Heartbeat {
    delayed: bool,
}
impl Heartbeat {
    fn tick(&mut self, pending: bool, path: &Path) {
        if self.delayed != pending {
            self.delayed = pending;
            if pending {
                monitor::log(
                    path,
                    &format!(
                        "UI did not acknowledge a message within {} seconds (version {}, last message 0x{:04X})",
                        INTERVAL.as_secs(),
                        env!("CARGO_PKG_VERSION"),
                        LAST_MESSAGE.load(Relaxed)
                    ),
                );
            } else {
                monitor::log(path, "UI is responding again");
            }
        }
    }
}

pub fn run(window: usize, stop: &OwnedHandle, tx: Sender<Command>, path: &Path) {
    let window = window as HWND;
    let mut subscriptions = Subscriptions::new(window);
    let mut heartbeat = Heartbeat::default();
    let mut next = Instant::now();
    loop {
        if Instant::now() >= next {
            // В очереди может быть только один запрос отклика, даже если окно зависло.
            let pending = PENDING.swap(true, Relaxed);
            if !pending && unsafe { PostMessageW(window, PING, 0, 0) } == 0 {
                acknowledge();
                monitor::log(path, "Failed to post UI heartbeat");
            }
            heartbeat.tick(pending, path);
            next = Instant::now() + INTERVAL;
        }
        match subscriptions.wait(stop, next) {
            Signal::Stop => break,
            Signal::Changed => {
                if tx.send(Command::Changed).is_err() {
                    break;
                }
            }
            Signal::Timeout => (),
        }
    }
}

#[test]
fn registry_signal_rearms_watch_without_writing_to_profile() {
    use windows_sys::Win32::System::Threading::SetEvent;
    let mut subscriptions = Subscriptions {
        window: null_mut(),
        session: false,
        keys: [Watch::open(KEYS[0]), None],
        retry: Instant::now() + Duration::from_secs(5),
    };
    let stop = stop_event().unwrap();
    for _ in 0..3 {
        let event = subscriptions.keys[0].as_ref().unwrap().event;
        assert_ne!(unsafe { SetEvent(event) }, 0);
        assert_eq!(
            subscriptions.wait(&stop, Instant::now() + INTERVAL),
            Signal::Changed
        );
        assert_ne!(subscriptions.keys[0].as_ref().unwrap().event, event);
    }
    assert_eq!(subscriptions.wait(&stop, Instant::now()), Signal::Timeout);
    assert_ne!(unsafe { SetEvent(stop.as_raw_handle()) }, 0);
    assert_eq!(
        subscriptions.wait(&stop, Instant::now() + INTERVAL),
        Signal::Stop
    );
}

#[test]
fn delayed_window_logs_once_and_reports_recovery() {
    let path = std::env::temp_dir().join(format!("birman-heartbeat-{}.log", std::process::id()));
    let mut heartbeat = Heartbeat::default();
    for pending in [false, false, true, true, true, false, false] {
        heartbeat.tick(pending, &path);
    }
    let lines = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(lines.lines().count(), 2);
    assert!(
        lines
            .lines()
            .next()
            .unwrap()
            .contains("UI did not acknowledge")
    );
    assert!(
        lines
            .lines()
            .last()
            .unwrap()
            .contains("UI is responding again")
    );
}
