use rune::tok::{Theme, type_};
use rune::{El, TextStyle, col, text};
use ytm_core::{Collection, ShelfItem, Track};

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
    card_shell(s, t, collection.cover.as_deref(), &collection.id, &collection.title, &collection.subtitle)
}

fn track_card(s: &State, t: &Theme, track: &Track) -> El {
    card_shell(s, t, track.cover.as_deref(), &track.id, &track.title, &track.artists)
}

fn card_shell(s: &State, t: &Theme, cover: Option<&str>, seed: &str, title: &str, subtitle: &str) -> El {
    col()
        .w(CARD_WIDTH)
        .h(CARD_HEIGHT)
        .px(8.0)
        .py(8.0)
        .gap(8.0)
        .radius(10.0)
        .hover(t.hover)
        .role("button")
        .label(format!("{title} by {subtitle}"))
        .child(track::cover_url(s, t, cover, seed, CARD_COVER))
        .child(
            col()
                .w_full()
                .gap(2.0)
                .child(text(title).font(CARD_TITLE).color(t.text).truncate())
                .child(text(subtitle).font(type_::LABEL).color(t.text_secondary).truncate()),
        )
}
