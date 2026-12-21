//! A turn can be arbitrarily long. Keep a bounded, local sample of recent
//! foreground states and the actual inputs that followed them. These samples
//! never authorize an input and are never sent to the model.
use crate::{action::Action, config::Result, frames::Frame};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const HISTORY: usize = 16;
const STALLED: &str = "Paused. Gestures are no longer making progress.";
const LOOP: &str = "Paused. Repeated gestures return to the same screen.";
const IDLE: &str = "Paused. No visible change for 30 seconds.";
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

struct View {
    pid: i32,
    size: (u32, u32),
    samples: Vec<[u8; 3]>,
}
impl View {
    fn from(frame: &Frame) -> Self {
        let screen = &frame.screen;
        let (width, height) = screen.pixels.dimensions();
        let stride = (width.max(height) / 200).max(1) as usize;
        let mut samples = Vec::new();
        for y in (0..height).step_by(stride) {
            for x in (0..width).step_by(stride) {
                // A log scrolling behind the active window is not progress.
                if screen.windows.is_empty()
                    || screen
                        .windows
                        .iter()
                        .any(|w| (w.left..w.right).contains(&x) && (w.top..w.bottom).contains(&y))
                {
                    samples.push(screen.pixels.get_pixel(x, y).0);
                }
            }
        }
        Self {
            pid: frame.pid,
            size: (width, height),
            samples,
        }
    }
    fn matches(&self, other: &Self) -> bool {
        if self.pid != other.pid
            || self.size != other.size
            || self.samples.len() != other.samples.len()
        {
            return false;
        }
        // Tolerate small changes like a caret or a clock tick.
        let tolerance = self.samples.len() / 2000;
        let mut changed = 0;
        let mut drift = 0;
        for (a, b) in self.samples.iter().zip(&other.samples) {
            let delta = a[0]
                .abs_diff(b[0])
                .max(a[1].abs_diff(b[1]))
                .max(a[2].abs_diff(b[2]));
            changed += usize::from(delta > 32);
            // A broad lower-contrast change also distinguishes states.
            drift += usize::from(delta);
            if changed > tolerance || drift > 4 * self.samples.len() {
                return false;
            }
        }
        true
    }
}

pub(super) struct Step {
    view: View,
    actions: Vec<Action>,
}
impl Step {
    fn matches(&self, other: &Self) -> bool {
        self.actions.len() == other.actions.len()
            && self
                .actions
                .iter()
                .zip(&other.actions)
                .all(|(a, b)| match (a.point(), b.point()) {
                    (Some((x, y)), Some((u, v)))
                        if a.kind() == b.kind() && !matches!(a, Action::Scroll { .. }) =>
                    {
                        x.abs_diff(u) <= 6 && y.abs_diff(v) <= 6
                    }
                    _ => a == b,
                })
            && self.view.matches(&other.view)
    }
}

#[derive(Default)]
pub(crate) struct Progress {
    steps: VecDeque<Step>,
    waiting: VecDeque<(View, Instant)>,
}

impl Progress {
    // A batch can contain intentional repeats, e.g. digits on a keypad.
    // Check before pointing or showing approval. Only retain successful steps.
    pub(super) fn propose(&self, frame: &Frame, actions: &[Action]) -> Result<Step> {
        let proposed = Step {
            view: View::from(frame),
            actions: actions.to_vec(),
        };
        let n = self.steps.len();
        for period in 1..=n / 2 {
            let last = n - period;
            if proposed.matches(&self.steps[last])
                && (last..n).all(|i| self.steps[i].matches(&self.steps[i - period]))
            {
                return Err(LOOP);
            }
        }
        if n >= 5
            && self
                .steps
                .iter()
                .rev()
                .take(5)
                .all(|s| proposed.view.matches(&s.view))
        {
            return Err(STALLED);
        }
        Ok(proposed)
    }
    pub(super) fn commit(&mut self, step: Step) {
        self.waiting.clear();
        if self.steps.len() == HISTORY {
            self.steps.pop_front();
        }
        self.steps.push_back(step);
    }

    pub(crate) fn input(&mut self, frame: &Frame, actions: &[Action]) -> Result<()> {
        let step = self.propose(frame, actions)?;
        self.commit(step);
        Ok(())
    }

