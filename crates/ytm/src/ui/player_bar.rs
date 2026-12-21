use rune::tok::{Theme, type_};
use rune::{Align, Color, El, Icon, col, el, icon, row, text};
use ytm_core::format_duration;

use super::{accent, icons, track};
use crate::app::State;

const SIDE_WIDTH: f32 = 300.0;
const COVER: f32 = 52.0;
const TIME_WIDTH: f32 = 52.0;

pub(super) fn player_bar(s: &State, t: &Theme) -> El {
    row()
        .key("player")
        .w_full()
        .h(84.0)
        .px(16.0)
        .gap(24.0)
        .items_center()
        .fill(t.card)
        .child(now_playing(s, t))
        .child(
            col().key("center").grow(1.0).shrink().gap(6.0).items_center().child(controls(s, t)).child(progress(s, t)),
        )
        // Balances `now_playing` so the controls sit in the middle of the window.
        .child(el().key("balance").w(SIDE_WIDTH))
}

fn now_playing(s: &State, t: &Theme) -> El {
    let track = s.playback.now_playing();
    let (title, artists) = track.map_or(("Not playing", ""), |t| (t.title.as_str(), t.artists.as_str()));
    row().key("now").w(SIDE_WIDTH).gap(12.0).items_center().child(track::cover(s, t, track, COVER)).child(
        col()
            .grow(1.0)
            .shrink()
            .gap(2.0)
            .child(text(title).key("now-title").font(type_::BODY).color(t.text).truncate())
            .child(text(artists).key("now-artists").font(type_::LABEL).color(t.text_secondary).truncate()),
    )
}

fn controls(s: &State, t: &Theme) -> El {
    let playing = !s.playback.paused && s.playback.now_playing().is_some();
    let (glyph, label) = if playing { (&icons::PAUSE, "Pause") } else { (&icons::PLAY, "Play") };
    row()
        .key("controls")
        .gap(12.0)
        .items_center()
        .child(
            button("previous", "Previous", &icons::PREVIOUS, 36.0, Color::TRANSPARENT, t.text)
                .hover(t.hover)
                .on_press(|s: &mut State| s.previous()),
        )
        .child(button("play", label, glyph, 44.0, t.text, t.bg).on_press(|s: &mut State| s.toggle_pause()))
        .child(
            button("next", "Next", &icons::NEXT, 36.0, Color::TRANSPARENT, t.text)
                .hover(t.hover)
                .on_press(|s: &mut State| s.next()),
        )
}

fn button(key: &'static str, label: &'static str, glyph: &'static Icon, size: f32, fill: Color, ink: Color) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .size(size, size)
        .radius(size / 2.0)
        .fill(fill)
        .center()
        .child(icon(glyph, size * 0.5).color(ink))
}

fn progress(s: &State, t: &Theme) -> El {
    let elapsed = if s.playback.buffering { text("Loading…") } else { text("").live_text(&s.playback.elapsed) };
    let total = if s.playback.duration > 0.0 { format_duration(s.playback.duration as u32) } else { String::new() };
    let bar = el().key("track").grow(1.0).shrink().h(4.0).radius(2.0).fill(t.control_track).child(
        el().key("fill")
            .w_full()
            .h_full()
            .radius(2.0)
            .fill(accent())
            .origin(0.0, 0.5)
            .live_w_frac(&s.playback.progress),
    );
    row()
        .key("progress")
        .w_full()
        .gap(10.0)
        .items_center()
        .child(elapsed.key("elapsed").font(type_::LABEL.mono()).color(t.text_secondary).w(TIME_WIDTH).align(Align::End))
        .child(bar)
        .child(text(total).key("total").font(type_::LABEL.mono()).color(t.text_secondary).w(TIME_WIDTH))
}
