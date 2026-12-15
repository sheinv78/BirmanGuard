use crate::{
    Result, ui,
    update::{self, Mode},
};
use std::{
    env,
    ffi::OsString,
    fs,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    process::Command,
};
use windows::{
    Win32::{System::Com::*, UI::Shell::*},
    core::{GUID, HSTRING, Interface},
};

fn folder(id: &GUID) -> Result<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)?;
        let dir = PathBuf::from(OsString::from_wide(p.as_wide()));
        CoTaskMemFree(Some(p.0.cast()));
        Ok(dir)
    }
}
pub fn root() -> Result<PathBuf> {
    Ok(folder(&FOLDERID_LocalAppData)?.join("BirmanGuard"))
}
pub fn exe() -> Result<PathBuf> {
    Ok(root()?.join("BirmanGuard.exe"))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub desktop: bool,
    pub startup: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            desktop: true,
            startup: true,
        }
    }
}

struct Link {
    path: PathBuf,
    args: &'static str,
    selected: bool,
}

fn links(options: Options) -> Result<[Link; 4]> {
    let menu = folder(&FOLDERID_Programs)?.join("BirmanGuard");
    Ok([
        Link {
            path: menu.join("BirmanGuard.lnk"),
            args: "--start",
            selected: true,
        },
        Link {
            path: menu.join("Удалить BirmanGuard.lnk"),
            args: "--uninstall",
            selected: true,
        },
        Link {
            path: folder(&FOLDERID_Desktop)?.join("BirmanGuard.lnk"),
            args: "--start",
            selected: options.desktop,
        },
        Link {
            path: folder(&FOLDERID_Startup)?.join("BirmanGuard.lnk"),
            args: "--watch",
            selected: options.startup,
        },
    ])
}
fn shortcut(path: &Path, args: &str, target: &Path, create: bool) -> Result<()> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let file: IPersistFile = link.cast()?;
        let name = HSTRING::from(path.as_os_str());
        if create {
            link.SetPath(&HSTRING::from(target.as_os_str()))?;
            link.SetArguments(&HSTRING::from(args))?;
            link.SetDescription(&HSTRING::from("BirmanGuard · Контроль раскладок"))?;
            file.Save(&name, true)?;
        } else {
            file.Load(&name, STGM_READ)?;
            let mut dst = [0u16; 1024];
            let mut opts = [0u16; 128];
            link.GetPath(&mut dst, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
            link.GetArguments(&mut opts)?;
            let read =
                |s: &[u16]| OsString::from_wide(s.split(|&n| n == 0).next().unwrap_or_default());
            if read(&dst) != target || read(&opts) != args {
                return Err(
                    format!("Чужой ярлык, оставляю без изменений\n{}", path.display()).into(),
                );
            }
        }
    }
    Ok(())
}
pub fn options(mode: Mode) -> Result<Options> {
    if mode == Mode::New {
        return Ok(Options::default());
    }
    let target = exe()?;
    let [_, _, desktop, startup] = links(Options::default())?;
    let enabled = |link: Link| -> Result<bool> {
        Ok(link.path.try_exists()? && shortcut(&link.path, link.args, &target, false).is_ok())
    };
    Ok(Options {
        desktop: enabled(desktop)?,
        startup: enabled(startup)?,
    })
}

fn check(target: &Path, items: &[Link]) -> Result<()> {
    for link in items {
        if link.selected && link.path.try_exists()? {
            shortcut(&link.path, link.args, target, false)?;
        }
    }
    Ok(())
}
// Пока один установщик меняет ярлыки и файлы, другой не должен начинать откат.
fn lock() -> Result<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::{
        Win32::{Foundation::*, System::Threading::CreateMutexW},
        core::w,
    };
    unsafe {
        let handle = CreateMutexW(std::ptr::null(), 0, w!("Local\\BirmanGuard.Setup.1"));
        if handle.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let exists = GetLastError() == ERROR_ALREADY_EXISTS;
        let lock = OwnedHandle::from_raw_handle(handle);
        if exists {
            return Err("Установка или удаление BirmanGuard уже выполняется.".into());
        }
        Ok(lock)
    }
}

