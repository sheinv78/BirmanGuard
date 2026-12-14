use crate::Result;
use std::{thread, time::Duration};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Language {
    English,
    Russian,
}
use Language::*;
pub const MIXED_US: u32 = 0x04090419;
pub const MIXED_TIP: &str = "0419:00000409";
pub const LANGS: [Language; 2] = [English, Russian];

impl Language {
    pub fn name(self) -> &'static str {
        match self {
            English => "Английская",
            Russian => "Русская",
        }
    }
    pub fn id(self) -> u32 {
        match self {
            English => 0x409,
            Russian => 0x419,
        }
    }
    pub fn dll(self) -> &'static str {
        match self {
            English => "IBTL-ENG.dll",
            Russian => "IBTL-RUS.dll",
        }
    }
    pub fn good_tip(self) -> String {
        format!("{:04X}:A000{:04X}", self.id(), self.id())
    }
    pub fn bad_tip(self) -> String {
        format!("{:04X}:0000{:04X}", self.id(), self.id())
    }
    pub fn standard(self) -> u32 {
        self.id() * 0x10001
    }
    pub fn accepts(self, tag: &str) -> bool {
        match self {
            English => tag.eq_ignore_ascii_case("en-US"),
            Russian => tag.eq_ignore_ascii_case("ru") || tag.eq_ignore_ascii_case("ru-RU"),
        }
    }
    pub fn replacement(self, file: &str, id: &str) -> Option<u32> {
        if !file.eq_ignore_ascii_case(self.dll())
            || id.len() != 4
            || !id.starts_with('0')
            || !id.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        Some(0xf0000000 | u32::from_str_radix(id, 16).ok()? << 16 | self.id())
    }
}

#[derive(Default, Debug, Clone)]
pub struct Snapshot {
    pub mixed_us: bool,
    pub saved: Vec<(String, Vec<String>)>,
    pub enabled: Vec<String>,
    pub loaded: Vec<usize>,
    pub replacements: [Option<u32>; 2],
}
impl Snapshot {
    pub fn has(&self, id: u32) -> bool {
        self.loaded.iter().any(|h| *h as u32 == id)
    }
    pub fn ready(&self, l: Language) -> bool {
        let tip = l.good_tip();
        self.replacements[l as usize].is_some_and(|id| self.has(id))
            && self.enabled.contains(&tip)
            && self
                .saved
                .iter()
                .any(|(tag, tips)| l.accepts(tag) && tips.contains(&tip))
            && self.saved.iter().all(|(tag, tips)| {
                !tips.contains(&l.bad_tip()) || (l.accepts(tag) && tips.contains(&tip))
            })
    }
    pub fn target(&self, l: Language) -> Result<usize> {
        let id = self.replacements[l as usize].ok_or("Нет замены")?;
        self.loaded
            .iter()
            .copied()
            .find(|&h| h as u32 == id)
            .ok_or_else(|| "Раскладка Бирмана не загружена".into())
    }
    pub fn in_profile(&self, l: Language) -> bool {
        self.saved
            .iter()
            .any(|(_, tips)| tips.contains(&l.bad_tip()))
    }
    fn removable_mixed(&self) -> bool {
        self.mixed_us
            && self.has(MIXED_US)
            && !self.enabled.iter().any(|t| t == MIXED_TIP)
            && !self
                .saved
                .iter()
                .any(|(_, tips)| tips.iter().any(|t| t == MIXED_TIP))
    }
    pub fn only_birman(&self) -> bool {
        self.loaded.len() == 2 && LANGS.into_iter().all(|l| self.ready(l) && !self.extra(l))
    }
    pub fn extra(&self, l: Language) -> bool {
        self.in_profile(l)
            || self.enabled.contains(&l.bad_tip())
            || self.has(l.standard())
            || (l == English && self.removable_mixed())
    }
    pub fn needs_fix(&self) -> bool {
        LANGS.into_iter().any(|l| self.ready(l) && self.extra(l))
    }
    pub fn summary(&self) -> String {
        LANGS
            .into_iter()
            .map(|l| {
                format!(
                    "{}  —  {}{}",
                    l.name(),
                    if self.ready(l) {
                        "Бирман активен"
                    } else {
                        "замена не подтверждена"
                    },
                    if self.extra(l) {
                        "   ·   есть стандартная"
                    } else {
                        ""
                    }
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
    pub fn details(&self) -> String {
        let handles = self
            .loaded
            .iter()
            .map(|h| format!("{:08X}", *h as u32))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "{}\nПрофиль {:?}\nTSF {:?}\nHKL [{}]",
            self.summary(),
            self.saved,
            self.enabled,
            handles
        )
    }
}
pub trait System {
    fn read(&self) -> Result<Snapshot>;
    fn prepare(&self, bad: u32, target: usize) -> Result<()>;
    fn remove_tip(&self, lang: Language) -> Result<()>;
    fn unload(&self, lang: Language, handle: usize) -> Result<()>;
    fn settle(&self) {
        thread::sleep(Duration::from_millis(650));
    }
}
pub fn fix(sys: &impl System) -> Result<Snapshot> {
    let before = sys.read()?;
    for l in LANGS {
        if !before.extra(l) || !before.ready(l) {
            continue;
        }
        let mut s = sys.read()?;
        if !s.ready(l) {
            continue;
        }
        if s.in_profile(l) || s.enabled.contains(&l.bad_tip()) {
            sys.prepare(l.standard(), s.target(l)?)?;
            let active = sys.read()?;
            if !active.ready(l) || active.target(l)? != s.target(l)? {
                return Err("Замена изменилась во время переключения".into());
            }
            sys.remove_tip(l)?;
            sys.settle();
            s = sys.read()?;
        }
        if s.ready(l)
            && !s.in_profile(l)
            && !s.enabled.contains(&l.bad_tip())
            && let Some(&h) = s.loaded.iter().find(|h| **h as u32 == l.standard())
        {
            sys.prepare(l.standard(), s.target(l)?)?;
            let active = sys.read()?;
            if active.ready(l)
                && active.target(l)? == s.target(l)?
                && active.loaded.contains(&h)
                && !active.in_profile(l)
                && !active.enabled.contains(&l.bad_tip())
            {
                sys.unload(l, h)?;
            }
            sys.settle();
        }
    }
    let mixed = sys.read()?;
    if mixed.removable_mixed() && mixed.ready(English) {
        let target = mixed.target(English)?;
        sys.prepare(MIXED_US, target)?;
        let active = sys.read()?;
        if active.removable_mixed()
            && active.ready(English)
            && active.target(English)? == target
            && let Some(&h) = active.loaded.iter().find(|&&h| h as u32 == MIXED_US)
        {
            sys.unload(English, h)?;
            sys.settle();
        }
    }
    let after = sys.read()?;
    for l in LANGS {
        if before.ready(l) && !after.ready(l) {
            return Err(format!("{} — пропала замена", l.name()).into());
        }
        if before.ready(l) && after.extra(l) {
            return Err(format!(
                "{} — стандартная раскладка осталась {}.",
                l.name(),
                if after.in_profile(l) {
                    "в профиле Windows"
                } else if after.enabled.contains(&l.bad_tip()) {
                    "в текстовых службах Windows"
                } else {
                    "в сеансе Windows"
                }
            )
            .into());
        }
    }
    Ok(after)
}
