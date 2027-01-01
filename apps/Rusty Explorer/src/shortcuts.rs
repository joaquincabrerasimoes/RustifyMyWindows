//! Win shortcuts owned by the shell. The hook only maps keys; work runs on the taskbar thread.
use crate::sys::*;
use crate::taskbar::{self, Cmd};
use std::cell::RefCell;

thread_local! {
    static MINIMIZED: RefCell<Vec<(HWND, bool)>> = const { RefCell::new(Vec::new()) };
    static OTHERS: RefCell<Vec<(HWND, bool)>> = const { RefCell::new(Vec::new()) };
}

const PEEK_PROP: &[u16] = &[66, 83, 95, 80, 101, 101, 107, 0]; // BS_Peek
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn RemovePropW(h: HWND, name: *const u16) -> HANDLE;
}

unsafe extern "system" fn restore_peek_window(h: HWND, _: LPARAM) -> BOOL {
    if GetPropW(h, PEEK_PROP.as_ptr()) != 0 {
        SetLayeredWindowAttributes(h, 0, 255, 2);
        // (changing the style waits for its program: one that hangs keeps the mark, for the next time)
        if IsHungAppWindow(h) != 0 {
            return 1;
        }
        SetWindowLongPtrW(h, GWL_EXSTYLE, GetWindowLongPtrW(h, GWL_EXSTYLE) & !(WS_EX_LAYERED as isize));
        RemovePropW(h, PEEK_PROP.as_ptr());
    }
    1
}

pub fn recover_peek() {
    unsafe { EnumWindows(restore_peek_window, 0) };
}

unsafe extern "system" fn fade_peek_window(h: HWND, _: LPARAM) -> BOOL {
    let _ = std::panic::catch_unwind(|| {
        if taskbar::is_task_window(h)
            && IsIconic(h) == 0
            && IsHungAppWindow(h) == 0
            && GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_LAYERED == 0
            && GetPropW(h, PEEK_PROP.as_ptr()) == 0
        {
            if SetPropW(h, PEEK_PROP.as_ptr(), 1) != 0 {
                let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
                SetWindowLongPtrW(h, GWL_EXSTYLE, ex | WS_EX_LAYERED as isize);
                if SetLayeredWindowAttributes(h, 0, 48, 2) == 0 {
                    restore_peek_window(h, 0);
                }
            }
        }
    });
    1
}

