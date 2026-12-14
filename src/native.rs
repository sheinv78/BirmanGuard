use crate::{Result, layouts::*, wide};
use std::{
    io,
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{LibraryLoader::*, Registry::*, SystemInformation::GetSystemDirectoryW},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[repr(C)]
#[derive(Clone, Copy)]
struct Profile {
    kind: u32,
    lang: u16,
    guids: [u32; 12],
    substitute: u32,
    flags: u32,
    id: [u16; 260],
}
const _: () = assert!(size_of::<Profile>() == 584);
type Enumerate =
    unsafe extern "system" fn(*const u16, *const u16, *const u16, *mut Profile, u32) -> u32;
type Install = unsafe extern "system" fn(*const u16, u32) -> i32;

pub struct Windows {
    module: HMODULE,
    enumerate: Enumerate,
    install: Install,
    system: PathBuf,
}
impl Drop for Windows {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.module);
        }
    }
}
impl Windows {
    pub fn open() -> Result<Self> {
        let mut path = [0u16; 1024];
        unsafe {
            let n = GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) as usize;
            if n == 0 || n >= path.len() {
                return Err(io::Error::last_os_error().into());
            }
            let system = PathBuf::from(String::from_utf16(&path[..n])?);
            let module = LoadLibraryExW(
                wide("input.dll").as_ptr(),
                null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if module.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            // input.dll supplies these documented exports without an import library.
            let en = GetProcAddress(module, c"EnumEnabledLayoutOrTip".as_ptr().cast());
            let ins = GetProcAddress(module, c"InstallLayoutOrTip".as_ptr().cast());
            let (Some(en), Some(ins)) = (en, ins) else {
                FreeLibrary(module);
                return Err("Недоступны функции input.dll".into());
            };
            Ok(Self {
                module,
                system,
                enumerate: std::mem::transmute::<unsafe extern "system" fn() -> isize, Enumerate>(
                    en,
                ),
                install: std::mem::transmute::<unsafe extern "system" fn() -> isize, Install>(ins),
            })
        }
    }
    fn enabled(&self) -> Result<Vec<String>> {
        unsafe {
            let n = (self.enumerate)(null(), null(), null(), null_mut(), 0);
            if !(1..=1024).contains(&n) {
                return Err("Нет профилей TSF".into());
            }
            let mut buf = vec![std::mem::zeroed::<Profile>(); n as usize + 4];
            let got = (self.enumerate)(null(), null(), null(), buf.as_mut_ptr(), buf.len() as u32)
                as usize;
            if got == 0 || got >= buf.len() {
                return Err("Список TSF изменился".into());
            }
            Ok(buf[..got]
                .iter()
                .filter(|p| p.kind == 2)
                .map(|p| text(&p.id).to_ascii_uppercase())
                .collect())
        }
    }
    fn registered(&self, l: Language) -> Option<u32> {
        let k = format!(
            r"SYSTEM\CurrentControlSet\Control\Keyboard Layouts\A000{:04X}",
            l.id()
        );
        let file = text(&value(HKEY_LOCAL_MACHINE, &k, "Layout File", RRF_RT_REG_SZ).ok()?);
        let id = text(&value(HKEY_LOCAL_MACHINE, &k, "Layout Id", RRF_RT_REG_SZ).ok()?);
        l.replacement(&file, &id)
            .filter(|_| self.system.join(l.dll()).is_file())
    }
}
fn text(s: &[u16]) -> String {
    String::from_utf16_lossy(s.split(|&n| n == 0).next().unwrap_or_default())
}
fn value(root: HKEY, key: &str, name: &str, flags: u32) -> io::Result<Vec<u16>> {
    let mut data = vec![0u16; 4096];
    let mut bytes = (data.len() * 2) as u32;
    let code = unsafe {
        RegGetValueW(
            root,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            flags,
            null_mut(),
            data.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if code != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    data.truncate(bytes as usize / 2);
    Ok(data)
}
fn saved() -> Result<Vec<(String, Vec<String>)>> {
    let mut saved = Vec::new();
    let base = r"Control Panel\International\User Profile";
    let tags = value(HKEY_CURRENT_USER, base, "Languages", RRF_RT_REG_MULTI_SZ)?;
    for name in tags.split(|&n| n == 0).take_while(|s| !s.is_empty()) {
        let tag = String::from_utf16(name)?;
        let mut tips = Vec::new();
        for l in LANGS {
            if !l.accepts(&tag) {
                continue;
            }
            let mut names = vec![l.good_tip(), l.bad_tip()];
            if l == Language::Russian {
                names.push(MIXED_TIP.into());
            }
            for tip in names {
                match value(
                    HKEY_CURRENT_USER,
                    &format!(r"{base}\{tag}"),
                    &tip,
                    RRF_RT_REG_DWORD,
                ) {
                    Ok(_) => tips.push(tip),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    Err(e) => return Err(e.into()),
                }
            }
        }
        if LANGS.iter().any(|l| l.accepts(&tag)) {
            saved.push((tag, tips));
        }
    }
    Ok(saved)
}

fn foreground() -> Result<(HWND, u32)> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return Err("Сейчас нет активного окна. Проверю ещё раз.".into());
        }
        let thread = GetWindowThreadProcessId(hwnd, null_mut());
        if thread == 0 {
            return Err("Активное окно сменилось.".into());
        }
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let focus = if GetGUIThreadInfo(thread, &mut info) != 0 && !info.hwndFocus.is_null() {
            info.hwndFocus
        } else {
            hwnd
        };
        let id = GetWindowThreadProcessId(focus, null_mut());
        if id == 0 {
            return Err("Фокус окна изменился.".into());
        }
        Ok((focus, id))
    }
}
fn current(thread: u32) -> Result<u32> {
    let h = unsafe { GetKeyboardLayout(thread) };
    if h.is_null() {
        return Err("Не удалось определить активную раскладку.".into());
    }
    Ok(h as u32)
}
fn switch_before_removal(bad: u32, target: usize) -> Result<()> {
    let (window, thread) = foreground()?;
    if current(thread)? == bad {
        if foreground()? != (window, thread) {
            return Err("Окно сменилось до переключения.".into());
        }
        if unsafe { PostMessageW(window, WM_INPUTLANGCHANGEREQUEST, 0, target as isize) } == 0 {
            return Err(format!(
                "Окно не приняло запрос смены раскладки ({})",
                io::Error::last_os_error()
            )
            .into());
        }
        for _ in 0..25 {
            std::thread::sleep(std::time::Duration::from_millis(40));
            if foreground()? != (window, thread) {
                return Err("Окно сменилось, удаление отложено.".into());
            }
            if current(thread)? != bad {
                break;
            }
        }
        if current(thread)? != target as u32 {
            return Err("Окно не подтвердило переключение на Бирмана.".into());
        }
    }
    // The worker may have inherited the old HKL too. Do not alter other applications.
    if current(0)? == bad {
        unsafe {
            ActivateKeyboardLayout(target as HKL, 0);
        }
        if current(0)? != target as u32 {
            return Err("Не удалось переключить поток мониторинга.".into());
        }
    }
    if foreground()? != (window, thread) || current(thread)? == bad {
        return Err("Раскладка или окно изменились, удаление отложено.".into());
    }
    Ok(())
}

