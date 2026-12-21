use rune::tok::{Theme, type_};
use rune::{Color, El, GrowthSpec, Icon, ScrollSpec, TextStyle, col, icon, row, text};
use ytm_core::{Collection, CollectionKind};

use super::{icons, theme, track};
use crate::app::{State, TrackList};

const COVER_SIZE: f32 = 172.0;
const DISPLAY: TextStyle = TextStyle::new(30.0, 700.0);

pub(super) fn collection(s: &State, t: &Theme, collection: &Collection) -> El {
    let id = collection.id.as_str();
    let list = if s.collections.tracks(id).is_empty() {
        let hint = if s.collections.is_loading(id) { "Loading tracks…" } else { "No tracks in this collection" };
        col()
            .key("collection-empty")
            .w_full()
            .grow(1.0)
            .center()
            .child(text(hint).font(type_::BODY).color(t.text_secondary))
    } else {
        track_list(s, id)
    };
    col().key("collection-page").w_full().grow(1.0).min_h(0.0).child(header(s, t, collection)).child(list)
}

fn header(s: &State, t: &Theme, collection: &Collection) -> El {
    let play_id = collection.id.clone();
    let shuffle_id = collection.id.clone();
    let play = action_button(t, "collection-play", "Play", &icons::PLAY, true)
        .on_press(move |s: &mut State| s.play_collection(&play_id, 0));
    let shuffle = action_button(t, "collection-shuffle", "Shuffle", &icons::SHUFFLE, false)
        .on_press(move |s: &mut State| s.shuffle_collection(&shuffle_id));
    row()
        .key("collection-header")
        .w_full()
        .px(24.0)
        .pt(18.0)
        .pb(16.0)
        .gap(20.0)
        .items_center()
        .child(track::cover_url(s, t, collection.cover.as_deref(), &collection.id, COVER_SIZE))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(8.0)
                .child(text(kind_label(collection.kind)).font(type_::SECTION).color(t.text_secondary))
                .child(text(collection.title.as_str()).font(DISPLAY).color(t.text).wrap())
                .child(text(collection.subtitle.as_str()).font(type_::BODY).color(t.text_secondary).truncate())
                .child(row().key("collection-actions").gap(10.0).pt(4.0).child(play).child(shuffle)),
        )
}

fn action_button(t: &Theme, key: &'static str, label: &'static str, glyph: &'static Icon, primary: bool) -> El {
    let (fill, ink, border) =
        if primary { (t.text, t.bg, t.text) } else { (Color::TRANSPARENT, t.text, t.card_border) };
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(36.0)
        .px(18.0)
        .gap(8.0)
        .items_center()
        .radius(18.0)
        .fill(fill)
        .border(1.0, border)
        .hover(if primary { t.text } else { t.hover })
        .child(icon(glyph, 15.0).color(ink))
        .child(text(label).font(type_::LABEL).color(ink))
}

fn kind_label(kind: CollectionKind) -> &'static str {
    match kind {
        CollectionKind::Playlist => "Playlist",
        CollectionKind::Album => "Album",
        CollectionKind::Mix => "Mix",
        CollectionKind::Artist => "Artist",
    }
}

fn track_list(s: &State, id: &str) -> El {
    let key_id = id.to_owned();
    let build_id = id.to_owned();
    let rows = col()
        .key("collection-list")
        .w_full()
        .px(16.0)
        .growth(GrowthSpec::default())
        .virtual_rows(
            s.collections.tracks(id).len(),
            track::ROW_HEIGHT,
            move |s: &State, i| {
                let key = s.collections.keys(&key_id).get(i).map_or("", String::as_str);
                format!("collection/{key_id}/{key}").into()
            },
            move |s: &State, i| {
                let track = &s.collections.tracks(&build_id)[i];
                let playing = s.playback.now_playing().is_some_and(|p| p.id == track.id);
                let play_id = build_id.clone();
                track::row(s, &theme(), track, playing).on_press(move |s: &mut State| s.play_collection(&play_id, i))
            },
        )
        .on_visible_rows(|s: &mut State, rows| {
            s.rows_visible(TrackList::Collection, rows);
            false
        });
    col().key("collection-scroll").grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows)
}
