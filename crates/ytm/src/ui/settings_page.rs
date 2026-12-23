//! Settings page.

use rune::tok::{Theme, type_};
use rune::{El, ScrollSpec, TextStyle, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Link, PaletteSeed, SegmentedControl, Slider, Switch};
use ytm_core::{AUDIO_CACHE_CAPS, AUDIO_QUALITY_ORDER, AudioQuality, GIB};

use super::{PAGE_TITLE, accent, danger};
use crate::app::{SleepMode, State, UpdateState};

const SECTION_TITLE: TextStyle = TextStyle::new(15.0, 650.0);
const CARD_RADIUS: f32 = 12.0;
const SECTION_GAP: f32 = 22.0;
const CAP_LABELS: [&str; 4] = ["1 GiB", "2 GiB", "5 GiB", "10 GiB"];
const REPO_URL: &str = "https://github.com/heditwo/ytm";
const ISSUES_URL: &str = "https://github.com/heditwo/ytm/issues";
const RELEASES_URL: &str = "https://github.com/heditwo/ytm/releases";

pub(super) fn page(s: &State, t: &Theme) -> El {
    let k = kit(t);
    let content = col()
        .key("settings-content")
        .w_full()
        .px(24.0)
        .pt(12.0)
        .pb(32.0)
        .gap(SECTION_GAP)
        .child(text("Settings").key("settings-heading").font(PAGE_TITLE).color(t.text))
        .child(playback_section(s, t, &k))
        .child(updates_section(s, t, &k))
        .child(sleep_section(s, t, &k))
        .child(integrations_section(s, t, &k))
        .child(storage_section(s, t, &k))
        .child(account_section(s, t, &k))
        .child(about_section(t, &k));
    col().key("settings").w_full().grow(1.0).min_h(0.0).child(
        col()
            .key("settings-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(content),
    )
}

fn kit(t: &Theme) -> Kit {
    let mut kit = Kit::from_palette(PaletteSeed { bg: t.bg, fg: t.text, accent: accent() });
    kit.c.layer_03 = t.control_track;
    kit.c.knob = t.knob;
    kit.c.knob_on = t.knob;
    kit.c.hover = t.hover;
    kit.c.pressed = t.press;
    kit.segments_fit_labels = true;
    kit
}

fn section(key: &'static str, title: &str, t: &Theme, card: El) -> El {
    col().key(key).w_full().gap(10.0).child(text(title).font(SECTION_TITLE).color(t.text)).child(card)
}

fn card(key: &'static str, t: &Theme, parts: Vec<El>) -> El {
    let mut card = col().key(key).w_full().fill(t.card).radius(CARD_RADIUS).border(1.0, t.card_border);
    for (index, part) in parts.into_iter().enumerate() {
        if index > 0 {
            card = card.child(row().w_full().px(16.0).child(rune::el().w_full().h(1.0).fill(t.separator)));
        }
        card = card.child(part);
    }
    card
}

fn setting_text(title: &str, description: &str, t: &Theme) -> El {
    let mut cell =
        col().grow(1.0).shrink().min_w(0.0).gap(2.0).child(text(title).font(type_::BODY).color(t.text).truncate());
    if !description.is_empty() {
        cell = cell.child(text(description).font(type_::LABEL).color(t.text_secondary).wrap());
    }
    cell
}

fn toggle_row(key: &'static str, title: &str, description: &str, switch: El, t: &Theme) -> El {
    row()
        .key(key)
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(14.0)
        .items_center()
        .child(setting_text(title, description, t))
        .child(switch)
}

fn playback_section(s: &State, t: &Theme, k: &Kit) -> El {
    let seconds = s.playback.crossfade_seconds;
    let crossfade_value = if seconds <= 0.0 { "Off".to_owned() } else { format!("{seconds:.0} s") };
    let crossfade = col()
        .key("setting-crossfade")
        .w_full()
        .px(16.0)
        .py(14.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(text("Crossfade").font(type_::BODY).color(t.text))
                .child(text(crossfade_value.clone()).font(type_::LABEL).color(t.text_secondary)),
        )
        .child(
            Slider::new("settings-crossfade-slider", seconds)
                .range(0.0..=ytm_core::MAX_CROSSFADE_SECONDS)
                .step(1.0)
                .keyboard_step(1.0)
                .label("Crossfade")
                .hide_label()
                .value_text(if seconds <= 0.0 { "Off".to_owned() } else { format!("{seconds:.0} s") })
                .control_size(ControlSize::Small)
                .width(416.0)
                .on_change(|s: &mut State, value: f32, done: bool| s.crossfade_slider(value, done))
                .build(k),
        );

    let quality = s.settings_page.audio_quality;
    let quality_labels = AUDIO_QUALITY_ORDER.map(AudioQuality::label);
    let quality_row = col()
        .key("setting-quality")
        .w_full()
        .px(16.0)
        .py(14.0)
        .gap(10.0)
        .child(text("Audio quality").font(type_::BODY).color(t.text))
        .child(text("High needs Premium for 256 kbps").font(type_::LABEL).color(t.text_secondary).wrap())
        .child(
            SegmentedControl::new(&quality_labels, Some(quality.index()))
                .label("Audio quality")
                .fit()
                .on_pick(|s: &mut State, index: usize, _: &mut Tx| s.set_audio_quality_index(index))
                .build(k),
        );

    let normalize = toggle_row(
        "setting-normalize",
        "Normalize volume",
        "Same loudness for every track",
        Switch::new(s.playback.normalize_volume)
            .key("normalize-volume-switch")
            .label("Normalize volume")
            .hide_label()
            .on_toggle(|s: &mut State| s.toggle_normalize_volume())
            .build(k),
        t,
    );

    section("section-playback", "Playback", t, card("card-playback", t, vec![crossfade, quality_row, normalize]))
}

fn updates_section(s: &State, t: &Theme, k: &Kit) -> El {
    let state = &s.updates.machine.state;
    let version_row = row()
        .key("setting-update-version")
        .w_full()
        .px(16.0)
        .py(14.0)
        .items_center()
        .justify_between()
        .child(text("Version").font(type_::BODY).color(t.text))
        .child(
            text(format!("v{}", env!("CARGO_PKG_VERSION")))
                .key("update-current-version")
                .font(type_::LABEL)
                .color(t.text_secondary),
        );
    let auto = toggle_row(
        "setting-auto-update",
        "Auto-update",
        "",
        Switch::new(s.settings_page.auto_update)
            .key("auto-update-switch")
            .label("Auto-update")
            .hide_label()
            .on_toggle(|s: &mut State| {
                let on = !s.settings_page.auto_update;
                s.set_auto_update(on);
            })
            .build(k),
        t,
    );
    let (status, color) = match state {
        UpdateState::Idle => ("Up to date".to_owned(), t.text_secondary),
        UpdateState::Checking => ("Checking…".to_owned(), t.text_secondary),
        UpdateState::Available(release) => (format!("Version {} available", release.version), accent()),
        UpdateState::Downloading { pct } => (format!("Downloading… {pct}%"), accent()),
        UpdateState::Ready(release) => (format!("Version {} ready", release.version), accent()),
        UpdateState::NotifyOnly(release) => (format!("Version {} available on GitHub", release.version), accent()),
        UpdateState::Error(message) => (message.clone(), danger()),
    };
    let mut status_row =
        row().key("update-status-row").w_full().gap(10.0).items_center().child(
            text(status).key("update-status").font(type_::LABEL).color(color).grow(1.0).shrink().min_w(0.0).wrap(),
        );
    match state {
        UpdateState::Ready(_) => {
            status_row = status_row.child(
                Button::new("Restart")
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Regular)
                    .on_press(|s: &mut State| s.restart_for_update())
                    .build(k)
                    .key("update-restart-button"),
            );
        }
        UpdateState::Available(_) => {
            status_row = status_row.child(
                Button::new("Install")
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Regular)
                    .on_press(|s: &mut State| s.install_update())
                    .build(k)
                    .key("update-install-button"),
            );
        }
        _ => {}
    }
    let busy = s.updates.machine.busy();
    let mut actions = row().key("update-actions").w_full().gap(12.0).items_center().child(
        Button::new("Check for updates")
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Regular)
            .disabled(busy)
            .on_press(|s: &mut State, tx: &mut Tx| s.check_for_updates_now(tx))
            .build(k)
            .key("update-check-now"),
    );
    let notes_url =
        s.updates.machine.release().map_or_else(|| RELEASES_URL.to_owned(), |release| release.notes_url.clone());
    actions = actions.child(Link::new("Release notes").href(notes_url).build(k).key("update-release-notes"));
    let body = col().key("setting-updates").w_full().px(16.0).py(14.0).gap(10.0).child(status_row).child(actions);
    section("section-updates", "Updates", t, card("card-updates", t, vec![version_row, auto, body]))
}

