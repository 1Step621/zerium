use crate::{media::TimeMapping, time::Time};

/// How a media input behaves after its source ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MediaEndBehavior {
    #[default]
    Stop,
    Loop,
    Hold,
}

/// Per-input time mapping and behavior at the reader's actual end of stream.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaPlayback {
    mapping: TimeMapping,
    item_duration: Time,
    end_behavior: MediaEndBehavior,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaSample {
    pub time: Time,
    /// A held video frame; audio is silent here.
    pub held: bool,
}

/// Audio uses the same item timing as video and can preserve the original pitch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioPlayback {
    timing: MediaPlayback,
    preserve_pitch: bool,
}

impl AudioPlayback {
    pub fn new(timing: MediaPlayback, preserve_pitch: bool) -> Self {
        Self {
            timing,
            preserve_pitch,
        }
    }

    pub fn timing(self) -> MediaPlayback {
        self.timing
    }

    pub fn preserve_pitch(self) -> bool {
        self.preserve_pitch
    }
}

impl MediaPlayback {
    pub(crate) fn new(
        mapping: TimeMapping,
        end_behavior: MediaEndBehavior,
        item_duration: Time,
    ) -> Self {
        Self {
            mapping,
            item_duration,
            end_behavior,
        }
    }

    /// Audio sample boundaries can fall inside the last occupied video frame.
    pub(crate) fn limit_to_source_span(mut self, span: Option<Time>) -> Self {
        if let Some(span) = span
            && self.speed() > 0.
        {
            self.item_duration = self.item_duration.min(span / self.speed());
        }
        self
    }

    pub fn item_duration(self) -> Time {
        self.item_duration
    }

    pub fn speed(self) -> f64 {
        self.mapping.speed()
    }

    /// The single mapping used by preview, export, and audio playback.
    pub fn sample(self, local_time: Time, source_duration: Time) -> Option<MediaSample> {
        if local_time < Time::ZERO || local_time >= self.item_duration {
            return None;
        }
        let time = self.mapping.source_time(local_time);
        if time < Time::ZERO || source_duration <= Time::ZERO {
            return None;
        }
        let (time, held) = match self.end_behavior {
            MediaEndBehavior::Stop if time >= source_duration => return None,
            MediaEndBehavior::Stop => (time, false),
            MediaEndBehavior::Loop => (time.rem_euclid(source_duration), false),
            MediaEndBehavior::Hold => (
                time.min(
                    (source_duration - Time::new(1e-9).expect("finite end offset")).max(Time::ZERO),
                ),
                time >= source_duration,
            ),
        };
        Some(MediaSample { time, held })
    }
}
