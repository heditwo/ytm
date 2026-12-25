# Compare two versions

**Run `tools/verify/run.sh` before every merge.** Merge only if it exits with 0.

`run.sh` shows if a change that must not change the app did change it. It builds an older commit and `HEAD`, and compares what they do.

```sh
tools/verify/run.sh                        # 84222b2 against HEAD
tools/verify/run.sh main                   # main against HEAD
tools/verify/run.sh --only snapshots,parsers main
tools/verify/run.sh --windows              # also build the Windows zip
```

It needs what `tools/package.sh` needs, and also Python 3 and ImageMagick. `windows-c` and `--windows` need the Windows SDK (`tools/setup.sh windows`).

| Check | Passes if |
| --- | --- |
| `archive` | The Linux build passes its own checks and the archive has the same file names. |
| `snapshots` | Each scene in `scenes.txt` has the same pixels. |
| `parsers` | Each response parser gives the same answer for each file in `innertube/fixtures`, for copies without some of their keys, and for bad files. |
| `bench` | Allocations, nodes and the type of each frame did not get worse, times are at most 15% + 0.02 ms longer, and a `tick` or `hover` frame runs at most 5% more instructions. |
| `live` | Signed out, home, a search and an album load from YouTube, covers load and none fails. The number of covers is near the base's, and the number of tracks is the same. |
| `smoke` | A song plays without sound and gets its stream in the same way. |
| `windows-c` | All C sources for Windows compile. |

The report, the images and the differences are in `out/verify/BASE-HEAD/`. The exit code is 0 if all checks pass, 1 if a check fails, and 2 if a check gives no answer because the base fails too, for example without a network.

- `HEAD` is the commit. Changes that are not committed are not compared.
- The programs run without a display and with an empty home folder, so they cannot open a window or reach your ytm data.
- Builds are kept by commit in `~/.cache/ytm-verify` (`YTM_VERIFY_CACHE`). You can delete this folder at any time.
- The compiler can inline differently after a change somewhere else, and that can make frames 30% slower. The Blood store keeps such decisions, so the benchmarks are built from an empty store each time.
- The number of instructions almost does not depend on other work on the computer. If it goes up but the code for frames did not change, the cause is the compiler.
- `bench` measures `bench/frames`, not `ytm`. The compiler can inline differently in the two.
- Times are the fastest of 5 to 20 alternate rounds, because other work on the computer makes a round slower.
- If a parser gets a new name or new parameters, add a block for it to `parsers.blood.in`. Keep the old block, because the base needs it.
