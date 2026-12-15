use crate::{Result, ui};
use std::{env, fs, io, os::windows::ffi::OsStrExt, path::Path, process::Command, ptr::null};
use windows_sys::Win32::{
    Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash},
    Storage::FileSystem::ReplaceFileW,
};

// SHA-256 опубликованных BirmanGuard.exe. У старых выпусков нет ресурса VERSIONINFO.
const RELEASES: &[(&str, &str)] = &[
    (
        "0.1.0",
        "9c7db01bb3ae5b455ca14e0b7e697dc206263f96391230f696ff530ff60ccd92",
    ),
    (
        "0.1.1",
        "6316cb01bcb6779dc47146bb5880a66e8103c6b37005064720e4379e16a19365",
    ),
    (
        "0.2.0",
        "1f96021594f8209563b4de00c1d9b2bf64a4579b461d1774562b6538321574d5",
    ),
    (
        "0.2.1",
        "8c3b61692aee4a3a4f15798a96b534b454cb636b5d9099ef73271a92feb49a5f",
    ),
];

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Mode {
    New,
    Current,
    Upgrade(&'static str),
}

fn sha256(bytes: &[u8]) -> Result<String> {
    use std::fmt::Write;
    let mut hash = [0u8; 32];
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            null(),
            0,
            bytes.as_ptr(),
            bytes.len().try_into()?,
            hash.as_mut_ptr(),
            hash.len() as u32,
        )
    };
    if status < 0 {
        return Err(format!("Не удалось вычислить SHA-256 ({status:#x}).").into());
    }
    let mut hex = String::with_capacity(64);
    for byte in hash {
        write!(&mut hex, "{byte:02x}")?;
    }
    Ok(hex)
}

pub fn detect(path: &Path) -> Result<Mode> {
    let metadata = match path.symlink_metadata() {
        Ok(value) => value,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Mode::New),
        Err(e) => return Err(e.into()),
    };
    let source = env::current_exe()?;
    // Все известные выпуски меньше мегабайта. Не читаем произвольно большие чужие файлы.
    if metadata.is_file() && metadata.len() <= fs::metadata(&source)?.len().max(1024 * 1024) {
        let bytes = fs::read(path)?;
        if bytes == fs::read(source)? {
            return Ok(Mode::Current);
        }
        let digest = sha256(&bytes)?;
        if let Some(&(version, _)) = RELEASES.iter().find(|(_, hash)| *hash == digest) {
            return Ok(Mode::Upgrade(version));
        }
    }
    Err(format!("Не удалось распознать установленную версию BirmanGuard. Файл оставлен без изменений.\n\n{}\n\nПроверьте файл или удалите прежнюю версию через меню «Пуск».", path.display()).into())
}

pub fn verify(path: &Path, expected: Mode) -> Result<()> {
    if detect(path)? != expected {
        return Err("Установленная версия изменилась. Запустите установщик заново.".into());
    }
    Ok(())
}

fn replace(dst: &Path, staged: &Path, backup: &Path) -> io::Result<()> {
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let ok = unsafe {
        ReplaceFileW(
            wide(dst).as_ptr(),
            wide(staged).as_ptr(),
            wide(backup).as_ptr(),
            0,
            null(),
            null(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn restore(dst: &Path, backup: &Path) -> Result<()> {
    // При частичной ошибке ReplaceFileW старый файл уже может находиться в резерве.
    if backup.try_exists()? {
        if dst.try_exists()? {
            verify(dst, Mode::Current)?;
        }
        fs::rename(backup, dst)?;
    }
    Ok(())
}

pub fn upgrade(dst: &Path, expected: Mode) -> Result<()> {
    // Временные файлы должны находиться на том же томе, что и установленная программа.
    let dir = dst.with_file_name(format!("update-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let staged = dir.join("new.exe");
    let backup = dir.join("previous.exe");
    let mut stopped = None;
    let result = (|| -> Result<()> {
        let mut output = fs::File::create_new(&staged)?;
        std::io::copy(&mut fs::File::open(env::current_exe()?)?, &mut output)?;
        output.sync_all()?;
        drop(output);
        verify(&staged, Mode::Current)?;
        verify(dst, expected)?;
        stopped = ui::stop()?;
        verify(dst, expected)?;
        replace(dst, &staged, &backup)?;
        verify(&backup, expected)?;
        verify(dst, Mode::Current)?;
        Command::new(dst).arg("--start").spawn()?;
        Ok(())
    })();
    let _ = fs::remove_file(&staged);
    if let Err(error) = result {
        if let Err(reason) = restore(dst, &backup) {
            return Err(format!(
                "{error}\nНе удалось вернуть прежний файл ({reason}). Проверьте резервную копию в {}",
                backup.display()
            )
            .into());
        }
        let _ = fs::remove_dir(&dir);
        if let Some(visible) = stopped {
            verify(dst, expected)?;
            Command::new(dst)
                .arg(if visible { "--start" } else { "--watch" })
                .spawn()?;
        }
        return Err(error);
    }
    let _ = fs::remove_file(backup);
    let _ = fs::remove_dir(dir);
    Ok(())
}

#[test]
fn rollback_restores_original_without_overwriting_an_unrelated_file() -> Result<()> {
    let dir = env::temp_dir().join(format!("BirmanGuard-update-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let dst = dir.join("current.exe");
    let staged = dir.join("new.exe");
    let backup = dir.join("previous.exe");
    fs::write(&dst, b"previous")?;
    fs::copy(env::current_exe()?, &staged)?;
    replace(&dst, &staged, &backup)?;
    assert_eq!(detect(&dst)?, Mode::Current);
    assert_eq!(fs::read(&backup)?, b"previous");
    restore(&dst, &backup)?;
    assert_eq!(fs::read(&dst)?, b"previous");
    fs::write(&backup, b"backup")?;
    assert!(restore(&dst, &backup).is_err());
    assert_eq!(fs::read(&dst)?, b"previous");
    fs::remove_file(&dst)?;
    restore(&dst, &backup)?;
    assert_eq!(fs::read(&dst)?, b"backup");
    fs::remove_file(&dst)?;
    fs::remove_dir(dir)?;
    Ok(())
}

#[test]
fn recognizes_sha256_and_rejects_unrelated_files() -> Result<()> {
    assert_eq!(
        sha256(b"abc")?,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let path = env::temp_dir().join(format!("BirmanGuard-unknown-{}.exe", std::process::id()));
    assert_eq!(detect(&path)?, Mode::New);
    fs::File::create_new(&path)?;
    assert!(detect(&path).is_err());
    fs::remove_file(path)?;
    assert_eq!(detect(&env::current_exe()?)?, Mode::Current);
    Ok(())
}
