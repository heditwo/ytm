use rune::tok::{Theme, type_};
use rune::{El, ScrollSpec, Tx, col, row, text};
use ytm_core::{ShelfItem, Track};

use super::{SHELF_TITLE, card, theme, track};
use crate::app::State;

const TRACK_SHELF_LIMIT: usize = 8;
const SHELF_GAP: f32 = 28.0;

pub(super) fn home(s: &State, t: &Theme) -> El {
    if s.home.shelves.is_empty() {
        let hint = if s.home.is_loading() || !s.is_ready() { "Loading your home page…" } else { "Nothing here yet" };
        return col()
            .key("home-empty")
            .w_full()
            .grow(1.0)
            .center()
            .child(text(hint).font(type_::BODY).color(t.text_secondary));
    }
    let mut content = col().key("home-content").w_full().px(24.0).pt(14.0).pb(32.0).gap(SHELF_GAP);
    for index in 0..s.home.shelves.len() {
        content = content.child(shelf(s, t, index));
    }
    col()
        .key("home")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(col().key("home-scroll").grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(content))
}

fn shelf(s: &State, t: &Theme, index: usize) -> El {
    let data = &s.home.shelves[index];
    let all_tracks = data.items.iter().all(|item| matches!(item, ShelfItem::Track(_)));
    let body = if all_tracks { track_shelf(s, t, index) } else { card_shelf(s, index) };
    col()
        .key(format!("shelf/{index}"))
        .w_full()
        .gap(10.0)
        .on_visible(move |s: &mut State, on: bool, tx: &mut Tx| {
            s.home_shelf_visible(index, on);
            tx.live_only();
        })
        .child(text(data.title.as_str()).font(SHELF_TITLE).color(t.text).truncate())
        .child(body)
}

fn track_shelf(s: &State, t: &Theme, index: usize) -> El {
    let items = &s.home.shelves[index].items;
    let tracks: Vec<&Track> = items
        .iter()
        .filter_map(|item| match item {
            ShelfItem::Track(track) => Some(track),
            ShelfItem::Collection(_) => None,
        })
        .take(TRACK_SHELF_LIMIT)
        .collect();
    let mut left = col().key("left").grow(1.0).min_w(0.0);
    let mut right = col().key("right").grow(1.0).min_w(0.0);
    for (position, track) in tracks.iter().enumerate() {
        let playing = s.playback.now_playing().is_some_and(|p| p.id == track.id);
        let play = (*track).clone();
        let row_el = track::row(s, t, track, playing)
            .key(format!("shelf-track/{index}/{position}"))
            .on_press(move |s: &mut State| s.play_track(play.clone()));
        if position % 2 == 0 {
            left = left.child(row_el);
        } else {
            right = right.child(row_el);
        }
    }
    row().key(format!("track-shelf/{index}")).w_full().gap(16.0).child(left).child(right)
}

fn card_shelf(s: &State, index: usize) -> El {
    let count = s.home.shelves[index].items.len();
    let cols = row()
        .key(format!("shelf-cols/{index}"))
        .h_full()
        .gap(card::CARD_GAP)
        .virtual_cols(
            count,
            card::CARD_WIDTH,
            move |_: &State, column| format!("home/{index}/{column}").into(),
            move |s: &State, column| {
                let item = &s.home.shelves[index].items[column];
                let el = card::card(s, &theme(), item);
                match item {
                    ShelfItem::Collection(collection) => {
                        let collection = collection.clone();
                        el.on_press(move |s: &mut State| s.open_collection(collection.clone()))
                    }
                    ShelfItem::Track(track) => {
                        let track = track.clone();
                        el.on_press(move |s: &mut State| s.play_track(track.clone()))
                    }
                }
            },
        )
        .on_visible_rows(move |s: &mut State, columns| {
            s.home_cols_visible(index, columns);
            false
        });
    row()
        .key(format!("shelf-strip/{index}"))
        .w_full()
        .h(card::CARD_HEIGHT)
        .scroll_x()
        .scroll_x_wheel(true)
        .scroll_edge_fade(24.0)
        .child(cols)
}
