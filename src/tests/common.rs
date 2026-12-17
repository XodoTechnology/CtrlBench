//! Shared helpers for analyzers.

use crate::model::PadFrame;
use std::collections::VecDeque;

/// Iterator over a time window of pad history.
///
/// History is append-only and time-ordered, so the window bounds are found
/// by binary search: O(log n + window) instead of scanning every frame.
pub struct FrameWindow<'a> {
    history: &'a VecDeque<PadFrame>,
    next: usize,
    end: usize,
}

impl<'a> Iterator for FrameWindow<'a> {
    type Item = &'a PadFrame;

    fn next(&mut self) -> Option<Self::Item> {
        if self.next >= self.end {
            return None;
        }
        let h: &'a VecDeque<PadFrame> = self.history;
        let f = &h[self.next];
        self.next += 1;
        Some(f)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.end - self.next;
        (n, Some(n))
    }
}

impl<'a> ExactSizeIterator for FrameWindow<'a> {}

/// First index whose frame has `t_micros >= t` (lower bound).
fn lower_bound(h: &VecDeque<PadFrame>, t: u64) -> usize {
    let (mut lo, mut hi) = (0usize, h.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        if h[mid].t_micros < t {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

/// First index whose frame has `t_micros > t` (upper bound).
fn upper_bound(h: &VecDeque<PadFrame>, t: u64) -> usize {
    let (mut lo, mut hi) = (0usize, h.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        if h[mid].t_micros <= t {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

/// Iterate frames with t_micros in [t0, t1]. History is time-ordered.
pub fn frames_in<'a>(
    history: &'a VecDeque<PadFrame>,
    t0: u64,
    t1: u64,
) -> impl Iterator<Item = &'a PadFrame> + ExactSizeIterator {
    let lo = lower_bound(history, t0);
    let hi = upper_bound(history, t1).max(lo);
    FrameWindow {
        history,
        next: lo,
        end: hi,
    }
}

pub fn mean(v: &[f32]) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.iter().sum::<f32>() / v.len() as f32
}

/// Population standard deviation.
pub fn stddev(v: &[f32], m: f32) -> f32 {
    if v.len() < 2 {
        return 0.0;
    }
    let var = v.iter().map(|x| (x - m) * (x - m)).sum::<f32>() / v.len() as f32;
    var.sqrt()
}

/// Nearest-rank percentile of a sorted-ascending slice.
pub fn percentile(sorted: &[f32], p: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((p / 100.0) * (sorted.len() - 1) as f32).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// Extract one axis' values from frames in a time window.
pub fn axis_values<'a>(
    frames: impl Iterator<Item = &'a PadFrame>,
    axis: usize,
) -> Vec<f32> {
    frames.map(|f| f.axes[axis]).collect()
}

pub fn duration_secs(t0: u64, t1: u64) -> f64 {
    (t1.saturating_sub(t0)) as f64 / 1_000_000.0
}
