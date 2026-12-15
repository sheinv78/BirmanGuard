use std::{env, fs, path::PathBuf, process::Command};

// Значок клавиши с золотыми кавычками для Проводника и трея в нескольких размерах.
fn icon(color: [u8; 4]) -> Vec<u8> {
    let mut bytes = vec![0, 0, 1, 0, 4, 0];
    let mut images = Vec::new();
    for n in [16i32, 32, 48, 64] {
        let mut img = Vec::new();
        let mask = ((n + 31) / 32) * 4 * n;
        for word in [40, n, n * 2, 0x00200001, 0, 4 * n * n, 0, 0, 0, 0] {
            img.extend(word.to_le_bytes());
        }
        for y in (0..n).rev() {
            for x in 0..n {
                let a = (2 * x + 1) * 32 / n;
                let b = (2 * y + 1) * 32 / n;
                let r = ((a - 32).abs() - 16).max(0).pow(2) + ((b - 32).abs() - 16).max(0).pow(2);
                let mark = [12, 29].into_iter().any(|left| {
                    (b - 30).abs() < 15 && (left..left + 10).contains(&(a - (b - 30).abs() * 3 / 4))
                });
                let bg = if r > 196 {
                    [0, 0, 0, 0]
                } else if mark {
                    [99, 217, 255, 255]
                } else if b > 54 {
                    [73, 36, 22, 255]
                } else {
                    color
                };
                img.extend(bg);
            }
        }
        img.resize(img.len() + mask as usize, 0);
        bytes.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        bytes.extend((img.len() as u32).to_le_bytes());
        bytes.extend((70 + images.len() as u32).to_le_bytes());
        images.extend(img);
    }
    bytes.extend(images);
    bytes
}
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/setup.rc");
    println!("cargo:rerun-if-env-changed=RC");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    // Лицензии входят в EXE и остаются с программой при копировании одного файла.
    for file in ["LICENSE", "THIRD_PARTY_NOTICES.txt"] {
        println!("cargo:rerun-if-changed={file}");
        fs::copy(file, out.join(file)).unwrap();
    }
    let mut rc_text = String::new();
    for (i, color) in [
        [141, 77, 35, 255],
        [76, 136, 6, 255],
        [45, 43, 206, 255],
        [19, 120, 172, 255],
    ]
    .into_iter()
    .enumerate()
    {
        fs::write(out.join(format!("guard{i}.ico")), icon(color)).unwrap();
        rc_text.push_str(&format!("{} ICON \"guard{i}.ico\"\n", i + 1));
    }
    rc_text.push_str(include_str!("src/setup.rc"));
    fs::write(out.join("guard.rc"), rc_text).unwrap();
    let rc = env::var_os("RC")
        .map(PathBuf::from)
        .or_else(|| {
            let base =
                PathBuf::from(env::var_os("ProgramFiles(x86)")?).join(r"Windows Kits\10\bin");
            fs::read_dir(base)
                .ok()?
                .flatten()
                .map(|d| d.path().join(r"x64\rc.exe"))
                .filter(|p| p.is_file())
                .max()
        })
        .unwrap_or_else(|| "rc.exe".into());
    let mut compiler = Command::new(&rc);
    // При сборке вне консоли Visual Studio пути к заголовкам SDK могут отсутствовать.
    if let Some(bin) = rc.parent().and_then(|p| p.parent())
        && let Some(version) = bin.file_name()
        && let Some(sdk) = bin.ancestors().nth(2)
    {
        let include = sdk.join("Include").join(version);
        for dir in ["um", "shared"] {
            compiler.arg("/i").arg(include.join(dir));
        }
    }
    assert!(
        compiler
            .current_dir(&out)
            .args(["/nologo", "/c65001", "/fo", "guard.res", "guard.rc"])
            .status()
            .expect("Install the Windows SDK")
            .success()
    );
    println!("cargo:rustc-link-arg={}", out.join("guard.res").display());
    println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
    );
}
