use crate::Result;
use std::{thread, time::Duration};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Language {
    English,
    Russian,
}
use Language::*;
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
    pub fn in_profile(&self, l: Language) -> bool {
        self.saved
            .iter()
            .any(|(_, tips)| tips.contains(&l.bad_tip()))
    }
    pub fn extra(&self, l: Language) -> bool {
        self.in_profile(l) || self.enabled.contains(&l.bad_tip()) || self.has(l.standard())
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
            sys.remove_tip(l)?;
            sys.settle();
            s = sys.read()?;
        }
        if s.ready(l)
            && !s.in_profile(l)
            && !s.enabled.contains(&l.bad_tip())
            && let Some(&h) = s.loaded.iter().find(|h| **h as u32 == l.standard())
        {
            sys.unload(l, h)?;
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
