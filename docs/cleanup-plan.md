# Cleanup plan

A refactor. What the user sees and the files on disk stay the same.

## Target layout

```mermaid
flowchart TB
    subgraph app["app: ytm"]
        run["run/: main loop, lanes, window, dev modes"]
        view["view/: shell and pages"]
        update["update/: one file per feature"]
        work["work/: jobs on the worker lanes"]
        state["state/: AppState, Msg, Job"]
        run --> view & update & work
        view & update & work --> state
    end
    app --> views["views/*: pages with their own state"]
    app --> offline & player & media & discord & system
    views --> theme --> ui["vendor/ui"]
    offline --> innertube --> auth & js
    system --> auth
    auth & system & offline & discord --> platform
    player & media & innertube & platform --> model
```

| Package | Job |
| --- | --- |
| `model` | Plain data, the version. No effects. |
| `platform` | Paths, private files, the log, processes, the window and OS calls. All general C shims: `platform/linux`, `platform/windows`. |
| `auth` | Cookies, account, browser sign-in. |
| `js` | QuickJS and the challenge solver. |
| `innertube` | YouTube Music requests and responses, streams. |
| `offline` | Range proxy, audio cache, downloads, library.db. |
| `player` | libmpv and crossfade. |
| `media` | Media keys: D-Bus and Windows (was `mpris`). |
| `discord` | Discord status (was in `system`). |
| `system` | Install, update, terminal commands. |
| `theme` | Palette, fonts, icons, shared widgets. |
| `views/*` | Pages that own a `State`, `Msg` and `Intent` and know nothing of the app. |
| `app` | State, updates, jobs, the shell and pages that draw `AppState` directly. |

Dependencies go down only. `update/` has no effects: it changes state and queues jobs. `work/` and `run/` have the effects.

## Rules

- A file has one subject and stays under about 700 lines.
- Tests are in `NAME_tests.blood` next to `NAME.blood`. Shared test helpers are in `*_tests.blood` files too, so no build contains them.
- Message handlers are named after the message. Jobs are `run_*`.
- C shims are in `linux/` or `windows/` of the package that needs them. Symbols start with `ytm_`.
- `tools/` is what CI and a developer run. `bench/` is what measures.
- One patch per vendor change, listed in `vendor/UPSTREAM.md`.

## Smells

| Where (before) | Smell | Action |
| --- | --- | --- |
| `app/state.blood:1357` | `on`: one function of 1,400 lines | Dispatch table; handlers by feature |
| `app/state.blood:244` | `AppState`, `Msg`, `Job`, navigation, queue and stream cache in one file | Split into `state/` and `update/` |
| `app/state.blood:671` and 15 others | The "session if signed in" expression, copied | `request_session` |
| `app/effects.blood:300` | Eight `effect_*` functions that only set a flag already set | Delete |
| `app/effects.blood:567,738,804,974` | The retry after a signed-out answer, copied in four workers | One helper |
| `app/live.blood:59,276`, `app/effects.blood:1204,1352` | Five channels and four atomics passed one by one | `Lanes` |
| `app/live.blood:318`, `app/bench.blood:128` | Start and stop of the lanes, copied four times | One `Lanes` start and stop |
| `app/main.blood:128` | The same stack of nine layers, four times | One stack |
| `innertube/stream_parse.blood`, `innertube/parse.blood` | Two parsers for the same renderers | One: cursors to navigate, one streaming reader for items |
| `innertube/main.blood`, `dump.blood` | A 900-line dev CLI, made to compare with the Rust app | Delete |
| `views/*/main.blood`, `views/menus/snapshot.blood` | Page previews with a fake shell, 2,300 lines | Delete; `ytm --snap --scene` shows the real shell |
| `innertube/watch.blood`, `lyrics.blood`, `innertube.blood` | `x`, `x_meta`, `x_cookies`, `x_signed_in` versions of each request | Keep the used one |
| `auth/store.blood:3`, `auth/log.blood`, `auth/host.blood` | Paths, log and OS facts in the sign-in package | `platform` |
| `app/win_shim.c`, `app/umask_shim.c`, `system/win_shim.c` | OS code in three places | `platform` |
| `offline/audio.blood:101,119`, `innertube/player.blood:42,70` | Copies of the private-file helpers | `platform` |
| `app/view_search.blood:33`, `views/{artist,downloads,library}` | `credits_text`, `art_key` four times | `theme` |
| `offline/fake_upstream.blood`, `player/player.blood:495` | Test doubles in shipped files | Test files |
| `app/tests.blood`, `views/*/tests.blood`, inline tests | Three test styles | `NAME_tests.blood` |
| `vendor/upstream-qa/repro/uiws` | A second copy of pkg/ui, 5.5 MB | Copy from the package cache when the repro runs |
| `vendor/patches` | Three name styles, no list | List in `UPSTREAM.md` |

`blood lint --dead` finds 209 definitions that nothing calls and 168 that only tests call.

## Kept on purpose

| Where | Finding | Why |
| --- | --- | --- |
| `player/mpv_shim.c`, 727 lines | Long file | Most of it is one flat C interface of short functions on one struct. |
| `app/state/lookup.blood`, `insert_at` | `empty_catch_swallow` | The index is clamped first, so the insert cannot fail. |
| `app/work/settings.blood`, `save_settings` | `empty_catch_swallow` | The old file does not exist on the first save. |
| `innertube`: `warm_player`, `fetch_tracking`, `probe_status`, `account_menu`, `resolve_direct` | `silent_catch` | The result is optional: a failure means "unknown", and the caller goes on without it. |
| `innertube/stream_tests.blood`, `offline/*_tests.blood` | `silent_catch`, `empty_catch_swallow`, `sleep_in_test` | Fake servers whose client can leave early, and one test that waits for a download in progress. |
| `Player.Memory`, `Native.Fake`, `Solver.None`, `Library.reported_since`, `parse_json` | Only tests use them | Test doubles and helpers that tests of more than one package or file share. |

`blood lint` also reports findings in `vendor/` and in the packages from Blood. Those stay as upstream has them.

## Order

1. Delete dead code.
2. `platform`, `media`, `discord`; move the shims.
3. One parser.
4. Split `app`.
5. Tests, tools, vendor, docs.
