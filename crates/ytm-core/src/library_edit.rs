//! Likes, playlists and their edits through YouTube Music's authenticated InnerTube endpoints.

use rustypipe::client::{ClientType, RustyPipe};
use serde_json::{Value, json};
use tokio::runtime::Handle;

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rating {
    Like,
    Dislike,
    None,
}

#[derive(Clone, Copy)]
enum Endpoint {
    Like,
    Dislike,
    RemoveLike,
    EditPlaylist,
    CreatePlaylist,
    DeletePlaylist,
}

impl Endpoint {
    fn path(self) -> &'static str {
        match self {
            Self::Like => "like/like",
            Self::Dislike => "like/dislike",
            Self::RemoveLike => "like/removelike",
            Self::EditPlaylist => "browse/edit_playlist",
            Self::CreatePlaylist => "playlist/create",
            Self::DeletePlaylist => "playlist/delete",
        }
    }
}

/// Changes to the signed-in account's likes and playlists.
pub struct LibraryEdit {
    rt: Handle,
    rp: RustyPipe,
}

impl LibraryEdit {
    pub(crate) fn new(rt: Handle, rp: RustyPipe) -> Self {
        Self { rt, rp }
    }

    pub fn like(&self, video_id: &str) -> Result<()> {
        self.rate(video_id, Rating::Like)
    }

    pub fn dislike(&self, video_id: &str) -> Result<()> {
        self.rate(video_id, Rating::Dislike)
    }

    pub fn remove_like(&self, video_id: &str) -> Result<()> {
        self.rate(video_id, Rating::None)
    }

    fn rate(&self, video_id: &str, rating: Rating) -> Result<()> {
        let endpoint = match rating {
            Rating::Like => Endpoint::Like,
            Rating::Dislike => Endpoint::Dislike,
            Rating::None => Endpoint::RemoveLike,
        };
        self.send(endpoint, &rate_body(video_id)).map(drop)
    }

    pub fn add_to_playlist(&self, playlist_id: &str, video_id: &str) -> Result<()> {
        let body = add_to_playlist_body(playlist_id, video_id);
        self.send(Endpoint::EditPlaylist, &body).map(drop)
    }

    pub fn remove_from_playlist(&self, playlist_id: &str, video_id: &str, set_video_id: &str) -> Result<()> {
        let body = remove_from_playlist_body(playlist_id, video_id, set_video_id);
        self.send(Endpoint::EditPlaylist, &body).map(drop)
    }

    pub fn create_playlist(&self, title: &str, privacy_status: &str, video_ids: &[String]) -> Result<String> {
        let title = validated_title(title)?;
        let body = create_playlist_body(&title, privacy_status, video_ids);
        let response = self.send(Endpoint::CreatePlaylist, &body)?;
        response
            .get("playlistId")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| Error::Action("YouTube did not return the new playlist's ID".into()))
    }

    pub fn rename_playlist(&self, playlist_id: &str, title: &str) -> Result<()> {
        let title = validated_title(title)?;
        let body = rename_playlist_body(playlist_id, &title);
        self.send(Endpoint::EditPlaylist, &body).map(drop)
    }

    pub fn delete_playlist(&self, playlist_id: &str) -> Result<()> {
        self.send(Endpoint::DeletePlaylist, &delete_playlist_body(playlist_id)).map(drop)
    }

    fn send(&self, endpoint: Endpoint, body: &Value) -> Result<Value> {
        let query = self.rp.query();
        if !query.auth_enabled(ClientType::DesktopMusic) {
            return Err(Error::Action("Sign in to change your library".into()));
        }
        let raw = self.rt.block_on(query.authenticated().raw(ClientType::DesktopMusic, endpoint.path(), body))?;
        let response: Value = serde_json::from_str(&raw)
            .map_err(|err| Error::Action(format!("unreadable reply from {}: {err}", endpoint.path())))?;
        check_response(endpoint.path(), &response)?;
        Ok(response)
    }
}

fn validated_title(title: &str) -> Result<String> {
    let title = title.trim();
    if title.is_empty() {
        return Err(Error::Action("Playlist name cannot be empty".into()));
    }
    if title.contains('<') || title.contains('>') {
        return Err(Error::Action("Playlist name cannot contain < or >".into()));
    }
    Ok(title.to_owned())
}

fn check_response(endpoint: &str, response: &Value) -> Result<()> {
    if let Some(message) = response.pointer("/error/message").and_then(Value::as_str) {
        return Err(Error::Action(message.to_owned()));
    }
    if response.pointer("/actions/0/showEngagementPanelEndpoint").is_some() {
        return Err(Error::Action("YouTube asked for confirmation before this change".into()));
    }
    if let Some(status) = response.get("status").and_then(Value::as_str)
        && status != "STATUS_SUCCEEDED"
    {
        return Err(Error::Action(format!("{endpoint} failed: {status}")));
    }
    Ok(())
}