    // A passive observation cannot use up the input history. Keep the
    // original reference until an actual change, including across requests.
    pub(super) fn observe(&mut self, frame: &Frame) -> Result<bool> {
        let view = View::from(frame);
        // A flashing indicator or a short animation can alternate between
        // the same views while the actual task remains blocked.
        if let Some((_, since)) = self.waiting.back()
            && self
                .waiting
                .iter()
                .rev()
                .any(|(previous, _)| previous.matches(&view))
        {
            if frame.started.saturating_duration_since(*since) >= IDLE_TIMEOUT {
                return Err(IDLE);
            }
            return Ok(false);
        }
        if self.waiting.len() == HISTORY {
            self.waiting.pop_front();
        }
        self.waiting.push_back((view, frame.started));
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::{Screen, Window};
    use image::{Rgb, RgbImage};

    fn frame(step: u8) -> Frame {
        Frame {
            number: u64::from(step),
            pid: 15,
            started: Instant::now(),
            screen: Screen {
                keyboard_owner: None,
                pixels: RgbImage::from_pixel(
                    120,
                    100,
                    Rgb([step.wrapping_mul(59), step.wrapping_mul(27), 0]),
                ),
                windows: vec![Window {
                    owner: 15,
                    id: 1,
                    left: 10,
                    top: 10,
                    right: 110,
                    bottom: 90,
                }],
                panels: vec![],
                background: vec![],
            },
        }
    }
    fn click(x: u32) -> Action {
        Action::Click { x, y: 45 }
    }

    #[test]
    fn progressing_turn_does_not_end_at_fourteen_or_at_the_history_size() {
        let mut track = Progress::default();
        for i in 0..100 {
            let sample = frame(i);
            track.input(&sample, &[click(54)]).unwrap();
            track.observe(&sample).unwrap();
        }
        assert_eq!(track.steps.len(), HISTORY);
    }

    #[test]
    fn repeated_clicks_can_advance_through_similar_low_contrast_pages() {
        let mut track = Progress::default();
        for i in 0..23u8 {
            let mut sample = frame(i);
            sample.screen.pixels = RgbImage::from_pixel(120, 100, Rgb([i.wrapping_mul(67); 3]));
            track.input(&sample, &[click(73)]).unwrap();
        }
    }

    #[test]
    fn repeated_cycle_stops_before_the_third_pass_even_with_observations() {
        let mut track = Progress::default();
        for x in [50, 52] {
            track.input(&frame(1), &[click(x)]).unwrap();
            track.observe(&frame(1)).unwrap();
            track.input(&frame(2), &[click(x + 25)]).unwrap();
        }
        assert_eq!(track.input(&frame(1), &[click(49)]), Err(LOOP));
        assert_eq!(track.steps.len(), 4);
        assert!(track.input(&frame(3), &[click(49)]).is_ok());
    }

    #[test]
    fn intentional_repetitions_and_unchanged_screens_are_distinct() {
        let mut track = Progress::default();
        let batch = vec![click(42); 12];
        track.input(&frame(1), &batch).unwrap();
        assert_eq!(track.steps.len(), 1);
        track.input(&frame(1), &batch).unwrap();
        assert_eq!(track.input(&frame(1), &batch), Err(LOOP));
        let mut track = Progress::default();
        for x in [20, 30, 40, 50, 60] {
            track.input(&frame(0), &[click(x)]).unwrap();
        }
        assert_eq!(track.input(&frame(0), &[click(80)]), Err(STALLED));
    }

    #[test]
    fn cycling_images_do_not_extend_a_passive_wait_forever() {
        let mut track = Progress::default();
        let start = Instant::now();
        for i in 0..=31 {
            let mut f = frame((i % 2) as u8);
            f.started = start + Duration::from_secs(i);
            let result = track.observe(&f);
            if i == 31 {
                assert_eq!(result, Err(IDLE))
            } else {
                assert_eq!(result, Ok(i < 2))
            }
        }
    }

    #[test]
    fn waiting_survives_many_frames_but_not_thirty_seconds_without_progress() {
        let mut track = Progress::default();
        let mut sample = frame(0);
        let start = sample.started;
        assert!(track.observe(&sample).unwrap());
        for i in 1..30 {
            sample.started = start + Duration::from_secs(i);
            for x in 0..120 {
                sample.screen.pixels.put_pixel(x, 2, Rgb([i as u8 * 5; 3]));
            }
            sample
                .screen
                .pixels
                .put_pixel(51, 30, Rgb([i as u8 * 5; 3]));
            assert!(!track.observe(&sample).unwrap());
        }
        sample.started = start + IDLE_TIMEOUT;
        assert_eq!(track.observe(&sample), Err(IDLE));
        assert!(track.steps.is_empty());
        let mut changed = frame(1);
        changed.started = sample.started;
        assert!(track.observe(&changed).unwrap());
        changed.started += Duration::from_secs(18);
        assert!(!track.observe(&changed).unwrap());
    }
}
