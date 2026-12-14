use crate::{
    Result,
    layouts::{Language::*, *},
    monitor::indicator,
};
use std::cell::RefCell;

#[derive(Default)]
struct Fake {
    state: RefCell<Snapshot>,
    busy: bool,
    lose_replacement: bool,
    ignore_remove: bool,
}
impl System for Fake {
    fn read(&self) -> Result<Snapshot> {
        Ok(self.state.borrow().clone())
    }
    fn settle(&self) {}
    fn remove_tip(&self, l: Language) -> Result<()> {
        let mut s = self.state.borrow_mut();
        assert!(s.ready(l));
        if self.ignore_remove {
            return Ok(());
        }
        for (_, tips) in &mut s.saved {
            tips.retain(|v| *v != l.bad_tip());
        }
        s.enabled.retain(|v| *v != l.bad_tip());
        if self.lose_replacement {
            s.enabled.retain(|v| *v != l.good_tip());
        }
        Ok(())
    }
    fn unload(&self, l: Language, h: usize) -> Result<()> {
        let mut s = self.state.borrow_mut();
        assert!(s.ready(l) && !s.in_profile(l));
        assert_eq!(l.standard(), h as u32);
        if self.busy {
            return Err("busy".into());
        }
        s.loaded.retain(|&v| v != h);
        Ok(())
    }
}
fn clean() -> Fake {
    let mut s = Snapshot::default();
    for (l, tag, id) in [(English, "en-US", "00C0"), (Russian, "ru", "00C1")] {
        let h = l.replacement(l.dll(), id).unwrap();
        s.saved.push((tag.into(), vec![l.good_tip()]));
        s.enabled.push(l.good_tip());
        s.loaded.push(h as usize);
        s.replacements[l as usize] = Some(h);
    }
    Fake {
        state: s.into(),
        ..Fake::default()
    }
}
fn dirty() -> Fake {
    let f = clean();
    for l in LANGS {
        let mut s = f.state.borrow_mut();
        s.saved[l as usize].1.push(l.bad_tip());
        s.enabled.push(l.bad_tip());
        s.loaded.push(l.standard() as usize);
    }
    f
}
#[test]
fn both_duplicates() {
    let f = dirty();
    assert_eq!(indicator(&f.state.borrow(), false), 3);
    let s = fix(&f).unwrap();
    assert_eq!(indicator(&s, false), 2);
    assert_eq!(s.loaded.len(), 2);
}
#[test]
fn paused_is_amber() {
    assert_eq!(indicator(&dirty().state.borrow(), true), 4);
}
#[test]
fn missing_dll_is_amber() {
    let f = clean();
    f.state.borrow_mut().replacements[0] = None;
    assert_eq!(indicator(&f.state.borrow(), false), 4);
}
#[test]
fn foreign_layout_survives() {
    let f = dirty();
    f.state.borrow_mut().loaded.push(0x04090419);
    assert!(fix(&f).unwrap().has(0x04090419));
}
#[test]
fn session_only() {
    let f = clean();
    f.state.borrow_mut().loaded.push(0x04190419);
    assert!(!fix(&f).unwrap().extra(Russian));
}
#[test]
fn tsf_only() {
    let f = clean();
    f.state.borrow_mut().enabled.push(English.bad_tip());
    assert!(!fix(&f).unwrap().extra(English));
}
#[test]
fn profile_only() {
    let f = clean();
    f.state.borrow_mut().saved[1].1.push(Russian.bad_tip());
    assert!(!fix(&f).unwrap().extra(Russian));
}
#[test]
fn missing_replacement_skips_one_language() {
    for i in 0..4 {
        let f = dirty();
        {
            let mut s = f.state.borrow_mut();
            match i {
                0 => s.enabled.retain(|v| *v != English.good_tip()),
                1 => s.saved[0].1.retain(|v| *v != English.good_tip()),
                2 => s.loaded.retain(|&v| v != 0xf0c00409),
                _ => s.replacements[0] = None,
            }
        }
        let s = fix(&f).unwrap();
        assert!(s.extra(English));
        assert!(!s.extra(Russian));
    }
}
#[test]
fn reject_different_profile() {
    let f = dirty();
    f.state
        .borrow_mut()
        .saved
        .push(("ru-RU".into(), vec![Russian.bad_tip()]));
    assert!(fix(&f).unwrap().extra(Russian));
}
#[test]
fn retry_after_busy() {
    let mut f = dirty();
    f.busy = true;
    assert!(fix(&f).is_err());
    f.busy = false;
    assert!(!fix(&f).unwrap().needs_fix());
}
#[test]
fn lost_replacement_blocks_unload() {
    let mut f = dirty();
    f.lose_replacement = true;
    assert!(fix(&f).is_err());
    assert!(f.state.borrow().has(English.standard()));
}
#[test]
fn failed_remove_never_green() {
    let mut f = dirty();
    f.ignore_remove = true;
    assert!(fix(&f).is_err());
    assert_eq!(indicator(&f.state.borrow(), false), 3);
}
#[test]
fn strict_registration() {
    assert_eq!(
        English.replacement("IBTL-eng.DLL", "00c0"),
        Some(0xf0c00409)
    );
    assert!(Russian.replacement(English.dll(), "00c1").is_none());
    for id in ["+001", "01000", "1000", "00zz", "000"] {
        assert!(English.replacement(English.dll(), id).is_none());
    }
}