// Probe fixed, synthetic key states only. Bit 2 preserves the thread's keyboard state.
// This session-only US keyboard can appear with a Russian language identifier.
fn plain_us(hkl: HKL) -> bool {
    let key = |vk: u32, altgr: bool| {
        let mut state = [0u8; 256];
        state[vk as usize] = 128;
        if altgr {
            for k in [0x11, 0x12, 0xa2, 0xa5] {
                state[k] = 128;
            }
        }
        let mut out = [0u16; 8];
        let n = unsafe {
            ToUnicodeEx(
                vk,
                MapVirtualKeyExW(vk, MAPVK_VK_TO_VSC, hkl),
                state.as_ptr(),
                out.as_mut_ptr(),
                out.len() as i32,
                4,
                hkl,
            )
        };
        (n, out[0])
    };
    b"AQWZ"
        .iter()
        .all(|&k| key(k as u32, false) == (1, k.to_ascii_lowercase() as u16))
        && [0xbc, 0xbe, 0xbd, 0xbf, 0x48]
            .into_iter()
            .all(|k| key(k, true).0 == 0)
}

impl System for Windows {
    fn prepare(&self, bad: u32, target: usize) -> Result<()> {
        switch_before_removal(bad, target)
    }
    fn read(&self) -> Result<Snapshot> {
        let mut buf = [null_mut(); 256];
        let n = unsafe { GetKeyboardLayoutList(buf.len() as i32, buf.as_mut_ptr()) };
        if n <= 0 || n as usize >= buf.len() {
            return Err("Недоступен список HKL".into());
        }
        let mixed_us = buf[..n as usize]
            .iter()
            .any(|&h| h as u32 == MIXED_US && plain_us(h));
        Ok(Snapshot {
            mixed_us,
            saved: saved()?,
            enabled: self.enabled()?,
            loaded: buf[..n as usize].iter().map(|p| *p as usize).collect(),
            replacements: LANGS.map(|l| self.registered(l)),
        })
    }
    fn remove_tip(&self, l: Language) -> Result<()> {
        const ILOT_UNINSTALL: u32 = 1;
        let spec = format!("0x{:04X}:0x0000{:04X}", l.id(), l.id());
        if unsafe { (self.install)(wide(&spec).as_ptr(), ILOT_UNINSTALL) } == 0 {
            return Err(format!("Не удалось отключить {}", l.bad_tip()).into());
        }
        Ok(())
    }
    fn unload(&self, l: Language, h: usize) -> Result<()> {
        if h as u32 != l.standard()
            && !(l == Language::English && h as u32 == MIXED_US && plain_us(h as HKL))
        {
            return Err("Неизвестная раскладка".into());
        }
        if unsafe { UnloadKeyboardLayout(h as HKL) } == 0 {
            return Err(format!(
                "{} — Windows не выгрузила раскладку ({})",
                l.name(),
                io::Error::last_os_error()
            )
            .into());
        }
        Ok(())
    }
}
