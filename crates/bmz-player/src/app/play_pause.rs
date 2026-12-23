//! Pause and quick restart of a single normal play, and the two second abort chord of courses.
//!
//! Pause reuses the Viewer's clock and audio pause. While paused the gameplay runtime drops
//! all input and no deadline advances. A quick restart is the ordinary abort without the
//! FAILED effect and the result screen, so it keeps the records an abort keeps.
use super::*;
use bmz_gameplay::session::{PlayEndRequest, PlayState};

/// Time shown on screen between asking to resume and the chart moving again.
pub(super) const PAUSE_RESUME_COUNTDOWN: Duration = Duration::from_secs(3);

/// How long E2+E3 is held to abort a course.
pub(super) const COURSE_ABORT_CHORD_HOLD: Duration = Duration::from_secs(2);

/// A second E1+E2 press this soon after the first aborts the play instead of pausing.
pub(super) const EXIT_CHORD_DOUBLE_WINDOW: Duration = Duration::from_millis(350);

/// How long E1+E2 is held for a quick restart.
pub(super) const QUICK_RESTART_HOLD: Duration = Duration::from_secs(2);

/// What the E1+E2 chord of a pausable play asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ChordAction {
    /// One press: pause, or resume when paused.
    Pause,
    /// Two quick presses.
    Abort,
    /// A long hold.
    QuickRestart,
}

/// Tells one E1+E2 press from a double press and a hold. A single press acts only once
/// the double press window is over and the chord is let go.
#[derive(Debug, Default)]
pub(super) struct ExitChord {
    held: bool,
    pressed_at: Option<Instant>,
    pending_single: Option<Instant>,
}

impl ExitChord {
    /// Forgets presses made so far. A chord still held does not count as a new press.
    pub(super) fn reset(&mut self, held: bool) {
        *self = Self { held, ..Self::default() };
    }

    /// Takes whether E1 and E2 are both held now and returns the action that is due.
    pub(super) fn update(&mut self, held: bool, now: Instant) -> Option<ChordAction> {
        let pressed = held && !self.held;
        let released = !held && self.held;
        self.held = held;
        if pressed {
            if self
                .pending_single
                .take()
                .is_some_and(|at| now.duration_since(at) < EXIT_CHORD_DOUBLE_WINDOW)
            {
                self.pressed_at = None;
                return Some(ChordAction::Abort);
            }
            self.pressed_at = Some(now);
        }
        if released && let Some(at) = self.pressed_at.take() {
            self.pending_single = Some(at);
        }
        if held && self.pressed_at.is_some_and(|at| now.duration_since(at) >= QUICK_RESTART_HOLD) {
            self.pressed_at = None;
            self.pending_single = None;
            return Some(ChordAction::QuickRestart);
        }
        if !held
            && self
                .pending_single
                .is_some_and(|at| now.duration_since(at) >= EXIT_CHORD_DOUBLE_WINDOW)
        {
            self.pending_single = None;
            return Some(ChordAction::Pause);
        }
        None
    }
}

/// The pause instant is this far ahead of now, so the gameplay thread never has to step back.
const PAUSE_LEAD_US: i64 = 2_000;

/// An E1 or E2 press made alone while paused. Releasing it restarts the play.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PauseTap {
    E1,
    E2,
}

pub(super) struct PlayPause {
    /// Set while the countdown runs.
    pub(super) resume_at: Option<Instant>,
    /// Lane inputs held when the play was paused.
    held_lane_inputs: Vec<(DeviceId, PhysicalControl)>,
    tap: Option<PauseTap>,
    /// When the pause or its countdown last changed. E1 / E2 taps right after it are the
    /// pause chord being let go, not a restart.
    changed_at: Instant,
}

/// Taps sooner than this after pausing or asking to resume do not restart.
const PAUSE_TAP_GUARD: Duration = Duration::from_millis(500);

/// Follows the E1 / E2 taps of a paused play and returns the restart a release asks for.
/// A press counts only when E1, E2 and E3 are otherwise up, so E1+E2 and E2+E3 never restart.
pub(super) fn pause_tap(
    tap: &mut Option<PauseTap>,
    key: Option<PauseTap>,
    pressed: bool,
    repeat: bool,
    (e1_held, e2_held, e3_held): (bool, bool, bool),
) -> Option<ResultRetryMode> {
    if repeat {
        return None;
    }
    if pressed {
        *tap = key.filter(|key| match key {
            PauseTap::E1 => !e2_held && !e3_held,
            PauseTap::E2 => !e1_held && !e3_held,
        });
        return None;
    }
    if key.is_none() || *tap != key {
        return None;
    }
    match tap.take()? {
        PauseTap::E1 => Some(ResultRetryMode::DifferentArrange),
        PauseTap::E2 => Some(ResultRetryMode::SameArrange),
    }
}

