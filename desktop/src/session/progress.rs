//! A turn can be arbitrarily long. Keep a bounded, local sample of recent
//! foreground states and the actual inputs that followed them. These samples
//! never authorize an input and are never sent to the model.
use crate::{action::Action, frames::Frame};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const HISTORY: usize = 16;
const IDLE: &str = "Paused. No visible change for 30 seconds.";
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// How often in one task the model can look for another way after a repetition.
const OTHER_WAYS: u8 = 2;

/// Why the next gestures would not make progress.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Stuck {
    ScrollReversal,
    Loop,
    Stalled,
}

impl From<Stuck> for &'static str {
    fn from(stuck: Stuck) -> Self {
        match stuck {
            Stuck::ScrollReversal => {
                "Paused to avoid scrolling back and forth. Which way should I scroll?"
            }
            Stuck::Loop => "Paused. Repeated gestures return to the same screen.",
            Stuck::Stalled => "Paused. Gestures are no longer making progress.",
        }
    }
}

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

pub(crate) struct Step {
    view: View,
    actions: Vec<Action>,
    scroll: Option<Scroll>,
}

// A small overshoot can put every screenshot at a different offset. Track
// direction within the same window independently of exact pixels and lines.
struct Scroll {
    window: Option<u32>,
    down: bool,
    corrected: bool,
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
                        if a.kind() == b.kind()
                            && !matches!(a, Action::Scroll { .. } | Action::Draw { .. }) =>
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
    // The screen did not change after the last step.
    inert: bool,
    withheld: u8,
}

impl Progress {
    pub(super) fn new_instruction(&mut self) {
        // Preserve the general loop and idle checks across spoken updates.
        if let Some(last) = self.steps.back_mut() {
            last.scroll = None;
        }
        self.withheld = 0;
    }

    /// The last step had no visible effect. It may still have worked, such as a
    /// button that saves without a word, so it must not be sent again.
    pub(super) fn no_reaction(&mut self) {
        self.inert = true;
    }

    /// Whether the model can choose something else instead of a repetition,
    /// which is never sent. It may know what blocks it, and say so. A new answer
    /// to a sensitive proposal could lose its approval.
    pub(crate) fn withhold(&mut self, stuck: Stuck, sensitive: bool) -> bool {
        let another = matches!(stuck, Stuck::Loop | Stuck::Stalled)
            && !sensitive
            && self.withheld < OTHER_WAYS;
        self.withheld += u8::from(another);
        another
    }

    fn next_scroll(&self, frame: &Frame, actions: &[Action]) -> Result<Option<Scroll>, Stuck> {
        let [Action::Scroll { x, y, lines }] = actions else {
            return Ok(None);
        };
        let window = frame.screen.target(Some((*x, *y))).map(|w| w.id);
        let down = *lines > 0;
        let previous = self
            .steps
            .back()
            .filter(|step| step.view.pid == frame.pid)
            .and_then(|step| step.scroll.as_ref())
            .filter(|scroll| scroll.window == window);
        let mut corrected = false;
        if let Some(last) = previous {
            let reversing = last.down != down;
            if reversing && last.corrected {
                return Err(Stuck::ScrollReversal);
            }
            corrected = last.corrected || reversing;
        }
        Ok(Some(Scroll {
            window,
            down,
            corrected,
        }))
    }

