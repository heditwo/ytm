use rune::tok::{Theme, type_};
use rune::{El, GrowthSpec, ScrollSpec, col, text};

use super::{theme, track};
use crate::app::{State, TrackList};

const WIDTH: f32 = 340.0;

pub(super) fn queue(s: &State, t: &Theme) -> El {
    col()
        .key("queue")
        .w(WIDTH)
        .h_full()
        .min_h(0.0)
        .fill(t.card)
        .radius(12.0)
        .mr(12.0)
        .mb(12.0)
        .child(text("Up next").key("queue-title").font(type_::TITLE).color(t.text).px(16.0).py(12.0))
        .child(tracks(s, t))
}

fn tracks(s: &State, t: &Theme) -> El {
    if s.playback.queue.is_empty() {
        return col()
            .key("queue-empty")
            .grow(1.0)
            .center()
            .child(text("Nothing queued").font(type_::LABEL).color(t.text_secondary));
    }
    let rows = col()
        .key("queue-list")
        .w_full()
        .px(8.0)
        .growth(GrowthSpec::default())
        .virtual_rows(
            s.playback.queue.len(),
            track::ROW_HEIGHT,
            |s: &State, i| format!("queue/{i}/{}", s.playback.queue[i].id).into(),
            |s: &State, i| {
                let playing = s.playback.current == Some(i);
                track::row(s, &theme(), &s.playback.queue[i], playing).on_press(move |s: &mut State| s.play_at(i))
            },
        )
        .on_visible_rows(|s: &mut State, rows| {
            s.rows_visible(TrackList::Queue, rows);
            false
        });
    col().key("queue-scroll").grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows)
}