/// The lane inputs that were held at the pause and are up at the resume.
pub(super) fn released_while_paused(
    held_at_pause: &[(DeviceId, PhysicalControl)],
    pressed_now: &HashSet<(DeviceId, PhysicalControl)>,
) -> Vec<(DeviceId, PhysicalControl)> {
    held_at_pause.iter().filter(|input| !pressed_now.contains(input)).cloned().collect()
}

/// The number the resume countdown shows, or `None` once it is over.
pub(super) fn countdown_seconds(resume_at: Instant, now: Instant) -> Option<u64> {
    let left = resume_at.checked_duration_since(now).filter(|left| !left.is_zero())?;
    Some(left.as_millis().div_ceil(1000) as u64)
}

impl WinitApp {
    /// Whether the pause input pauses or resumes here. Elsewhere it keeps aborting the play.
    pub(super) fn can_pause_play(&self) -> bool {
        if !self.pre_start_rearrange_eligible() || self.play.play_ending.is_some() {
            return false;
        }
        let Some(active) = &self.play.active_play else {
            return false;
        };
        let gameplay = &active.running.gameplay;
        gameplay.is_running()
            && (self.play.pause.is_some() || gameplay.session.chart_started())
            && !matches!(gameplay.session.state, PlayState::Finished | PlayState::Failed)
            && !gameplay.session.exhausted
            && !gameplay.final_notes_processed()
            && gameplay.result.is_none()
            && !gameplay.end_request_active()
    }

    /// The pause input: pause, start the resume countdown, or cancel the countdown.
    pub(super) fn toggle_play_pause(&mut self) {
        match &mut self.play.pause {
            Some(pause) => {
                pause.resume_at = match pause.resume_at {
                    Some(_) => None,
                    None => Some(Instant::now() + PAUSE_RESUME_COUNTDOWN),
                };
                pause.tap = None;
                pause.changed_at = Instant::now();
                self.update_play_pause();
            }
            None => self.pause_play(),
        }
    }

    fn pause_play(&mut self) {
        let held_lane_inputs = self.play.play_option_input.as_ref().map_or_else(Vec::new, |play| {
            self.input
                .pressed_play_inputs
                .iter()
                .filter(|(device, control)| play.resolves_lane(*device, control))
                .cloned()
                .collect()
        });
        let Some(active) = &mut self.play.active_play else {
            return;
        };
        let at = TimeUs(active.running.audio.clock().now().0 + PAUSE_LEAD_US);
        if let Err(error) = active.running.pause_viewer_playback(at) {
            tracing::warn!(%error, "failed to pause play");
            return;
        }
        active.running.gameplay.edit(|session| session.was_paused = true);
        self.play.pause = Some(PlayPause {
            resume_at: None,
            held_lane_inputs,
            tap: None,
            changed_at: Instant::now(),
        });
        self.clear_play_control_holds();
        self.latch_play_exit_hold();
        self.update_play_pause();
        tracing::info!("paused play");
    }

    /// Shows the pause notice and resumes once the countdown is over.
    pub(super) fn update_play_pause(&mut self) {
        let Some(pause) = &self.play.pause else {
            return;
        };
        let text = Localizer::new(self.boot.profile_config.ui.locale());
        let notice = match pause.resume_at {
            None => text.text("toast-play-paused"),
            Some(resume_at) => {
                let Some(seconds) = countdown_seconds(resume_at, Instant::now()) else {
                    self.resume_play();
                    return;
                };
                let mut args = FluentArgs::new();
                args.set("seconds", seconds as i64);
                text.format("toast-play-resume-countdown", &args)
            }
        };
        self.show_play_toast(notice);
    }

    fn resume_play(&mut self) {
        let Some(active) = &mut self.play.active_play else {
            self.play.pause = None;
            return;
        };
        if let Err(error) = active.running.resume_viewer_playback() {
            tracing::warn!(%error, "failed to resume play");
            if let Some(pause) = &mut self.play.pause {
                pause.resume_at = None;
            }
            return;
        }
        let Some(pause) = self.play.pause.take() else {
            return;
        };
        // A lane let go during the pause sent its release to nobody, so send it again.
        let released =
            released_while_paused(&pause.held_lane_inputs, &self.input.pressed_play_inputs);
        if !released.is_empty() {
            let input = active.input.clone();
            active.running.gameplay.edit(move |_| {
                for (device, control) in released {
                    input.push_shared_event(DeviceInputEvent {
                        device,
                        control,
                        kind: InputKind::Release,
                        timestamp: DeviceTimestamp::Unknown,
                        bounce_policy: InputBouncePolicy::Bypass,
                    });
                }
            });
        }
        self.smoke.left_overlay_toast = None;
        tracing::info!("resumed play");
    }

