use gpui::{App, Context, Entity};
use rust_i18n::t;
use zerium_core::{
    project::TimelineEditor,
    time::{Frame, Time, clock},
};

use crate::{
    app::project::TimelineEditorEntityExt as _,
    engine::{
        output::audio::{
            AudioPlaybackEngine, AudioPlaybackError, AudioPlaybackEvent, PlaybackClock,
        },
        processing::audio::PlaybackRate,
    },
    ui::workspace::notifications::UiNotifications,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScrubSource {
    Timeline,
    AnimationCurve,
    Preview,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PlaybackSession {
    return_frame: Frame,
    anchor_time: Time,
    anchored_at: Time,
    clock: PlaybackClock,
    pub(crate) rate: PlaybackRate,
    audio_recovery_attempted: bool,
}

impl PlaybackSession {
    fn time_at(&mut self, audio_time: Option<Time>, displayed_time: Time, now: Time) -> Time {
        match self.clock {
            PlaybackClock::Audio => audio_time.unwrap_or_else(|| {
                // A failed output resumes from the last displayed position.
                self.set_clock(PlaybackClock::Wall, displayed_time, now);
                displayed_time
            }),
            PlaybackClock::Preparing => self.anchor_time,
            PlaybackClock::Wall => {
                self.anchor_time + (now - self.anchored_at) * f64::from(self.rate.multiplier())
            }
        }
    }

    fn set_clock(&mut self, clock: PlaybackClock, time: Time, now: Time) {
        if clock != self.clock && clock != PlaybackClock::Audio {
            self.anchor_time = time;
            self.anchored_at = now;
        }
        self.clock = clock;
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum TransportMode {
    Stopped,
    Playing(PlaybackSession),
    Scrubbing(ScrubSource),
}

pub(crate) struct TransportController {
    editor: Entity<TimelineEditor>,
    audio: Entity<AudioPlaybackEngine>,
    notifications: Entity<UiNotifications>,
    mode: TransportMode,
}

impl TransportController {
    pub(crate) fn new(
        editor: Entity<TimelineEditor>,
        audio: Entity<AudioPlaybackEngine>,
        notifications: Entity<UiNotifications>,
    ) -> Self {
        Self {
            editor,
            audio,
            notifications,
            mode: TransportMode::Stopped,
        }
    }

    pub(crate) fn mode(&self) -> TransportMode {
        self.mode
    }

    pub(crate) fn set_fast_forward(&mut self, enabled: bool, cx: &mut Context<Self>) -> bool {
        let TransportMode::Playing(mut playback) = self.mode else {
            return false;
        };
        let rate = if enabled {
            PlaybackRate::DOUBLE
        } else {
            PlaybackRate::NORMAL
        };
        if playback.rate == rate {
            return false;
        }
        let now = clock::now();
        let editor = self.editor.read(cx);
        let displayed = editor.playhead_time();
        let timeline = editor.audio_snapshot();
        let time = playback.time_at(self.audio.read(cx).playhead_time(), displayed, now);
        let result = self
            .audio
            .update(cx, |audio, _| audio.play(timeline, time, rate));
        let clock = self.audio_clock(result, cx);
        playback.anchor_time = time;
        playback.anchored_at = now;
        playback.clock = clock;
        playback.rate = rate;
        self.mode = TransportMode::Playing(playback);
        self.editor
            .update_if_changed(cx, |editor| editor.set_playback_time(time));
        cx.notify();
        true
    }

    pub(crate) fn audio_levels(&self, cx: &App) -> [f32; 2] {
        self.audio.read(cx).levels()
    }

    pub(crate) fn toggle_playback(&mut self, cx: &mut Context<Self>) {
        if let TransportMode::Playing(_) = self.mode {
            self.stop(cx);
        } else {
            self.play(cx);
        }
    }

    pub(crate) fn toggle_playback_in_place(&mut self, cx: &mut Context<Self>) {
        if let TransportMode::Playing(_) = self.mode {
            self.stop_in_place(cx);
        } else {
            self.play(cx);
        }
    }

    fn play(&mut self, cx: &mut Context<Self>) {
        let (start_frame, timeline) = {
            let editor = self.editor.read(cx);
            let playhead = editor.playhead();
            let start = if playhead >= editor.end_frame_exclusive() {
                Frame::ZERO
            } else {
                playhead
            };
            (start, editor.audio_snapshot())
        };
        let frame_rate = timeline.frame_rate();
        let start_time = Time::from_frame(start_frame, frame_rate);
        let result = self.audio.update(cx, |audio, _| {
            audio.play(timeline, start_time, PlaybackRate::NORMAL)
        });
        let clock = self.audio_clock(result, cx);
        self.mode = TransportMode::Playing(PlaybackSession {
            return_frame: start_frame,
            anchor_time: start_time,
            anchored_at: clock::now(),
            clock,
            rate: PlaybackRate::NORMAL,
            audio_recovery_attempted: false,
        });
        self.editor
            .update_if_changed(cx, |editor| editor.set_playback_time(start_time));
        cx.notify();
    }

    pub(crate) fn stop(&mut self, cx: &mut Context<Self>) -> bool {
        let start_frame = match self.mode {
            TransportMode::Playing(playback) => Some(playback.return_frame),
            _ => None,
        };
        let stopped = self.stop_in_place(cx);
        if let Some(frame) = start_frame {
            self.set_playhead(frame, cx);
        }
        stopped
    }

    pub(crate) fn stop_in_place(&mut self, cx: &mut Context<Self>) -> bool {
        if let TransportMode::Stopped = self.mode {
            return false;
        }
        self.stop_audio(cx);
        self.mode = TransportMode::Stopped;
        self.editor
            .update_if_changed(cx, |editor| editor.set_playhead(editor.playhead()));
        cx.notify();
        true
    }

    fn stop_audio(&self, cx: &mut Context<Self>) {
        self.audio.update(cx, |audio, _| {
            audio.request_stop();
        });
    }

    pub(crate) fn begin_scrub(&mut self, source: ScrubSource, cx: &mut Context<Self>) {
        self.stop_audio(cx);
        self.mode = TransportMode::Scrubbing(source);
        cx.notify();
    }

    pub(crate) fn end_scrub(&mut self, source: ScrubSource, cx: &mut Context<Self>) {
        if let TransportMode::Scrubbing(current) = self.mode
            && current == source
        {
            self.stop_in_place(cx);
        }
    }

    pub(crate) fn set_playhead(&mut self, frame: Frame, cx: &mut Context<Self>) -> bool {
        let stopped = if let TransportMode::Playing(_) = self.mode {
            self.stop_in_place(cx)
        } else {
            false
        };
        self.editor
            .update_if_changed(cx, |editor| editor.set_playhead(frame))
            || stopped
    }

    pub(crate) fn step(&mut self, delta: Frame, cx: &mut Context<Self>) {
        self.stop_in_place(cx);
        self.editor
            .update_if_changed(cx, |editor| editor.set_playhead(editor.playhead() + delta));
    }

    pub(crate) fn advance(&mut self, cx: &mut Context<Self>) {
        self.report_audio_events(cx);
        let TransportMode::Playing(mut playback) = self.mode else {
            return;
        };
        let (frame_rate, end, displayed_time) = {
            let editor = self.editor.read(cx);
            (
                editor.frame_rate(),
                editor.end_frame_exclusive(),
                editor.playhead_time(),
            )
        };
        let audio_time = self.audio.read(cx).playhead_time();
        let mut time = playback.time_at(audio_time, displayed_time, clock::now());
        if time.nearest_frame(frame_rate) >= end {
            self.stop(cx);
            return;
        }
        let timeline = self.editor.read(cx).audio_snapshot();
        let result = self.audio.update(cx, |audio, _| {
            audio.update_timeline(timeline, time, playback.rate)
        });
        let clock = self.audio_clock(result, cx);
        if clock == PlaybackClock::Audio {
            time = self.audio.read(cx).playhead_time().unwrap_or(time);
            // After one second of output, allow recovery from a later
            // failure without looping on a broken device.
            if time - playback.anchor_time
                >= Time::new(1.).unwrap() * f64::from(playback.rate.multiplier())
            {
                playback.audio_recovery_attempted = false;
            }
        }
        playback.set_clock(clock, time, clock::now());
        if time.nearest_frame(frame_rate) >= end {
            self.stop(cx);
            return;
        }
        self.mode = TransportMode::Playing(playback);
        self.editor
            .update_if_changed(cx, |editor| editor.set_playback_time(time));
    }

    fn audio_clock(
        &self,
        result: Result<PlaybackClock, AudioPlaybackError>,
        cx: &mut Context<Self>,
    ) -> PlaybackClock {
        match result {
            Ok(clock) => clock,
            Err(error) => {
                self.notifications.update(cx, |notifications, cx| {
                    notifications.push(
                        t!("transport.start_playback_failed", error = error).to_string(),
                        cx,
                    );
                });
                PlaybackClock::Wall
            }
        }
    }

    fn report_audio_events(&mut self, cx: &mut Context<Self>) {
        let events = self.audio.update(cx, |audio, _| audio.take_events());
        for event in events {
            let message = match event {
                AudioPlaybackEvent::DecodeFailed(error) => {
                    t!("transport.audio_decode_failed", error = error).to_string()
                }
                AudioPlaybackEvent::DeviceFailed(error) => {
                    if self.recover_audio(cx) {
                        log::warn!(
                            "Audio output failed; reopening at the current position: {error}"
                        );
                        continue;
                    }
                    t!("transport.audio_device_failed", error = error).to_string()
                }
                AudioPlaybackEvent::WorkerPanicked => {
                    t!("transport.audio_worker_panicked").to_string()
                }
            };
            self.notifications
                .update(cx, |notifications, cx| notifications.push(message, cx));
        }
    }

    fn recover_audio(&mut self, cx: &mut Context<Self>) -> bool {
        let TransportMode::Playing(mut playback) = self.mode else {
            return false;
        };
        if playback.audio_recovery_attempted || playback.clock != PlaybackClock::Audio {
            return false;
        }
        let editor = self.editor.read(cx);
        // An event from a retired stream must not restart a healthy replacement.
        if self.audio.read(cx).playhead_time().is_some() {
            return false;
        }
        let time = editor.playhead_time();
        let timeline = editor.audio_snapshot();
        playback.audio_recovery_attempted = true;
        let now = clock::now();
        match self
            .audio
            .update(cx, |audio, _| audio.play(timeline, time, playback.rate))
        {
            Ok(clock) => {
                playback.set_clock(clock, time, now);
                self.mode = TransportMode::Playing(playback);
                true
            }
            Err(error) => {
                log::warn!("Failed to reopen audio output: {error}");
                playback.set_clock(PlaybackClock::Wall, time, now);
                self.mode = TransportMode::Playing(playback);
                false
            }
        }
    }

    pub(crate) fn reset_for_project_change(&mut self, cx: &mut Context<Self>) {
        self.stop_audio(cx);
        self.mode = TransportMode::Stopped;
        cx.notify();
    }
}
