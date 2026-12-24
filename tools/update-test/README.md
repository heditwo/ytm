# Windows update test

Tests an update from a published version to your build, in a Windows 11 virtual machine. It does not touch the ytm on this computer.

```sh
tools/version.sh 0.2.0 && tools/package.sh windows; tools/version.sh 0.1.2   # a build that calls itself 0.2.0
tools/update-test/prepare.sh 0.1.2 0.2.0                                     # the two packages
tools/update-test/run.sh                                                     # all checks, or: run.sh b
```

| Check | What it does |
| --- | --- |
| a | `ytm.exe update` in a terminal, then the app removes the `*.old` files |
| b | The app updates itself; a click on the blue pill restarts it |
| c | A wrong checksum is refused and changes nothing |
| d | Uninstall, and remove the test's settings from the machine |

The machine must be on, with its user signed in to the desktop. Its folder is `~/Work/vms/win11`, or `YTM_VM_DIR`. It has the SSH key `id_ed25519` and `screenshot.sh NAME`, and SSH on port 22220. Packages, logs and screenshots go to `~/Work/worktrees/ytm/update-test-out`, or `OUTDIR`.

- `fake-release.py` serves a folder in the form of GitHub's releases API and logs each request.
- `vm.sh` runs commands, copies files, starts programs on the desktop, takes screenshots and clicks.
- `YTM_UPDATE_URL` tells ytm where the latest release is. The machine reaches this computer at `10.0.2.2`.
- Check b finds the pill by its color. If that fails, set `B_CLICK_X` and `B_CLICK_Y`.

v0.1.x on Linux cannot update itself: it opens its own running file for writing, which Linux refuses. It then only links to the release.