    /// Ends the play the way an abort does. With `restart` the play starts over at once,
    /// without the FAILED effect and the result screen. Returns whether the request was made.
    pub(super) fn end_play_as_abort(&mut self, restart: Option<ResultRetryMode>) -> bool {
        let paused = self.play.pause.is_some();
        let Some(active) = &mut self.play.active_play else {
            return false;
        };
        if paused {
            // Let the clock run so the abort is the usual one. The frozen sounds are muted
            // first. Stopping the playback here would shut the command queue and drop the resume.
            let _ = active.running.audio.engine.set_master_gain(0.0);
            if let Err(error) = active.running.resume_viewer_playback() {
                tracing::warn!(%error, "failed to leave pause for abort");
                return false;
            }
        }
        let requested = if paused {
            // Queued behind the clock change, so the abort never meets a stopped clock.
            active
                .running
                .gameplay
                .edit(|session| session.play_end.request(PlayEndRequest::ManualStop))
        } else {
            active.running.gameplay.request_play_end(PlayEndRequest::ManualStop)
        };
        if !requested {
            return false;
        }
        tracing::info!(?restart, paused, "aborting play");
        self.play.quick_restart = restart;
        if self.play.pause.take().is_some() {
            self.smoke.left_overlay_toast = None;
        }
        self.clear_play_control_holds();
        self.latch_play_exit_hold();
        true
    }

    /// Runs the E1+E2 chord of a pausable play. Returns whether the play was ended.
    pub(super) fn update_exit_chord(&mut self) -> bool {
        let (e1_held, e2_held, _) = self.physical_play_control_holds();
        let held = e1_held && e2_held;
        if self.play.pause.is_none() && !self.can_pause_play() {
            self.play.exit_chord.reset(held);
            return false;
        }
        match self.play.exit_chord.update(held, Instant::now()) {
            Some(ChordAction::Pause) => {
                self.toggle_play_pause();
                false
            }
            Some(ChordAction::Abort) => self.end_play_as_abort(None),
            Some(ChordAction::QuickRestart) => {
                self.end_play_as_abort(Some(ResultRetryMode::SameArrange))
            }
            None => false,
        }
    }

    /// Input of a paused play: Escape or E1+E2 resumes, E1 or E2 alone restarts.
    /// All other input is dropped.
    pub(super) fn route_paused_play_input(&mut self, input: &ResolvedInput) {
        self.sync_play_control_holds_from_pressed_controls();
        let holds = (self.play.play_e1_held, self.play.play_e2_held, self.play.play_e3_held);
        let control = input.play().unwrap_or(input.scene());
        let melodia = self.boot.profile_config.play.rule_mode
            == bmz_gameplay::rule::RuleMode::Melodia;
        // Under Melodia E4 changes the speed and is no E1.
        let e1 = if melodia { control.is_start() } else { control.is_play_start() };
        let key = if e1 {
            Some(PauseTap::E1)
        } else if control.is_e2() {
            Some(PauseTap::E2)
        } else {
            None
        };
        let escape = input.pressed()
            && !input.repeat()
            && input.scene().standard() == Some(StandardKey::Escape);
        let Some(pause) = &mut self.play.pause else {
            return;
        };
        let restart = pause_tap(&mut pause.tap, key, input.pressed(), input.repeat(), holds)
            .filter(|_| pause.changed_at.elapsed() >= PAUSE_TAP_GUARD);
        if escape {
            self.toggle_play_pause();
        } else if let Some(mode) = restart {
            self.end_play_as_abort(Some(mode));
        } else {
            self.update_exit_chord();
        }
    }

    /// E1, E2 and E3 as they are physically held, whatever the play has cleared.
    pub(super) fn physical_play_control_holds(&self) -> (bool, bool, bool) {
        self.play.play_option_input.as_ref().map_or((false, false, false), |input| {
            play_control_hold_state_from_pressed_inputs(&self.input.pressed_play_inputs, input)
        })
    }

