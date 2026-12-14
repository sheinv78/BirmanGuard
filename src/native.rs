use crate::{Result, layouts::*, wide};
use std::{
    io,
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{LibraryLoader::*, Registry::*, SystemInformation::GetSystemDirectoryW},
    UI::Input::KeyboardAndMouse::*,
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
            for tip in [l.good_tip(), l.bad_tip()] {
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
impl System for Windows {
    fn read(&self) -> Result<Snapshot> {
        let mut buf = [null_mut(); 256];
        let n = unsafe { GetKeyboardLayoutList(buf.len() as i32, buf.as_mut_ptr()) };
        if n <= 0 || n as usize >= buf.len() {
            return Err("Недоступен список HKL".into());
        }
        Ok(Snapshot {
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
        if h as u32 != l.standard() {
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
