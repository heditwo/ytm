# Data parity with the Rust app

Measured on 2026-12-23. Both clients used the same signed-in session (read-only requests) and signed-out requests. "Rust" is `ytm-core` called from a small test program. "Blood" is `itcli dump`, which prints every item. YouTube changes home, radio, artist search and "similar" results on each request, so counts there can differ by a few items.

## Causes

| Problem | Effect | Fix |
|---|---|---|
| A song row took the wheel event and dropped it, so the list never scrolled. Lists drew a fixed window of 16 rows. | "My Supermix only has 16 songs." The same limit applied to playlists, albums, the queue, search and Recently played. | Rows send the wheel to their list (`app/feeds.blood`). A list draws only its visible rows and scrolls to the last one. |
| `X-Goog-AuthUser` was always `0`. | With more than one Google account in the browser session, all signed-in data came from the wrong account. | `auth/account.blood` finds the active account once and saves it: from the Rust app's cache, www.youtube.com or music.youtube.com. If this fails, reads go out without an account, as in rustypipe, and the app asks again in the background. Edits and play reports wait for the account. |
| The app loaded only the first page of a collection. | A playlist stopped at 100 songs. | Pages load in the background, for the open page and for the queue. |

## Endpoints

| Endpoint | Rust | Blood before | Blood after |
|---|---|---|---|
| My Supermix (signed in) | 100 (first page only) | 100 parsed, 16 reachable | 100, then more near the end, without repeats |
| Playlist, about 500 songs | 100 (see note 1) | 100 parsed, 16 reachable | 499 |
| Playlist, about 1000 songs | 100 (see note 1) | 100 parsed, 16 reachable | 954 |
| Mix without a playlist page (`RDAMPL…`) | 1109 rows, 983 different | parse error (from the code, not measured) | 1367 rows, 900 different |
| Liked songs page | 319 | 0 (wrong account), 100 after the account fix | 319 |
| "Liked Music" playlist | 100 (see note 1) | 0 | 319 |
| Library: playlists / albums / songs / artists | 12 / 1 / 292 / 7 | wrong account | 12 / 1 / 292 / 7 |
| Sidebar collections | 13 (playlists and albums) | playlists only | 13 |
| YouTube Music history | 200 | wrong account (200 after the account fix) | 200 |
| Recently played (local) | up to 500 | up to 64 | up to 500 |
| Home, signed in | 9 to 11 shelves | 3 shelves | 9 to 11 shelves |
| Home, signed out | 8 to 9 shelves | 2 shelves | 8 to 9 shelves |
| Album, 14 to 60 songs (7 albums) | all | not measured | same songs, same order |
| Album, 631 tracks | 631 | first page only (not measured) | 631, same order |
| Artist: top songs | 25 | 5 | 25 |
| Artist: albums / singles (Queen) | 55 / 26 | 10 / 10 | 55 / 26 |
| Artist: videos / featured / similar | 12 / 21 / 10 | 12 / 20 / 10 | 12 / 21 / 10 |
| Search, Top: albums / playlists | 20 / 20 | 3 / 6 | main results, then up to 20 more from each filtered search |
| Search filters in the app | own request for each filter | reused the Top results | own request for each filter |
| Track radio, signed in | 50 | 6 (measured after the account fix) | 50 |
| Track radio, signed out | 50 | 50 | 50 |
| Lyrics | timed | plain only | timed |
| Explore: albums / videos / artists / genres | 145 / 100 / 40 / 39 | 145 / 99 / 40 / 39 | 145 / 100 / 40 / 39 |
| Explore: charts | 62 in one shelf | the same 62 in three shelves, plus top albums | not changed |
| Mood and genre page | 366 | not measured | 366 |
| Search suggestions | 8 | 8 | 8 |

Note 1: YouTube changed the continuation format of playlists. The Rust function `continuation_token` in `discover.rs` does not read the new one, so the Rust app also stops at 100 songs. Its liked songs page uses rustypipe and is not affected.

## Other fixes

- Album tracks have the album name, album id and album artists. Songs that YouTube replaced with a video use the song version again.
- Play on a collection keeps the full list in the queue and starts at the selected song.
- Liked songs and Recently played no longer show each other's songs.
- Artist cards open the artist page. Before, the app opened them as a playlist.
- Links to user channels, podcast playlists on artist pages, podcast episodes in New videos.
- Cookie expiry uses Unix time. Before, it used time since boot.

## Library edits

Each edit shows at once, goes to YouTube in the background, and is taken back with a message if YouTube refuses it. Edits go one at a time, in order. The tests use a stub server; no edit was sent to a real account.

| Edit | Rust | Blood |
|---|---|---|
| Like, dislike, remove rating | yes | yes |
| Create, rename, delete a playlist | yes | yes |
| Add a song to a playlist, remove a song | yes | yes |
| Move a song in a playlist | no | yes, with "Move up" and "Move down" in the song menu |
| Save an album or playlist to the library, remove it | no | yes, on the collection page |
| Subscribe, unsubscribe | no | yes, on the artist page |

## What a click plays

| Place | Queue, the same as Rust |
|---|---|
| Search, Home, Explore, artist videos, "Start radio", Recently played, Liked songs | the song, then its radio |
| Playlist, album, artist top songs | the whole list, from the song |
| Library songs and uploads | the whole list as sorted on screen, from the song |
| Downloads | all downloads, from the song |
| Queue | the song at that place |

## YouTube history

The rules are the same as in the Rust app. The tests use a stub server; no report was sent to a real account.

- When a song starts: one playback ping. When it ends, is skipped or is stopped: one watch time ping, if the user listened for 30 seconds or to the end. There are no pings in between.
- A retry of a failed stream is the same play. Repeat one and crossfade start a new play.
- YouTube gets nothing if the setting is off, if the user is signed out, or in screenshot and smoke runs (the last rule is not in Rust).
- Each accepted ping is saved in `reported_plays`.
- If the app closes during a song, the watch time ping is not sent. Rust does the same.

## Shuffle

- Shuffle mixes the songs after the current one. When it is turned off, the original order comes back and the current song stays.
- Songs added or removed during shuffle also change in the original order.
- A long playlist loads in pages. Each page is shuffled when it arrives, so the first 100 songs play before the others.

## Remaining differences

- The Rust app offers the song last played on another device when it opens. The Blood app does not have this. It is the only reader of `reported_plays`, which Blood writes.
- The queue has no control to move a song. The Rust app lets you drag queue rows.
- Artists: "A, B & C" (YouTube's text), not "A, B, C". Artists without a channel have no link entry.
- Audience text is YouTube's own ("214M monthly audience"). Rust shows that number as subscribers.
- Checked only with synthetic data: podcasts, uploads and secondary channels (`page_id`). This account has none.

## Check again

```sh
blood build innertube -o out/itcli
./out/itcli dump - tracks PLAYLIST_ID
./out/itcli dump COOKIES_TXT library
```
