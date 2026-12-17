//! Button and trigger coverage test: verifies every input registers.

use super::common::*;
use super::Verdict;
use crate::model::{A_LT, A_RT, BUTTON_COUNT, BUTTON_NAMES, PadCaps, PadFrame};
use serde::Serialize;
use std::collections::VecDeque;

/// Analog trigger "fully pressed" threshold.
const TRIGGER_FULL: f32 = 0.90;
/// A state run shorter than this counts toward chatter suspicion.
const CHATTY_PULSE_US: u64 = 15_000;
/// Number of suspiciously short runs that flags a button as chatty.
const CHATTY_MIN_SHORT: u32 = 3;

#[derive(Clone, Debug, Serialize)]
pub struct ButtonResult {
    pub name: String,
    /// False when the pad does not expose this input at all.
    pub present: bool,
    pub pressed: bool,
    /// Microseconds (test-relative) of first press, if any.
    pub first_press_micros: Option<u64>,
    /// Total press/release transitions seen.
    pub transitions: u32,
    /// Completed state runs shorter than CHATTY_PULSE_US (switch bounce).
    pub short_pulses: u32,
    /// True when the button shows chatter-like behavior.
    pub chatter: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct TriggerResult {
    pub name: &'static str,
    /// False when the pad has no analog axis for this trigger.
    pub present: bool,
    /// Max analog value seen, 0..1.
    pub max_value: f32,
    pub reached_full: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ButtonsReport {
    pub buttons: Vec<ButtonResult>,
    pub triggers: Vec<TriggerResult>,
    pub tested_count: usize,
    pub total_count: usize,
    /// Names of inputs showing chatter-like bounce.
    pub chatty_inputs: Vec<String>,
    pub verdict: Verdict,
    pub sample_count: usize,
    pub duration_secs: f64,
}

/// Presence flags per tracked button; all-present when caps are unknown.
fn button_presence(caps: Option<&PadCaps>) -> [bool; BUTTON_COUNT] {
    caps.map(|c| c.buttons).unwrap_or([true; BUTTON_COUNT])
}

fn trigger_presence(caps: Option<&PadCaps>) -> [bool; 2] {
    caps.map(|c| c.triggers).unwrap_or([true; 2])
}

pub fn analyze_buttons(
    history: &VecDeque<PadFrame>,
    t0: u64,
    t1: u64,
    caps: Option<&PadCaps>,
) -> ButtonsReport {
    let frames: Vec<&PadFrame> = frames_in(history, t0, t1).collect();

    let mut pressed = [false; BUTTON_COUNT];
    let mut first_press = [None::<u64>; BUTTON_COUNT];
    let mut prev = [false; BUTTON_COUNT];
    let mut run_start = [0u64; BUTTON_COUNT];
    let mut transitions = [0u32; BUTTON_COUNT];
    let mut short_pulses = [0u32; BUTTON_COUNT];
    let mut lt_max = 0.0f32;
    let mut rt_max = 0.0f32;

    for f in &frames {
        for (i, &b) in f.buttons.iter().enumerate() {
            if b != prev[i] {
                transitions[i] += 1;
                // The run that just ended: short runs in either state
                // are bounce signatures.
                let dur = f.t_micros.saturating_sub(run_start[i]);
                if dur < CHATTY_PULSE_US && transitions[i] > 1 {
                    short_pulses[i] += 1;
                }
                run_start[i] = f.t_micros;
                prev[i] = b;
                if b && first_press[i].is_none() {
                    first_press[i] = Some(f.t_micros.saturating_sub(t0));
                }
            }
            if b {
                pressed[i] = true;
                if first_press[i].is_none() {
                    first_press[i] = Some(f.t_micros.saturating_sub(t0));
                }
            }
        }
        lt_max = lt_max.max(f.axes[A_LT]);
        rt_max = rt_max.max(f.axes[A_RT]);
    }

    let btn_present = button_presence(caps);
    let trg_present = trigger_presence(caps);

    let buttons: Vec<ButtonResult> = BUTTON_NAMES
        .iter()
        .enumerate()
        .map(|(i, &name)| ButtonResult {
            name: name.to_string(),
            present: btn_present[i],
            pressed: pressed[i],
            first_press_micros: first_press[i],
            transitions: transitions[i],
            short_pulses: short_pulses[i],
            chatter: short_pulses[i] >= CHATTY_MIN_SHORT,
        })
        .collect();

    let chatty_inputs: Vec<String> = buttons
        .iter()
        .filter(|b| b.present && b.chatter)
        .map(|b| b.name.clone())
        .collect();

    let triggers = vec![
        TriggerResult {
            name: "L2 analog",
            present: trg_present[0],
            max_value: lt_max,
            reached_full: lt_max >= TRIGGER_FULL,
        },
        TriggerResult {
            name: "R2 analog",
            present: trg_present[1],
            max_value: rt_max,
            reached_full: rt_max >= TRIGGER_FULL,
        },
    ];

    // Only inputs the pad actually has count toward the score.
    let tested = buttons.iter().filter(|b| b.present && b.pressed).count()
        + triggers.iter().filter(|t| t.present && t.reached_full).count();
    let total = buttons.iter().filter(|b| b.present).count()
        + triggers.iter().filter(|t| t.present).count();

    // All inputs fired, but bounce on any of them is a hardware defect:
    // cap the verdict at Warn so it does not read as a clean pass.
    let verdict = if frames.len() < 10 || total == 0 {
        Verdict::Incomplete
    } else if tested == total && chatty_inputs.is_empty() {
        Verdict::Pass
    } else if tested == total {
        Verdict::Warn
    } else if tested * 2 >= total {
        Verdict::Warn
    } else {
        Verdict::Fail
    };

    ButtonsReport {
        buttons,
        triggers,
        tested_count: tested,
        total_count: total,
        chatty_inputs,
        verdict,
        sample_count: frames.len(),
        duration_secs: duration_secs(t0, t1),
    }
}

/// Live progress for the UI: (tested, total, untested button names).
pub fn live_progress(
    history: &VecDeque<PadFrame>,
    t0: u64,
    t1: u64,
    caps: Option<&PadCaps>,
) -> (usize, usize, Vec<String>, f32, f32) {
    let btn_present = button_presence(caps);
    let trg_present = trigger_presence(caps);
    let mut pressed = [false; BUTTON_COUNT];
    let mut lt_max = 0.0f32;
    let mut rt_max = 0.0f32;
    for f in frames_in(history, t0, t1) {
        for (i, &b) in f.buttons.iter().enumerate() {
            pressed[i] |= b;
        }
        lt_max = lt_max.max(f.axes[A_LT]);
        rt_max = rt_max.max(f.axes[A_RT]);
    }
    let mut untested: Vec<String> = BUTTON_NAMES
        .iter()
        .enumerate()
        .filter(|(i, _)| btn_present[*i] && !pressed[*i])
        .map(|(_, &n)| n.to_string())
        .collect();
    if trg_present[0] && lt_max < TRIGGER_FULL {
        untested.push("L2 analog".into());
    }
    if trg_present[1] && rt_max < TRIGGER_FULL {
        untested.push("R2 analog".into());
    }
    let total = btn_present.iter().filter(|&&p| p).count()
        + trg_present.iter().filter(|&&p| p).count();
    let tested = total - untested.len();
    (tested, total, untested, lt_max, rt_max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{A_LT, A_RT, BUTTON_COUNT};

    fn hist_with(frames: &[(u64, [bool; BUTTON_COUNT], f32, f32)]) -> VecDeque<PadFrame> {
        frames
            .iter()
            .map(|&(t, buttons, lt, rt)| PadFrame {
                t_micros: t,
                axes: {
                    let mut a = [0.0; crate::model::AXIS_COUNT];
                    a[A_LT] = lt;
                    a[A_RT] = rt;
                    a
                },
                buttons,
            })
            .collect()
    }

    #[test]
    fn absent_buttons_not_required() {
        // Pad exposes everything except C, Z and the analog triggers.
        let mut caps = PadCaps {
            buttons: [true; BUTTON_COUNT],
            triggers: [false, false],
        };
        caps.buttons[4] = false; // C
        caps.buttons[5] = false; // Z

        let mut pressed = [false; BUTTON_COUNT];
        for i in [0usize, 1, 2, 3, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18] {
            pressed[i] = true;
        }
        let frames: Vec<_> = (0..20u64)
            .map(|i| (i * 4000, pressed, 0.0, 0.0))
            .collect();
        let h = hist_with(&frames);
        let r = analyze_buttons(&h, 0, 80_000, Some(&caps));
        // 17 buttons present + 0 triggers = 17 total, all pressed.
        assert_eq!(r.total_count, 17);
        assert_eq!(r.tested_count, 17);
        assert_eq!(r.verdict, Verdict::Pass);
        assert!(r.buttons[4].present == false && !r.buttons[4].pressed);
    }

    #[test]
    fn no_caps_requires_everything() {
        let h = hist_with(&[(0, [false; BUTTON_COUNT], 0.0, 0.0)]);
        let r = analyze_buttons(&h, 0, 4000, None);
        assert_eq!(r.total_count, BUTTON_COUNT + 2);
    }

    #[test]
    fn chattering_button_flagged() {
        // Every input covered; button 0 additionally toggles every frame
        // for a stretch, producing a burst of 4ms state runs.
        let mut frames = Vec::new();
        for i in 0..200u64 {
            let mut b = [true; BUTTON_COUNT];
            if (100..140).contains(&i) {
                b[0] = i % 2 == 0;
            }
            frames.push((i * 4000, b, 0.95, 0.95));
        }
        let h = hist_with(&frames);
        let r = analyze_buttons(&h, 0, 800_000, None);
        let b0 = &r.buttons[0];
        assert!(b0.chatter, "expected chatter on button 0");
        assert!(b0.short_pulses >= CHATTY_MIN_SHORT);
        assert!(r.chatty_inputs.iter().any(|n| n == "South (A/Cross)"));
        // Everything fired, but bounce caps the verdict at Warn.
        assert_eq!(r.tested_count, r.total_count);
        assert_eq!(r.verdict, Verdict::Warn);
    }

    #[test]
    fn steady_press_not_chatty() {
        let frames: Vec<_> = (0..100u64)
            .map(|i| (i * 4000, [true; BUTTON_COUNT], 0.95, 0.95))
            .collect();
        let h = hist_with(&frames);
        let r = analyze_buttons(&h, 0, 400_000, None);
        assert!(!r.buttons[0].chatter);
        assert_eq!(r.verdict, Verdict::Pass);
    }
}