fn sleep_section(s: &State, t: &Theme, k: &Kit) -> El {
    let mode = s.sleep.timer.mode();
    let mut body = col()
        .key("setting-sleep")
        .w_full()
        .px(16.0)
        .py(14.0)
        .gap(10.0)
        .child(text("Fades out, then pauses").font(type_::LABEL).color(t.text_secondary).wrap())
        .child(
            SegmentedControl::new(&SleepMode::LABELS, Some(mode.index()))
                .label("Sleep timer")
                .width(Some(416.0))
                .on_pick(|s: &mut State, index: usize, _: &mut Tx| s.set_sleep_mode(SleepMode::from_index(index)))
                .build(k),
        );
    if s.sleep.timer.is_active() {
        body =
            body.child(text("").key("sleep-remaining").font(type_::LABEL).color(accent()).live_text(&s.sleep.status));
    }
    section("section-sleep", "Sleep timer", t, card("card-sleep", t, vec![body]))
}

fn integrations_section(s: &State, t: &Theme, k: &Kit) -> El {
    let discord = toggle_row(
        "setting-discord",
        "Discord status",
        "",
        Switch::new(s.playback.discord_presence)
            .key("settings-discord-switch")
            .label("Discord status")
            .hide_label()
            .on_toggle(|s: &mut State| s.toggle_discord_presence())
            .build(k),
        t,
    );
    let history = toggle_row(
        "setting-history",
        "YouTube history",
        "Save plays to YouTube history",
        Switch::new(s.settings_page.report_history)
            .key("report-history-switch")
            .label("YouTube history")
            .hide_label()
            .on_toggle(|s: &mut State| {
                let on = !s.settings_page.report_history;
                s.set_report_history(on);
            })
            .build(k),
        t,
    );
    section("section-integrations", "Integrations", t, card("card-integrations", t, vec![discord, history]))
}

