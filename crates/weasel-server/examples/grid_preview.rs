// SPDX-License-Identifier: GPL-3.0-only
//! Render actual server responses without activating an input method.
//! cargo run -p weasel-server --example grid_preview -- <sandbox> <output> [pinyin] [dpi]
//! Use a private installation with compiled configs and dictionaries in user/build.
#[path = "../../weasel-ui/examples/support/mod.rs"]
mod support;
use std::path::PathBuf;
use weasel_ipc::*;
use weasel_server::place::Place;
use weasel_ui::offscreen::{Offscreen, View};

fn main() {
    let mut args = std::env::args().skip(1);
    let root = PathBuf::from(args.next().expect("sandbox directory"));
    let out = PathBuf::from(args.next().expect("output directory"));
    let keys = args.next().unwrap_or_else(|| "nihao".into());
    let dpi = args.next().map_or(144, |s| s.parse().expect("DPI"));
    assert!(root.join("user/build/weasel.yaml").is_file());
    let place = Place::sandbox(&root);
    let mut c = Client::with_pipe_name(&place.pipe);
    assert!(c.connect(None), "start WeaselRsServer /sandbox <directory> first");
    let mut style = c.start_session("preview.exe").unwrap().style.unwrap();
    std::fs::create_dir_all(&out).unwrap();
    let mut press = |keycode, mask| c.process_key_event(KeyEvent { keycode, mask }).unwrap();
    let first = keys.chars().map(|ch| press(ch as u32, 0)).last().unwrap();
    let mut send = |code| press(code, GRID_CAPABLE | ROW_PAGING_CAPABLE | ALIGNED_GRID_CAPABLE);
    let along = if style.layout_type == LayoutType::Vertical { 0xff54 } else { 0xff53 };
    let mut off = Offscreen::new();
    let view = View { dpi, ..View::default() };
    for (name, mut r) in [
        ("original", first), ("compact", send(0)), ("expanded", send(0xff56)),
        ("second", send(0xff56)), ("third", send(0xff56)), ("fourth", send(0xff56)),
        ("fifth", send(0xff56)), ("scrolled", send(0xff56)), ("collapsed", send(0xff1b)),
        // Check the two ends of the numbered band (top and bottom for columns).
        ("reopened", send(0xff56)), ("left", send(0xff56)),
        ("middle", (0..5).map(|_| send(along)).last().unwrap()),
        ("right", (0..4).map(|_| send(along)).last().unwrap()),
    ] {
        if let Some(s) = r.style.take() {
            style = s;
        }
        if style.inline_preedit {
            style.client_caps |= INLINE_PREEDIT_CAPABLE;
        }
        let ctx =
            Context { preedit: r.preedit.unwrap_or_default(), aux: r.aux.unwrap_or_default(), cinfo: r.cinfo.unwrap() };
        let picture = off.render(&style, &ctx, &r.status.unwrap(), &view);
        let bytes: Vec<_> = picture
            .pixels
            .iter()
            .flat_map(|p| {
                let a = p >> 24;
                let part = |shift: u32| (((p >> shift & 255) * 255 + a / 2).checked_div(a).unwrap_or(0)).min(255) as u8;
                [part(16), part(8), part(0), a as u8]
            })
            .collect();
        let png = support::png(picture.width, picture.height, &bytes);
        std::fs::write(out.join(format!("{name}.png")), png).unwrap();
        println!(
            "{name}: {:?}, {}x{}, {} candidates, highlighted {}, {:?}",
            style.layout_type,
            picture.width,
            picture.height,
            ctx.cinfo.candies.len(),
            ctx.cinfo.highlighted,
            ctx.cinfo.grid
        );
    }
    c.send(Request::ClearComposition);
    c.end_session();
}
