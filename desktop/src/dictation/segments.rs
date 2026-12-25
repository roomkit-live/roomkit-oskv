//! The order of the spoken segments: which ones continue the previous one, and
//! which ones stop it.
use super::{
    ERROR, Event,
    control::{Control, intent, retracts},
    turn::Turn,
};
use crate::config::Result;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

// The acoustic boundary can fall in the middle of a sentence. Only hold
// explicitly unfinished fragments, and only until the next nearby onset.
// Never carry an outstanding mouse motion or inference into another segment.
pub(super) const CONTINUATION: Duration = Duration::from_millis(800);
pub(super) fn join_fragment(turns: &mut VecDeque<Turn>, now: Instant) -> Result<bool> {
    while let Some(first) = turns.front_mut() {
        let Some(end) = first.ended else { break };
        let tail = first.live.text.trim_end();
        if first.discarded
            || !first.live.is_final
            || first.wait.is_some()
            || first.aim.is_some()
            || first.text().len() > 8192
            || !(tail.ends_with("...") || tail.ends_with('…'))
        {
            break;
        }
        if first.pending.is_some() || first.live.aim.is_some() {
            first.invalidate();
        }
        let Some(next) = turns.get(1) else {
            return Ok(now < end + CONTINUATION);
        };
        if next.discarded || next.started > end + CONTINUATION {
            break;
        }
        let previous = turns.pop_front().ok_or(ERROR)?;
        let next = turns.front_mut().ok_or(ERROR)?;
        previous.trace.link("continued", &next.trace);
        let prefix = previous.text();
        next.prefix = format!(
            "{} ",
            prefix.trim_end().trim_end_matches(['.', '…']).trim_end()
        );
        next.receipts = previous.receipts;
        next.progress = previous.progress;
        timing!(
            "OSKV voice · continuation gap_ms={}",
            next.started.saturating_duration_since(end).as_millis()
        );
    }
    Ok(false)
}

/// Whether a whole sentence only asks to stop.
pub(super) fn stops(text: &str) -> bool {
    intent("", text, true).is_some_and(|control| control != Control::Redirect)
}

// The decoder finishes segments in order, but the first one can still be
// waiting for a frame, a sequence of clicks or the end of a fragment.
// Give the newest instruction priority before ANY of those paths run.
pub(super) fn priority(turns: &mut VecDeque<Turn>, index: usize, busy: bool) -> Option<Event> {
    let turn = &mut turns[index];
    let was_stopping = turn.stopping;
    let running = busy || index > 0 || turn.stopped_task;
    // With nothing to stop, "arrête de lire la vidéo" is a desktop command.
    let intent = intent(&turn.prefix, &turn.live.text, turn.live.is_final)
        .filter(|c| *c != Control::Activity || running);
    let stop = intent.is_some_and(|c| c != Control::Redirect);
    turn.stopping = stop;
    let is_final = turn.live.is_final;
    let redirect = !stop && intent.is_some() && !turn.took_over && (busy || index > 0);
    // "Close the file" can go on with "once you are done". Only the whole
    // sentence replaces the task, which sends nothing until then.
    turn.redirecting = redirect && !is_final;
    if turn.redirecting || (index > 0 && retracts("", &turn.live.text)) {
        // The words said before a short pause may still move the pointer.
        turns
            .iter_mut()
            .take(index)
            .for_each(|earlier| earlier.invalidate());
    }
    let turn = &mut turns[index];
    if !stop && (!redirect || !is_final) {
        return None;
    }
    if was_stopping {
        if is_final {
            turns.remove(index);
        }
        return None;
    }
    // Every earlier segment already received its final. Keep later audio
    // and the interrupted segment's own receipts in sync with the decoder.
    turn.trace.mark(if stop { "stop" } else { "redirect" });
    turn.took_over = true;
    if stop {
        turn.invalidate();
    } else {
        // The plan prepared for the whole sentence is still checked against the
        // screen. Nothing was sent since its first words.
        turn.live.aim = None;
        turn.aim = None;
        turn.sending = None;
    }
    turn.wait = None;
    turn.live.sent = Some(Instant::now());
    if stop {
        turn.stopped_task = running;
        turn.prefix.clear();
    }
    turns.drain(..index);
    if stop && is_final {
        turns.pop_front();
    }
    Some(Event::Preempt { stop, is_final })
}
