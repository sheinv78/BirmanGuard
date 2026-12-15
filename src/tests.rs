use crate::{
    Result,
    layouts::{Language::*, *},
    monitor::indicator,
    setup,
};
use std::cell::RefCell;

#[derive(Default)]
struct Fake {
    state: RefCell<Snapshot>,
    busy: bool,
    refuse: bool,
    switches: RefCell<Vec<(u32, usize)>>,
    lose_replacement: bool,
    ignore_remove: bool,
}
impl System for Fake {
    fn read(&self) -> Result<Snapshot> {
        Ok(self.state.borrow().clone())
    }
    fn settle(&self) {}
    fn prepare(&self, bad: u32, target: usize) -> Result<()> {
        self.switches.borrow_mut().push((bad, target));
        if self.refuse {
            return Err("rejected".into());
        }
        Ok(())
    }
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
        assert!(l.standard() == h as u32 || (l == English && h as u32 == MIXED_US && s.mixed_us));
        if self.busy {
            return Err("busy".into());
        }
        s.loaded.retain(|&v| v != h);
        Ok(())
    }
}
#[test]
fn switch_refusal_defers_removal() {
    let mut f = dirty();
    f.refuse = true;
    assert!(fix(&f).is_err());
    assert!(f.state.borrow().in_profile(English));
    assert!(f.state.borrow().has(English.standard()));
    assert_eq!(f.switches.borrow()[0], (0x04090409, 0xf0c00409));
}
#[test]
fn session_switch_before_unload() {
    let f = clean();
    f.state.borrow_mut().loaded.push(0x04190419);
    fix(&f).unwrap();
    assert_eq!(&*f.switches.borrow(), &[(0x04190419, 0xf0c10419)]);
}
#[test]
fn mixed_us_switches_to_english_before_removal() {
    let f = clean();
    f.state.borrow_mut().loaded.push(MIXED_US as usize);
    f.state.borrow_mut().mixed_us = true;
    assert_eq!(indicator(&f.state.borrow(), false), 3);
    let after = fix(&f).unwrap();
    assert!(after.only_birman());
    assert_eq!(&*f.switches.borrow(), &[(MIXED_US, 0xf0c00409)]);
}
#[test]
fn unknown_third_never_shows_green() {
    let f = clean();
    f.state.borrow_mut().loaded.push(0x04090419);
    assert_eq!(indicator(&f.state.borrow(), false), 4);
    assert!(fix(&f).unwrap().has(MIXED_US));
}
#[test]
fn preserve_explicit_mixed_profile() {
    let f = clean();
    {
        let mut s = f.state.borrow_mut();
        s.loaded.push(MIXED_US as usize);
        s.mixed_us = true;
        s.saved[1].1.push(MIXED_TIP.into());
    }
    assert!(fix(&f).unwrap().has(MIXED_US));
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
#[test]
fn setup_requires_both_replacements_but_accepts_duplicates() {
    assert!(setup::ready(&clean().state.borrow()));
    assert!(setup::ready(&dirty().state.borrow()));
    for language in LANGS {
        let mut state = clean().state.into_inner();
        state.replacements[language as usize] = None;
        assert!(!setup::ready(&state));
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

#[test]
fn worker_handles_burst_pause_during_warning_resume_and_stop() {
    use crate::monitor::{Command, REPORT, Update, run_with};
    use std::{sync::mpsc, time::Duration};
    let (tx, rx) = mpsc::channel();
    let (updates, reports) = mpsc::channel();
    let (completed, completions) = mpsc::channel();
    let (opened, checks) = mpsc::channel();
    let (states, next) = mpsc::channel();
    let log = std::env::temp_dir().join(format!("birman-test-{}.log", std::process::id()));
    let path = log.clone();
    let worker = std::thread::spawn(move || {
        run_with(
            rx,
            &path,
            |update| match update {
                Update::Report => updates
                    .send(REPORT.lock().unwrap().as_ref().unwrap().color)
                    .is_ok(),
                Update::Checked(id, success) => completed.send((id, success)).is_ok(),
            },
            || {
                opened.send(()).unwrap();
                Ok(next.recv_timeout(Duration::from_secs(3)).unwrap())
            },
            || Ok(clean().read()?.loaded),
        )
    });
    let expect = |color| {
        checks.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(reports.recv_timeout(Duration::from_secs(3)).unwrap(), color);
    };
    states.send(clean()).unwrap();
    expect(2);
    states.send(dirty()).unwrap();
    for _ in 0..20 {
        tx.send(Command::Changed).unwrap();
    }
    expect(3);
    tx.send(Command::Check(1)).unwrap();
    tx.send(Command::Changed).unwrap();
    tx.send(Command::Pause(true)).unwrap();
    assert_eq!(reports.recv_timeout(Duration::from_secs(2)).unwrap(), 4);
    assert_eq!(
        completions.recv_timeout(Duration::from_secs(2)).unwrap(),
        (1, true)
    );
    states.send(dirty()).unwrap();
    tx.send(Command::Pause(false)).unwrap();
    expect(3);
    assert_eq!(reports.recv_timeout(Duration::from_secs(3)).unwrap(), 2);
    // The correction's own signals cause one verification, no further UI work.
    states.send(clean()).unwrap();
    for _ in 0..5 {
        tx.send(Command::Changed).unwrap();
    }
    checks.recv_timeout(Duration::from_secs(3)).unwrap();
    states.send(clean()).unwrap();
    tx.send(Command::Check(2)).unwrap();
    checks.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(
        completions.recv_timeout(Duration::from_secs(2)).unwrap(),
        (2, true)
    );
    assert!(completions.try_recv().is_err());
    tx.send(Command::Stop).unwrap();
    worker.join().unwrap();
    assert!(reports.try_recv().is_err());
    assert!(checks.try_recv().is_err());
    let events = std::fs::read_to_string(&log).unwrap();
    std::fs::remove_file(log).unwrap();
    assert_eq!(events.matches("До исправления").count(), 1);
    assert_eq!(events.matches("После исправления").count(), 1);
}
