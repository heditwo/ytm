//! Update checks, downloads and restart.

use std::time::{Duration, Instant};

use rune::{Tx, WakeKey};
use ytm_core::{InstallMode, Release as CoreRelease, install_mode, restart};

use super::{State, spawn};

pub(crate) const FIRST_CHECK_DELAY: Duration = Duration::from_secs(10);
pub(crate) const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

const UPDATE_WAKE: WakeKey = WakeKey::new(0x75706461);

/// Release with the core value kept for installing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Release {
    pub(crate) version: String,
    pub(crate) notes_url: String,
    install: Option<CoreRelease>,
}

impl Release {
    /// Release for tests and snapshots; cannot be installed.
    pub(crate) fn new(version: &str, notes_url: &str) -> Self {
        Self { version: version.trim_start_matches('v').to_owned(), notes_url: notes_url.to_owned(), install: None }
    }

    fn from_core(release: CoreRelease) -> Self {
        Self {
            version: release.version.trim_start_matches('v').to_owned(),
            notes_url: release.notes_url.clone(),
            install: Some(release),
        }
    }

    pub(crate) fn display_version(&self) -> String {
        format!("v{}", self.version)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum UpdateState {
    #[default]
    Idle,
    Checking,
    Available(Release),
    Downloading {
        pct: u8,
    },
    Ready(Release),
    NotifyOnly(Release),
    Error(String),
}

impl UpdateState {
    pub(crate) fn release(&self) -> Option<&Release> {
        match self {
            Self::Available(release) | Self::Ready(release) | Self::NotifyOnly(release) => Some(release),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum UpdateAction {
    None,
    Install(Release),
}

pub(crate) fn download_percent(downloaded: u64, total: Option<u64>) -> Option<u8> {
    let total = total.filter(|&total| total > 0)?;
    let pct = u128::from(downloaded.min(total)) * 100 / u128::from(total);
    Some(pct as u8)
}

#[derive(Debug, Default)]
pub(crate) struct UpdateMachine {
    pub(crate) state: UpdateState,
    pub(crate) next_check: Option<Instant>,
    latest: Option<Release>,
    check_running: bool,
    install_running: bool,
    generation: u64,
}

impl UpdateMachine {
    pub(crate) fn client_started(&mut self, now: Instant) {
        if self.next_check.is_none() {
            self.next_check = Some(now + FIRST_CHECK_DELAY);
        }
    }

    /// True while a check, download or ready update is active.
    pub(crate) fn busy(&self) -> bool {
        self.check_running
            || self.install_running
            || matches!(self.state, UpdateState::Checking | UpdateState::Downloading { .. } | UpdateState::Ready(_))
    }

    pub(crate) fn release(&self) -> Option<&Release> {
        self.latest.as_ref().or_else(|| self.state.release())
    }

    pub(crate) fn is_due(&self, now: Instant) -> bool {
        self.next_check.is_some_and(|at| now >= at)
    }

    pub(crate) fn wake_delay(&self, now: Instant) -> Option<Duration> {
        let next = self.next_check?;
        Some(next.saturating_duration_since(now))
    }

    /// Starts a check and schedules the next one.
    pub(crate) fn start_check(&mut self, now: Instant) -> Option<u64> {
        if self.busy() {
            return None;
        }
        self.check_running = true;
        self.generation = self.generation.wrapping_add(1);
        self.state = UpdateState::Checking;
        self.next_check = Some(now + CHECK_INTERVAL);
        Some(self.generation)
    }

    /// Defers a due check while busy.
    pub(crate) fn defer_busy_check(&mut self, now: Instant) {
        if self.busy() {
            self.next_check = Some(now + CHECK_INTERVAL);
        }
    }

    /// Applies a check result; `None` if stale.
    pub(crate) fn apply_check_result(
        &mut self,
        generation: u64,
        result: Result<Option<Release>, String>,
        auto_update: bool,
        mode: InstallMode,
    ) -> Option<UpdateAction> {
        if !self.check_running || generation != self.generation {
            return None;
        }
        self.check_running = false;
        match result {
            Err(message) => {
                self.state = UpdateState::Error(message);
                Some(UpdateAction::None)
            }
            Ok(None) => {
                self.latest = None;
                self.state = UpdateState::Idle;
                Some(UpdateAction::None)
            }
            Ok(Some(release)) => {
                self.latest = Some(release.clone());
                match mode {
                    InstallMode::NotifyOnly => {
                        self.state = UpdateState::NotifyOnly(release);
                        Some(UpdateAction::None)
                    }
                    InstallMode::InPlace if auto_update => {
                        Some(self.begin_install(release).map(UpdateAction::Install).unwrap_or(UpdateAction::None))
                    }
                    InstallMode::InPlace => {
                        self.state = UpdateState::Available(release);
                        Some(UpdateAction::None)
                    }
                }
            }
        }
    }

    /// Starts an install if its state allows.
    pub(crate) fn begin_install(&mut self, release: Release) -> Option<Release> {
        if self.install_running || !matches!(self.state, UpdateState::Checking | UpdateState::Available(_)) {
            return None;
        }
        self.install_running = true;
        self.latest = Some(release.clone());
        self.state = UpdateState::Downloading { pct: 0 };
        Some(release)
    }

    pub(crate) fn apply_progress(&mut self, pct: u8) -> bool {
        let pct = pct.min(100);
        match &mut self.state {
            UpdateState::Downloading { pct: current } if *current != pct => {
                *current = pct;
                true
            }
            _ => false,
        }
    }

    pub(crate) fn finish_install(&mut self, release: Release, error: Option<String>) -> bool {
        if !self.install_running {
            return false;
        }
        self.install_running = false;
        match error {
            Some(message) => self.state = UpdateState::Error(message),
            None => {
                self.state = UpdateState::Ready(release);
                self.next_check = None;
            }
        }
        true
    }

    pub(crate) fn set_scene(&mut self, state: UpdateState, latest: Option<Release>) {
        self.install_running = matches!(state, UpdateState::Downloading { .. });
        self.check_running = false;
        self.next_check = None;
        self.latest = state.release().cloned().or(latest);
        self.state = state;
    }
}

#[derive(Default)]
pub(crate) struct UpdatesUi {
    pub(crate) machine: UpdateMachine,
}

impl State {
    /// Starts update scheduling and cleans up old update files.
    pub(crate) fn start_updates(&mut self, tx: &mut Tx) {
        let now = Instant::now();
        self.updates.machine.client_started(now);
        self.schedule_update_wake(tx, now);
        spawn("ytm-update-cleanup", ytm_core::cleanup_old_files);
    }

    fn schedule_update_wake(&self, tx: &mut Tx, now: Instant) {
        if !self.is_ready() {
            tx.cancel_wake(UPDATE_WAKE);
            return;
        }
        match self.updates.machine.wake_delay(now) {
            Some(delay) => tx.wake_after_key(UPDATE_WAKE, delay),
            None => tx.cancel_wake(UPDATE_WAKE),
        }
    }

    pub(crate) fn poll_updates(&mut self, tx: &mut Tx) -> bool {
        if !self.is_ready() {
            tx.cancel_wake(UPDATE_WAKE);
            return false;
        }
        let now = Instant::now();
        if self.updates.machine.next_check.is_none() {
            self.updates.machine.client_started(now);
        }
        let mut changed = false;
        if self.updates.machine.is_due(now) {
            if self.updates.machine.busy() {
                if matches!(self.updates.machine.state, UpdateState::Ready(_)) {
                    self.updates.machine.next_check = None;
                } else {
                    self.updates.machine.defer_busy_check(now);
                }
            } else if let Some(generation) = self.updates.machine.start_check(now) {
                self.spawn_update_check(generation);
                changed = true;
            }
        }
        self.schedule_update_wake(tx, now);
        changed
    }

    pub(crate) fn check_for_updates_now(&mut self, tx: &mut Tx) {
        if !self.is_ready() {
            return;
        }
        let now = Instant::now();
        if let Some(generation) = self.updates.machine.start_check(now) {
            self.spawn_update_check(generation);
            self.schedule_update_wake(tx, now);
        }
    }

    fn spawn_update_check(&mut self, generation: u64) {
        let Some(client) = self.client() else { return };
        let handle = self.handle.clone();
        spawn("ytm-update-check", move || {
            let checked = client.updates().check();
            let result = checked
                .map(|release| release.map(Release::from_core))
                .map_err(|err| format!("Couldn't check for updates: {err}"));
            handle.update_if(move |s, tx| {
                let auto_update = s.settings_page.auto_update;
                let applied = s.updates.machine.apply_check_result(generation, result, auto_update, install_mode());
                let changed = applied.is_some();
                if let Some(UpdateAction::Install(release)) = applied {
                    s.spawn_install(release);
                }
                s.schedule_update_wake(tx, Instant::now());
                changed
            });
        });
    }

    pub(crate) fn install_update(&mut self) {
        if !self.is_ready() || install_mode() != InstallMode::InPlace {
            return;
        }
        let Some(UpdateState::Available(release)) = Some(&self.updates.machine.state) else { return };
        let release = release.clone();
        let Some(release) = self.updates.machine.begin_install(release) else { return };
        self.spawn_install(release);
    }

    fn spawn_install(&mut self, release: Release) {
        let Some(client) = self.client() else {
            self.updates.machine.finish_install(release, Some("Couldn't install update: app not ready".into()));
            return;
        };
        let handle = self.handle.clone();
        let progress_handle = handle.clone();
        spawn("ytm-update-install", move || {
            let mut last_pct = None;
            let result = match release.install.as_ref() {
                Some(core_release) => client.updates().download_and_install(core_release, |downloaded, total| {
                    let Some(pct) = download_percent(downloaded, total) else { return };
                    if last_pct == Some(pct) {
                        return;
                    }
                    last_pct = Some(pct);
                    let handle = progress_handle.clone();
                    handle.update_if(move |s, _| s.updates.machine.apply_progress(pct));
                }),
                None => Err(ytm_core::Error::Update("no download for this release".into())),
            };
            let error = result.err().map(|err| format!("Couldn't install update: {err}"));
            handle.update_if(move |s, tx| {
                let changed = s.updates.machine.finish_install(release, error);
                s.schedule_update_wake(tx, Instant::now());
                changed
            });
        });
    }

    pub(crate) fn auto_update_changed(&mut self, on: bool) {
        if on {
            self.install_update();
        }
    }

    /// Restarts into the installed update.
    pub(crate) fn restart_for_update(&mut self) {
        if !matches!(self.updates.machine.state, UpdateState::Ready(_)) {
            return;
        }
        match restart() {
            Ok(()) => self.handle.quit(),
            Err(err) => self.updates.machine.state = UpdateState::Error(format!("Couldn't restart: {err}")),
        }
    }

    pub(crate) fn set_scene_update(&mut self, state: UpdateState, latest: Option<Release>, auto_update: bool) {
        self.settings_page.auto_update = auto_update;
        self.updates.machine.set_scene(state, latest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTES: &str = "https://github.com/heditwo/ytm/releases/tag/v0.3.0";

    fn release() -> Release {
        Release::new("0.3.0", NOTES)
    }

    fn checked(machine: &mut UpdateMachine, now: Instant) -> u64 {
        machine.client_started(now);
        machine.start_check(now).expect("check starts")
    }

    #[test]
    fn first_check_runs_ten_seconds_after_client_starts_and_every_six_hours() {
        let start = Instant::now();
        let mut machine = UpdateMachine::default();
        assert_eq!(machine.wake_delay(start), None);
        machine.client_started(start);
        assert_eq!(machine.next_check, Some(start + FIRST_CHECK_DELAY));
        assert!(!machine.is_due(start + Duration::from_secs(9)));
        assert!(machine.is_due(start + FIRST_CHECK_DELAY));
        assert_eq!(machine.wake_delay(start), Some(FIRST_CHECK_DELAY));

        let generation = machine.start_check(start + FIRST_CHECK_DELAY).unwrap();
        assert!(generation > 0);
        assert_eq!(machine.next_check, Some(start + FIRST_CHECK_DELAY + CHECK_INTERVAL));
        assert_eq!(machine.wake_delay(start + FIRST_CHECK_DELAY), Some(CHECK_INTERVAL));
        assert_eq!(machine.state, UpdateState::Checking);
        assert!(machine.busy());
    }

    #[test]
    fn no_check_starts_while_one_is_running_or_downloading() {
        let start = Instant::now();
        let mut machine = UpdateMachine::default();
        let generation = checked(&mut machine, start);
        assert_eq!(machine.start_check(start + Duration::from_secs(20)), None, "check in flight");

        machine.apply_check_result(generation, Ok(Some(release())), true, InstallMode::InPlace);
        assert!(matches!(machine.state, UpdateState::Downloading { .. }));
        assert_eq!(machine.start_check(start + Duration::from_secs(30)), None, "download in flight");

        machine.finish_install(release(), None);
        assert!(matches!(machine.state, UpdateState::Ready(_)));
        assert_eq!(machine.start_check(start + Duration::from_secs(40)), None, "ready waits for restart");
    }

    #[test]
    fn auto_update_on_downloads_installs_and_waits_ready() {
        let start = Instant::now();
        let mut machine = UpdateMachine::default();
        let generation = checked(&mut machine, start);
        let action = machine.apply_check_result(generation, Ok(Some(release())), true, InstallMode::InPlace);
        assert_eq!(action, Some(UpdateAction::Install(release())));
        assert_eq!(machine.state, UpdateState::Downloading { pct: 0 });

        assert!(machine.apply_progress(42));
        assert_eq!(machine.state, UpdateState::Downloading { pct: 42 });
        assert!(machine.finish_install(release(), None));
        assert_eq!(machine.state, UpdateState::Ready(release()));
        assert_eq!(machine.next_check, None, "a ready update stops the check timer");
        assert!(machine.busy(), "a ready update holds the check slot until restart");
    }

    #[test]
    fn auto_update_off_offers_available_until_install_is_clicked() {
        let start = Instant::now();
        let mut machine = UpdateMachine::default();
        let generation = checked(&mut machine, start);
        let action = machine.apply_check_result(generation, Ok(Some(release())), false, InstallMode::InPlace);
        assert_eq!(action, Some(UpdateAction::None));
        assert_eq!(machine.state, UpdateState::Available(release()));
        assert!(machine.wake_delay(start).is_some(), "automatic checks keep running");

        let started = machine.begin_install(release());
        assert_eq!(started, Some(release()));
        assert_eq!(machine.state, UpdateState::Downloading { pct: 0 });
        assert!(machine.apply_progress(100));
        assert!(machine.finish_install(release(), None));
        assert_eq!(machine.state, UpdateState::Ready(release()));
    }

    #[test]
    fn notify_only_never_downloads() {
        let start = Instant::now();
        let mut machine = UpdateMachine::default();
        let generation = checked(&mut machine, start);
        let action = machine.apply_check_result(generation, Ok(Some(release())), true, InstallMode::NotifyOnly);
        assert_eq!(action, Some(UpdateAction::None));
        assert_eq!(machine.state, UpdateState::NotifyOnly(release()));
        assert_eq!(machine.begin_install(release()), None);
        assert_eq!(machine.state, UpdateState::NotifyOnly(release()));
    }

    #[test]
    fn check_and_install_errors_become_error_states() {
        let start = Instant::now();
        let mut machine = UpdateMachine::default();
        let generation = checked(&mut machine, start);
        let action = machine.apply_check_result(
            generation,
            Err("Couldn't check for updates: offline".into()),
            true,
            InstallMode::InPlace,
        );
        assert_eq!(action, Some(UpdateAction::None));
        assert_eq!(machine.state, UpdateState::Error("Couldn't check for updates: offline".into()));
        assert!(!machine.busy(), "a failed check allows a retry");

        let generation = machine.start_check(start + Duration::from_secs(60)).unwrap();
        machine.apply_check_result(generation, Ok(Some(release())), true, InstallMode::InPlace);
        assert!(machine.finish_install(release(), Some("Couldn't install update: checksum mismatch".into())));
        assert_eq!(machine.state, UpdateState::Error("Couldn't install update: checksum mismatch".into()));
        assert!(!machine.apply_progress(50), "late progress does not change an error");
        assert!(!machine.finish_install(release(), None), "only one install finishes");
    }

    #[test]
    fn progress_is_throttled_to_whole_percent_changes() {
        assert_eq!(download_percent(0, Some(1000)), Some(0));
        assert_eq!(download_percent(4, Some(1000)), Some(0));
        assert_eq!(download_percent(10, Some(1000)), Some(1));
        assert_eq!(download_percent(999, Some(1000)), Some(99));
        assert_eq!(download_percent(1000, Some(1000)), Some(100));
        assert_eq!(download_percent(500, None), None);
        assert_eq!(download_percent(500, Some(0)), None);

        let start = Instant::now();
        let mut machine = UpdateMachine::default();
        let generation = checked(&mut machine, start);
        machine.apply_check_result(generation, Ok(Some(release())), true, InstallMode::InPlace);
        assert!(machine.apply_progress(1));
        assert!(!machine.apply_progress(1), "same percent is not redrawn");
        assert!(machine.apply_progress(2));
        assert_eq!(machine.state, UpdateState::Downloading { pct: 2 });
        assert!(machine.apply_progress(150));
        assert_eq!(machine.state, UpdateState::Downloading { pct: 100 });
    }

    #[test]
    fn up_to_date_and_stale_results_leave_the_machine_clean() {
        let start = Instant::now();
        let mut machine = UpdateMachine::default();
        let generation = checked(&mut machine, start);
        assert_eq!(machine.apply_check_result(generation + 1, Ok(None), true, InstallMode::InPlace), None);
        assert_eq!(machine.state, UpdateState::Checking, "stale result is ignored");

        let generation = machine.generation;
        assert_eq!(
            machine.apply_check_result(generation, Ok(None), true, InstallMode::InPlace),
            Some(UpdateAction::None)
        );
        assert_eq!(machine.state, UpdateState::Idle);
        assert_eq!(machine.release(), None);
        assert!(!machine.busy());
        assert!(machine.wake_delay(start).is_some());
    }

    #[test]
    fn busy_check_defers_six_hours() {
        let start = Instant::now();
        let mut machine = UpdateMachine::default();
        let generation = checked(&mut machine, start);
        machine.apply_check_result(generation, Ok(Some(release())), true, InstallMode::InPlace);
        let later = start + CHECK_INTERVAL;
        assert!(machine.is_due(later));
        machine.defer_busy_check(later);
        assert_eq!(machine.next_check, Some(later + CHECK_INTERVAL));
    }
}
