use std::collections::HashSet;

use zerium_core::{
    project::{BeatGuide, ItemId, TimelineEditor},
    time::{Frame, FrameRate, Time},
};

const TARGET_RULER_TICK_SPACING: f64 = 90.;
const TARGET_FRAME_GRID_SPACING: f64 = 10.;
const SNAP_THRESHOLD_PIXELS: f64 = 8.;

pub(crate) fn format_timestamp(time: Time) -> String {
    let total_seconds = time.get().round().clamp(0., u64::MAX as f64) as u64;
    let seconds = total_seconds % 60;
    let total_minutes = total_seconds / 60;
    let minutes = total_minutes % 60;
    let hours = total_minutes / 60;
    format!("{hours:02}:{minutes:02}:{seconds:02}")
}

/// Physical guide positions, shared by painting and snapping.
#[derive(Clone, Copy)]
pub(crate) struct Grid {
    spacing: Time,
    origin: Time,
    frame_rate: Option<FrameRate>,
}

impl Grid {
    pub(crate) fn ruler(pixels_per_second: f64) -> Self {
        Self {
            spacing: Time::new(1.).unwrap() * tick_step(pixels_per_second),
            origin: Time::ZERO,
            frame_rate: None,
        }
    }

    pub(crate) fn frames(pixels_per_second: f64, frame_rate: FrameRate) -> Self {
        const STEPS: [u64; 13] = [1, 2, 3, 5, 10, 15, 30, 60, 120, 300, 600, 1_800, 3_600];
        let frames = STEPS
            .into_iter()
            .find(|frames| {
                (*frames as f64 / frame_rate.fps()) * pixels_per_second >= TARGET_FRAME_GRID_SPACING
            })
            .map(Frame::new)
            .unwrap_or_else(|| {
                let desired = TARGET_FRAME_GRID_SPACING * frame_rate.fps() / pixels_per_second;
                Frame::new(coarse_step(desired) as i128)
            });
        Self {
            spacing: Time::from_frame(frames, frame_rate),
            origin: Time::ZERO,
            frame_rate: Some(frame_rate),
        }
    }

    pub(crate) fn beats(pixels_per_second: f64, guide: BeatGuide, frame_rate: FrameRate) -> Self {
        let period = guide.beat_period();
        Self {
            spacing: period * tick_step(pixels_per_second * period.get()),
            origin: guide.offset(),
            frame_rate: Some(frame_rate),
        }
    }

    pub(crate) fn visible_times(self, start: Time, end: Time) -> impl Iterator<Item = Time> {
        let first_index = ((start - self.origin) / self.spacing).floor();
        let count =
            (((end - self.origin) / self.spacing).ceil() - first_index).max(0.) as usize + 1;
        (0..count).filter_map(move |index| self.time_at(first_index + index as f64))
    }

    fn neighboring_times(self, time: Time) -> impl Iterator<Item = Time> {
        let index = ((time - self.origin) / self.spacing).floor();
        [index, index + 1.]
            .into_iter()
            .filter_map(move |index| self.time_at(index))
    }

    fn time_at(self, index: f64) -> Option<Time> {
        let time = self.origin + self.spacing * index;
        (time >= Time::ZERO).then(|| {
            if let Some(frame_rate) = self.frame_rate {
                Time::from_frame(time.nearest_frame(frame_rate), frame_rate)
            } else {
                time
            }
        })
    }
}

fn tick_step(pixels_per_unit: f64) -> f64 {
    const STEPS: [f64; 11] = [1., 2., 5., 10., 20., 30., 60., 120., 300., 600., 1_800.];
    let desired = TARGET_RULER_TICK_SPACING / pixels_per_unit;
    STEPS
        .into_iter()
        .find(|step| *step >= desired)
        .unwrap_or_else(|| coarse_step(desired))
}

/// Keep full-clip overviews proportional to the viewport even for very long spans.
/// Larger grids stay aligned to the coarsest standard interval.
fn coarse_step(desired: f64) -> f64 {
    if desired.is_finite() && desired > 0. {
        (desired / 3_600.).ceil() * 3_600.
    } else {
        3_600.
    }
}

/// Beats take priority within the snap threshold. Otherwise use item edges,
/// the gesture's starting playhead, and frame guides. Targets use editable frames.
pub(crate) fn snap_frame_offset(
    moving_frames: &[Frame],
    editor: &TimelineEditor,
    snap_playhead: Frame,
    excluded_items: &[ItemId],
    pixels_per_second: f64,
) -> Frame {
    if !pixels_per_second.is_finite() || pixels_per_second <= 0. {
        return Frame::ZERO;
    }
    let frame_rate = editor.frame_rate();
    let Some(threshold) = Time::new(SNAP_THRESHOLD_PIXELS / pixels_per_second) else {
        return Frame::ZERO;
    };
    let nearest = |targets: &[Time], grid: Grid| {
        let mut best: Option<Time> = None;
        for &frame in moving_frames {
            let moving = Time::from_frame(frame, frame_rate);
            for target in targets
                .iter()
                .copied()
                .chain(grid.neighboring_times(moving))
            {
                let offset = target - moving;
                if offset.abs() <= threshold && best.is_none_or(|old| offset.abs() < old.abs()) {
                    best = Some(offset);
                }
            }
        }
        best
    };
    nearest(
        &[],
        Grid::beats(pixels_per_second, editor.beat_guide(), frame_rate),
    )
    .or_else(|| {
        let excluded_items = excluded_items.iter().copied().collect::<HashSet<_>>();
        let mut targets = vec![Time::from_frame(snap_playhead, frame_rate)];
        for (_, item) in editor.items_with_layers() {
            if !excluded_items.contains(&item.id()) {
                targets.push(Time::from_frame(item.start(), frame_rate));
                targets.push(Time::from_frame(item.end_exclusive(), frame_rate));
            }
        }
        nearest(&targets, Grid::frames(pixels_per_second, frame_rate))
    })
    .map(|offset| Frame::new(offset.frames(frame_rate).round() as i128))
    .unwrap_or(Frame::ZERO)
}
