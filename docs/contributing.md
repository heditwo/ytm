# Contributing

Read [architecture.md](architecture.md) first.

## Set up

You need Blood 0.0.26, clang 19 or newer, lld, wgpu-native v29, and the development files of libmpv, D-Bus, Wayland, xkbcommon, XCB, FreeType, HarfBuzz and Fontconfig. On Ubuntu 24.04, this installs all of them:

```sh
tools/setup.sh test       # to build and test on Linux
tools/setup.sh windows    # to build for Windows; downloads the Windows SDK from Microsoft
```

Source `tools/env.sh` before you run `blood` yourself. It selects the compiler wrapper and the CPU that releases use.

## Build

| Command | Result |
| --- | --- |
| `tools/build.sh` | `out/ytm` |
| `tools/build.sh windows` | `out/ytm.exe`, built on Linux |
| `tools/package.sh` | `out/ytm-linux-x86_64.tar.gz` |
| `tools/package.sh windows` | `out/ytm-windows-x86_64.zip`, with libmpv, yt-dlp and QuickJS |
| `tools/build.sh && out/ytm install` | Your build, installed |

Each build checks which system libraries the program needs. If you add one, you must also add it to the list in `tools/build.sh`, and it must be on every supported system.

## Test

```sh
tools/test.sh                    # all tests
tools/test.sh auth -k cookies    # one package, tests with this name
tools/check.sh                   # all packages compile; vendor/ is upstream with our patches
tools/check.sh windows           # the Windows C code has no warnings
```

- **If you run `blood test` yourself, set `CI=1`.** Without it, the sign-in test opens browser windows, and some tests fail on a busy PC. `tools/test.sh` sets it; `CI= tools/test.sh` runs those tests too.
- `tools/test.sh` gives the tests an empty home folder. If you run `out/ytm` yourself, set `HOME` to a temporary folder, or it uses your ytm data.
- Tests are in `NAME_tests.blood` next to `NAME.blood`.

Without a window:

```sh
export HOME=$(mktemp -d); unset XDG_DATA_HOME XDG_CACHE_HOME XDG_CONFIG_HOME
out/ytm --snap out.png --scene demo --size 1120x740    # a page with fixed content
out/ytm --live --snap out.png --query "daft punk"      # a page with real content
out/ytm --smoke-play KzLlVKXKnyU                       # plays without sound
```

### Before you merge a refactor

```sh
tools/verify/run.sh main    # main against your last commit
```

It builds both versions and compares their pixels, parser answers, frame times, archives and playback. See [its README](../tools/verify/README.md).

CI does not run it. It needs YouTube, which can answer CI servers with a bot check, and frame times are not stable there. It also reports each change of the look as a failure, which is right for a refactor only.

### Measure

`bench/perf.py` measures frames, start and memory ([results](../bench/results.md)). [bench/latency.md](../bench/latency.md) tells how to measure the time to the first audio.

## Interface icons

`assets/lucide/` contains the SVG files and license from `lucide-static` 1.96.0.
To add an icon, copy its SVG into that folder and add its name to `ICONS` in
`tools/render-lucide.py`. Run `tools/render-lucide.py` with Python 3, `rsvg-convert`
and ImageMagick 7. Keep both generated files: `theme/icon_set.blood` and
`assets/lucide/masks.bin`.

The generator fills the playback icons and renders each strip at four times
its target size. It then reduces the strip to an 8-bit alpha mask. The first
two bytes of `masks.bin` give the number of columns and the maximum size.
The strips follow in order from 1 to 64 pixels. The renderer uploads each
size once per window and applies the current color when it draws the icon.
Larger sizes use the 64-pixel strip.

## Test on Windows

Use a Windows 11 virtual machine with SSH and a user that is signed in to the desktop. Programs that you start through SSH have no desktop, so start windows with a scheduled task. `tools/update-test/vm.sh` does this, and also takes screenshots and clicks.

`tools/update-test/run.sh` tests an update from a published version to your build. See [its README](../tools/update-test/README.md).

Do not put addresses, keys or passwords of a machine in the repository.

## Write code

- One subject for each file, at most about 700 lines.
- Comments tell why, not what.
- C code is in `linux/` or `windows/` of the package that needs it. Its symbols start with `ytm_`.
- Only `work/` and `run/` in `app` have effects. `update/` changes the state and queues jobs, so tests need no network.
- To change `vendor/`, add or change a patch. See [vendor/UPSTREAM.md](../vendor/UPSTREAM.md).

## Check a Blood release

`tools/blood-version` selects the compiler. `tools/audit-blood.sh` tests an unpatched copy of the matching UI, checks each patch separately, then refreshes dependencies and runs `blood check` in a temporary copy of ytm. Read `out/blood-audit/report.md` and its logs. A patch can depend on earlier patches. A failed patch check alone does not mean that the patch is obsolete.

The Blood compatibility workflow runs daily and on request with the latest stable compiler. It uploads the report and logs. A failed application check fails the job. The UI checks are for review. They do not change the release version or the repository.

## Release

Commit the changes on `main`. Write the release notes in Markdown outside the repository. Run:

```sh
tools/release.sh patch /path/to/notes.md
```

Use `patch`, `minor`, `major`, or a version such as `0.3.0`. The command checks the remote branch and latest release, commits the version with the notes, pushes, and follows CI for that commit. CI publishes only when the subject is `Release vX.Y.Z` for the current version on `main`. It runs the tests and checks both archive layouts before publication.

The command then checks the tag, downloads, checksums, and public update feed. If CI fails, inspect the run and rerun the failed jobs. To repeat only the public checks, run `tools/verify-release.sh vX.Y.Z COMMIT` from the repository root.

To take a release back, publish a higher version. Installed copies never go to a lower one. Do not change the names of the archives or their content: see [Updates](architecture.md#updates).