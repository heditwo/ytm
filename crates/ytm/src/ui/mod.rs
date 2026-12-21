//! Views: pure functions from `&State` to Rune elements.

mod browse;
mod header;
mod icons;
mod player_bar;
mod queue;
mod track;

use rune::tok::{self, Theme};
use rune::{Color, Cx, El, col, row};

use crate::app::State;

pub(crate) use header::SEARCH_KEY;

/// Dark only for now: rows that `virtual_rows` builds lazily have no `Cx` to ask the system.
const DARK: bool = true;

fn theme() -> Theme {
    tok::theme(DARK)
}

fn accent() -> Color {
    tok::accent(0, DARK)
}

fn danger() -> Color {
    tok::accent(3, DARK)
}

pub(crate) fn view(s: &State, _: &mut Cx<State>) -> El {
    let t = theme();
    col()
        .key("root")
        .w_full()
        .h_full()
        .fill(t.bg)
        .child(header::header(s, &t))
        .child(row().key("body").w_full().grow(1.0).min_h(0.0).child(browse::browse(s, &t)).child(queue::queue(s, &t)))
        .child(player_bar::player_bar(s, &t))
}
