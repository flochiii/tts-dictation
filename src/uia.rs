use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, Once, OnceLock};
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, ITextProvider, IUIAutomation2, IUIAutomationElement, IUIAutomationValuePattern,
    UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_TextPatternId, UIA_ValuePatternId,
};

use crate::logger;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Probe {
    Editable,
    NotEditable,
    Unknown,
}

enum Req {
    Probe { hwnd: isize, tx: Sender<Probe> },
    Value { tx: Sender<Option<String>> },
}

static TX: OnceLock<Mutex<Sender<Req>>> = OnceLock::new();
static INIT: Once = Once::new();

pub fn init() {
    INIT.call_once(|| {
        let (tx, rx) = mpsc::channel();
        let _ = TX.set(Mutex::new(tx));
        thread::spawn(move || worker(rx));
    });
}

fn sender() -> Option<Sender<Req>> {
    TX.get().and_then(|m| m.lock().ok().map(|g| g.clone()))
}

pub fn probe(hwnd: isize) -> Probe {
    init();
    let Some(tx) = sender() else {
        return Probe::Unknown;
    };
    let (rtx, rrx) = mpsc::channel();
    if tx.send(Req::Probe { hwnd, tx: rtx }).is_err() {
        return Probe::Unknown;
    }
    rrx.recv_timeout(Duration::from_millis(450))
        .unwrap_or(Probe::Unknown)
}

pub fn focused_text() -> Option<String> {
    init();
    let tx = sender()?;
    let (rtx, rrx) = mpsc::channel();
    tx.send(Req::Value { tx: rtx }).ok()?;
    rrx.recv_timeout(Duration::from_millis(450)).ok().flatten()
}

fn worker(rx: mpsc::Receiver<Req>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let automation: Option<IUIAutomation2> =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok();
        let automation = match automation {
            Some(a) => {
                let _ = a.SetConnectionTimeout(1200);
                let _ = a.SetTransactionTimeout(1200);
                Some(a)
            }
            None => {
                logger::error("UIAutomation unavailable");
                None
            }
        };
        while let Ok(req) = rx.recv() {
            match req {
                Req::Probe { hwnd, tx } => {
                    let r = match &automation {
                        Some(a) => probe_inner(a, hwnd),
                        None => Probe::Unknown,
                    };
                    let _ = tx.send(r);
                }
                Req::Value { tx } => {
                    let v = automation.as_ref().and_then(|a| value_inner(a));
                    let _ = tx.send(v);
                }
            }
        }
        CoUninitialize();
    }
}

unsafe fn focused_or_hwnd(a: &IUIAutomation2, hwnd: isize) -> Option<IUIAutomationElement> {
    let h = HWND(hwnd as *mut core::ffi::c_void);
    let focused = a.GetFocusedElement().ok();
    if let Some(f) = &focused {
        let pid = f.CurrentProcessId().unwrap_or(0) as u32;
        if pid == crate::util::hwnd_pid(h) {
            return focused;
        }
    }
    a.ElementFromHandle(h).ok().or(focused)
}

unsafe fn probe_inner(a: &IUIAutomation2, hwnd: isize) -> Probe {
    let Some(el) = focused_or_hwnd(a, hwnd) else {
        return Probe::Unknown;
    };
    let enabled = el.CurrentIsEnabled().map(|b| b.as_bool()).unwrap_or(true);
    let password = el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false);
    if password || !enabled {
        return Probe::NotEditable;
    }
    let ct = match el.CurrentControlType() {
        Ok(c) => c,
        Err(_) => return Probe::Unknown,
    };
    if ct == UIA_EditControlTypeId {
        if let Ok(vp) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
            if let Ok(ro) = vp.CurrentIsReadOnly() {
                if ro.as_bool() {
                    return Probe::NotEditable;
                }
            }
        }
        Probe::Editable
    } else if ct == UIA_DocumentControlTypeId {
        Probe::Editable
    } else {
        Probe::NotEditable
    }
}

unsafe fn value_inner(a: &IUIAutomation2) -> Option<String> {
    let el = a.GetFocusedElement().ok()?;
    if el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false) {
        return None;
    }
    if let Ok(vp) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
        if let Ok(v) = vp.CurrentValue() {
            let s = v.to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    if let Ok(tp) = el.GetCurrentPatternAs::<ITextProvider>(UIA_TextPatternId) {
        if let Ok(range) = tp.DocumentRange() {
            if let Ok(t) = range.GetText(4000) {
                return Some(t.to_string());
            }
        }
    }
    None
}
