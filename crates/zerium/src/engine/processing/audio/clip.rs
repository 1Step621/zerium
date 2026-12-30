//! Clip scheduling, source time conversion, and mixing.

use std::{collections::HashMap, ops::Range};

use zerium_core::{
    media::{AudioPlayback, SampleClock},
    project::{AudioClipId, AudioTimelineSnapshot},
    time::{Frame, Time},
};

use crate::engine::{
    input::{AudioDecodeSession, AudioFormat, MediaError},
    processing::audio::{AudioTimelineError, PlaybackRate, control::RampSegment},
};

/// One clip of the plan, with the decoder that reads it.
pub(super) struct AudioClip {
    pub(super) id: AudioClipId,
    pub(super) samples: Range<Frame>,
    playback: AudioPlayback,
    decoder: AudioDecodeSession,
}

impl AudioClip {
    /// Keep the current schedule intact until every replacement decoder has opened.
    pub(super) fn schedule(
        clips: &mut Vec<Self>,
        timeline: &AudioTimelineSnapshot,
        clock: SampleClock,
        format: AudioFormat,
    ) -> Result<(), AudioTimelineError> {
        // A clip ID survives file edits, so compare the asset including its revision.
        let existing = clips
            .iter()
            .map(|clip| (&clip.id, clip.decoder.asset()))
            .collect::<HashMap<_, _>>();
        let mut desired = Vec::new();
        for input in timeline.sources() {
            let start = clock.sample_boundary(input.start);
            let end = clock.sample_boundary(input.start.saturating_add(input.duration));
            if end <= start {
                continue;
            }
            let replacement = if existing.get(&input.id).copied() == Some(&input.asset) {
                None
            } else {
                Some(
                    AudioDecodeSession::open(&input.asset, format).map_err(|error| {
                        AudioTimelineError::Media {
                            clip: input.id.clone(),
                            error,
                        }
                    })?,
                )
            };
            desired.push((input, start..end, replacement));
        }

        let mut previous = clips
            .drain(..)
            .map(|clip| (clip.id, clip.decoder))
            .collect::<HashMap<_, _>>();
        for (input, samples, replacement) in desired {
            clips.push(Self {
                id: input.id.clone(),
                samples,
                playback: input.playback,
                decoder: replacement
                    .unwrap_or_else(|| previous.remove(&input.id).expect("retained audio decoder")),
            });
        }
        clips.sort_by_key(|clip| clip.samples.start);
        Ok(())
    }

    /// Mix the part of the clip that lies inside the block.
    pub(super) fn mix_into(
        &mut self,
        mix: &mut [f32],
        block: &Range<Frame>,
        rate: PlaybackRate,
        ramp: &[RampSegment],
    ) -> Result<(), AudioTimelineError> {
        let channels = usize::from(self.decoder.format().channels);
        let intersection = block.start.max(self.samples.start)..block.end.min(self.samples.end);
        let frame_count = usize::try_from((intersection.end - intersection.start).get())
            .map_err(|_| AudioTimelineError::RangeTooLarge)?;
        let source_offset = intersection.start.saturating_sub(self.samples.start);
        let samples = self
            .read(source_offset, frame_count, rate)
            .map_err(|error| AudioTimelineError::Media {
                clip: self.id.clone(),
                error,
            })?;
        let target_frame = usize::try_from((intersection.start - block.start).get())
            .map_err(|_| AudioTimelineError::RangeTooLarge)?;
        let mix_start = target_frame
            .checked_mul(channels)
            .ok_or(AudioTimelineError::RangeTooLarge)?;
        for segment in ramp {
            let start = intersection.start.max(segment.samples.start);
            let end = intersection.end.min(segment.samples.end);
            for index in start.get()..end.get() {
                let cursor = Frame::new(index);
                let gain = segment.value_at(cursor);
                let source_frame = (cursor - intersection.start).get() as usize;
                let target = mix_start + source_frame * channels;
                for channel in 0..channels {
                    mix[target + channel] += samples[source_frame * channels + channel] * gain;
                }
            }
        }
        Ok(())
    }

    fn read(
        &mut self,
        start_sample_frame: Frame,
        sample_frames: usize,
        rate: PlaybackRate,
    ) -> Result<Vec<f32>, MediaError> {
        let source_duration = self.decoder.asset().duration;
        let format = self.decoder.format();
        let timing = self.playback.timing();
        let rate = f64::from(rate.multiplier());
        let speed = timing.speed() * rate;
        let pitch = if self.playback.preserve_pitch() {
            1.
        } else {
            timing.speed()
        };
        let channels = usize::from(format.channels);
        let sample_count = sample_frames
            .checked_mul(channels)
            .ok_or_else(|| MediaError::External("Audio block is too large".into()))?;
        let mut output = vec![0.; sample_count];
        if speed == 0. {
            return Ok(output);
        }
        self.decoder.set_playback_rate(speed, pitch)?;
        let mut written = 0;
        while written < sample_frames {
            let local_sample_frame = start_sample_frame.saturating_add(Frame::new(written as u64));
            let local_time = Time::from_frame(local_sample_frame, format.frame_rate()) * rate;
            let Some(sample) = timing
                .sample(local_time, source_duration)
                .filter(|sample| !sample.held)
            else {
                break;
            };
            let source_time = sample.time;
            let until_source_end = ((source_duration - source_time) / speed)
                .frames(format.frame_rate())
                .ceil()
                .max(1.) as usize;
            let until_item_end = ((timing.item_duration() - local_time) / rate)
                .frames(format.frame_rate())
                .ceil()
                .max(1.) as usize;
            let requested = (sample_frames - written)
                .min(until_source_end)
                .min(until_item_end);
            let samples = self.decoder.decode_sample_frames(source_time, requested)?;
            if source_time == Time::ZERO && samples.is_empty() {
                break;
            }
            let start = written * channels;
            output[start..start + samples.len()].copy_from_slice(&samples);
            written += requested;
        }
        Ok(output)
    }
}