fn storage_section(s: &State, t: &Theme, k: &Kit) -> El {
    let limit = s.settings_page.cache_limit_bytes;
    let usage = if s.settings_page.cache_loaded {
        format!("{} of {}", human_bytes(s.settings_page.cache_bytes), human_bytes(limit))
    } else {
        "Loading…".to_owned()
    };
    let selected = AUDIO_CACHE_CAPS.iter().position(|cap| *cap == limit).or_else(|| {
        AUDIO_CACHE_CAPS.iter().enumerate().min_by_key(|(_, cap)| cap.abs_diff(limit)).map(|(index, _)| index)
    });
    let clear_label = if s.settings_page.clearing { "Clearing…" } else { "Clear cache" };
    let clear = Button::new(clear_label)
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .disabled(s.settings_page.clearing)
        .on_press(|s: &mut State| s.clear_cache())
        .build(k)
        .key("clear-cache-button");
    let open = Button::new("Open data folder")
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Regular)
        .on_press(|s: &mut State| s.open_data_folder())
        .build(k)
        .key("open-data-folder-button");
    let mut actions = row().key("cache-actions").w_full().gap(8.0).items_center().child(clear).child(open);
    if let Some(notice) = &s.settings_page.notice {
        actions = actions
            .child(text(notice.as_str()).key("cache-notice").font(type_::LABEL).color(accent()).shrink().truncate());
    }
    let body = col()
        .key("setting-cache")
        .w_full()
        .px(16.0)
        .py(14.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(text("Audio cache").font(type_::BODY).color(t.text))
                .child(text(usage).key("cache-usage").font(type_::LABEL).color(t.text_secondary)),
        )
        .child(text("Played tracks, oldest removed first").font(type_::LABEL).color(t.text_secondary).wrap())
        .child(
            SegmentedControl::new(&CAP_LABELS, selected)
                .label("Cache limit")
                .fit()
                .on_pick(|s: &mut State, index: usize, _: &mut Tx| s.set_cache_limit_index(index))
                .build(k),
        )
        .child(actions);
    section("section-storage", "Storage", t, card("card-storage", t, vec![body]))
}

