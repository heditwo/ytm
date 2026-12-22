//! Views: pure functions from `&State` to Rune elements.

mod artist;
mod browse;
mod card;
mod collection;
mod downloads;
mod explore;
mod header;
mod home;
mod icons;
mod library_page;
mod lyrics;
mod menu;
mod player_bar;
mod queue;
mod right_panel;
mod search;
mod settings_page;
mod sidebar;
mod track;

use rune::tok::{self, Theme};
use rune::{Color, Cx, El, TextStyle, col, row};

use crate::app::{Page, State};

pub(crate) use header::{HEIGHT as TITLEBAR_HEIGHT, SEARCH_KEY};

/// Dark only for now: rows that `virtual_rows` builds lazily have no `Cx` to ask the system.
const DARK: bool = true;
const PAGE_TITLE: TextStyle = TextStyle::new(22.0, 700.0);
const SHELF_TITLE: TextStyle = TextStyle::new(18.0, 650.0);

fn theme() -> Theme {
    tok::theme(DARK)
}

fn accent() -> Color {
    tok::accent(0, DARK)
}

fn danger() -> Color {
    tok::accent(3, DARK)
}

fn main(s: &State, t: &Theme) -> El {
    if !s.browse.has_query() {
        match &s.nav.page {
            Page::Explore => return explore::explore(s, t),
            Page::Genre { id, title } => return explore::genre(s, t, id, title),
            Page::Library => return library_page::library_page(s, t),
            Page::Settings => return settings_page::page(s, t),
            _ => {}
        }
    }
    browse::main(s, t)
}

pub(crate) fn view(s: &State, cx: &mut Cx<State>) -> El {
    let t = theme();
    let focused = cx.window_focused();
    let insets = cx.chrome_insets();
    let titlebar_inset = cx.titlebar_inset();
    cx.caption_color(if focused { t.text } else { t.text_secondary });
    let mut root = col()
        .key("root")
        .w_full()
        .h_full()
        .fill(t.bg)
        .child(header::header(s, &t, insets, titlebar_inset, focused))
        .child(
            row()
                .key("body")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(sidebar::sidebar(s, &t))
                .child(main(s, &t))
                .child(right_panel::right_panel(s, &t)),
        )
        .child(player_bar::player_bar(s, &t))
        .on_window_focus(|s: &mut State, focused, _| {
            if focused {
                s.on_window_focus_gained();
            } else {
                s.on_window_focus_lost();
            }
        });
    if let Some(overlay) = search::suggestions(s, &t) {
        root = root.child(overlay);
    }
    let mut layer = Vec::new();
    menu::overlay(s, &t, &mut layer);
    rune_kit::root(root, layer)
}
