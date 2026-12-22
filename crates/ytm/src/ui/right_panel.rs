use rune::tok::{Theme, type_};
use rune::{Color, El, col, row, text};

use super::{lyrics, queue};
use crate::app::{RightTab, State};

const WIDTH: f32 = 352.0;
const TAB_HEIGHT: f32 = 26.0;

pub(super) fn right_panel(s: &State, t: &Theme) -> El {
    let body = match s.lyrics.tab {
        RightTab::UpNext => queue::queue(s, t),
        RightTab::Lyrics => lyrics::lyrics_panel(s, t),
    };
    col()
        .key("right-panel")
        .w(WIDTH)
        .h_full()
        .min_h(0.0)
        .child(col().key("right-body").w_full().grow(1.0).min_h(0.0).child(body))
        .child(tabs(s, t))
}

fn tabs(s: &State, t: &Theme) -> El {
    row()
        .key("right-tabs")
        .pin(Some(10.0), Some(8.0), None, None)
        .h(36.0)
        .px(4.0)
        .items_center()
        .gap(2.0)
        .radius(10.0)
        .fill(t.card)
        .child(tab(s, t, RightTab::UpNext, "right-tab-queue", "Up next"))
        .child(tab(s, t, RightTab::Lyrics, "right-tab-lyrics", "Lyrics"))
}

fn tab(s: &State, t: &Theme, tab: RightTab, key: &'static str, label: &'static str) -> El {
    let active = s.lyrics.tab == tab;
    let ink = if active { t.text } else { t.text_secondary };
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(TAB_HEIGHT)
        .px(12.0)
        .items_center()
        .radius(7.0)
        .fill(if active { t.control_off } else { Color::TRANSPARENT })
        .hover(t.hover)
        .on_press(move |s: &mut State| s.select_right_tab(tab))
        .child(text(label).font(type_::LABEL).color(ink))
}
