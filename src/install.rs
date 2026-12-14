use crate::{Result, ui};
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
fn links() -> Result<Vec<(PathBuf, &'static str)>> {
    let menu = folder(&FOLDERID_Programs)?.join("BirmanGuard");
    Ok(vec![
        (
            folder(&FOLDERID_Desktop)?.join("BirmanGuard.lnk"),
            "--start",
        ),
        (menu.join("BirmanGuard.lnk"), "--start"),
        (menu.join("Удалить BirmanGuard.lnk"), "--uninstall"),
        (
            folder(&FOLDERID_Startup)?.join("BirmanGuard.lnk"),
            "--watch",
        ),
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
fn check(target: &Path, items: &[(PathBuf, &str)]) -> Result<()> {
    for (path, args) in items {
        if path.try_exists()? {
            shortcut(path, args, target, false)?;
        }
    }
    if target.try_exists()? && fs::read(target)? != fs::read(env::current_exe()?)? {
        return Err(
            "В папке установки другой EXE. Сначала удалите прежнюю версию через меню «Пуск»."
                .into(),
        );
    }
    Ok(())
}
pub fn install() -> Result<()> {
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
    let items = links()?;
    check(&dst, &items)?;
    fs::create_dir_all(root()?)?;
    let new = !dst.try_exists()?;
    let mut added = vec![];
    let result = (|| -> Result<()> {
        if new {
            let mut output = fs::File::create_new(&dst)?;
            added.push(dst.clone());
            std::io::copy(&mut fs::File::open(env::current_exe()?)?, &mut output)?;
            output.sync_all()?;
        }
        for (path, args) in &items {
            if path.try_exists()? {
                continue;
            }
            fs::create_dir_all(path.parent().unwrap())?;
            shortcut(path, args, &dst, true)?;
            added.push(path.clone());
            shortcut(path, args, &dst, false)?;
        }
        Command::new(&dst).arg("--start").spawn()?;
        Ok(())
    })();
    if result.is_err() {
        for p in added.into_iter().rev() {
            let _ = fs::remove_file(p);
        }
    }
    result
}
pub fn uninstall() -> Result<()> {
    let dst = exe()?;
    let items = links()?;
    check(&dst, &items)?;
    if !ui::confirm(
        "Остановить BirmanGuard и удалить программу и ярлыки?\n\nРаскладки останутся без изменений. Журнал сохранится.",
    ) {
        return Ok(());
    }
    ui::stop()?;
    for (p, _) in items {
        if p.try_exists()? {
            fs::remove_file(p)?;
        }
    }
    let _ = fs::remove_dir(folder(&FOLDERID_Programs)?.join("BirmanGuard"));
    if dst.try_exists()? {
        if env::current_exe()? == dst {
            // An executing image is locked until this process exits.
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
