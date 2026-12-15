use crate::{
    Result,
    install::{self, Options},
    layouts::{LANGS, Language, Snapshot},
    update::Mode,
    wide,
};
use std::{cell::Cell, io, ptr::null_mut};
use windows::Win32::{
    Graphics::{Gdi::HDC, GdiPlus as gp},
    System::Com::IStream,
    UI::Shell::SHCreateMemStream,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{
        COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor, GetSysColorBrush, SetBkColor, SetTextColor,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::{
            BST_CHECKED, BST_UNCHECKED, CheckDlgButton, DRAWITEMSTRUCT, IsDlgButtonChecked,
        },
        Input::KeyboardAndMouse::EnableWindow,
        WindowsAndMessaging::*,
    },
};

// Идентификаторы элементов шаблона setup.rc.
const DIALOG: usize = 100;
const BANNER: usize = 101;
const ENGLISH: i32 = 102;
const RUSSIAN: i32 = 103;
const DESCRIPTION: i32 = 104;
const DESKTOP: i32 = 105;
const STARTUP: i32 = 106;
const LOCATION: i32 = 107;
const VERSION: i32 = 108;

struct Banner {
    token: usize,
    image: *mut gp::GpImage,
    // GDI+ может обращаться к исходному потоку вплоть до удаления изображения.
    _stream: IStream,
}
impl Banner {
    fn load() -> Result<Self> {
        unsafe {
            let stream = SHCreateMemStream(Some(include_bytes!("../assets/birmanguard-x64.jpg")))
                .ok_or("Не удалось открыть изображение установщика.")?;
            let input = gp::GdiplusStartupInput {
                GdiplusVersion: 1,
                SuppressExternalCodecs: true.into(),
                ..Default::default()
            };
            let mut token = 0;
            if gp::GdiplusStartup(&mut token, &input, null_mut()) != gp::Ok {
                return Err("Не удалось запустить GDI+.".into());
            }
            let mut image = null_mut();
            if gp::GdipLoadImageFromStream(&stream, &mut image) != gp::Ok {
                gp::GdiplusShutdown(token);
                return Err("Не удалось загрузить изображение установщика.".into());
            }
            Ok(Self {
                token,
                image,
                _stream: stream,
            })
        }
    }

    fn draw(&self, item: &DRAWITEMSTRUCT) {
        unsafe {
            let mut graphics = null_mut();
            if gp::GdipCreateFromHDC(HDC(item.hDC), &mut graphics) == gp::Ok {
                let r = &item.rcItem;
                gp::GdipSetInterpolationMode(graphics, gp::InterpolationModeHighQualityBicubic);
                gp::GdipSetPixelOffsetMode(graphics, gp::PixelOffsetModeHalf);
                gp::GdipDrawImageRectI(
                    graphics,
                    self.image,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                );
                gp::GdipDeleteGraphics(graphics);
            }
        }
    }
}
impl Drop for Banner {
    fn drop(&mut self) {
        unsafe {
            gp::GdipDisposeImage(self.image);
            gp::GdiplusShutdown(self.token);
        }
    }
}

pub fn ready(state: &Snapshot) -> bool {
    LANGS.into_iter().all(|language| state.ready(language))
}

fn status(state: &Snapshot, language: Language) -> &'static str {
    if !state.ready(language) {
        "Раскладка Бирмана не подтверждена"
    } else if state.extra(language) {
        "Бирман активен · есть стандартная раскладка"
    } else {
        "Бирман активен"
    }
}

struct Dialog<'a> {
    state: &'a Snapshot,
    mode: Mode,
    defaults: Options,
    location: String,
    banner: Banner,
    selection: Cell<Option<Options>>,
}