pub fn install(mode: Mode, options: Options) -> Result<()> {
    let _lock = lock()?;
    if folder(&FOLDERID_Startup)?
        .join("Birman Layout Guard.lnk")
        .exists()
    {
        return Err(
            "Обнаружен прежний автозапуск. Сначала удалите версию PowerShell через меню «Пуск»."
                .into(),
        );
    }
    let dst = exe()?;
    update::verify(&dst, mode)?;
    let items = links(options)?;
    check(&dst, &items)?;
    fs::create_dir_all(root()?)?;
    let mut added = vec![];
    let mut removed = vec![];
    let result = (|| -> Result<()> {
        if mode == Mode::New {
            let mut output = fs::File::create_new(&dst)?;
            added.push(dst.clone());
            std::io::copy(&mut fs::File::open(env::current_exe()?)?, &mut output)?;
            output.sync_all()?;
        }
        for Link {
            path,
            args,
            selected,
        } in &items
        {
            if !selected {
                // При повторной установке снимаем только собственные ярлыки.
                if path.try_exists()? && shortcut(path, args, &dst, false).is_ok() {
                    let bytes = fs::read(path)?;
                    fs::remove_file(path)?;
                    removed.push((path, bytes));
                }
                continue;
            }
            if path.try_exists()? {
                continue;
            }
            fs::create_dir_all(path.parent().unwrap())?;
            shortcut(path, args, &dst, true)?;
            added.push(path.clone());
            shortcut(path, args, &dst, false)?;
        }
        if matches!(mode, Mode::Upgrade(_)) {
            return update::upgrade(&dst, mode);
        }
        update::verify(&dst, Mode::Current)?;
        Command::new(&dst).arg("--start").spawn()?;
        Ok(())
    })();
    if result.is_err() {
        for (path, bytes) in removed {
            if let Ok(mut file) = fs::File::create_new(path) {
                let _ = std::io::Write::write_all(&mut file, &bytes);
            }
        }
        for p in added.into_iter().rev() {
            let _ = fs::remove_file(p);
        }
    }
    result
}
pub fn uninstall() -> Result<()> {
    let dst = exe()?;
    update::verify(&dst, Mode::Current)?;
    let items = links(Options {
        desktop: false,
        startup: false,
    })?;
    check(&dst, &items)?;
    if !ui::confirm(
        "Остановить BirmanGuard и удалить программу и ярлыки?\n\nРаскладки останутся без изменений. Журнал сохранится.",
    ) {
        return Ok(());
    }
    let _lock = lock()?;
    update::verify(&dst, Mode::Current)?;
    ui::stop()?;
    for link in items {
        if link.path.try_exists()? && shortcut(&link.path, link.args, &dst, false).is_ok() {
            fs::remove_file(link.path)?;
        }
    }
    let _ = fs::remove_dir(folder(&FOLDERID_Programs)?.join("BirmanGuard"));
    if dst.try_exists()? {
        if env::current_exe()? == dst {
            // Windows держит запущенный файл открытым до завершения процесса.
            let tmp = env::temp_dir().join(format!("BirmanGuard-{}.tmp", std::process::id()));
            if tmp.try_exists()? {
                return Err("Временный файл занят".into());
            }
            fs::rename(&dst, &tmp)?;
            let _ = fs::remove_file(tmp);
        } else {
            fs::remove_file(dst)?;
        }
    }
    ui::info("BirmanGuard удалён.");
    Ok(())
}

#[test]
fn setup_options_only_affect_desktop_and_startup() -> Result<()> {
    let defaults = Options::default();
    assert!(defaults.desktop && defaults.startup);
    for desktop in [false, true] {
        for startup in [false, true] {
            let items = links(Options { desktop, startup })?;
            assert_eq!(
                items.map(|link| (link.args, link.selected)),
                [
                    ("--start", true),
                    ("--uninstall", true),
                    ("--start", desktop),
                    ("--watch", startup)
                ]
            );
        }
    }
    Ok(())
}

#[test]
fn round_trip_shortcut_in_temp_folder() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let dir = env::temp_dir().join(format!("BirmanGuard-test-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let path = dir.join("Тест ярлыка.lnk");
    let target = env::current_exe()?;
    let result = (|| -> Result<()> {
        shortcut(&path, "--watch", &target, true)?;
        shortcut(&path, "--watch", &target, false)?;
        assert!(shortcut(&path, "--start", &target, false).is_err());
        assert!(shortcut(&path, "--watch", &dir.join("other.exe"), false).is_err());
        Ok(())
    })();
    unsafe { CoUninitialize() };
    if path.exists() {
        fs::remove_file(&path)?;
    }
    fs::remove_dir(&dir)?;
    result
}
