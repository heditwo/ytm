use rune::tok::{Theme, type_};
use rune::{El, GrowthSpec, ScrollSpec, col, row, text};

use super::{PAGE_TITLE, artist, collection, downloads, home, search, theme, track};
use crate::app::{Page, State, TrackList};

/// The main area: search results while there is a query, otherwise the current page.
pub(super) fn main(s: &State, t: &Theme) -> El {
    let content = if s.browse.has_query() {
        search::page(s, t)
    } else {
        match &s.nav.page {
            Page::Home => home::home(s, t),
            Page::Recent => {
                let hint = if s.is_ready() { "Nothing played yet" } else { "" };
                track_page(s, t, "Recently played", hint)
            }
            Page::Liked => {
                let hint = match (s.is_ready(), s.account.signed_in) {
                    (false, _) => "",
                    (true, false) => "Sign in to see your liked songs",
                    (true, true) => "No liked songs yet",
                };
                track_page(s, t, "Liked songs", hint)
            }
            Page::Downloads => downloads::downloads(s, t),
            Page::Collection(collection) => collection::collection(s, t, collection),
            Page::Artist(id) => artist::artist_page(s, t, id),
            Page::Album(id) => artist::album_page(s, t, id),
            Page::Explore | Page::Genre { .. } | Page::Library | Page::Settings => col().key("routed-elsewhere"),
        }
    };
    col().key("main").grow(1.0).shrink().h_full().min_h(0.0).child(content)
}

fn track_page(s: &State, t: &Theme, title: &str, hint: &'static str) -> El {
    let list = if s.browse.tracks.is_empty() {
        col().key("empty").grow(1.0).center().child(text(hint).font(type_::BODY).color(t.text_secondary))
    } else {
        track_list(s)
    };
    col()
        .key("track-page")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(
            row()
                .key("page-heading")
                .px(24.0)
                .pt(14.0)
                .pb(8.0)
                .child(text(title).font(PAGE_TITLE).color(t.text).truncate()),
        )
        .child(list)
}

fn track_list(s: &State) -> El {
    let rows = col()
        .key("list")
        .w_full()
        .px(16.0)
        .growth(GrowthSpec::default())
        .virtual_rows(
            s.browse.tracks.len(),
            track::ROW_HEIGHT,
            |s: &State, i| format!("list/{}", s.browse.keys[i]).into(),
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
