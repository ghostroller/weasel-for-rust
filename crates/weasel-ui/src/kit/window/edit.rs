// SPDX-FileCopyrightText: 2026 jonathannzhao
// SPDX-License-Identifier: GPL-3.0-only
//! Native editing within the drawn controls. Only the line with focus has a child window.
use super::super::ui::Field;
use super::{Area, Theme};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::{EM_SETMARGINS, EM_SETSEL};
use windows::Win32::UI::Input::Ime::{HIMC, ImmAssociateContext};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

pub(super) fn colors(dc: HDC, theme: Theme) -> LRESULT {
    let back = COLORREF(theme.back.swapped() as u32 & 0xff_ffff);
    unsafe {
        SetTextColor(dc, COLORREF(theme.text.swapped() as u32 & 0xff_ffff));
        SetBkColor(dc, back);
        SetDCBrushColor(dc, back);
        LRESULT(GetStockObject(DC_BRUSH).0 as isize)
    }
}

/// Keep composition keys with the IME. Otherwise navigate the scene and submit just like
/// the drawn controls. Left and right still move the caret.
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, id: usize, _: usize) -> LRESULT {
    unsafe {
        match msg {
            WM_IME_STARTCOMPOSITION | WM_IME_ENDCOMPOSITION | WM_KILLFOCUS => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, (msg == WM_IME_STARTCOMPOSITION) as _);
                if msg == WM_IME_ENDCOMPOSITION && let Ok(parent) = GetParent(hwnd) {
                    // EN_CHANGE may have arrived while the text was still provisional.
                    let _ = PostMessageW(Some(parent), WM_NULL, WPARAM(0), LPARAM(0));
                }
            }
            WM_KEYDOWN if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == 0 => match VIRTUAL_KEY(w.0 as u16) {
                VK_TAB | VK_RETURN | VK_ESCAPE | VK_UP | VK_DOWN => {
                    if let Ok(parent) = GetParent(hwnd) {
                        return SendMessageW(parent, msg, Some(w), Some(l));
                    }
                }
                VK_A if GetKeyState(VK_CONTROL.0 as i32) < 0 => {
                    return SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                }
                _ => {}
            },
            // TranslateMessage also generated a character for these keys.
            WM_CHAR if matches!(w.0, 1 | 9 | 13 | 27) => return LRESULT(0),
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(hwnd, Some(procedure), id);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

pub(super) struct Editor {
    hwnd: HWND,
    font: HFONT,
    // The original association of an ASCII field. The context itself is owned by Windows.
    original: Option<HIMC>,
    id: u64,
    area: Area,
    scale: f32,
    dark: bool,
    // Last value shared with the scene. Moving the mouse must not reset the selection.
    text: String,
}

impl Editor {
    pub fn changed(&mut self) -> Option<String> {
        unsafe {
            if GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) != 0 {
                return None;
            }
            let mut data = vec![0; GetWindowTextLengthW(self.hwnd) as usize + 1];
            let n = GetWindowTextW(self.hwnd, &mut data) as usize;
            let text = String::from_utf16_lossy(&data[..n]);
            if text == self.text {
                return None;
            }
            self.text.clone_from(&text);
            Some(text)
        }
    }

    pub fn sync(current: &mut Option<Self>, parent: HWND, field: Option<&Field>, scale: f32, dark: bool) {
        let Some(field) = field else {
            *current = None;
            return;
        };
        if let Some(e) = current
            && e.original.is_some() == field.ascii
            && (e.id, e.area, e.scale, e.dark) == (field.id, field.area, scale, dark)
        {
            unsafe {
                if e.text != field.text {
                    let _ = SetWindowTextW(e.hwnd, &HSTRING::from(&field.text));
                    e.text.clone_from(&field.text);
                }
                if GetFocus() == parent {
                    let _ = SetFocus(Some(e.hwnd));
                }
            }
            return;
        }
        *current = None;
        let px = |n: f32| (n * scale).round() as i32;
        let Field { id, area: a, text, ascii } = field;
        let h = a.h.min(20.0);
        unsafe {
            let Ok(hwnd) = CreateWindowExW(
                WINDOW_EX_STYLE::default(), w!("EDIT"), &HSTRING::from(text), WS_CHILD | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                px(a.x), px(a.y + (a.h - h) / 2.0), px(a.w), px(h), Some(parent), None, Some(super::module()), None,
            ) else { return };
            // Detach only this EDIT before it receives focus. The shared context stays
            // open for the candidate text field and every other window.
            let original = ascii.then(|| ImmAssociateContext(hwnd, HIMC::default()));
            let font = CreateFontW(
                -px(14.0), 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"),
            );
            let _ = SetWindowSubclass(hwnd, Some(procedure), 1, 0);
            SendMessageW(hwnd, WM_SETFONT, Some(WPARAM(font.0 as usize)), None);
            SendMessageW(hwnd, EM_SETMARGINS, Some(WPARAM((EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize)), None);
            let _ = ShowWindow(hwnd, SW_SHOWNA);
            let _ = SetFocus(Some(hwnd));
            SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            *current = Some(Editor { hwnd, font, original, id: *id, area: *a, scale, dark, text: text.clone() });
        }
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        unsafe {
            if GetFocus() == self.hwnd && let Ok(parent) = GetParent(self.hwnd) {
                let _ = SetFocus(Some(parent));
            }
            if let Some(context) = self.original.filter(|c| !c.is_invalid()) {
                ImmAssociateContext(self.hwnd, context);
            }
            let _ = DestroyWindow(self.hwnd);
            let _ = DeleteObject(self.font.into());
        }
    }
}

#[cfg(test)]
#[test]
fn native_editor_preserves_composition_and_closes_with_the_field() {
    let _only = crate::tests::alone();
    // The parent is never shown. It records the keys offered to the scene.
    unsafe extern "system" fn record(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
        unsafe {
            if msg == WM_KEYDOWN {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, w.0 as _);
            }
            DefSubclassProc(hwnd, msg, w, l)
        }
    }
    unsafe {
        let window = CreateWindowExW(
            WINDOW_EX_STYLE::default(), w!("STATIC"), None, WS_POPUP | WS_CLIPCHILDREN,
            0, 0, 200, 100, None, None, None, None,
        ).unwrap();
        assert!(SetWindowSubclass(window, Some(record), 1, 0).as_bool());
        let mut field = Field { id: 1, area: Area::new(10.0, 0.0, 100.0, 40.0), text: "旧词".into(), ascii: false };
        let mut edit = None;
        Editor::sync(&mut edit, window, Some(&field), 1.5, true);
        let e = edit.as_mut().unwrap();
        let child = e.hwnd;
        let enter = || SendMessageW(child, WM_KEYDOWN, Some(WPARAM(VK_RETURN.0 as usize)), None);
        SendMessageW(e.hwnd, WM_IME_STARTCOMPOSITION, None, None);
        SetWindowTextW(e.hwnd, w!("看看")).unwrap();
        enter();
        assert_eq!(GetWindowLongPtrW(window, GWLP_USERDATA), 0);
        assert_eq!(e.changed(), None);
        SendMessageW(e.hwnd, WM_IME_ENDCOMPOSITION, None, None);
        assert_eq!(e.changed().as_deref(), Some("看看"));
        enter();
        assert_eq!(GetWindowLongPtrW(window, GWLP_USERDATA) as u16, VK_RETURN.0);
        field.text = "KK".into();
        Editor::sync(&mut edit, window, Some(&field), 1.5, true);
        let e = edit.as_mut().unwrap();
        assert_eq!(e.changed(), None);
        Editor::sync(&mut edit, window, None, 1.5, true);
        assert!(!IsWindow(Some(child)).as_bool());
        DestroyWindow(window).unwrap();
    }
}