fn account_section(s: &State, t: &Theme, k: &Kit) -> El {
    let (title, description) = if s.account.signed_in {
        ("Signed in", "")
    } else if s.account.signing_in {
        ("Signing in…", "Finish sign-in in the Google window")
    } else {
        ("Not signed in", "Sign in to see liked songs")
    };
    let (label, variant, action_sign_in) = if s.account.signed_in {
        ("Sign out", ButtonVariant::Outline, false)
    } else {
        ("Sign in", ButtonVariant::Contrast, true)
    };
    let button = Button::new(label)
        .variant(variant)
        .control_size(ControlSize::Regular)
        .disabled(s.account.signing_in)
        .on_press(move |s: &mut State| {
            if action_sign_in {
                s.sign_in();
            } else {
                s.sign_out();
            }
        })
        .build(k)
        .key(if action_sign_in { "settings-sign-in" } else { "settings-sign-out" });
    let body = row()
        .key("setting-account")
        .w_full()
        .px(16.0)
        .py(14.0)
        .gap(14.0)
        .items_center()
        .child(setting_text(title, description, t))
        .child(button);
    section("section-account", "Account", t, card("card-account", t, vec![body]))
}

fn about_section(t: &Theme, k: &Kit) -> El {
    let open_log = Button::new("Open log")
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Regular)
        .on_press(|s: &mut State| s.open_log())
        .build(k)
        .key("open-log-button");
    let links = row()
        .key("about-links")
        .gap(16.0)
        .items_center()
        .child(Link::new("GitHub").href(REPO_URL).build(k).key("link-repo"))
        .child(Link::new("Report an issue").href(ISSUES_URL).build(k).key("link-issues"))
        .child(open_log)
        .child(text("GPL-3.0-only").font(type_::LABEL).color(t.text_secondary));
    let body = col()
        .key("setting-about")
        .w_full()
        .px(16.0)
        .py(14.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(text("YouTube Music").font(type_::BODY).color(t.text))
                .child(
                    text(format!("ytm {}", env!("CARGO_PKG_VERSION")))
                        .key("app-version")
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                ),
        )
        .child(text("Native YouTube Music client").font(type_::LABEL).color(t.text_secondary).wrap())
        .child(links);
    section("section-about", "About", t, card("card-about", t, vec![body]))
}

fn human_bytes(bytes: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    if bytes >= GIB {
        let gib = bytes as f64 / GIB as f64;
        if (gib - gib.round()).abs() < 0.05 { format!("{gib:.0} GiB") } else { format!("{gib:.1} GiB") }
    } else if bytes >= MIB {
        format!("{} MB", (bytes + MIB / 2) / MIB)
    } else if bytes >= 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Page;

    #[test]
    fn formats_cache_sizes_readably() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(1536), "1 KB");
        assert_eq!(human_bytes(1024 * 1024), "1 MB");
        assert_eq!(human_bytes(812 * 1024 * 1024), "812 MB");
        assert_eq!(human_bytes(2 * GIB), "2 GiB");
        assert_eq!(human_bytes(GIB + GIB / 2), "1.5 GiB");
        assert_eq!(human_bytes(10 * GIB), "10 GiB");
    }

    #[test]
    fn settings_page_is_routed_from_nav() {
        assert!(Page::Settings.same(&Page::Settings));
        assert!(!Page::Settings.same(&Page::Home));
    }
}