    /// Stops a held E1+E2 from counting again until one of them is let go.
    pub(super) fn latch_play_exit_hold(&mut self) {
        let (e1_held, e2_held, _) = self.physical_play_control_holds();
        self.play.play_exit_hold_latched = e1_held && e2_held;
        self.play.play_exit_hold_started_at = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UP: (bool, bool, bool) = (false, false, false);

    #[test]
    fn a_lone_tap_restarts_on_release() {
        for (key, mode) in [
            (PauseTap::E1, ResultRetryMode::DifferentArrange),
            (PauseTap::E2, ResultRetryMode::SameArrange),
        ] {
            let mut tap = None;
            assert_eq!(pause_tap(&mut tap, Some(key), true, false, UP), None);
            assert_eq!(pause_tap(&mut tap, Some(key), true, true, UP), None);
            assert_eq!(pause_tap(&mut tap, Some(key), false, false, UP), Some(mode));
            assert_eq!(pause_tap(&mut tap, Some(key), false, false, UP), None);
        }
    }

    #[test]
    fn chords_never_restart() {
        let e1 = Some(PauseTap::E1);
        let e2 = Some(PauseTap::E2);
        // E1 then E2 (the abort hold).
        let mut tap = None;
        pause_tap(&mut tap, e1, true, false, (true, false, false));
        pause_tap(&mut tap, e2, true, false, (true, true, false));
        assert_eq!(pause_tap(&mut tap, e1, false, false, (false, true, false)), None);
        assert_eq!(pause_tap(&mut tap, e2, false, false, UP), None);
        // E2 then E3 (the resume chord).
        pause_tap(&mut tap, e2, true, false, (false, true, false));
        pause_tap(&mut tap, None, true, false, (false, true, true));
        assert_eq!(pause_tap(&mut tap, e2, false, false, UP), None);
        // A release whose press was made before the pause.
        assert_eq!(pause_tap(&mut tap, e2, false, false, UP), None);
    }

    fn chord_steps(steps: &[(u64, bool)]) -> Vec<Option<ChordAction>> {
        let start = Instant::now();
        let mut chord = ExitChord::default();
        steps
            .iter()
            .map(|&(ms, held)| chord.update(held, start + Duration::from_millis(ms)))
            .collect()
    }

    #[test]
    fn one_press_pauses_after_the_double_press_window() {
        let actions = chord_steps(&[(0, true), (100, false), (300, false), (360, false)]);
        assert_eq!(actions, vec![None, None, None, Some(ChordAction::Pause)]);
        // A press held past the window pauses as it is let go.
        let actions = chord_steps(&[(0, true), (800, true), (900, false)]);
        assert_eq!(actions, vec![None, None, Some(ChordAction::Pause)]);
    }

    #[test]
    fn two_quick_presses_abort_and_never_pause() {
        let actions =
            chord_steps(&[(0, true), (80, false), (200, true), (260, false), (1000, false)]);
        assert_eq!(actions, vec![None, None, Some(ChordAction::Abort), None, None]);
    }

    #[test]
    fn a_two_second_hold_restarts_once() {
        let actions = chord_steps(&[(0, true), (1999, true), (2000, true), (2500, true), (2600, false), (3500, false)]);
        assert_eq!(
            actions,
            vec![None, None, Some(ChordAction::QuickRestart), None, None, None]
        );
    }

    #[test]
    fn a_chord_held_through_a_reset_is_no_new_press() {
        let start = Instant::now();
        let mut chord = ExitChord::default();
        chord.reset(true);
        assert_eq!(chord.update(true, start + Duration::from_secs(5)), None);
        assert_eq!(chord.update(false, start + Duration::from_secs(6)), None);
        assert_eq!(chord.update(false, start + Duration::from_secs(7)), None);
    }

    #[test]
    fn countdown_counts_three_two_one() {
        let start = Instant::now();
        let resume_at = start + PAUSE_RESUME_COUNTDOWN;
        let at = |ms| countdown_seconds(resume_at, start + Duration::from_millis(ms));
        assert_eq!(at(0), Some(3));
        assert_eq!(at(999), Some(3));
        assert_eq!(at(1000), Some(2));
        assert_eq!(at(2999), Some(1));
        assert_eq!(at(3000), None);
        assert_eq!(at(3500), None);
    }

    #[test]
    fn only_lanes_let_go_during_the_pause_are_released() {
        let key = |name: &str| (W_KEYBOARD_DEVICE_ID, PhysicalControl::KeyboardKey(name.into()));
        let held = [key("Z"), key("S")];
        let pressed = HashSet::from([key("S"), key("X")]);
        assert_eq!(released_while_paused(&held, &pressed), vec![key("Z")]);
    }
}