#[cfg(test)]
#[test]
fn ascii_editor_detaches_only_its_own_ime_context() {
    use windows::Win32::UI::Input::Ime::{ImmGetContext, ImmReleaseContext};
    let _only = crate::tests::alone();
    let context = |window| unsafe {
        let c = ImmGetContext(window);
        if !c.is_invalid() {
            let _ = ImmReleaseContext(window, c);
        }
        c
    };
    unsafe {
        let parent = CreateWindowExW(
            WINDOW_EX_STYLE::default(), w!("STATIC"), None, WS_POPUP | WS_CLIPCHILDREN,
            0, 0, 200, 100, None, None, None, None,
        ).unwrap();
        let mut edit = None;
        let mut field = Field { id: 1, area: Area::new(10.0, 0.0, 100.0, 40.0), text: String::new(), ascii: false };
        Editor::sync(&mut edit, parent, Some(&field), 1.0, false);
        let ordinary = context(edit.as_ref().unwrap().hwnd);
        let before = context(parent);
        field.ascii = true;
        Editor::sync(&mut edit, parent, Some(&field), 1.0, false);
        let e = edit.as_mut().unwrap();
        assert!(context(e.hwnd).is_invalid());
        assert_eq!(context(parent), before);
        for _ in 0..2 {
            SendMessageW(e.hwnd, WM_CHAR, Some(WPARAM(b'k' as usize)), None);
        }
        assert_eq!(e.changed().as_deref(), Some("kk"));
        field.ascii = false;
        Editor::sync(&mut edit, parent, Some(&field), 1.0, false);
        // Some desktops have no IME installed at all.
        assert_eq!(context(edit.as_ref().unwrap().hwnd).is_invalid(), ordinary.is_invalid());
        assert_eq!(context(parent), before);
        drop(edit);
        DestroyWindow(parent).unwrap();
    }
}
