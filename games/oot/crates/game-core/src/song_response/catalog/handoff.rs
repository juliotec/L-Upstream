//! Find the handoff in the same complete stream the game is about to submit.
//! Work in short energy windows on the preparation thread. Never infer a
//! successful performance from the sound, and never write any of it to disk.

use std::mem::MaybeUninit;

use hos_audio_dsp::voice::Adpcm;

use super::{CHANNEL, Cues, HEADER, Wave, short, word};

type History = [[i16; 2]; 3];

impl Wave<'_> {
    fn channel(&self, ch: usize) -> Option<Vec<i16>> {
        let header = HEADER + ch * CHANNEL;
        let mut state = Adpcm {
            coefs: [0; 16],
            yn1: short(self.data, header + 70)? as i16,
            yn2: short(self.data, header + 72)? as i16,
        };
        for (i, c) in state.coefs.iter_mut().enumerate() {
            *c = short(self.data, header + 16 + 2 * i)? as i16;
        }
        let bytes = self.data.get(word(self.data, header + 52)? as usize..)?;
        let mut scratch = [MaybeUninit::uninit(); 1];
        let mut channel = Vec::with_capacity(self.frames);
        for i in 0..self.frames {
            if state.decode(&bytes[i / 14 * 8..], i % 14, &mut scratch) != 1 {
                return None;
            }
            channel.push(state.yn1);
        }
        Some(channel)
    }
}

fn peak(samples: &[i16]) -> u16 {
    samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0)
}

// Compare short windows before and after each possible attack. Scale by
// this channel's own level, ignoring floor noise on quiet recordings.
fn rises(samples: &[i16], hop: usize, delta: usize) -> Option<Vec<f64>> {
    let energy: Vec<f64> = samples
        .chunks_exact(hop)
        .map(|s| (s.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / hop as f64).sqrt())
        .collect();
    let top = energy.iter().copied().reduce(f64::max)?;
    if top == 0.0 {
        return None;
    }
    let level = |i: usize| energy[i - 3..i + 3].iter().sum::<f64>() / (top * 6.0);
    let mut scores = vec![0.0; energy.len()];
    for (i, score) in scores.iter_mut().enumerate().take(energy.len().saturating_sub(delta + 3)).skip(delta + 3) {
        let before = level(i - delta);
        let after = level(i + delta);
        *score = ((after - before) / after.max(0.16)).max(0.0) * (after / 0.2).min(1.0);
    }
    Some(scores)
}

fn stereo(left: &[i16], right: &[i16], rate: usize, last: usize) -> Option<usize> {
    let hop = (rate * 3 + 500) / 1000;
    let steps = |ms| (rate * ms + 500 * hop) / (1000 * hop);
    let (a, b) = (rises(left, hop, steps(33))?, rises(right, hop, steps(33))?);
    let score = |i: usize| (a[i] + b[i]) * 0.5;
    let start = (last + hop / 2) / hop + steps(115);
    let stop = (start + steps(2400)).min(a.len().checked_sub(steps(80))?);
    let radius = steps(65);
    let onset = (start..stop).find(|&i| score(i) > 0.4 && (i - radius..=i + radius).all(|j| score(j) <= score(i)))?;
    Some(onset * hop)
}

// A third channel in a warp response is silent through the opening. Use
// its real entrance even when a pickup in the accompaniment comes earlier.
fn entrance(voice: &[i16], rate: usize, last: usize) -> Option<usize> {
    let top = peak(voice);
    let threshold = (top / 1000).max(3);
    let at = voice.iter().position(|v| v.unsigned_abs() > threshold)?;
    (at > last + rate / 10 && at < voice.len() / 2 + rate / 20).then_some(at)
}

// Minimise discontinuity on one shared lead. Ramp only the lead, so no
// channel is faded independently and the new attack plays at full gain.
fn lead(channels: &[Vec<i16>], rate: usize, onset: usize) -> Option<(usize, usize)> {
    let lo = onset.checked_sub(rate / 20)?;
    let hi = onset.checked_sub((rate * 11 + 500) / 1000)?;
    let margin = (rate * 4 + 500) / 1000;
    let level = |i: usize| channels.iter().map(|c| c[i].unsigned_abs()).max().unwrap_or_default();
    let cost = |i: usize| {
        let first = i - margin / 2;
        let sum = (first..first + margin).map(|n| u64::from(level(n))).sum::<u64>();
        20 * margin as u64 * u64::from(level(i)) + 9 * sum
    };
    let cut = (lo + margin..hi.checked_sub(margin)?).min_by_key(|&i| cost(i))?;
    let ramp = if (cut..cut + margin).any(|i| level(i) > 20) { margin } else { 0 };
    Some((cut, ramp))
}

pub(super) fn resolve(wave: &Wave<'_>, cues: &Cues) -> Option<(usize, usize, History)> {
    let channels = (0..wave.channels).map(|i| wave.channel(i)).collect::<Option<Vec<_>>>()?;
    let last = *cues.opening.last()?;
    let onset = match channels.as_slice() {
        [a, b] => stereo(a, b, wave.rate, last)?,
        [_, _, voice] => entrance(voice, wave.rate, last)?,
        _ => return None,
    };
    let (cut, ramp) = lead(&channels, wave.rate, onset)?;
    if cut < 2 || cut >= wave.frames / 2 || cut + ramp >= onset || !cues.supports(cut, wave.rate) {
        return None;
    }
    let mut history = [[0; 2]; 3];
    for (pair, channel) in history.iter_mut().zip(channels) {
        *pair = [channel[cut - 1], channel[cut - 2]];
    }
    Some((cut, ramp, history))
}
