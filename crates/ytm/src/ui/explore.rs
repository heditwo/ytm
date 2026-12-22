use std::ops::Range;

use rune::tok::{Theme, type_};
use rune::{Color, El, ScrollSpec, Tx, col, el, row, text};
use ytm_core::{Genre, Shelf, ShelfItem, Track};

use super::{PAGE_TITLE, SHELF_TITLE, card, theme, track};
use crate::app::State;

const SHELF_GAP: f32 = 26.0;
const TRACK_SHELF_LIMIT: usize = 8;
const CHIP_HEIGHT: f32 = 34.0;

#[derive(Clone)]
enum Scope {
    Explore,
    Genre(String),
}

pub(super) fn explore(s: &State, t: &Theme) -> El {
    if s.explore.shelves.is_empty() && s.explore.genres.is_empty() {
        let hint = if s.explore.is_loading() || !s.is_ready() { "Loading Explore…" } else { "Nothing here yet" };
        return main_frame(
            col()
                .key("explore-empty")
                .w_full()
                .grow(1.0)
                .center()
                .child(text(hint).font(type_::BODY).color(t.text_secondary)),
        );
    }
    let mut content = col().key("explore-content").w_full().px(24.0).pt(14.0).pb(32.0).gap(SHELF_GAP);
    content = content.child(text("Explore").key("explore-title").font(PAGE_TITLE).color(t.text));
    if !s.explore.genres.is_empty() {
        content = content.child(genres_section(s, t));
    }
    for index in 0..s.explore.shelves.len() {
        content = content.child(shelf(s, t, &s.explore.shelves, index, Scope::Explore));
    }
    page("explore-page", "explore-scroll", content)
}

pub(super) fn genre(s: &State, t: &Theme, id: &str, fallback_title: &str) -> El {
    let entry = s.explore.genre(id);
    let shelves = entry.map_or(&[][..], |entry| entry.shelves.as_slice());
    let title = entry.map(|entry| entry.title.as_str()).filter(|title| !title.is_empty()).unwrap_or(fallback_title);
    if shelves.is_empty() {
        let hint = if !s.is_ready() || s.explore.genre_is_loading(id) { "Loading…" } else { "Nothing here yet" };
        return main_frame(
            col()
                .key("genre-page")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(text(title).font(PAGE_TITLE).color(t.text).px(24.0).pt(14.0))
                .child(
                    col()
                        .key("genre-empty")
                        .w_full()
                        .grow(1.0)
                        .center()
                        .child(text(hint).font(type_::BODY).color(t.text_secondary)),
                ),
        );
    }
    let scope = Scope::Genre(id.to_owned());
    let mut content = col().key("genre-content").w_full().px(24.0).pt(14.0).pb(32.0).gap(SHELF_GAP);
    content = content.child(text(title).key("genre-title").font(PAGE_TITLE).color(t.text));
    for index in 0..shelves.len() {
        content = content.child(shelf(s, t, shelves, index, scope.clone()));
    }
    page("genre-root", "genre-scroll", content)
}

fn main_frame(content: El) -> El {
    col().key("main").grow(1.0).shrink().h_full().min_h(0.0).child(content)
}

fn page(key: &'static str, scroll_key: &'static str, content: El) -> El {
    main_frame(
        col().key(key).w_full().grow(1.0).min_h(0.0).child(
            col().key(scroll_key).grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(content),
        ),
    )
}

fn genres_section(s: &State, t: &Theme) -> El {
    let mut chips = row().key("genres-row").h_full().items_center().gap(8.0);
    for (index, genre) in s.explore.genres.iter().enumerate() {
        chips = chips.child(genre_chip(t, index, genre));
    }
    col()
        .key("genres-section")
        .w_full()
        .gap(10.0)
        .child(text("Moods & genres").font(SHELF_TITLE).color(t.text).truncate())
        .child(
            row()
                .key("genres-strip")
                .w_full()
                .h(CHIP_HEIGHT)
                .scroll_x()
                .scroll_x_wheel(true)
                .scroll_edge_fade(24.0)
                .child(chips),
        )
}

