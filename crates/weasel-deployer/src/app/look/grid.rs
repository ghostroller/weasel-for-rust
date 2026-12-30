// SPDX-License-Identifier: GPL-3.0-only
//! A first page and the same page just after Page Down, as in weasel-server's Grid.
use super::super::{Shown, shown};
use weasel_ipc::{ALIGNED_GRID, CandidateGrid, LayoutType, UIStyle};

pub(super) const LETTERS: &str = "ni hao";

const WORDS: [&str; 34] = [
    "你好", "拟好", "你号", "泥蒿", "你", "尼", "呢", "拟", "泥", "逆",
    "妮", "腻", "倪", "霓", "溺", "匿", "妳", "昵", "睨", "旎",
    "鲵", "伲", "猊", "铌", "怩", "坭", "蜺", "麑", "腻歪", "昵称",
    "你们", "泥土", "拟定", "逆风",
];

/// Only upright text can switch to the variable-width horizontal panel.
pub(super) fn aligned(layout: LayoutType, expanded_horizontal: bool) -> bool {
    matches!(layout, LayoutType::Vertical | LayoutType::Horizontal)
        || (layout == LayoutType::VerticalText && !expanded_horizontal)
}

pub(crate) fn apply_style(style: &mut UIStyle, expanded_horizontal: bool, expanded: bool) {
    if aligned(style.layout_type, expanded_horizontal) {
        style.client_caps |= ALIGNED_GRID;
    } else if expanded && style.layout_type == LayoutType::VerticalText {
        style.layout_type = LayoutType::Horizontal;
    }
}

pub(super) fn sample(count: usize, aligned: bool, expanded: bool) -> Shown {
    let first = count.clamp(1, 10);
    let (columns, extra_rows) = if aligned { (first, 2) } else { (first.min(6), 4) };
    let visible = if expanded { first + columns * extra_rows } else { first };
    let mut ctx = shown(LETTERS, &WORDS[..visible], false);
    let info = &mut ctx.cinfo;
    info.grid = Some(CandidateGrid { first_row: first as u32, columns: columns as u32, expanded, token: 1 });
    info.current_page = i32::from(expanded);
    info.is_last_page = false;
    // Opening keeps the highlight and the selection keys on the first row or column.
    info.labels[first..].fill(Default::default());
    ctx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_upright_text_can_change_direction_when_opened() {
        use LayoutType::*;
        for (layout, horizontal, open_layout, use_grid) in [
            (Vertical, false, Vertical, true),
            (Vertical, true, Vertical, true),
            (Horizontal, false, Horizontal, true),
            (Horizontal, true, Horizontal, true),
            (VerticalText, false, VerticalText, true),
            (VerticalText, true, Horizontal, false),
        ] {
            for expanded in [false, true] {
                let mut style = UIStyle { layout_type: layout, ..Default::default() };
                apply_style(&mut style, horizontal, expanded);
                assert_eq!(style.layout_type, if expanded { open_layout } else { layout });
                assert_eq!(style.client_caps & ALIGNED_GRID != 0, use_grid);
            }
        }
    }

    #[test]
    fn opening_preserves_the_numbered_row() {
        for (aligned, count, columns, visible) in [(true, 10, 10, 30), (true, 5, 5, 15), (false, 10, 6, 34), (false, 5, 5, 25)] {
            let compact = sample(count, aligned, false).cinfo;
            let open = sample(count, aligned, true).cinfo;
            assert_eq!(compact.candies.len(), count);
            assert_eq!(open.candies.len(), visible);
            assert_eq!(open.candies[..count], compact.candies);
            assert_eq!(open.labels[..count], compact.labels);
            assert!(open.labels[count..].iter().all(|l| l.is_empty()));
            if count == 10 {
                assert_eq!(open.labels[9].str, [b'0' as u16]);
            }
            assert!(!compact.grid.unwrap().expanded);
            assert!(open.grid.unwrap().expanded);
            assert_eq!(open.grid.unwrap().columns, columns);
            assert_eq!((compact.current_page, open.current_page), (0, 1));
        }
    }
}