fn rate_body(video_id: &str) -> Value {
    json!({ "target": { "videoId": video_id } })
}

fn add_to_playlist_body(playlist_id: &str, video_id: &str) -> Value {
    json!({
        "playlistId": playlist_id,
        "actions": [{ "action": "ACTION_ADD_VIDEO", "addedVideoId": video_id }],
    })
}

fn remove_from_playlist_body(playlist_id: &str, video_id: &str, set_video_id: &str) -> Value {
    json!({
        "playlistId": playlist_id,
        "actions": [{
            "action": "ACTION_REMOVE_VIDEO",
            "removedVideoId": video_id,
            "setVideoId": set_video_id,
        }],
    })
}

fn create_playlist_body(title: &str, privacy_status: &str, video_ids: &[String]) -> Value {
    let mut body = json!({
        "title": title,
        "description": "",
        "privacyStatus": privacy_status,
    });
    if !video_ids.is_empty() {
        body["videoIds"] = json!(video_ids);
    }
    body
}

fn rename_playlist_body(playlist_id: &str, title: &str) -> Value {
    json!({
        "playlistId": playlist_id,
        "actions": [{ "action": "ACTION_SET_PLAYLIST_NAME", "playlistName": title }],
    })
}

fn delete_playlist_body(playlist_id: &str) -> Value {
    json!({ "playlistId": playlist_id })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rating_endpoints_match_ytmusicapi() {
        assert_eq!(Endpoint::Like.path(), "like/like");
        assert_eq!(Endpoint::Dislike.path(), "like/dislike");
        assert_eq!(Endpoint::RemoveLike.path(), "like/removelike");
        assert_eq!(rate_body("abc"), json!({ "target": { "videoId": "abc" } }));
    }

    #[test]
    fn add_to_playlist_body_matches_ytmusicapi() {
        assert_eq!(
            add_to_playlist_body("PL123", "vid"),
            json!({
                "playlistId": "PL123",
                "actions": [{ "action": "ACTION_ADD_VIDEO", "addedVideoId": "vid" }],
            })
        );
    }

    #[test]
    fn remove_from_playlist_body_includes_set_video_id() {
        assert_eq!(
            remove_from_playlist_body("PL123", "vid", "set-1"),
            json!({
                "playlistId": "PL123",
                "actions": [{
                    "action": "ACTION_REMOVE_VIDEO",
                    "removedVideoId": "vid",
                    "setVideoId": "set-1",
                }],
            })
        );
    }

    #[test]
    fn create_playlist_body_sets_privacy_and_optional_video_ids() {
        assert_eq!(
            create_playlist_body("Mix", "PRIVATE", &[]),
            json!({ "title": "Mix", "description": "", "privacyStatus": "PRIVATE" })
        );
        let videos = vec!["a".to_owned(), "b".to_owned()];
        assert_eq!(
            create_playlist_body("Mix", "PRIVATE", &videos),
            json!({
                "title": "Mix",
                "description": "",
                "privacyStatus": "PRIVATE",
                "videoIds": ["a", "b"],
            })
        );
    }

    #[test]
    fn rename_and_delete_bodies_match_ytmusicapi() {
        assert_eq!(
            rename_playlist_body("PL123", "New name"),
            json!({
                "playlistId": "PL123",
                "actions": [{ "action": "ACTION_SET_PLAYLIST_NAME", "playlistName": "New name" }],
            })
        );
        assert_eq!(delete_playlist_body("PL123"), json!({ "playlistId": "PL123" }));
    }

    #[test]
    fn titles_are_trimmed_and_checked() {
        assert_eq!(validated_title("  Road trip  ").unwrap(), "Road trip");
        assert!(validated_title("   ").is_err());
        assert!(validated_title("bad <name>").is_err());
    }

    #[test]
    fn response_errors_and_failed_statuses_are_reported() {
        assert!(check_response("like/like", &json!({ "responseContext": {} })).is_ok());
        assert!(check_response("browse/edit_playlist", &json!({ "status": "STATUS_SUCCEEDED" })).is_ok());
        assert!(check_response("browse/edit_playlist", &json!({ "status": "STATUS_FAILED" })).is_err());
        assert!(check_response("like/like", &json!({ "error": { "message": "Unauthorized" } })).is_err());
        assert!(check_response("like/like", &json!({ "actions": [{ "showEngagementPanelEndpoint": {} }] })).is_err());
    }
}