    // A batch can contain intentional repeats, e.g. digits on a keypad.
    // Check before pointing or showing approval. Only retain successful steps.
    pub(crate) fn propose(&self, frame: &Frame, actions: &[Action]) -> Result<Step, Stuck> {
        let proposed = Step {
            scroll: self.next_scroll(frame, actions)?,
            view: View::from(frame),
            actions: actions.to_vec(),
        };
        if self.inert && self.steps.back().is_some_and(|last| proposed.matches(last)) {
            return Err(Stuck::Loop);
        }
        let n = self.steps.len();
        for period in 1..=n / 2 {
            let last = n - period;
            if proposed.matches(&self.steps[last])
                && (last..n).all(|i| self.steps[i].matches(&self.steps[i - period]))
            {
                return Err(Stuck::Loop);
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
            return Err(Stuck::Stalled);
        }
        Ok(proposed)
    }
    pub(crate) fn commit(&mut self, step: Step) {
        self.waiting.clear();
        self.inert = false;
        if self.steps.len() == HISTORY {
            self.steps.pop_front();
        }
        self.steps.push_back(step);
    }

    /// Only the first gestures of the last step were sent. The others are not a
    /// repetition when the model proposes them again.
    pub(super) fn cut(&mut self, sent: usize) {
        if sent > 0
            && let Some(last) = self.steps.back_mut()
        {
            last.actions.truncate(sent);
        }
    }

    #[cfg(test)]
    fn input(&mut self, frame: &Frame, actions: &[Action]) -> Result<(), Stuck> {
        let step = self.propose(frame, actions)?;
        self.commit(step);
        Ok(())
    }

    // A passive observation cannot use up the input history. Keep the
    // original reference until an actual change, including across requests.
    pub(super) fn observe(&mut self, frame: &Frame) -> crate::config::Result<bool> {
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

// Long enough for the next part of a page to show.
const STILL: Duration = Duration::from_millis(300);

/// Tells when the window in front stops changing.
#[derive(Default)]
pub(super) struct Still(Option<(View, Instant)>);
impl Still {
    /// Whether this image shows what the first one did, a moment later. Any
    /// change starts the moment again.
    pub fn reached(&mut self, frame: &Frame) -> bool {
        let view = View::from(frame);
        if let Some((known, since)) = &self.0
            && known.matches(&view)
        {
            return frame.started >= *since + STILL;
        }
        self.0 = Some((view, frame.started));
        false
    }
}

/// Whether the image after a gesture the model marked as its last can end the
/// turn: the same application keeps the foreground, no window, panel or
/// keyboard owner appeared, and the screen changed more than a caret or a
/// clock would. Anything else goes back to the planner. This never
/// authorizes an input: it only skips a request after one.
pub(crate) fn finished(planned: &Frame, after: &Frame) -> bool {
    let (before, now) = (&planned.screen, &after.screen);
    let known = |list: &[crate::action::Window], old: &[crate::action::Window]| {
        list.iter().all(|w| old.iter().any(|o| o.id == w.id))
    };
    planned.pid == after.pid
        && now.keyboard_owner == before.keyboard_owner
        && known(&now.windows, &before.windows)
        && known(&now.panels, &before.panels)
        && !View::from(planned).matches(&View::from(after))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::{Screen, Surfaces, Window};
    use image::{Rgb, RgbImage};

    fn frame(step: u8) -> Frame {
        Frame {
            number: u64::from(step),
            pid: 15,
            started: Instant::now(),
            screen: Screen {
                display: None,
                keyboard_owner: None,
                pixels: RgbImage::from_pixel(
                    120,
                    100,
                    Rgb([step.wrapping_mul(59), step.wrapping_mul(27), 0]),
                ),
                surfaces: Surfaces::Listed,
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

    fn scroll(lines: i32) -> Action {
        Action::Scroll {
            x: 60,
            y: 50,
            lines,
        }
    }

    #[test]
    fn changing_offsets_and_observations_do_not_hide_scroll_reversals() {
        let mut track = Progress::default();
        // The pointer moves between the top and bottom of the same pane.
        let down = Action::Scroll {
            x: 85,
            y: 79,
            lines: 17,
        };
        let up = Action::Scroll {
            x: 86,
            y: 39,
            lines: -12,
        };
        let again = Action::Scroll {
            x: 87,
            y: 75,
            lines: 14,
        };
        track.input(&frame(1), &[down]).unwrap();
        track.input(&frame(2), &[up]).unwrap();
        track.observe(&frame(3)).unwrap();
        for i in 4..=5 {
            assert_eq!(
                track.input(&frame(i), std::slice::from_ref(&again)),
                Err(Stuck::ScrollReversal)
            );
        }
        assert_eq!(track.steps.len(), 2);
        track.new_instruction();
        track.input(&frame(6), &[again]).unwrap();
    }

    #[test]
    fn scroll_direction_tracks_only_delivered_inputs_in_the_same_window() {
        let mut track = Progress::default();
        for i in 0..30 {
            track.input(&frame(i), &[scroll(-6)]).unwrap();
        }
        // A proposal discarded before dispatch cannot spend the correction.
        track.propose(&frame(30), &[scroll(3)]).unwrap();
        track.input(&frame(31), &[scroll(-4)]).unwrap();
        track.input(&frame(32), &[scroll(2)]).unwrap();
        assert_eq!(
            track.input(&frame(33), &[scroll(-1)]),
            Err(Stuck::ScrollReversal)
        );
        let mut other = frame(34);
        other.screen.windows[0].id += 1;
        track.input(&other, &[scroll(-1)]).unwrap();
        track.input(&other, &[scroll(1)]).unwrap();
        other.pid += 1;
        track.input(&other, &[scroll(-1)]).unwrap();
        track.input(&other, &[scroll(1)]).unwrap();
        track.input(&other, &[click(55)]).unwrap();
        track.input(&other, &[scroll(-2)]).unwrap();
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
        assert_eq!(track.input(&frame(1), &[click(49)]), Err(Stuck::Loop));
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
        assert_eq!(track.input(&frame(1), &batch), Err(Stuck::Loop));
        let mut track = Progress::default();
        for x in [20, 30, 40, 50, 60] {
            track.input(&frame(0), &[click(x)]).unwrap();
        }
        assert_eq!(track.input(&frame(0), &[click(80)]), Err(Stuck::Stalled));
    }

    #[test]
    fn an_input_without_visible_effect_is_never_sent_twice_on_the_same_screen() {
        let mut track = Progress::default();
        let save = |x| [click(x)];
        track.input(&frame(1), &save(50)).unwrap();
        track.no_reaction();
        // Neither a wait nor a point beside it makes it another input.
        track.observe(&frame(1)).unwrap();
        for x in [50, 54] {
            assert_eq!(track.input(&frame(1), &save(x)), Err(Stuck::Loop));
        }
        // It is another input elsewhere, or once the screen has changed.
        track.propose(&frame(2), &save(50)).unwrap();
        track.input(&frame(1), &save(80)).unwrap();
        // That one showed something, so the first one can follow it.
        track.input(&frame(1), &save(50)).unwrap();
    }

    #[test]
    fn the_steps_of_a_stopped_plan_are_not_a_repetition() {
        let plan = [click(50), Action::Type { text: "Ada".into() }];
        let mut track = Progress::default();
        // Only the click was sent, three times, on a field that shows nothing.
        for _ in 0..3 {
            track.input(&frame(2), &plan).unwrap();
            track.cut(1);
            track.no_reaction();
        }
        assert!(track.propose(&frame(2), &plan).is_ok());
        assert_eq!(track.input(&frame(2), &plan[..1]), Err(Stuck::Loop));
    }

    #[test]
    fn the_model_can_choose_another_way_twice_but_never_for_a_sensitive_gesture() {
        let mut track = Progress::default();
        for stuck in [Stuck::Loop, Stuck::Stalled] {
            assert!(!track.withhold(stuck, true));
            assert!(!track.withhold(Stuck::ScrollReversal, false));
            assert!(track.withhold(stuck, false));
        }
        assert!(!track.withhold(Stuck::Loop, false));
        // Gestures in between do not give more tries, but the person does.
        track.input(&frame(1), &[click(50)]).unwrap();
        assert!(!track.withhold(Stuck::Loop, false));
        track.new_instruction();
        assert!(track.withhold(Stuck::Loop, false));
    }

    #[test]
    fn a_page_that_loads_is_still_only_after_its_last_change() {
        let start = Instant::now();
        let at = |step, ms| {
            let mut frame = frame(step);
            frame.started = start + Duration::from_millis(ms);
            frame
        };
        let mut still = Still::default();
        for (step, ms, reached) in [
            (1, 0, false),
            (1, 200, false),
            (2, 299, false),
            (3, 400, false),
            (3, 699, false),
            (3, 700, true),
        ] {
            assert_eq!(still.reached(&at(step, ms)), reached, "{ms} ms");
        }
        // Another application is another screen.
        let mut other = at(3, 1100);
        other.pid += 1;
        assert!(!still.reached(&other));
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

    #[test]
    fn a_last_gesture_ends_the_turn_only_on_a_visible_change_in_the_same_app() {
        let planned = frame(1);
        assert!(finished(&planned, &frame(2)));
        // Nothing visible happened.
        assert!(!finished(&planned, &frame(1)));
        // Another application took the foreground.
        let mut other = frame(2);
        other.pid = 16;
        assert!(!finished(&planned, &other));
        // A dialog or a menu opened.
        let mut dialog = frame(2);
        dialog.screen.windows.push(Window {
            id: 2,
            ..dialog.screen.windows[0]
        });
        assert!(!finished(&planned, &dialog));
        let mut panel = frame(2);
        panel.screen.panels.push(panel.screen.windows[0]);
        assert!(!finished(&planned, &panel));
        let mut keyboard = frame(2);
        keyboard.screen.keyboard_owner = Some(16);
        assert!(!finished(&planned, &keyboard));
        // A window that closed is a change.
        let mut closed = frame(2);
        closed.screen.windows.clear();
        assert!(finished(&planned, &closed));
    }
}
