use std::time::Duration;

use rune::tok::{Theme, type_};
use rune::{El, SurfaceFit, col, el, text};
use ytm_core::{Track, format_duration};

use super::accent;
use crate::app::{HOVER_DELAY, State};

pub(super) const ROW_HEIGHT: f32 = 56.0;
const ROW_COVER: f32 = 40.0;

/// A track in a list: cover, title, artists and duration.
pub(super) fn row(s: &State, t: &Theme, track: &Track, playing: bool) -> El {
    let title_color = if playing { accent() } else { t.text };
    let id = track.id.clone();
    rune::row()
        .role("button")
        .label(format!("{} by {}", track.title, track.artists))
        .w_full()
        .h(ROW_HEIGHT)
        .px(8.0)
        .gap(12.0)
        .items_center()
        .radius(8.0)
        .hover(t.hover)
        .hover_delays(HOVER_DELAY, Duration::ZERO)
        .on_hover_change(move |s: &mut State, inside, tx| {
            if inside {
                s.hovered(&id);
            }
            tx.live_only();
        })
        .child(cover(s, t, Some(track), ROW_COVER))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .gap(2.0)
                .child(text(track.title.as_str()).font(type_::BODY).color(title_color).truncate())
                .child(text(track.artists.as_str()).font(type_::LABEL).color(t.text_secondary).truncate()),
        )
        .child(text(track.duration.map(format_duration).unwrap_or_default()).font(type_::LABEL).color(t.text_secondary))
}

/// Album art, or a placeholder square until it loads.
pub(super) fn cover(s: &State, t: &Theme, track: Option<&Track>, size: f32) -> El {
    let square = el().size(size, size).radius(size / 10.0).fill(t.control_off);
    match s.artwork.get(track.and_then(|t| t.cover.as_deref())) {
        Some(image) => square.pixels_fit(image.pixels(), SurfaceFit::Fill),
        None => square,
    }
}
