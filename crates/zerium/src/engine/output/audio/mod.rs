mod error;
pub(crate) use error::AudioPlaybackError;
mod output;
mod preparation;
mod session;

use zerium_core::{project::AudioTimelineSnapshot, time::Time};

use self::{
    preparation::{AudioPreparation, PreparedAudio},
    session::{AudioPlaybackSession, AudioWorker},
};
use crate::engine::processing::audio::{AudioTimelineError, PlaybackRate};

const MIX_BLOCK_SAMPLE_FRAMES: usize = 2_048;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaybackClock {
    Audio,
    Wall,
    Preparing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AudioPlaybackEvent {
    DecodeFailed(AudioTimelineError),
    DeviceFailed(String),
    WorkerPanicked,
}

#[derive(Default)]
enum AudioPlaybackState {
    #[default]
    Idle,
    Preparing(AudioPreparation),
    Playing(AudioPlaybackSession),
}

impl AudioPlaybackState {
    fn clock(&self) -> PlaybackClock {
        match self {
            Self::Idle => PlaybackClock::Wall,
            Self::Preparing(_) => PlaybackClock::Preparing,
            Self::Playing(_) => PlaybackClock::Audio,
        }
    }
}

#[derive(Default)]
pub(crate) struct AudioPlaybackEngine {
    requested_timeline: Option<AudioTimelineSnapshot>,
    state: AudioPlaybackState,
    retiring: Vec<AudioWorker>,
    events: Vec<AudioPlaybackEvent>,
}

impl AudioPlaybackEngine {
    pub(crate) fn play(
        &mut self,
        timeline: AudioTimelineSnapshot,
        time: Time,
        rate: PlaybackRate,
    ) -> Result<PlaybackClock, AudioPlaybackError> {
        self.request_stop();
        self.requested_timeline = Some(timeline.clone());
        self.state = AudioPlaybackState::Preparing(AudioPreparation::spawn(timeline, time, rate)?);
        Ok(PlaybackClock::Preparing)
    }

    fn start_prepared(
        &mut self,
        prepared: PreparedAudio,
    ) -> Result<PlaybackClock, AudioPlaybackError> {
        let session = AudioPlaybackSession::new(prepared)?;
        if let Err(error) = session.play() {
            self.retiring.push(session.retire(&mut self.events));
            return Err(error);
        }
        self.state = AudioPlaybackState::Playing(session);
        Ok(PlaybackClock::Audio)
    }

    /// Accept edits and resume deferred playback at the current cursor. Decoder
    /// rebuilding happens in the mixer worker; UI code only follows the clock.
    pub(crate) fn update_timeline(
        &mut self,
        timeline: AudioTimelineSnapshot,
        time: Time,
        rate: PlaybackRate,
    ) -> Result<PlaybackClock, AudioPlaybackError> {
        self.reap_workers();
        self.retire_stopped_session();
        let changed = self
            .requested_timeline
            .as_ref()
            .is_none_or(|previous| !previous.same_content(&timeline));
        if let AudioPlaybackState::Preparing(preparation) = &mut self.state {
            if !preparation.is_finished() {
                return Ok(PlaybackClock::Preparing);
            }
            // Coalesce edits while the worker runs. Its queued samples belong
            // to the original snapshot and must never start a newer session.
            if changed {
                return self.play(timeline, time, rate);
            }
            let prepared = preparation.finish();
            self.state = AudioPlaybackState::Idle;
            return match prepared? {
                Some(prepared) => self.start_prepared(prepared),
                None => Ok(PlaybackClock::Wall),
            };
        }
        if !changed {
            return Ok(self.state.clock());
        }
        let AudioPlaybackState::Playing(session) = &self.state else {
            return self.play(timeline, time, rate);
        };
        self.requested_timeline = Some(timeline.clone());
        session.update_timeline(timeline);
        Ok(PlaybackClock::Audio)
    }

    pub(crate) fn request_stop(&mut self) {
        self.requested_timeline = None;
        self.retire_session();
        self.reap_workers();
    }

    fn retire_session(&mut self) {
        if let AudioPlaybackState::Playing(session) = std::mem::take(&mut self.state) {
            self.retiring.push(session.retire(&mut self.events));
        }
    }

    /// Keep the requested revision after a worker failure, so an unchanged
    /// timeline does not repeatedly restart a failed decoder or output device.
    fn retire_stopped_session(&mut self) {
        if let AudioPlaybackState::Playing(session) = &self.state
            && session.has_stopped()
        {
            self.retire_session();
        }
    }

    /// Retiring workers never block the UI thread.
    fn reap_workers(&mut self) {
        for worker in self.retiring.extract_if(.., |worker| worker.is_finished()) {
            match worker.join() {
                Ok(Ok(())) => {}
                Ok(Err(error)) => self.events.push(AudioPlaybackEvent::DecodeFailed(error)),
                Err(_) => self.events.push(AudioPlaybackEvent::WorkerPanicked),
            }
        }
    }

    pub(crate) fn take_events(&mut self) -> Vec<AudioPlaybackEvent> {
        self.retire_stopped_session();
        self.reap_workers();
        std::mem::take(&mut self.events)
    }

    pub(crate) fn playhead_time(&self) -> Option<Time> {
        let AudioPlaybackState::Playing(session) = &self.state else {
            return None;
        };
        session.playhead_time()
    }

    pub(crate) fn levels(&self) -> [f32; 2] {
        match &self.state {
            AudioPlaybackState::Playing(session) => session.levels(),
            _ => [0.; 2],
        }
    }
}
