use crate::{
    Result, install,
    monitor::{self, Command, Report, Update},
    watch, wide,
};
use std::{
    io,
    os::windows::io::AsRawHandle,
    ptr::{null, null_mut},
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        mpsc,
    },
    thread,
    time::Duration,
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};

const CLASS: *const u16 = w!("BirmanGuard.Status.1");
const REPORT_READY: u32 = WM_APP + 15;
const TRAY_RETRY: usize = 1;
const CHECK_RESET: usize = 2;
const CHECK_DONE: u32 = WM_APP + 16;
const CHECK_LABEL: &str = "Проверить сейчас";
const TRAY: u32 = WM_APP + 12;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
const EXIT_ID: usize = 5;
const EXIT_LABEL: &str = "Выход";
const STOP: u32 = WM_APP + 13;
const OPEN: u32 = WM_APP + 14;
static TASKBAR: AtomicU32 = AtomicU32::new(0);
static PAUSED: AtomicBool = AtomicBool::new(false);
static TX: OnceLock<mpsc::Sender<Command>> = OnceLock::new();
thread_local! {
    static CHECK_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static CHECK_ID: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static LAST: std::cell::RefCell<Option<Report>> = const { std::cell::RefCell::new(None) };
    static WARNED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static ADDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
pub fn confirm(s: &str) -> bool {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(s).as_ptr(),
            w!("BirmanGuard"),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        ) == IDYES
    }
}
pub fn info(s: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(s).as_ptr(),
            w!("BirmanGuard"),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}
