//! All registrations and handles belong to the window thread.
use std::{
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::{
            Registry::*,
            RemoteDesktop::*,
            Threading::{CreateEventW, INFINITE},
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

pub struct Subscriptions {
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
    pub fn new(window: HWND) -> Self {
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

    // Wait on registry events and the window queue together. Missing keys or
    // Remote Desktop Services at logon must not prevent normal HKL checks.
    pub fn wait(&mut self) -> bool {
        let mut handles = [null_mut(); KEYS.len()];
        let mut indices = [0; KEYS.len()];
        let mut count = 0;
        for (i, watch) in self.keys.iter().enumerate() {
            if let Some(w) = watch {
                handles[count] = w.event;
                indices[count] = i;
                count += 1;
            }
        }
        let timeout = if self.session && count == KEYS.len() {
            INFINITE
        } else {
            let now = Instant::now();
            if now >= self.retry {
                return self.connect();
            }
            (self.retry - now).as_millis() as u32 + 1
        };
        let result = unsafe {
            MsgWaitForMultipleObjectsEx(
                count as u32,
                handles.as_ptr(),
                timeout,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            )
        };
        if result == WAIT_FAILED {
            // Keep serving the window, even if a registry handle failed.
            self.keys = [None, None];
            std::thread::sleep(Duration::from_millis(100));
            self.retry = Instant::now() + Duration::from_secs(60);
            return true;
        }
        if result < count as u32 {
            let i = indices[result as usize];
            // Notifications are one-shot. Reopen by name in case the key was
            // deleted and recreated, before asking the worker for a snapshot.
            self.keys[i] = Watch::open(KEYS[i]);
            if self.keys[i].is_none() {
                self.retry = Instant::now() + Duration::from_secs(60);
            }
            return true;
        }
        false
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
    for _ in 0..3 {
        let event = subscriptions.keys[0].as_ref().unwrap().event;
        assert_ne!(unsafe { SetEvent(event) }, 0);
        assert!(subscriptions.wait());
        assert_ne!(subscriptions.keys[0].as_ref().unwrap().event, event);
    }
}
