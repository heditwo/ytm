# Windows update test harness

Tests ytm's self-update end to end in the Windows 11 VM at `~/Work/vms/win11`.
Nothing here changes the main checkout or the host's ytm installation.

## Files

- `fake-release.py`: serves a GitHub-shaped release from a folder:
  `GET /repos/heditwo/ytm/releases/latest` (also `/releases/latest`, `/latest`, `/`),
  the release assets, and `SHA256SUMS`. Download URLs in the JSON point back at
  the server using the request's `Host` header, so the VM reaches them through
  `http://10.0.2.2:<port>`. Supports `Range` and logs every request.
- `prepare-packages.sh <old> <new> [zip]`: downloads the published old version and
  takes a local zip as the new one. Output: `~/Work/worktrees/ytm/update-test-out/v<version>/`
  with the zip and SHA-256 files.
- `vm.sh`: SSH/scp helpers for the VM, scheduled task runner in the interactive
  desktop session, screenshots, and the mouse/keyboard input helper.
- `run-test.sh [a] [b] [c] [d]`: runs the checks below and writes logs and
  screenshots to `~/Work/worktrees/ytm/update-test-out/test-logs-<timestamp>/`.
  Check b starts the app hidden-console via `wscript.exe`, locates the accent-blue
  update pill by connected components in the screenshot, and clicks its center, so it
  does not depend on the window position or pill label (the current label is
  "Restart to update"). Override with `B_CLICK_X`/`B_CLICK_Y` if needed.

## Usage

```sh
# A build that calls itself 0.2.0, from the published v0.1.2 (the last Rust version):
tools/version.sh 0.2.0 && tools/build-windows.sh; tools/version.sh 0.1.2
scripts/test-update/prepare-packages.sh 0.1.2 0.2.0
# All checks (a: CLI update, b: GUI auto-update and Restart, c: checksum mismatch, d: uninstall):
scripts/test-update/run-test.sh
# Or one check at a time:
scripts/test-update/run-test.sh b
```

v0.1.x on Linux cannot update itself: it opens its own running file for writing, which Linux
refuses, and then only links to the release.

Scripts can be run while the VM is booted and logged in. They leave the VM running.

## Environment variable

ytm reads `YTM_UPDATE_URL` as the full latest-release URL
(`https://api.github.com/repos/heditwo/ytm/releases/latest` by default), so the
tests set it to `http://10.0.2.2:<port>/repos/heditwo/ytm/releases/latest`.
The scripts set it for the user through `HKCU\Environment` and also pass it
directly to the processes they start. `run-test.sh d` removes it.

## Running the server by hand

```sh
# Folder containing ytm-windows-x86_64.zip (and possibly SHA256SUMS):
scripts/test-update/fake-release.py --dir /path/to/release --version 0.2.0 \
    --port 18080 --log /tmp/release.log
# In the VM:
#   $env:YTM_UPDATE_URL = 'http://10.0.2.2:18080/repos/heditwo/ytm/releases/latest'
#   & "$env:LOCALAPPDATA\Programs\ytm\ytm.exe" update
```