fn peek(start: bool) {
    unsafe { EnumWindows(if start { fade_peek_window } else { restore_peek_window }, 0) };
    if start {
        // the hook doesn't hear that the key was let go while a program of an administrator is in front
        std::thread::spawn(|| {
            let held = |k: i32| unsafe { GetAsyncKeyState(k) } < 0;
            while held(0xBC) && (held(VK_LWIN as i32) || held(VK_RWIN as i32)) {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            taskbar::post_cmd(Cmd::PeekEnd);
        });
    }
}

/// The command of a key pressed with Win (and not with Ctrl or Alt).
pub fn find(vk: u32, shift: bool) -> Option<Cmd> {
    match (vk, shift) {
        (v, _) if v == b'P' as u32 => Some(Cmd::Project),
        (v, _) if v == b'K' as u32 => Some(Cmd::Cast),
        (v, _) if v == b'U' as u32 => Some(Cmd::Accessibility),
        (v, _) if v == b'B' as u32 => Some(Cmd::FocusTray),
        (v, _) if v == b'T' as u32 => Some(Cmd::FocusTasks),
        (v, true) if v == b'M' as u32 => Some(Cmd::UndoMinimize),
        (v, false) if v == VK_HOME => Some(Cmd::MinimizeOthers),
        (v, true) if v == VK_LEFT => Some(Cmd::MoveLeft),
        (v, true) if v == VK_RIGHT => Some(Cmd::MoveRight),
        (v, true) if v == VK_UP => Some(Cmd::Tall),
        (v, true) if v == VK_DOWN => Some(Cmd::TallDown),
        (0x13, _) => Some(Cmd::About),
        _ => None,
    }
}

fn minimize_except(keep: HWND, others: bool) {
    let mut windows = Vec::new();
    let mut h = unsafe { GetTopWindow(0) };
    while h != 0 {
        if h != keep && taskbar::is_task_window(h) && unsafe { IsIconic(h) } == 0 {
            windows.push((h, unsafe { IsZoomed(h) } != 0));
        }
        h = unsafe { GetWindow(h, GW_HWNDNEXT) };
    }
    for &(h, _) in &windows {
        unsafe { ShowWindowAsync(h, SW_MINIMIZE) };
    }
    if others {
        OTHERS.with(|s| *s.borrow_mut() = windows);
    } else {
        MINIMIZED.with(|s| {
            let mut v = s.borrow_mut();
            v.retain(|e| unsafe { IsIconic(e.0) } != 0);
            for e in windows {
                if !v.iter().any(|x| x.0 == e.0) {
                    v.push(e);
                }
            }
        });
    }
}

pub fn minimize_all() {
    minimize_except(0, false);
}

fn restore(others: bool) {
    let list = if others {
        OTHERS.with(|s| std::mem::take(&mut *s.borrow_mut()))
    } else {
        MINIMIZED.with(|s| std::mem::take(&mut *s.borrow_mut()))
    };
    for &(h, maxed) in list.iter().rev() {
        if unsafe { IsWindow(h) != 0 && IsIconic(h) != 0 } {
            unsafe { ShowWindowAsync(h, if maxed { SW_MAXIMIZE } else { SW_SHOWNOACTIVATE }) };
        }
    }
}

/// `fg` was in front when the key was pressed. False: the command isn't one of this module.
pub fn run(c: usize, fg: HWND, _mon: HMONITOR) -> bool {
    if (Cmd::NumberNew as usize..Cmd::NumberNew as usize + 9).contains(&c) {
        taskbar::number_shortcut(c - Cmd::NumberNew as usize, 0);
        return true;
    }
    if (Cmd::NumberMenu as usize..Cmd::NumberMenu as usize + 9).contains(&c) {
        taskbar::number_shortcut(c - Cmd::NumberMenu as usize, 1);
        return true;
    }
    if (Cmd::NumberLast as usize..Cmd::NumberLast as usize + 9).contains(&c) {
        taskbar::number_shortcut(c - Cmd::NumberLast as usize, 2);
        return true;
    }
    match c {
        x if x == Cmd::Project as usize => crate::quick::project_key(taskbar::end_anchor()),
        x if x == Cmd::Cast as usize => taskbar::launch("ms-settings-connectabledevices:devicediscovery"),
        x if x == Cmd::Accessibility as usize => {
            let _ = crate::cpanel::open_uri("ms-settings:easeofaccess");
        }
        x if x == Cmd::About as usize => {
            let _ = crate::cpanel::open_uri("ms-settings:about");
        }
        x if x == Cmd::Peek as usize => peek(true),
        x if x == Cmd::PeekEnd as usize => peek(false),
        x if x == Cmd::FocusTray as usize => taskbar::focus_shortcut(true, fg),
        x if x == Cmd::FocusTasks as usize => taskbar::focus_shortcut(false, fg),
        x if x == Cmd::MinimizeOthers as usize => {
            if OTHERS.with(|s| !s.borrow().is_empty()) {
                restore(true);
            } else {
                minimize_except(fg, true);
            }
        }
        x if x == Cmd::UndoMinimize as usize => restore(false),
        x if x == Cmd::MoveLeft as usize => crate::snap::move_monitor(fg, true),
        x if x == Cmd::MoveRight as usize => crate::snap::move_monitor(fg, false),
        x if x == Cmd::Tall as usize => crate::snap::tall(fg, true),
        x if x == Cmd::TallDown as usize => crate::snap::tall(fg, false),
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_shortcuts_without_window_calls() {
        assert_eq!(find(b'P' as u32, false), Some(Cmd::Project));
        assert_eq!(find(b'M' as u32, true), Some(Cmd::UndoMinimize));
        assert_eq!(find(VK_LEFT, true), Some(Cmd::MoveLeft));
        assert_eq!(find(VK_UP, false), None);
    }
}
