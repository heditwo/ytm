use rustypipe::model::{Thumbnail, TrackItem};

/// Artist name and optional channel ID; `id` is `None` when YouTube gives only a name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ArtistLink {
    pub id: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artists: String,
    pub artist_links: Vec<ArtistLink>,
    pub album: Option<String>,
    pub album_id: Option<String>,
    /// Seconds; unknown for some tracks on artist pages.
    pub duration: Option<u32>,
    pub cover: Option<String>,
}

impl From<TrackItem> for Track {
    fn from(item: TrackItem) -> Self {
        let artist_links: Vec<ArtistLink> =
            item.artists.iter().map(|a| ArtistLink { id: a.id.clone(), name: a.name.clone() }).collect();
        let album_id = item.album.as_ref().map(|a| a.id.clone());
        Self {
            artists: item.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "),
            artist_links,
            album: item.album.map(|a| a.name),
            album_id,
            cover: pick_cover(&item.cover),
            id: item.id,
            title: item.name,
            duration: item.duration,
        }
    }
}

/// Covers draw at up to 56 pt, so 160 px is sharp at 2x.
pub(crate) const COVER_PX: u32 = 160;

pub(crate) fn pick_cover(thumbs: &[Thumbnail]) -> Option<String> {
    pick_cover_sized(thumbs, COVER_PX)
}

pub(crate) fn pick_cover_sized(thumbs: &[Thumbnail], px: u32) -> Option<String> {
    let best = thumbs
        .iter()
        .filter(|t| t.width >= px)
        .min_by_key(|t| t.width)
        .or_else(|| thumbs.iter().max_by_key(|t| t.width))?;
    Some(resize_googleusercontent_px(&best.url, px))
}

/// lh3.googleusercontent.com sizes from the URL suffix; request what the UI draws.
pub(crate) fn resize_googleusercontent(url: &str) -> String {
    resize_googleusercontent_px(url, COVER_PX)
}

pub(crate) fn resize_googleusercontent_px(url: &str, px: u32) -> String {
    match url.rsplit_once('=') {
        Some((base, suffix)) if url.contains("googleusercontent.com") && suffix.starts_with('w') => {
            format!("{base}=w{px}-h{px}-l90-rj")
        }
        _ => url.to_owned(),
    }
}

pub fn format_duration(secs: u32) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_durations() {
        assert_eq!(format_duration(0), "0:00");
        assert_eq!(format_duration(215), "3:35");
        assert_eq!(format_duration(3725), "1:02:05");
    }

    #[test]
    fn resizes_album_art() {
        assert_eq!(
            resize_googleusercontent("https://lh3.googleusercontent.com/abc=w60-h60-l90-rj"),
            "https://lh3.googleusercontent.com/abc=w160-h160-l90-rj"
        );
        let video = "https://i.ytimg.com/vi/x/sddefault.jpg?sqp=a=b";
        assert_eq!(resize_googleusercontent(video), video);
    }
}
