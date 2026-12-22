use rune::tok::{Theme, type_};
use rune::{Align, Color, Drag, El, Icon, KeyEvent, Tx, WheelEvent, col, el, icon, row, text};
use rune_kit::{ControlSize, Kit, PaletteSeed, Placement, Popover, Slider};
use ytm_core::{RepeatMode, format_duration};

use super::{accent, icons, track};
use crate::app::{State, volume::VOLUME_STEP};

const SIDE_WIDTH: f32 = 300.0;
const COVER: f32 = 52.0;
const TIME_WIDTH: f32 = 52.0;

pub(super) fn player_bar(s: &State, t: &Theme) -> El {
    let mut layer = Vec::new();
    let settings_button =
        button("settings-button", "Playback settings", &icons::SETTINGS, 32.0, Color::TRANSPARENT, t.text)
            .hover(t.hover)
            .on_press(|s: &mut State| s.toggle_settings());
    let gear = Popover::new("settings")
        .trigger(settings_button)
        .open(s.playback.settings_open)
        .on_close(|s: &mut State| s.close_settings())
        .title("Playback")
        .placement(Placement::Top)
        .gutter(10.0)
        .child(crossfade_setting(s, t))
        .build(&kit(t), &mut layer);
    let bar = row()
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
        .child(volume(s, t, gear));
    if layer.is_empty() { bar } else { el().key("player-shell").w_full().h(84.0).child(bar).children(layer) }
}

fn crossfade_setting(s: &State, t: &Theme) -> El {
    let seconds = s.playback.crossfade_seconds;
    let value = if seconds <= 0.0 { "Off".to_owned() } else { format!("{seconds:.0} s") };
    col()
        .key("crossfade-setting")
        .w_full()
        .gap(8.0)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(text("Crossfade").font(type_::BODY).color(t.text))
                .child(text(value).font(type_::LABEL).color(t.text_secondary)),
        )
        .child(
            Slider::new("crossfade-slider", s.playback.crossfade_seconds)
                .range(0.0..=ytm_core::MAX_CROSSFADE_SECONDS)
                .step(1.0)
                .keyboard_step(1.0)
                .label("Crossfade seconds")
                .hide_label()
                .value_text(if seconds <= 0.0 { "Off".to_owned() } else { format!("{seconds:.0} seconds") })
                .control_size(ControlSize::Small)
                .width(200.0)
                .on_change(|s: &mut State, v: f32, done: bool| s.crossfade_slider(v, done))
                .build(&kit(t)),
        )
}

fn volume(s: &State, t: &Theme, gear: El) -> El {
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
        .child(gear)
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
    let info = row().key("now").w(SIDE_WIDTH).gap(12.0).items_center().child(track::cover(s, t, track, COVER)).child(
        col()
            .grow(1.0)
            .shrink()
            .gap(2.0)
            .child(text(title).key("now-title").font(type_::BODY).color(t.text).truncate())
            .child(text(artists).key("now-artists").font(type_::LABEL).color(t.text_secondary).truncate()),
    );
    if track.is_some() && s.account.signed_in { info.child(like_button(s, t)) } else { info }
}

fn like_button(s: &State, t: &Theme) -> El {
    let liked = s.is_current_liked();
    let (glyph, label, ink) =
        if liked { (&icons::HEART_FILLED, "Remove like", accent()) } else { (&icons::HEART, "Like", t.text_secondary) };
    el().key("like")
        .role("button")
        .label(label)
        .size(32.0, 32.0)
        .radius(16.0)
        .center()
        .hover(t.hover)
        .on_press(|s: &mut State| s.toggle_like_current())
        .child(icon(glyph, 18.0).color(ink))
}

fn controls(s: &State, t: &Theme) -> El {
    let playing = !s.playback.paused && s.playback.now_playing().is_some();
    let (glyph, label) = if playing { (&icons::PAUSE, "Pause") } else { (&icons::PLAY, "Play") };
    let shuffle_ink = if s.playback.shuffle { accent() } else { t.text };
    let shuffle_label = if s.playback.shuffle { "Shuffle on" } else { "Shuffle off" };
    let (repeat_glyph, repeat_label, repeat_ink) = match s.playback.repeat {
        RepeatMode::Off => (&icons::REPEAT, "Repeat off", t.text),
        RepeatMode::All => (&icons::REPEAT, "Repeat all", accent()),
        RepeatMode::One => (&icons::REPEAT_ONE, "Repeat one", accent()),
    };
    row()
        .key("controls")
        .gap(12.0)
        .items_center()
        .child(
            button("shuffle", shuffle_label, &icons::SHUFFLE, 36.0, Color::TRANSPARENT, shuffle_ink)
                .hover(t.hover)
                .on_press(|s: &mut State| s.toggle_shuffle()),
        )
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
        .child(
            button("repeat", repeat_label, repeat_glyph, 36.0, Color::TRANSPARENT, repeat_ink)
                .hover(t.hover)
                .on_press(|s: &mut State| s.cycle_repeat()),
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
    let fraction = s.playback.progress.get().clamp(0.0, 1.0);
    let bar = el()
        .key("seek")
        .grow(1.0)
        .shrink()
        .h(22.0)
        .items_center()
        .role("slider")
        .label("Seek")
        .range_value(f64::from(fraction), 0.0, 1.0)
        .range_step(0.01)
        .live_range_value(&s.playback.progress)
        .a11y_value(s.playback.elapsed.get().to_string())
        .focusable(true)
        .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| s.seek_drag(d, tx))
        .on_key(|s: &mut State, ev: &KeyEvent, _: &mut Tx| s.seek_key(ev))
        .on_step(|s: &mut State, direction: i32, _: &mut Tx| s.seek_step_fraction(direction))
        .on_set_value(|s: &mut State, value: f64, _: &mut Tx| s.seek_fraction(value))
        .child(
            el().key("track").w_full().h(4.0).radius(2.0).fill(t.control_track).child(
                el().key("fill")
                    .w_full()
                    .h_full()
                    .radius(2.0)
                    .fill(accent())
                    .origin(0.0, 0.5)
                    .live_w_frac(&s.playback.progress),
            ),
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
