use rune::tok::{Theme, type_};
use rune::{Align, Color, El, Icon, Tx, WheelEvent, col, el, icon, row, text};
use rune_kit::{ControlSize, Kit, PaletteSeed, Slider};
use ytm_core::format_duration;

use super::{accent, icons, track};
use crate::app::{State, volume::VOLUME_STEP};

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
        // Same width as `now_playing` so the controls sit in the middle of the window.
        .child(volume(s, t))
}

fn volume(s: &State, t: &Theme) -> El {
    let muted = s.playback.is_muted();
    let (glyph, label) = match (muted, s.playback.volume < 50.0) {
        (true, _) => (&icons::VOLUME_MUTED, "Unmute"),
        (false, true) => (&icons::VOLUME_LOW, "Mute"),
        (false, false) => (&icons::VOLUME_HIGH, "Mute"),
    };
    row()
        .key("volume")
        .w(SIDE_WIDTH)
        .gap(8.0)
        .items_center()
        .justify_end()
        .child(
            button("mute", label, glyph, 32.0, Color::TRANSPARENT, t.text)
                .hover(t.hover)
                .on_press(|s: &mut State| s.toggle_mute()),
        )
        .child(
            Slider::new("volume-slider", s.playback.volume)
                .range(0.0..=100.0)
                .keyboard_step(VOLUME_STEP)
                .label("Volume")
                .hide_label()
                .value_text(format!("{:.0}%", s.playback.volume))
                .control_size(ControlSize::Small)
                .width(160.0)
                .on_change(|s: &mut State, v: f32, done: bool| s.slider_volume(v, done))
                .build(&kit(t)),
        )
        .on_wheel(|s: &mut State, ev: WheelEvent, _: &mut Tx| s.scroll_volume(ev.dy, ev.ticks))
}

fn kit(t: &Theme) -> Kit {
    let mut kit = Kit::from_palette(PaletteSeed { bg: t.bg, fg: t.text, accent: accent() });
    kit.c.layer_03 = t.control_track;
    kit.c.knob = t.knob;
    kit.c.knob_on = t.knob;
    kit.c.hover = t.hover;
    kit.c.pressed = t.press;
    kit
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