impl Dialog<'_> {
    fn init(&self, window: HWND) {
        let allowed = ready(self.state);
        let version = env!("CARGO_PKG_VERSION");
        let (title, button, label, description) = match self.mode {
            Mode::New => (
                "Установка BirmanGuard",
                "Установить",
                format!("Версия {version}"),
                "BirmanGuard добавит ярлыки в меню «Пуск» и сразу начнёт мониторинг. Если раскладка Бирмана активна, программа уберёт её стандартный дубль, даже если вы добавили его вручную.",
            ),
            Mode::Upgrade(previous) => (
                "Обновление BirmanGuard",
                "Обновить",
                format!("Версия {previous} → {version}"),
                "Установщик закроет BirmanGuard и запустит новую версию. Журнал сохранится. Ниже показаны текущие настройки ярлыка и автозапуска. Их можно изменить.",
            ),
            Mode::Current => (
                "Настройка BirmanGuard",
                "Применить",
                format!("Версия {version}"),
                "Эта версия уже установлена. Выберите, нужен ли ярлык на рабочем столе и следует ли запускать BirmanGuard при входе в Windows.",
            ),
        };
        let description = if allowed {
            description
        } else {
            "Для работы нужны обе типографские раскладки Ильи Бирмана. Установите и включите их в параметрах Windows, затем снова запустите установщик."
        };
        let defaults = self.defaults;
        unsafe {
            SetWindowTextW(window, wide(title).as_ptr());
            let icon = crate::ui::icon(1);
            SendMessageW(window, WM_SETICON, ICON_SMALL as usize, icon as isize);
            for (id, value) in [
                (ENGLISH, status(self.state, Language::English)),
                (RUSSIAN, status(self.state, Language::Russian)),
                (DESCRIPTION, description),
                (LOCATION, &self.location),
                (VERSION, &label),
                (IDOK, button),
            ] {
                SetDlgItemTextW(window, id, wide(value).as_ptr());
            }
            for (id, checked) in [(DESKTOP, defaults.desktop), (STARTUP, defaults.startup)] {
                CheckDlgButton(
                    window,
                    id,
                    if checked { BST_CHECKED } else { BST_UNCHECKED },
                );
                EnableWindow(GetDlgItem(window, id), allowed.into());
            }
            EnableWindow(GetDlgItem(window, IDOK), allowed.into());
        }
    }
}

unsafe extern "system" fn dialog_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    unsafe {
        // DialogBoxParamW синхронен. Данные принадлежат show до завершения диалога.
        if msg == WM_INITDIALOG {
            SetWindowLongPtrW(h, GWLP_USERDATA, l);
        }
        let ptr = GetWindowLongPtrW(h, GWLP_USERDATA) as *const Dialog<'_>;
        let Some(dialog) = ptr.as_ref() else { return 0 };
        match msg {
            WM_INITDIALOG => dialog.init(h),
            WM_CTLCOLORDLG => return GetSysColorBrush(COLOR_WINDOW) as isize,
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                let dc = w as *mut _;
                let background = GetSysColor(COLOR_WINDOW);
                SetBkColor(dc, background);
                // В нестандартных цветовых схемах сохраняем системный контраст.
                if background == 0xffffff && GetSysColor(COLOR_WINDOWTEXT) == 0 {
                    let accent = |language| {
                        if dialog.state.ready(language) {
                            0x516700
                        } else {
                            0x104298
                        }
                    };
                    let color = match GetDlgCtrlID(l as HWND) {
                        ENGLISH => accent(Language::English),
                        RUSSIAN => accent(Language::Russian),
                        LOCATION | VERSION => 0x705c4b,
                        _ => 0,
                    };
                    SetTextColor(dc, color);
                }
                return GetSysColorBrush(COLOR_WINDOW) as isize;
            }
            WM_DRAWITEM if w == BANNER => {
                dialog.banner.draw(&*(l as *const DRAWITEMSTRUCT));
            }
            WM_COMMAND if (w & 0xffff) as i32 == IDOK => {
                if ready(dialog.state) {
                    dialog.selection.set(Some(Options {
                        desktop: IsDlgButtonChecked(h, DESKTOP) == BST_CHECKED,
                        startup: IsDlgButtonChecked(h, STARTUP) == BST_CHECKED,
                    }));
                    EndDialog(h, IDOK as isize);
                }
            }
            WM_COMMAND if (w & 0xffff) as i32 == IDCANCEL => {
                EndDialog(h, IDCANCEL as isize);
            }
            WM_CLOSE => {
                EndDialog(h, IDCANCEL as isize);
            }
            _ => return 0,
        }
    }
    1
}

pub fn show(state: &Snapshot, mode: Mode, defaults: Options) -> Result<Option<Options>> {
    let dialog = Dialog {
        state,
        mode,
        defaults,
        location: format!("Папка установки   {}", install::root()?.display()),
        banner: Banner::load()?,
        selection: Cell::new(None),
    };
    let outcome = unsafe {
        DialogBoxParamW(
            GetModuleHandleW(null_mut()),
            DIALOG as *const u16,
            null_mut(),
            Some(dialog_proc),
            &dialog as *const _ as isize,
        )
    };
    if outcome == -1 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(dialog.selection.get())
}
