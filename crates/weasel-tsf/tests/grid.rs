// SPDX-License-Identifier: GPL-3.0-only
//! End-to-end test using the real Rust server, a private Rime installation,
//! a hidden TSF document and the actual candidate window's message handler.
//! Set WEASEL_GRID_SANDBOX to a disposable folder with data/ and user/,
//! a supported non-fullscreen layout, expandable candidates, and
//! a pinyin schema with ] bound to Page_Down.
//! WEASEL_GRID_ALIGNED=1 requires three aligned rows or columns.
//! WEASEL_GRID_MIXED=1 requires a switch from vertical text to horizontal.
#![cfg(feature = "ui")]
mod host;
use host::{Host, project, pump};
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use weasel_ipc::{ALIGNED_GRID, Client, LayoutType};
use weasel_tsf::ui::UiEvent;
use windows::Win32::Foundation::WPARAM;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_MOUSEWHEEL};

struct Sandbox {
    process: Child,
    pipe: String,
}
impl Sandbox {
    fn start() -> Self {
        let root = std::path::absolute(std::env::var_os("WEASEL_GRID_SANDBOX").expect("WEASEL_GRID_SANDBOX")).unwrap();
        assert!(root.join("data").is_dir() && root.join("user").is_dir());
        let pipe = format!(r"\\.\pipe\WeaselRsSandbox-{:016x}", weasel_ipc::sandbox_id(&root));
        assert!(!Client::with_pipe_name(&pipe).connect(None), "this sandbox is already in use");
        let exe = project().join("target/release/WeaselRsServer.exe");
        let process = Command::new(exe).arg("/sandbox").arg(root).spawn().expect("build weasel-server --release first");
        let mut server = Self { process, pipe };
        let begin = Instant::now();
        // The pipe can already answer while the private installation is
        // compiling its configs. Wait for a real session before typing.
        loop {
            let mut probe = Client::with_pipe_name(&server.pipe);
            if probe.connect(None) && probe.start_session("grid-ready.exe").is_some() && probe.session() != 0 {
                probe.end_session();
                break;
            }
            assert!(begin.elapsed() < Duration::from_secs(60) && server.process.try_wait().unwrap().is_none());
            std::thread::sleep(Duration::from_millis(50));
        }
        server
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        if let Ok(None) = self.process.try_wait() {
            let mut client = Client::with_pipe_name(&self.pipe);
            if client.connect(None) {
                client.send(weasel_ipc::Request::ShutdownServer);
            }
            let begin = Instant::now();
            while matches!(self.process.try_wait(), Ok(None)) {
                if begin.elapsed() > Duration::from_secs(10) {
                    let _ = self.process.kill();
                    let _ = self.process.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

#[test]
#[ignore = "needs a private installation in WEASEL_GRID_SANDBOX and a release server"]
fn grid_in_a_tsf_document() {
    let server = Sandbox::start();
    let mut h = Host::sandbox(server.pipe.clone());
    let other = h.open_document();
    let grid = || h.window.context.borrow().cinfo.grid.expect("expandable list");
    let highlighted = || h.window.context.borrow().cinfo.highlighted as usize;
    let wheel = |delta: i16| {
        let hwnd = h.window.hwnd.get();
        unsafe { SendMessageW(hwnd, WM_MOUSEWHEEL, Some(WPARAM((delta as u16 as usize) << 16)), None) };
        pump();
    };
    let event = UiEvent::default();
    h.keys("shi");
    let layout = h.window.style.borrow().layout_type;
    assert!(matches!(layout, LayoutType::Vertical | LayoutType::Horizontal | LayoutType::VerticalText));
    let first = h.window.candidates();
    let labels = h.window.context.borrow().cinfo.labels.clone();
    let check_numbers = |start: usize, count: usize| {
        let ctx = h.window.context.borrow();
        let menu = &ctx.cinfo;
        let end = start + count;
        assert!((start..end).contains(&(menu.highlighted as usize)));
        assert!(menu.labels[..start].iter().all(|t| t.is_empty()));
        assert_eq!(menu.labels[start..end], labels[..count]);
        assert!(menu.labels[end..].iter().all(|t| t.is_empty()));
    };
    assert!(!grid().expanded && first.len() == grid().first_row as usize);
    assert!(h.press(VK_NEXT));
    let expanded = h.window.candidates();
    assert!(grid().expanded);
    let expanded_layout = h.window.style.borrow().layout_type;
    let aligned = h.window.style.borrow().client_caps & ALIGNED_GRID != 0;
    eprintln!("Expanded layout: {expanded_layout:?}, aligned: {aligned}");
    if layout != LayoutType::VerticalText || std::env::var("WEASEL_GRID_ALIGNED").as_deref() == Ok("1") {
        assert!(aligned, "the TSF panel did not receive the aligned style");
    }
    if aligned {
        assert_eq!(expanded_layout, layout);
    }
    if std::env::var("WEASEL_GRID_MIXED").as_deref() == Ok("1") {
        assert!(!aligned);
        assert_eq!(layout, LayoutType::VerticalText);
        assert_eq!(expanded_layout, LayoutType::Horizontal);
    }
    assert_eq!(grid().first_row as usize, first.len());
    let cols = grid().columns as usize;
    let tail_rows = if aligned { 2 } else { 4 };
    assert_eq!(cols, if aligned { first.len() } else { first.len().min(6) });
    assert_eq!(expanded.len(), first.len() + tail_rows * cols);
    assert!(expanded.starts_with(&first));
    check_numbers(0, first.len());
    eprintln!("shi ({layout:?}): {} numbered, {} expanded", first.len(), expanded.len());

    // Navigation changes only the numbered row until the bottom of the
    // panel is reached. At that point one row leaves and one enters.
    let token = grid().token;
    for row in 0..tail_rows {
        assert!(h.press(VK_NEXT));
        let start = first.len() + row * cols;
        assert_eq!(highlighted(), start);
        check_numbers(start, cols);
        assert_eq!(grid().token, token);
        assert_eq!(h.window.candidates(), expanded);
    }
    // Reach logical row five. A three-row panel has now scrolled three
    // times, while a five-row panel has scrolled only once.
    let mut seen = expanded.clone();
    let bottom = tail_rows * cols;
    for _ in tail_rows..5 {
        let before = h.window.candidates();
        let old = grid();
        assert!(h.press(VK_NEXT));
        let scrolled = h.window.candidates();
        assert_ne!(grid().token, old.token);
        assert_eq!(grid().first_row as usize, cols);
        assert_eq!(grid().columns as usize, cols);
        assert_eq!(scrolled.len(), bottom + cols);
        assert_eq!(scrolled[..bottom], before[old.first_row as usize..]);
        seen.extend_from_slice(&scrolled[bottom..]);
        assert_eq!(highlighted(), bottom);
        check_numbers(bottom, cols);
    }
    for row in (1usize..5).rev() {
        assert!(h.press(VK_PRIOR));
        assert_eq!(highlighted(), row.saturating_sub(5 - tail_rows) * cols);
        assert_eq!(h.window.candidates()[highlighted()], seen[first.len() + (row - 1) * cols]);
        check_numbers(highlighted(), cols);
    }
    assert!(h.press(VK_PRIOR));
    assert_eq!(h.window.candidates(), expanded);
    check_numbers(0, first.len());
    let (next_group, next_item) = match expanded_layout {
        LayoutType::Vertical => (VK_RIGHT, VK_DOWN),
        LayoutType::VerticalText if !h.window.style.borrow().vertical_text_left_to_right => (VK_DOWN, VK_LEFT),
        _ => (VK_DOWN, VK_RIGHT),
    };
    assert!(h.press(next_group));
    assert_eq!(highlighted(), first.len());
    assert!(h.press(next_item));
    assert_eq!(highlighted(), first.len() + 1);
    check_numbers(first.len(), cols);
    assert!(h.press(VK_ESCAPE));
    assert!(!grid().expanded);
    assert_eq!(h.window.style.borrow().layout_type, layout);
    assert_eq!(h.window.candidates(), first);
    assert!(h.press(VK_ESCAPE));
    h.assert_idle();
    assert_eq!(h.text(), "");

    h.keys("ni");
    let first = h.window.candidates();
    assert!(h.press(VK_OEM_6)); // ]
    assert!(grid().expanded);
    wheel(120);
    assert!(!grid().expanded);
    wheel(-120);
    assert!(grid().expanded);
    h.focus(other);
    assert!(!h.window.shown.get());
    h.focus(0);
    assert!(h.window.shown.get() && !grid().expanded);
    h.window.mouse(UiEvent { next_page: Some(true), ..event });
    let i = first.len() + 1;
    let token = grid().token;
    h.window.mouse(UiEvent { hover: Some(i), ..event });
    assert_eq!(highlighted(), i);
    assert_eq!(grid().token, token);
    check_numbers(first.len(), cols);
    let selected = h.window.candidates()[i].clone();
    h.window.mouse(UiEvent { select: Some(i), ..event });
    assert_eq!(h.text(), selected);
    h.assert_idle();

    h.keys("shi");
    wheel(-120);
    wheel(-120);
    let start = grid().first_row as usize;
    check_numbers(start, cols);
    let numbered = h.window.candidates()[start + 1].clone();
    h.keys("2");
    assert_eq!(h.text(), format!("{selected}{numbered}"));
    h.assert_idle();

    h.keys("ni");
    wheel(-120);
    assert!(grid().expanded);
    // A mouse click is already queued when the next keystroke changes
    // the menu. It must never select the same index from the new list.
    h.window.deliver(UiEvent { select: Some(1), ..event });
    h.keys("h");
    pump();
    assert!(!h.window.context.borrow().cinfo.grid.is_some_and(|g| g.expanded));
    assert!(h.window.shown.get());
    h.press(VK_ESCAPE);
    assert_eq!(h.text(), format!("{selected}{numbered}"));
    h.assert_idle();

    h.keys("shi");
    for _ in 0..6 {
        assert!(h.press(VK_NEXT));
    }
    assert!(h.press(next_item));
    let deep = h.window.candidates()[highlighted()].clone();
    assert_eq!(highlighted(), bottom + 1);
    check_numbers(bottom, cols);
    assert!(h.press(VK_SPACE));
    assert_eq!(h.text(), format!("{selected}{numbered}{deep}"));
    h.assert_idle();
}
