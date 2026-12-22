use rune::tok::{Theme, type_};
use rune::{Color, El, Key, el, icon, row, text, text_input};

use super::{danger, icons};
use crate::app::State;

/// Element key of the search field, for keyboard focus.
pub(crate) const SEARCH_KEY: &str = "search";

pub(super) fn header(s: &State, t: &Theme) -> El {
    row()
        .key("header")
        .w_full()
        .h(56.0)
        .px(16.0)
        .gap(12.0)
        .items_center()
        .child(back_button(s, t))
        .child(search_box(s, t))
        .child(status(s, t))
        .child(el().key("spacer").grow(1.0))
        .child(account_button(s, t))
}

fn back_button(s: &State, t: &Theme) -> El {
    let enabled = s.can_go_back();
    let button = row()
        .key("back")
        .role("button")
        .label("Back")
        .size(32.0, 32.0)
        .center()
        .radius(16.0)
        .fill(t.card)
        .border(1.0, t.card_border)
        .child(icon(&icons::BACK, 18.0).color(if enabled { t.text } else { t.text_secondary }));
    if enabled {
        button.hover(t.hover).on_press(|s: &mut State| {
            s.go_back();
        })
    } else {
        button
    }
}

fn search_box(s: &State, t: &Theme) -> El {
    let field = text_input(&s.browse.query, type_::BODY)
        .key(SEARCH_KEY)
        .label("Search songs")
        .placeholder("Search songs", t.text_secondary)
        .color(t.text)
        .grow(1.0)
        .shrink()
        .on_edit(|s: &mut State| &mut s.browse.query)
        .on_input_key(|s: &mut State, ev: &rune::KeyEvent, _| match ev.key {
            Key::Down if s.search.suggestions_open => s.move_suggestion(1),
            Key::Up if s.search.suggestions_open => s.move_suggestion(-1),
            Key::Enter if s.search.suggestion_index.is_some() => {
                s.accept_suggestion();
                true
            }
            Key::Escape if s.search.suggestions_open => {
                s.close_suggestions();
                true
            }
            _ => false,
        })
        .on_submit(|s: &mut State, _| s.close_suggestions())
        .on_input_change(|s: &mut State, _| s.query_changed());
    let search = row()
        .key("search-box")
        .grow(1.0)
        .max_w(560.0)
        .h(36.0)
        .px(12.0)
        .gap(8.0)
        .items_center()
        .radius(18.0)
        .fill(t.card)
        .border(1.0, t.card_border)
        .child(icon(&icons::SEARCH, 16.0).color(t.text_secondary))
        .child(field);
    if s.browse.has_query() {
        search.child(
            el().key("clear-search")
                .role("button")
                .label("Clear search")
                .size(24.0, 24.0)
                .radius(12.0)
                .center()
                .hover(t.hover)
                .on_press(|s: &mut State| s.clear_search())
                .child(icon(&icons::CLOSE, 14.0).color(t.text_secondary)),
        )
    } else {
        search
    }
}

fn status(s: &State, t: &Theme) -> El {
    let (label, color) = match (&s.error, s.is_ready(), s.browse.searching, s.account.signing_in) {
        (Some(err), ..) => (err.as_str(), danger()),
        (None, false, ..) => ("Starting…", t.text_secondary),
        (None, true, _, true) => {
            ("Sign in in the Google window. It closes when YouTube Music opens.", t.text_secondary)
        }
        (None, true, true, false) => ("Searching…", t.text_secondary),
        (None, true, false, false) => ("", t.text_secondary),
    };
    text(label).key("status").font(type_::LABEL).color(color).shrink().truncate()
}

fn account_button(s: &State, t: &Theme) -> El {
    let (key, label, primary) = match (s.account.signed_in, s.account.signing_in) {
        (true, _) => ("sign-out", "Sign out", false),
        (false, true) => ("signing-in", "Signing in…", false),
        (false, false) => ("sign-in", "Sign in", true),
    };
    let button = row()
        .key(key)
        .role("button")
        .label(label)
        .h(32.0)
        .px(16.0)
        .items_center()
        .radius(16.0)
        .fill(if primary { t.text } else { Color::TRANSPARENT })
        .border(1.0, if primary { Color::TRANSPARENT } else { t.card_border })
        .hover(if primary { t.text } else { t.hover })
        .child(text(label).font(type_::LABEL).color(if primary { t.bg } else { t.text }));
    match (s.is_ready(), s.account.signed_in, s.account.signing_in) {
        (false, ..) | (_, false, true) => button,
        (true, true, _) => button.on_press(|s: &mut State| s.sign_out()),
        (true, false, false) => button.on_press(|s: &mut State| s.sign_in()),
    }
}
