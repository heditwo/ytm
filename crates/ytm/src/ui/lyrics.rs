use rune::tok::{Theme, type_};
use rune::{El, ScrollSpec, TextStyle, col, text};

use crate::app::State;

const WIDTH: f32 = 340.0;
const SYNCED_LINE: TextStyle = TextStyle::new(16.0, 600.0);
const PLAIN_LINE: TextStyle = TextStyle::new(15.0, 500.0);
const TRACK_TITLE: TextStyle = TextStyle::new(14.0, 650.0);

pub(super) fn lyrics_panel(s: &State, t: &Theme) -> El {
    let panel = col().key("lyrics-panel").w(WIDTH).h_full().min_h(0.0).fill(t.card).radius(12.0).mr(12.0).mb(12.0);
    let Some(track) = s.playback.now_playing() else {
        return panel.child(hint(t, "Nothing playing"));
    };

    let heading = col()
        .key("lyrics-heading")
        .w_full()
        .px(18.0)
        .pt(54.0)
        .pb(10.0)
        .gap(2.0)
        .child(text(track.title.as_str()).font(TRACK_TITLE).color(t.text).truncate())
        .child(text(track.artists.as_str()).font(type_::LABEL).color(t.text_secondary).truncate());

    if let Some(lyrics) = &s.lyrics.lyrics {
        if lyrics.is_empty() {
            return panel.child(heading).child(hint(t, "No lyrics available"));
        }
        weather_body(panel, t, heading, s, lyrics)
    } else if let Some(err) = &s.lyrics.error {
        let _ = err;
        panel.child(heading).child(hint(t, "Could not load lyrics"))
    } else {
        panel.child(heading).child(hint(t, "Loading lyrics…"))
    }
}

fn weather_body(mut panel: El, t: &Theme, heading: El, s: &State, lyrics: &ytm_core::Lyrics) -> El {
    let mut lines = col().key("lyrics-lines").w_full().gap(2.0);
    for (index, line) in lyrics.lines.iter().enumerate() {
        let content = if line.text.trim().is_empty() { " " } else { line.text.as_str() };
        let mut body = text(content)
            .key(format!("lyric-text/{index}"))
            .w_full()
            .font(if lyrics.synced { SYNCED_LINE } else { PLAIN_LINE })
            .color(t.text)
            .wrap();
        if lyrics.synced {
            if let Some(opacity) = s.lyrics.colors.get(index) {
                body = body.live_opacity(opacity);
            }
        } else {
            body = body.opacity(0.86);
        }
        lines = lines.child(col().key(format!("lyric/{index}")).w_full().px(8.0).py(4.0).child(body));
    }
    let scroll = col()
        .key("lyrics-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(col().key("lyrics-content").w_full().px(10.0).pb(12.0).child(lines));
    panel = panel.child(heading).child(scroll);
    if !lyrics.source.is_empty() {
        panel = panel.child(
            col()
                .key("lyrics-footer")
                .w_full()
                .px(18.0)
                .pt(8.0)
                .pb(12.0)
                .gap(8.0)
                .child(rune::el().key("lyrics-divider").w_full().h(1.0).fill(t.separator))
                .child(text(lyrics.source.as_str()).font(type_::LABEL).color(t.text_secondary).truncate()),
        );
    }
    panel
}

fn hint(t: &Theme, message: &str) -> El {
    col().key("lyrics-empty").w_full().grow(1.0).center().child(text(message).font(type_::BODY).color(t.text_secondary))
}
