#![windows_subsystem = "windows"]
mod install;
mod layouts;
mod monitor;
mod native;
mod setup;
mod ui;
mod update;
mod watch;
use layouts::System;
use std::env;
use windows::Win32::System::Com::*;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn run(mode: &str) -> Result<()> {
    match mode {
        "--status" | "--fix" => {
            let sys = native::Windows::open()?;
            let state = if mode == "--fix" {
                if ui::running() {
                    return Err("Уже работает фоновый контроль".into());
                }
                layouts::fix(&sys)?
            } else {
                sys.read()?
            };
            println!("{}\nМониторинг = {}", state.details(), ui::running());
        }
        "--watch" => ui::run(false)?,
        "--start" => ui::run(true)?,
        "--uninstall" => install::uninstall()?,
        "" if env::current_exe()? == install::exe()? => ui::run(true)?,
        "" => {
            let mode = update::detect(&install::exe()?)?;
            let state = native::Windows::open()?.read()?;
            if let Some(options) = setup::show(&state, mode, install::options(mode)?)? {
                let current = native::Windows::open()?.read()?;
                if !setup::ready(&current) {
                    return Err("Раскладки изменились. Включите обе раскладки Бирмана и повторите установку.".into());
                }
                install::install(mode, options)?;
            }
        }
        _ => return Err("Неизвестный параметр".into()),
    }
    Ok(())
}
fn main() {
    let arg = env::args().nth(1).unwrap_or_default();
    let result = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .map_err(Into::into)
        .and_then(|()| {
            let r = run(&arg);
            unsafe { CoUninitialize() };
            r
        });
    if let Err(e) = result {
        if matches!(arg.as_str(), "--status" | "--fix" | "--watch") {
            eprintln!("{e}");
        } else {
            ui::error(&e.to_string());
        }
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests;