pub fn error(s: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(s).as_ptr(),
            w!("BirmanGuard"),
            MB_OK | MB_ICONERROR,
        );
    }
}
fn find() -> HWND {
    unsafe { FindWindowW(CLASS, null()) }
}
pub fn running() -> bool {
    !find().is_null()
}
pub fn stop() -> Result<Option<bool>> {
    use std::os::windows::{
        ffi::OsStringExt,
        io::{FromRawHandle, OwnedHandle},
    };
    use windows_sys::Win32::System::Threading::*;

    let h = find();
    if h.is_null() {
        return Ok(None);
    }
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, &mut pid);
        let process = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        );
        if process.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let process = OwnedHandle::from_raw_handle(process);
        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        if QueryFullProcessImageNameW(
            process.as_raw_handle(),
            PROCESS_NAME_WIN32,
            path.as_mut_ptr(),
            &mut len,
        ) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        if std::ffi::OsString::from_wide(&path[..len as usize]) != install::exe()? {
            return Err("BirmanGuard запущен из другой папки. Закройте его через меню трея и повторите попытку.".into());
        }
        // Окно исчезает раньше, чем Windows освобождает EXE и блокировку экземпляра.
        let visible = IsWindowVisible(h) != 0;
        if PostMessageW(h, STOP, 0, 0) == 0 {
            return Err(io::Error::last_os_error().into());
        }
        if WaitForSingleObject(process.as_raw_handle(), 7000) == WAIT_OBJECT_0 {
            return Ok(Some(visible));
        }
    }
    Err("Не удалось остановить BirmanGuard. Закройте программу через меню трея и повторите попытку.".into())
}
pub(crate) fn icon(id: u16) -> HICON {
    unsafe { LoadIconW(GetModuleHandleW(null()), id as usize as *const u16) }
}
fn copy<const N: usize>(buf: &mut [u16; N], s: &str) {
    for (d, c) in buf.iter_mut().take(N - 1).zip(s.encode_utf16()) {
        *d = c;
    }
}
fn tray(h: HWND, r: &Report, balloon: bool) -> bool {
    let mut d = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: h,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
        uCallbackMessage: TRAY,
        hIcon: icon(r.color),
        ..Default::default()
    };
    copy(&mut d.szTip, &format!("BirmanGuard · {}", r.tip));
    if balloon {
        d.uFlags |= NIF_INFO;
        d.dwInfoFlags = NIIF_WARNING;
        copy(
            &mut d.szInfoTitle,
            "BirmanGuard · Осталась стандартная раскладка",
        );
        copy(&mut d.szInfo, &r.detail);
    }
    let adding = !ADDED.get();
    let ok = unsafe { Shell_NotifyIconW(if adding { NIM_ADD } else { NIM_MODIFY }, &d) != 0 };
    ADDED.set(ok);
    unsafe {
        if ok {
            if adding {
                // После каждого добавления, в том числе после перезапуска Проводника.
                d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                Shell_NotifyIconW(NIM_SETVERSION, &d);
            }
            KillTimer(h, TRAY_RETRY);
        } else {
            SetTimer(h, TRAY_RETRY, 3000, None);
        }
    }
    ok
}
fn refresh(h: HWND) {
    let Some(report) = monitor::REPORT.lock().unwrap().clone() else {
        return;
    };
    let old = LAST.with_borrow(Clone::clone);
    if old.as_ref() == Some(&report) && ADDED.get() {
        return;
    }
    if report.color != 3 {
        WARNED.set(false);
    }
    let warn = report.notify && !WARNED.get();
    if tray(h, &report, warn) {
        if warn {
            WARNED.set(true);
        }
        LAST.with_borrow_mut(|p| *p = Some(report.clone()));
    }
    unsafe {
        for (id, text) in [
            (21, &report.title),
            (22, &report.rows),
            (23, &report.detail),
        ] {
            SetWindowTextW(GetDlgItem(h, id), wide(text).as_ptr());
        }
        SendMessageW(
            h,
            WM_SETICON,
            ICON_SMALL as usize,
            icon(report.color) as isize,
        );
    }
}
fn pause_label() -> &'static str {
    if PAUSED.load(Relaxed) {
        "Продолжить"
    } else {
        "Пауза"
    }
}
fn send(cmd: Command) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(cmd);
    }
}
fn check_label(h: HWND, label: &str, reset_ms: u32) {
    unsafe {
        KillTimer(h, CHECK_RESET);
        let button = GetDlgItem(h, 12);
        let label = if reset_ms != 0 && SetTimer(h, CHECK_RESET, reset_ms, None) == 0 {
            CHECK_PENDING.set(false);
            CHECK_LABEL
        } else {
            label
        };
        SetWindowTextW(button, wide(label).as_ptr());
    }
}
fn action(h: HWND, id: usize) {
    unsafe {
        match id {
            1 => {
                ShowWindow(h, SW_RESTORE);
                SetForegroundWindow(h);
            }
            12 if !CHECK_PENDING.replace(true) => {
                check_label(h, "Проверяю…", 30000);
                let id = CHECK_ID.get().wrapping_add(1);
                CHECK_ID.set(id);
                send(Command::Check(id));
            }
            3 => {
                send(Command::Pause(!PAUSED.fetch_xor(true, Relaxed)));
                SetWindowTextW(GetDlgItem(h, 3), wide(pause_label()).as_ptr());
            }
            2 => {
                ShowWindow(h, SW_HIDE);
            }
            EXIT_ID => {
                PostMessageW(h, STOP, 0, 0);
            }
            6 => {
                if let Ok(p) = install::root() {
                    let _ = std::process::Command::new(
                        std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or_default())
                            .join("explorer.exe"),
                    )
                    .arg(p)
                    .spawn();
                }
            }
            _ => (),
        }
    }
}
fn menu(h: HWND) {
    unsafe {
        let m = CreatePopupMenu();
        if m.is_null() {
            return;
        }
        for (id, s) in [
            (1, "Открыть BirmanGuard"),
            (12, "Проверить сейчас"),
            (3, pause_label()),
            (6, "Папка журнала"),
            (0, ""),
            (EXIT_ID, EXIT_LABEL),
        ] {
            AppendMenuW(
                m,
                if id == 0 { MF_SEPARATOR } else { MF_STRING },
                id,
                wide(s).as_ptr(),
            );
        }
        let mut p = POINT::default();
        GetCursorPos(&mut p);
        SetForegroundWindow(h);
        let id = TrackPopupMenu(
            m,
            TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
            p.x,
            p.y,
            0,
            h,
            null(),
        );
        DestroyMenu(m);
        PostMessageW(h, WM_NULL, 0, 0);
        if id != 0 {
            action(h, id as usize);
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum TrayAction {
    Open,
    Menu,
}

fn tray_action(data: LPARAM) -> Option<TrayAction> {
    // В версии 4 старшее слово содержит идентификатор значка. Для одного щелчка
    // приходят и события мыши, и уведомление о действии. Обрабатываем его один раз.
    let legacy = data as u32 >> 16 == 0;
    match data as u32 & 0xffff {
        WM_CONTEXTMENU => Some(TrayAction::Menu),
        NIN_SELECT | NIN_KEYSELECT => Some(TrayAction::Open),
        WM_RBUTTONUP if legacy => Some(TrayAction::Menu),
        WM_LBUTTONUP | WM_LBUTTONDBLCLK if legacy => Some(TrayAction::Open),
        _ => None,
    }
}
unsafe extern "system" fn proc(h: HWND, msg: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            watch::PING => watch::acknowledge(),
            WM_COMMAND => action(h, a & 0xffff),
            REPORT_READY => refresh(h),
            // Запоздалый ответ после тайм-аута не завершает следующую проверку.
            CHECK_DONE if CHECK_PENDING.get() && CHECK_ID.get() == b as usize => {
                CHECK_PENDING.set(false);
                check_label(
                    h,
                    if a != 0 {
                        "Проверено"
                    } else {
                        "Ошибка проверки"
                    },
                    2000,
                );
            }
            WM_TIMER if a == CHECK_RESET => {
                if CHECK_PENDING.replace(false) {
                    check_label(h, "Нет ответа", 2000);
                } else {
                    check_label(h, CHECK_LABEL, 0);
                }
            }
            WM_TIMER if a == TRAY_RETRY => refresh(h),
            WM_SETTINGCHANGE => send(Command::Changed),
            WM_WTSSESSION_CHANGE if a as u32 == WTS_SESSION_UNLOCK => send(Command::Changed),
            WM_POWERBROADCAST
                if matches!(
                    a as u32,
                    PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMECRITICAL | PBT_APMRESUMESUSPEND
                ) =>
            {
                send(Command::Changed);
                return 1;
            }
            OPEN => action(h, 1),
            WM_CLOSE => action(h, 2),
            WM_SIZE if a == SIZE_MINIMIZED as usize => action(h, 2),
            TRAY => match tray_action(b) {
                Some(TrayAction::Open) => action(h, 1),
                Some(TrayAction::Menu) => menu(h),
                None => (),
            },
            STOP => {
                PostQuitMessage(0);
            }
            WM_DESTROY => {
                let d = NOTIFYICONDATAW {
                    cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: h,
                    uID: 1,
                    ..Default::default()
                };
                Shell_NotifyIconW(NIM_DELETE, &d);
                PostQuitMessage(0);
            }
            m if m != 0 && m == TASKBAR.load(Relaxed) => {
                ADDED.set(false);
                refresh(h);
            }
            _ => return DefWindowProcW(h, msg, a, b),
        }
    }
    0
}
fn pump(h: HWND) -> io::Result<()> {
    let mut msg = MSG::default();
    unsafe {
        loop {
            match GetMessageW(&mut msg, null_mut(), 0, 0) {
                -1 => return Err(io::Error::last_os_error()),
                0 => return Ok(()),
                _ => (),
            }
            watch::record_message(msg.message);
            if IsDialogMessageW(h, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

pub fn run(show: bool) -> Result<()> {
    use windows_sys::Win32::System::Threading::{CreateMutexW, SetEvent};
    let path = install::root()?;
    std::fs::create_dir_all(&path)?;
    unsafe {
        // Retained for the lifetime of this UI process, scoped to the login session.
        let lock = CreateMutexW(null(), 0, w!("Local\\BirmanGuard.Tray.1"));
        if lock.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            for _ in 0..30 {
                let prev = find();
                if !prev.is_null() {
                    if show {
                        PostMessageW(prev, OPEN, 0, 0);
                    }
                    return Ok(());
                }
                thread::sleep(Duration::from_millis(50));
            }
            return Err("Экземпляр BirmanGuard не отвечает".into());
        }
        let instance = GetModuleHandleW(null());
        TASKBAR.store(RegisterWindowMessageW(w!("TaskbarCreated")), Relaxed);
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: CLASS,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as HBRUSH,
            hIcon: icon(1),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 478,
            bottom: 242,
        };
        AdjustWindowRect(&mut rect, style, 0);
        let h = CreateWindowExW(
            0,
            CLASS,
            w!("BirmanGuard"),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rect.right - rect.left,
            rect.bottom - rect.top,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if h.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let font = |size, weight| {
            CreateFontW(
                size,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                w!("Segoe UI"),
            )
        };
        let normal = font(-16, 400);
        let heading = font(-22, 600);
        for (id, label, x, y, width, height) in [
            (21, "Проверяю раскладки…", 22, 16, 438, 34),
            (22, "", 23, 60, 436, 49),
            (23, "", 23, 119, 430, 61),
            (12, CHECK_LABEL, 22, 187, 175, 36),
            (3, "Пауза", 207, 187, 115, 36),
            (EXIT_ID, EXIT_LABEL, 332, 187, 123, 36),
        ] {
            let button = id < 20;
            let child = CreateWindowExW(
                0,
                if button { w!("BUTTON") } else { w!("STATIC") },
                wide(label).as_ptr(),
                WS_CHILD | WS_VISIBLE | if button { WS_TABSTOP } else { 0 },
                x,
                y,
                width,
                height,
                h,
                id as HMENU,
                instance,
                null(),
            );
            if child.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            SendMessageW(
                child,
                WM_SETFONT,
                if id == 21 { heading } else { normal } as usize,
                1,
            );
        }
        let (tx, rx) = mpsc::channel();
        TX.set(tx.clone()).map_err(|_| "Повторный запуск")?;
        let stop = watch::stop_event()?;
        let window = h as usize;
        let log = path.join("events.log");
        let result = thread::scope(|scope| {
            scope.spawn(|| watch::run(window, &stop, tx, &log));
            scope.spawn(|| {
                monitor::run(rx, &log, |update| {
                    let (message, value, id) = match update {
                        Update::Report => (REPORT_READY, 0, 0),
                        Update::Checked(id, success) => (CHECK_DONE, success as usize, id),
                    };
                    PostMessageW(window as HWND, message, value, id as isize) != 0
                })
            });
            let added = tray(
                h,
                &Report {
                    color: 4,
                    tip: "Проверяю раскладки".into(),
                    ..Default::default()
                },
                false,
            );
            if show || !added {
                ShowWindow(h, SW_SHOW);
            }
            let result = pump(h);
            SetEvent(stop.as_raw_handle());
            send(Command::Stop);
            result
        });
        DestroyWindow(h);
        DeleteObject(normal);
        DeleteObject(heading);
        CloseHandle(lock);
        result?;
    }
    Ok(())
}

#[test]
fn tray_handles_legacy_and_version_four_events_once() {
    let packed = |event: u32| (1 << 16 | event) as LPARAM;
    assert_eq!(tray_action(WM_RBUTTONUP as LPARAM), Some(TrayAction::Menu));
    assert_eq!(tray_action(WM_LBUTTONUP as LPARAM), Some(TrayAction::Open));
    assert_eq!(tray_action(packed(WM_RBUTTONUP)), None);
    assert_eq!(tray_action(packed(WM_CONTEXTMENU)), Some(TrayAction::Menu));
    assert_eq!(tray_action(packed(WM_LBUTTONUP)), None);
    assert_eq!(tray_action(packed(NIN_SELECT)), Some(TrayAction::Open));
    assert_eq!(tray_action(packed(NIN_KEYSELECT)), Some(TrayAction::Open));
    assert_eq!(tray_action(packed(WM_MOUSEMOVE)), None);
}

#[test]
fn embedded_icons_exist() {
    for id in 1..=4 {
        assert!(!icon(id).is_null(), "Missing icon {id}");
    }
}

#[test]
fn message_loop_recovers_after_delayed_first_dispatch() {
    use std::time::Instant;
    use windows_sys::Win32::System::Threading::SetEvent;

    let path = std::env::temp_dir().join(format!("birman-window-{}.log", std::process::id()));
    let (tx, _rx) = mpsc::channel();
    let stop = watch::stop_event().unwrap();
    let wait_for_log = |text: &str| {
        let deadline = Instant::now() + Duration::from_secs(9);
        while Instant::now() < deadline {
            if std::fs::read_to_string(&path).is_ok_and(|log| log.contains(text)) {
                return true;
            }
            thread::sleep(Duration::from_millis(50));
        }
        false
    };
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: GetModuleHandleW(null()),
            lpszClassName: w!("BirmanGuard.Test.DelayedWindow"),
            ..Default::default()
        };
        assert_ne!(RegisterClassW(&class), 0);
        let h = CreateWindowExW(
            0,
            class.lpszClassName,
            null(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            class.hInstance,
            null(),
        );
        assert!(!h.is_null());
        let window = h as usize;
        let (delayed, recovered) = thread::scope(|scope| {
            scope.spawn(|| watch::run(window, &stop, tx, &path));
            // Имитируем зависание до первого чтения очереди скрытого окна.
            let delayed = wait_for_log("UI did not acknowledge");
            let observer = scope.spawn(|| {
                let recovered = wait_for_log("UI is responding again");
                PostMessageW(window as HWND, STOP, 0, 0);
                recovered
            });
            let result = pump(h);
            SetEvent(stop.as_raw_handle());
            result.unwrap();
            (delayed, observer.join().unwrap())
        });
        DestroyWindow(h);
        UnregisterClassW(class.lpszClassName, class.hInstance);
        let _ = std::fs::remove_file(path);
        assert!(delayed && recovered);
    }
}
