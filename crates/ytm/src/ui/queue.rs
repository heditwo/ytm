use std::borrow::Cow;

use rune::tok::{Theme, type_};
use rune::{El, ScrollSpec, Tx, col, row, text};
use rune_kit::{SortableItem, SortableList, SortableMove};

use super::{menu, theme, track};
use crate::app::{State, TrackList, TrackOrigin, queue_row_id};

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
        .child(header(s, t))
        .child(tracks(s, t))
}

fn header(s: &State, t: &Theme) -> El {
    let mut head = row()
        .key("queue-header")
        .w_full()
        .h(48.0)
        .px(16.0)
        .items_center()
        .gap(8.0)
        .child(text("Up next").key("queue-title").font(type_::TITLE).color(t.text).grow(1.0).truncate());
    if !s.playback.queue.is_empty() {
        head = head.child(
            row()
                .key("queue-clear")
                .role("button")
                .label("Clear queue")
                .h(28.0)
                .px(10.0)
                .items_center()
                .gap(6.0)
                .radius(14.0)
                .hover(t.hover)
                .on_press(|s: &mut State| s.clear_queue())
                .child(text("Clear").font(type_::LABEL).color(t.text_secondary)),
        );
    }
    head
}

fn tracks(s: &State, t: &Theme) -> El {
    if s.playback.queue.is_empty() {
        return col()
            .key("queue-empty")
            .grow(1.0)
            .center()
            .child(text("Nothing queued").font(type_::LABEL).color(t.text_secondary));
    }
    let list = SortableList::new("queue-list")
        .label("Up next")
        .gap(2.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .virtual_rows(
            s.playback.queue.len(),
            track::ROW_HEIGHT,
            |s: &State, i| Cow::Owned(queue_row_id(&s.playback.queue, i)),
            |s: &State, i| {
                let track = &s.playback.queue[i];
                let playing = s.playback.current == Some(i);
                let row = track::row_with_origin(s, &theme(), track, playing, TrackOrigin::Queue { index: i })
                    .on_press(move |s: &mut State| s.play_at(i));
                SortableItem::new(
                    queue_row_id(&s.playback.queue, i),
                    format!("{} by {}", track.title, track.artists),
                    row,
                )
            },
        )
        .state(&s.queue_ui.sortable, |s: &mut State| &mut s.queue_ui.sortable)
        .on_move_tx(|s: &mut State, mv: SortableMove, tx: &mut Tx| {
            s.move_queue_item(mv.from_index, mv.to_index);
            tx.instant();
        })
        .on_visible_rows(|s: &mut State, rows| {
            s.rows_visible(TrackList::Queue, rows);
            false
        })
        .build(&menu::kit(t));
    col().key("queue-scroll").w_full().grow(1.0).min_h(0.0).px(8.0).child(list)
}
