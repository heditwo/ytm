use rune::tok::{Theme, type_};
use rune::{Color, El, GrowthSpec, ScrollSpec, col, row, text};

use super::{theme, track};
use crate::app::{LibraryTab, State, TrackList};

/// The main list: search results, or a library tab when the search field is empty.
pub(super) fn browse(s: &State, t: &Theme) -> El {
    let heading = if s.browse.has_query() {
        row()
            .key("list-title")
            .px(16.0)
            .py(8.0)
            .child(text(s.browse.title.as_str()).font(type_::TITLE).color(t.text).truncate())
    } else {
        tabs(s, t)
    };
    col().key("main").grow(1.0).shrink().h_full().min_h(0.0).child(heading).child(tracks(s, t))
}

fn tabs(s: &State, t: &Theme) -> El {
    let tabs = row().key("tabs").px(12.0).py(4.0).gap(4.0).child(tab(s, t, LibraryTab::Recent, "Recently played"));
    if s.account.signed_in { tabs.child(tab(s, t, LibraryTab::Liked, "Liked songs")) } else { tabs }
}

fn tab(s: &State, t: &Theme, library: LibraryTab, label: &'static str) -> El {
    let selected = s.browse.tab == library;
    row()
        .key(label)
        .role("tab")
        .label(label)
        .checked(selected)
        .h(32.0)
        .px(14.0)
        .items_center()
        .radius(16.0)
        .fill(if selected { t.text } else { Color::TRANSPARENT })
        .hover(if selected { t.text } else { t.hover })
        .on_press(move |s: &mut State| s.show_library(library))
        .child(text(label).font(type_::LABEL).color(if selected { t.bg } else { t.text }))
}

fn tracks(s: &State, t: &Theme) -> El {
    if s.browse.tracks.is_empty() {
        let hint = match (s.is_ready(), s.account.signed_in) {
            (false, _) => "",
            (true, true) => "Search for a song to start",
            (true, false) => "Search for a song to start, or sign in to see your liked songs",
        };
        return col().key("empty").grow(1.0).center().child(text(hint).font(type_::BODY).color(t.text_secondary));
    }
    let rows = col()
        .key("list")
        .w_full()
        .px(8.0)
        .growth(GrowthSpec::default())
        .virtual_rows(
            s.browse.tracks.len(),
            track::ROW_HEIGHT,
            |s: &State, i| format!("list/{i}/{}", s.browse.tracks[i].id).into(),
            |s: &State, i| {
                let track = &s.browse.tracks[i];
                let playing = s.playback.now_playing().is_some_and(|p| p.id == track.id);
                track::row(s, &theme(), track, playing).on_press(move |s: &mut State| s.play_from_browse(i))
            },
        )
        .on_visible_rows(|s: &mut State, rows| {
            s.rows_visible(TrackList::Browse, rows);
            false
        });
    col().key("list-scroll").grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows)
}