fn genre_chip(t: &Theme, index: usize, genre: &Genre) -> El {
    let (fill, border) = chip_colors(genre.color, t);
    let id = genre.id.clone();
    let title = genre.name.clone();
    row()
        .key(format!("genre-chip/{index}"))
        .role("button")
        .label(genre.name.as_str())
        .h(CHIP_HEIGHT)
        .px(16.0)
        .items_center()
        .radius(CHIP_HEIGHT / 2.0)
        .fill(fill)
        .border(1.0, border)
        .hover(t.hover)
        .on_press(move |s: &mut State| s.open_genre(&id, &title))
        .child(text(genre.name.as_str()).font(type_::LABEL).color(t.text).truncate())
}

fn chip_colors(color: Option<u32>, t: &Theme) -> (Color, Color) {
    let Some(color) = color else {
        return (t.control_off, t.card_border);
    };
    let channel = |shift: u32| ((color >> shift) & 0xff) as f32 / 255.0;
    let (r, g, b) = (channel(16), channel(8), channel(0));
    let fill = Color { r: r * 0.34, g: g * 0.34, b: b * 0.34, a: 1.0 };
    let border =
        Color { r: (r * 0.34 + 0.18).min(1.0), g: (g * 0.34 + 0.18).min(1.0), b: (b * 0.34 + 0.18).min(1.0), a: 1.0 };
    (fill, border)
}

fn shelf(s: &State, t: &Theme, shelves: &[Shelf], index: usize, scope: Scope) -> El {
    let data = &shelves[index];
    let all_tracks = data.items.iter().all(|item| matches!(item, ShelfItem::Track(_)));
    let body = if all_tracks { track_shelf(s, t, data, index) } else { card_shelf(shelves, index, scope.clone()) };
    let scope_live = scope.clone();
    col()
        .key(format!("shelf/{index}"))
        .w_full()
        .gap(10.0)
        .on_visible(move |s: &mut State, on: bool, tx: &mut Tx| {
            match &scope_live {
                Scope::Explore => s.explore_shelf_visible(index, on),
                Scope::Genre(id) => s.genre_shelf_visible(id, index, on),
            }
            tx.live_only();
        })
        .child(text(data.title.as_str()).font(SHELF_TITLE).color(t.text).truncate())
        .child(body)
}

fn track_shelf(s: &State, t: &Theme, data: &Shelf, index: usize) -> El {
    let tracks: Vec<&Track> = data
        .items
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

fn card_shelf(shelves: &[Shelf], index: usize, scope: Scope) -> El {
    let count = shelves[index].items.len();
    let scope_key = match &scope {
        Scope::Explore => "explore".to_owned(),
        Scope::Genre(id) => format!("genre-{id}"),
    };
    let visible_scope = scope.clone();
    let build_scope = scope.clone();
    let cols = row()
        .key(format!("shelf-cols/{index}"))
        .h_full()
        .gap(card::CARD_GAP)
        .virtual_cols(
            count,
            card::CARD_WIDTH,
            move |_: &State, column| format!("{scope_key}/{index}/{column}").into(),
            move |s: &State, column| {
                let Some(item) = item_at(s, &build_scope, index, column) else { return el() };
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
        .on_visible_rows(move |s: &mut State, columns: Range<usize>| {
            match &visible_scope {
                Scope::Explore => s.explore_cols_visible(index, columns),
                Scope::Genre(id) => s.genre_cols_visible(id, index, columns),
            }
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

fn item_at<'a>(s: &'a State, scope: &Scope, shelf: usize, column: usize) -> Option<&'a ShelfItem> {
    match scope {
        Scope::Explore => s.explore.shelves.get(shelf)?.items.get(column),
        Scope::Genre(id) => s.explore.genre_pages.get(id)?.shelves.get(shelf)?.items.get(column),
    }
}
