use rune::tok::{Theme, type_};
use rune::{Align, El, TextStyle, col, row, text};
use ytm_core::{ArtistSummary, Collection, ShelfItem, Track, format_subscribers};

use super::track;
use crate::app::State;

pub(super) const CARD_WIDTH: f32 = 176.0;
pub(super) const CARD_HEIGHT: f32 = 220.0;
pub(super) const CARD_GAP: f32 = 16.0;
const CARD_COVER: f32 = 160.0;
const CARD_TITLE: TextStyle = TextStyle::new(13.5, 550.0);

pub(super) fn card(s: &State, t: &Theme, item: &ShelfItem) -> El {
    match item {
        ShelfItem::Collection(collection) => collection_card(s, t, collection),
        ShelfItem::Track(track) => track_card(s, t, track),
    }
}

pub(super) fn collection_card(s: &State, t: &Theme, collection: &Collection) -> El {
    card_shell(
        s,
        t,
        collection.cover.as_deref(),
        &collection.id,
        collection.title.as_str(),
        &collection.subtitle,
        text(collection.subtitle.as_str()).font(type_::LABEL).color(t.text_secondary).truncate(),
    )
}

pub(super) fn track_card(s: &State, t: &Theme, track: &Track) -> El {
    card_shell(
        s,
        t,
        track.cover.as_deref(),
        &track.id,
        track.title.as_str(),
        track.artists.as_str(),
        track::credits(t, track, false),
    )
}

fn card_shell(
    s: &State,
    t: &Theme,
    cover: Option<&str>,
    seed: &str,
    title: &str,
    subtitle_text: &str,
    subtitle: El,
) -> El {
    col()
        .w(CARD_WIDTH)
        .h(CARD_HEIGHT)
        .px(8.0)
        .py(8.0)
        .gap(8.0)
        .radius(10.0)
        .hover(t.hover)
        .role("button")
        .label(format!("{title} by {subtitle_text}"))
        .child(track::cover_url(s, t, cover, seed, CARD_COVER))
        .child(col().w_full().gap(2.0).child(text(title).font(CARD_TITLE).color(t.text).truncate()).child(subtitle))
}

pub(super) fn artist_card(s: &State, t: &Theme, artist: &ArtistSummary) -> El {
    let subtitle = artist.subscribers.map(format_subscribers).unwrap_or_else(|| "Artist".to_owned());
    let avatar = track::cover_url(s, t, artist.cover.as_deref(), &artist.id, CARD_COVER)
        .radius(CARD_COVER / 2.0)
        .clip_rounded(CARD_COVER / 2.0);
    col()
        .w(CARD_WIDTH)
        .h(CARD_HEIGHT)
        .px(8.0)
        .py(8.0)
        .gap(8.0)
        .radius(10.0)
        .hover(t.hover)
        .role("button")
        .label(format!("{} artist", artist.name))
        .child(row().w_full().center().child(avatar))
        .child(
            col()
                .w_full()
                .items_center()
                .gap(2.0)
                .child(text(artist.name.as_str()).font(CARD_TITLE).color(t.text).align(Align::Center).truncate())
                .child(text(subtitle).font(type_::LABEL).color(t.text_secondary).align(Align::Center).truncate()),
        )
}

/// A horizontally scrolling row of cards. `build` gets the item index in the current state.
pub(super) fn strip(key: String, count: usize, build: impl Fn(&State, usize) -> El + 'static) -> El {
    let key_closure = key.clone();
    let cols = row().key(format!("{key}-cols")).h_full().gap(CARD_GAP).virtual_cols(
        count,
        CARD_WIDTH,
        move |_: &State, column| format!("{key_closure}/{column}").into(),
        move |s: &State, column| build(s, column),
    );
    row().key(key).w_full().h(CARD_HEIGHT).scroll_x().scroll_x_wheel(true).scroll_edge_fade(24.0).child(cols)
}
