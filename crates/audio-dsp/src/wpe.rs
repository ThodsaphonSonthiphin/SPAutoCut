//! Weighted prediction error (WPE) de-reverberation, written from the papers: T. Nakatani,
//! T. Yoshioka, K. Kinoshita, M. Miyoshi and B.-H. Juang, "Speech dereverberation based on
//! variance-normalized delayed linear prediction", IEEE TASLP 18(7), 2010; T. Yoshioka and
//! T. Nakatani, "Generalization of multi-channel linear prediction methods for blind MIMO
//! impulse response shortening", IEEE TASLP 20(10), 2012.
//!
//! In the short-time Fourier domain the late reverberation of each frequency bin is predicted
//! from the frames at least `delay` frames back (`taps` of them, every channel) and subtracted:
//!
//! ```text
//! z_t = y_t − Gᴴ ỹ_t,   ỹ_t = [y_{t−Δ}, …, y_{t−Δ−K+1}]   (K·D values for D channels)
//! G   = R⁻¹ P,  R = Σ_t ỹ_t ỹ_tᴴ / λ_t,  P = Σ_t ỹ_t y_tᴴ / λ_t
//! λ_t = mean over channels (and ±`context` frames) of |z_t|²
//! ```
//!
//! starting from λ of the observation and re-estimating it from the output `iterations` times —
//! the maximum-likelihood estimate under a time-varying Gaussian model of the dry speech. The
//! delay keeps the direct sound and the early reflections (they help intelligibility); what the
//! filter removes is the late tail that smears syllables. Every bin is independent, so the bins
//! run on scoped threads where the platform has them (one thread on the web).
//!
//! **Long audio** goes through [`WpeStream`] in blocks (`block_seconds`, cross-faded over
//! `overlap_seconds`): each block estimates its own filters (so a moving recorder's room is
//! followed) and memory stays at a block's spectrum however long the sound is.
//! [`dereverberate`] is the one-call form. Hostile settings are errors; non-finite samples are
//! silence; a bin whose correlation matrix will not factor is left as it is.

use crate::fft::Fft;

/// WPE settings. [`WpeParams::for_rate`] gives the measured defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WpeParams {
    /// STFT frame, samples: a power of two, 128–8192.
    pub frame: usize,
    /// Frame step, samples: a power of two from `frame / 8` to `frame / 2`.
    pub hop: usize,
    /// Prediction filter length per channel, frames (1–40; `taps × channels` at most 80).
    pub taps: usize,
    /// Prediction delay, frames (1–20): what arrives sooner after a sound is kept.
    pub delay: usize,
    /// Power re-estimation rounds (1–10).
    pub iterations: usize,
    /// Frames either side averaged into each power estimate (0–8).
    pub context: usize,
    /// Smallest power used as a weight, relative to the bin's mean power (1e-12–1).
    pub floor: f32,
    /// Block length for long audio, seconds (4–600).
    pub block_seconds: f64,
    /// Cross-fade between blocks, seconds (0.1 up to a third of a block).
    pub overlap_seconds: f64,
    /// Threads for the bins (0: as many as the machine has, at most 16).
    pub threads: usize,
}

impl WpeParams {
    /// The defaults for `rate`, measured at 48 kHz (crate README, "De-reverberation (WPE)"): a
    /// ≈85 ms frame (4096 samples at 44.1/48 kHz, the power of two nearest in octaves) stepped by
    /// a quarter, 10 taps (≈210 ms of the past) after a delay of 2 frames (≈43 ms of early
    /// reflections kept), 3 rounds, each power averaged with the frames either side and floored at
    /// 1 % of its bin's mean, 30 s blocks cross-faded over 2 s.
    pub fn for_rate(rate: u32) -> WpeParams {
        let target = (f64::from(rate.max(1)) * 0.0853).max(128.0);
        let frame = (1usize << (target.log2().round() as u32).clamp(7, 13)).clamp(128, 8192);
        WpeParams { frame, hop: frame / 4, taps: 10, delay: 2, iterations: 3, context: 1, floor: 1e-2, block_seconds: 30.0, overlap_seconds: 2.0, threads: 0 }
    }

    /// Check the settings for `channels` channels.
    pub fn check(&self, channels: usize) -> Result<(), WpeError> {
        let pow2 = |v: usize| v.is_power_of_two();
        if !(pow2(self.frame) && (128..=8192).contains(&self.frame)) {
            return Err(WpeError::new(format!("frame {} is not a power of two from 128 to 8192", self.frame)));
        }
        if !(pow2(self.hop) && self.hop >= self.frame / 8 && self.hop <= self.frame / 2) {
            return Err(WpeError::new(format!("hop {} is not a power of two from frame/8 to frame/2", self.hop)));
        }
        if !(1..=40).contains(&self.taps) || !(1..=20).contains(&self.delay) || !(1..=10).contains(&self.iterations) || self.context > 8 {
            return Err(WpeError::new("taps 1–40, delay 1–20, iterations 1–10 and context 0–8".to_string()));
        }
        if !(1..=MAX_CHANNELS).contains(&channels) || self.taps.saturating_mul(channels) > MAX_ORDER {
            return Err(WpeError::new(format!("{channels} channels × {} taps: at most {MAX_CHANNELS} channels and {MAX_ORDER} in all", self.taps)));
        }
        if !(self.floor.is_finite() && (1e-12..=1.0).contains(&self.floor)) {
            return Err(WpeError::new("floor is 1e-12 to 1".to_string()));
        }
        if !(self.block_seconds.is_finite() && (4.0..=600.0).contains(&self.block_seconds)) {
            return Err(WpeError::new("block_seconds is 4 to 600".to_string()));
        }
        if !(self.overlap_seconds.is_finite() && self.overlap_seconds >= 0.1 && self.overlap_seconds <= self.block_seconds / 3.0) {
            return Err(WpeError::new("overlap_seconds is 0.1 to a third of the block".to_string()));
        }
        if self.threads > 64 {
            return Err(WpeError::new("threads is 0 to 64".to_string()));
        }
        Ok(())
    }
}

/// Most channels processed together.
pub const MAX_CHANNELS: usize = 8;
/// Largest prediction order (taps × channels).
pub const MAX_ORDER: usize = 80;

/// What went wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WpeError(pub String);

impl WpeError {
    fn new(s: String) -> Self {
        WpeError(s)
    }
}

impl std::fmt::Display for WpeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WPE: {}", self.0)
    }
}

impl std::error::Error for WpeError {}

/// De-reverberate planar audio (all channels the same length) at `rate`: the output has the
/// input's length and is time-aligned with it. Long audio is processed in blocks.
pub fn dereverberate(input: &[&[f32]], rate: u32, p: &WpeParams) -> Result<Vec<Vec<f32>>, WpeError> {
    let mut s = WpeStream::new(rate, input.len(), *p)?;
    let len = input.iter().map(|c| c.len()).min().unwrap_or(0);
    let mut out: Vec<Vec<f32>> = vec![Vec::new(); input.len()];
    for o in &mut out {
        o.try_reserve_exact(len).map_err(|_| WpeError::new("out of memory".into()))?;
    }
    let mut append = |piece: Vec<Vec<f32>>| {
        for (o, p) in out.iter_mut().zip(piece) {
            o.extend_from_slice(&p);
        }
    };
    append(s.push(input)?);
    append(s.finish()?);
    Ok(out)
}

/// Block-wise WPE over a stream: [`WpeStream::push`] input of any length, get the output that
/// is final; [`WpeStream::finish`] gives the rest. The output, concatenated, is the input's
/// length and does not depend on how the input was cut.
pub struct WpeStream {
    p: WpeParams,
    channels: usize,
    block: usize,
    overlap: usize,
    /// Input from the current block's start.
    pending: Vec<Vec<f32>>,
    /// The previous block's output over the overlap, already faded out.
    tail: Vec<Vec<f32>>,
    plan: Plan,
}

impl WpeStream {
    pub fn new(rate: u32, channels: usize, p: WpeParams) -> Result<WpeStream, WpeError> {
        p.check(channels)?;
        if !(8_000..=192_000).contains(&rate) {
            return Err(WpeError::new(format!("sample rate {rate} is not 8–192 kHz")));
        }
        let fs = f64::from(rate);
        let block = ((p.block_seconds * fs) as usize).max(4 * p.frame);
        let overlap = ((p.overlap_seconds * fs) as usize).clamp(p.frame, block / 3);
        Ok(WpeStream { p, channels, block, overlap, pending: vec![Vec::new(); channels], tail: Vec::new(), plan: Plan::new(p.frame, p.hop) })
    }

    /// Feed planar input (missing channels are silence; extra ones are ignored); returns the
    /// output that is final (whole blocks, less the overlap the next block fades into).
    pub fn push(&mut self, input: &[&[f32]]) -> Result<Vec<Vec<f32>>, WpeError> {
        let len = input.iter().map(|c| c.len()).min().unwrap_or(0);
        for (c, pend) in self.pending.iter_mut().enumerate() {
            pend.try_reserve(len).map_err(|_| WpeError::new("out of memory".into()))?;
            match input.get(c) {
                Some(x) => pend.extend(x.iter().take(len).map(|v| if v.is_finite() { *v } else { 0.0 })),
                None => pend.resize(pend.len() + len, 0.0),
            }
        }
        let mut out: Vec<Vec<f32>> = vec![Vec::new(); self.channels];
        while self.pending.first().map_or(0, Vec::len) >= self.block {
            let seg: Vec<&[f32]> = self.pending.iter().map(|c| &c[..self.block]).collect();
            let y = wpe_segment(&seg, &self.p, &self.plan)?;
            let keep = self.block - self.overlap;
            for (c, yc) in y.iter().enumerate() {
                let mut piece = yc[..keep].to_vec();
                self.fade_in(c, &mut piece);
                out[c].extend_from_slice(&piece);
            }
            self.tail = y.iter().map(|yc| yc[keep..].iter().enumerate().map(|(i, v)| v * fade(i, self.overlap, false)).collect()).collect();
            for pend in &mut self.pending {
                pend.drain(..keep);
            }
        }
        Ok(out)
    }

    /// The rest of the output.
    pub fn finish(mut self) -> Result<Vec<Vec<f32>>, WpeError> {
        let r = self.pending.first().map_or(0, Vec::len);
        if r == 0 {
            return Ok(vec![Vec::new(); self.channels]);
        }
        let seg: Vec<&[f32]> = self.pending.iter().map(Vec::as_slice).collect();
        let y = wpe_segment(&seg, &self.p, &self.plan)?;
        let mut out = Vec::with_capacity(self.channels);
        for (c, mut yc) in y.into_iter().enumerate() {
            self.fade_in(c, &mut yc);
            out.push(yc);
        }
        self.tail.clear();
        Ok(out)
    }

    /// Fade the start of a block's output in and add the previous block's faded tail.
    fn fade_in(&self, c: usize, piece: &mut [f32]) {
        let Some(t) = self.tail.get(c) else { return };
        for (i, (v, tv)) in piece.iter_mut().zip(t).enumerate() {
            *v = *v * fade(i, self.overlap, true) + tv;
        }
    }

    /// Output samples held back so far (the latency of the stream, at most a block).
    pub fn pending(&self) -> usize {
        self.pending.first().map_or(0, Vec::len)
    }
}

/// Raised-cosine cross-fade weight at `i` of `n` (in or out; the two sum to one).
fn fade(i: usize, n: usize, fade_in: bool) -> f32 {
    let x = (i as f64 + 0.5) / n.max(1) as f64;
    let w = (0.5 - 0.5 * (std::f64::consts::PI * x.clamp(0.0, 1.0)).cos()) as f32;
    if fade_in { w } else { 1.0 - w }
}

/// The STFT: √(periodic Hann) analysis and synthesis windows and their overlap normaliser.
struct Plan {
    n: usize,
    hop: usize,
    fft: Fft,
    win: Vec<f32>,
    /// Σ of analysis × synthesis window over the frames covering each sample (per hop phase).
    norm: Vec<f32>,
}

impl Plan {
    fn new(n: usize, hop: usize) -> Plan {
        let win: Vec<f32> = (0..n).map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos()).sqrt() as f32).collect();
        let norm = (0..hop).map(|i| (0..n / hop).map(|k| win[i + k * hop] * win[i + k * hop]).sum::<f32>().max(1e-6)).collect();
        Plan { n, hop, fft: Fft::new(n), win, norm }
    }

    fn frames(&self, len: usize) -> usize {
        (len + self.n - self.hop).div_ceil(self.hop)
    }

    /// The first sample of frame `m` (may be negative: the signal is padded with silence).
    fn start(&self, m: usize) -> isize {
        (m * self.hop) as isize - (self.n - self.hop) as isize
    }
}

type C32 = [f32; 2];
type C64 = [f64; 2];

/// WPE over one segment held in memory.
fn wpe_segment(seg: &[&[f32]], p: &WpeParams, plan: &Plan) -> Result<Vec<Vec<f32>>, WpeError> {
    let d = seg.len();
    let len = seg.iter().map(|c| c.len()).min().unwrap_or(0);
    if len == 0 || d == 0 {
        return Ok(vec![vec![0.0; len]; d]);
    }
    let m = plan.frames(len);
    let bins = plan.n / 2 + 1;
    let cells = bins.checked_mul(d).and_then(|v| v.checked_mul(m)).ok_or_else(|| WpeError::new("segment too long".into()))?;
    if cells > 1 << 30 {
        return Err(WpeError::new("segment too long".into()));
    }
    // analysis: spec[bin][c·m + t]
    let mut spec: Vec<Vec<C32>> = Vec::new();
    spec.try_reserve_exact(bins).map_err(|_| WpeError::new("out of memory".into()))?;
    for _ in 0..bins {
        let mut v = Vec::new();
        v.try_reserve_exact(d * m).map_err(|_| WpeError::new("out of memory".into()))?;
        v.resize(d * m, [0.0; 2]);
        spec.push(v);
    }
    stft(seg, len, m, plan, &mut spec);
    // the bins, side by side
    let mut out: Vec<Vec<C32>> = spec.iter().map(|v| vec![[0.0; 2]; v.len()]).collect();
    let threads = thread_count(p.threads, bins);
    run_bins(&spec, &mut out, d, m, p, threads);
    drop(spec);
    // DC and Nyquist are real
    for k in [0, bins - 1] {
        if let Some(b) = out.get_mut(k) {
            b.iter_mut().for_each(|v| v[1] = 0.0);
        }
    }
    Ok(istft(&out, d, len, m, plan))
}

fn thread_count(asked: usize, bins: usize) -> usize {
    let have = std::thread::available_parallelism().map_or(1, |n| n.get());
    let want = if asked == 0 { have.min(16) } else { asked.min(have.max(1)) };
    want.clamp(1, (bins / 8).max(1))
}

fn run_bins(spec: &[Vec<C32>], out: &mut [Vec<C32>], d: usize, m: usize, p: &WpeParams, threads: usize) {
    let serial = |spec: &[Vec<C32>], out: &mut [Vec<C32>]| {
        let mut w = BinWork::new(d, m, p);
        for (y, z) in spec.iter().zip(out.iter_mut()) {
            process_bin(y, z, d, m, p, &mut w);
        }
    };
    if threads <= 1 {
        serial(spec, out);
        return;
    }
    let per = spec.len().div_ceil(threads).max(1);
    let (spawn_failed, join_failed) = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        let mut spawn_failed = false;
        let mut shares = spec.chunks(per).zip(out.chunks_mut(per));
        let first = shares.next();
        for (a, oa) in shares {
            match std::thread::Builder::new().name("wpe".into()).spawn_scoped(scope, move || serial(a, oa)) {
                Ok(h) => handles.push(h),
                Err(_) => spawn_failed = true,
            }
        }
        // this thread does the first share
        if let Some((a, oa)) = first {
            serial(a, oa);
        }
        let join_failed = handles.into_iter().fold(false, |f, h| f | h.join().is_err());
        (spawn_failed, join_failed)
    });
    if join_failed {
        // a worker failed: leave the signal as it is rather than half-processed
        for (y, z) in spec.iter().zip(out.iter_mut()) {
            z.copy_from_slice(y);
        }
    } else if spawn_failed {
        // a share no thread took: do it all here
        serial(spec, out);
    }
}

/// Analysis of every channel into `spec[bin][c·m + t]`, two frames per complex FFT.
fn stft(seg: &[&[f32]], len: usize, m: usize, plan: &Plan, spec: &mut [Vec<C32>]) {
    let n = plan.n;
    let (mut re, mut im) = (vec![0f32; n], vec![0f32; n]);
    for (c, x) in seg.iter().enumerate() {
        let mut t = 0;
        while t < m {
            for (slot, frame) in [(&mut re, t), (&mut im, t + 1)] {
                let s = plan.start(frame);
                for (i, v) in slot.iter_mut().enumerate() {
                    let at = s + i as isize;
                    *v = if frame < m && at >= 0 && (at as usize) < len { x[at as usize] * plan.win[i] } else { 0.0 };
                }
            }
            plan.fft.forward(&mut re, &mut im);
            for (k, b) in spec.iter_mut().enumerate() {
                let j = (n - k) % n;
                let x1 = [(re[k] + re[j]) * 0.5, (im[k] - im[j]) * 0.5];
                let x2 = [(im[k] + im[j]) * 0.5, -(re[k] - re[j]) * 0.5];
                b[c * m + t] = x1;
                if t + 1 < m {
                    b[c * m + t + 1] = x2;
                }
            }
            t += 2;
        }
    }
}

/// Synthesis back to `len` samples per channel.
fn istft(spec: &[Vec<C32>], d: usize, len: usize, m: usize, plan: &Plan) -> Vec<Vec<f32>> {
    let n = plan.n;
    let pad = n - plan.hop;
    let (mut re, mut im) = (vec![0f32; n], vec![0f32; n]);
    let mut out = Vec::with_capacity(d);
    for c in 0..d {
        let mut acc = vec![0f32; len + pad + n];
        let mut t = 0;
        while t < m {
            for k in 0..n {
                let (kk, conj) = if k <= n / 2 { (k, false) } else { (n - k, true) };
                let b = &spec[kk];
                let x1 = b[c * m + t];
                let x2 = if t + 1 < m { b[c * m + t + 1] } else { [0.0; 2] };
                let (x1, x2) = if conj { ([x1[0], -x1[1]], [x2[0], -x2[1]]) } else { (x1, x2) };
                re[k] = x1[0] - x2[1];
                im[k] = x1[1] + x2[0];
            }
            plan.fft.inverse(&mut re, &mut im);
            let scale = 1.0 / n as f32;
            for (frame, buf) in [(t, &re), (t + 1, &im)] {
                if frame >= m {
                    continue;
                }
                let s = (plan.start(frame) + pad as isize) as usize;
                for (i, v) in buf.iter().enumerate() {
                    acc[s + i] += v * scale * plan.win[i];
                }
            }
            t += 2;
        }
        let y: Vec<f32> = (0..len).map(|i| acc[i + pad] / plan.norm[i % plan.hop]).collect();
        out.push(y);
    }
    out
}

/// Scratch for one bin's solve.
struct BinWork {
    lambda: Vec<f32>,
    pw: Vec<f32>,
    r: Vec<C64>,
    l: Vec<C64>,
    pm: Vec<C64>,
    g: Vec<C64>,
    x: Vec<C64>,
}

impl BinWork {
    fn new(d: usize, m: usize, p: &WpeParams) -> BinWork {
        let nx = p.taps * d;
        BinWork {
            lambda: vec![0.0; m],
            pw: vec![0.0; m],
            r: vec![[0.0; 2]; nx * nx],
            l: vec![[0.0; 2]; nx * nx],
            pm: vec![[0.0; 2]; nx * d],
            g: vec![[0.0; 2]; nx * d],
            x: vec![[0.0; 2]; nx],
        }
    }
}

/// λ_t: the channels' mean power, averaged over ±`context` frames, floored.
fn power(z: &[C32], d: usize, m: usize, p: &WpeParams, w: &mut BinWork) -> f32 {
    for t in 0..m {
        let mut s = 0.0f32;
        for c in 0..d {
            let v = z[c * m + t];
            s += v[0] * v[0] + v[1] * v[1];
        }
        w.pw[t] = s / d as f32;
    }
    let mean = w.pw.iter().map(|v| f64::from(*v)).sum::<f64>() / m.max(1) as f64;
    let floor = ((mean * f64::from(p.floor)) as f32).max(1e-30);
    let ctx = p.context;
    if ctx == 0 {
        for (l, v) in w.lambda.iter_mut().zip(&w.pw) {
            *l = v.max(floor);
        }
    } else {
        // running sum over the window
        let mut acc = 0.0f64;
        let (mut a, mut b) = (0usize, 0usize);
        for t in 0..m {
            let lo = t.saturating_sub(ctx);
            let hi = (t + ctx + 1).min(m);
            while b < hi {
                acc += f64::from(w.pw[b]);
                b += 1;
            }
            while a < lo {
                acc -= f64::from(w.pw[a]);
                a += 1;
            }
            w.lambda[t] = ((acc / (hi - lo) as f64) as f32).max(floor);
        }
    }
    mean as f32
}

/// WPE of one bin: `y` and `z` hold `d` channels of `m` frames each (`c·m + t`).
fn process_bin(y: &[C32], z: &mut [C32], d: usize, m: usize, p: &WpeParams, w: &mut BinWork) {
    z.copy_from_slice(y);
    let (taps, delay) = (p.taps, p.delay);
    let nx = taps * d;
    if m <= delay || power(z, d, m, p, w) <= 0.0 {
        return;
    }
    for it in 0..p.iterations {
        if it > 0 && power(z, d, m, p, w) <= 0.0 {
            return;
        }
        w.r.iter_mut().for_each(|v| *v = [0.0; 2]);
        w.pm.iter_mut().for_each(|v| *v = [0.0; 2]);
        for t in delay..m {
            let wt = 1.0 / f64::from(w.lambda[t]);
            fill_x(y, d, m, t, taps, delay, &mut w.x);
            // R += wt·x·xᴴ (upper triangle), P += wt·x·y_tᴴ
            for a in 0..nx {
                let xa = w.x[a];
                if xa[0] == 0.0 && xa[1] == 0.0 {
                    continue;
                }
                let (ar, ai) = (xa[0] * wt, xa[1] * wt);
                let row = &mut w.r[a * nx..(a + 1) * nx];
                for (rb, xb) in row[a..].iter_mut().zip(&w.x[a..]) {
                    rb[0] += ar * xb[0] + ai * xb[1];
                    rb[1] += ai * xb[0] - ar * xb[1];
                }
                for c in 0..d {
                    let yv = y[c * m + t];
                    let (br, bi) = (f64::from(yv[0]), f64::from(yv[1]));
                    let pv = &mut w.pm[a * d + c];
                    pv[0] += ar * br + ai * bi;
                    pv[1] += ai * br - ar * bi;
                }
            }
        }
        if !solve(&mut w.r, &mut w.l, &w.pm, &mut w.g, nx, d) {
            z.copy_from_slice(y);
            return;
        }
        // z_t = y_t − Gᴴ x_t
        for t in 0..m {
            if t < delay {
                for c in 0..d {
                    z[c * m + t] = y[c * m + t];
                }
                continue;
            }
            fill_x(y, d, m, t, taps, delay, &mut w.x);
            for c in 0..d {
                let (mut sr, mut si) = (0.0f64, 0.0f64);
                for (j, xj) in w.x.iter().enumerate() {
                    let gj = w.g[j * d + c];
                    // conj(g)·x
                    sr += gj[0] * xj[0] + gj[1] * xj[1];
                    si += gj[0] * xj[1] - gj[1] * xj[0];
                }
                let yv = y[c * m + t];
                z[c * m + t] = [(f64::from(yv[0]) - sr) as f32, (f64::from(yv[1]) - si) as f32];
            }
        }
    }
}

/// x_t: the delayed frames of every channel (zeros before the start).
#[inline]
fn fill_x(y: &[C32], d: usize, m: usize, t: usize, taps: usize, delay: usize, x: &mut [C64]) {
    for k in 0..taps {
        let back = delay + k;
        for c in 0..d {
            x[k * d + c] = if t >= back {
                let v = y[c * m + t - back];
                [f64::from(v[0]), f64::from(v[1])]
            } else {
                [0.0; 2]
            };
        }
    }
}

/// G = R⁻¹ P by Cholesky (`R` Hermitian, upper triangle filled), with diagonal loading raised
/// until it factors. False when it never does.
fn solve(r: &mut [C64], l: &mut [C64], pm: &[C64], g: &mut [C64], n: usize, d: usize) -> bool {
    let trace: f64 = (0..n).map(|i| r[i * n + i][0]).sum();
    if !(trace.is_finite() && trace > 0.0) {
        return false;
    }
    let mut load = 1e-9 * trace / n as f64;
    for _ in 0..6 {
        if cholesky(r, l, n, load) {
            // forward L u = P, back Lᴴ g = u (column by column)
            for c in 0..d {
                for i in 0..n {
                    let mut s = pm[i * d + c];
                    for k in 0..i {
                        let (a, b) = (l[i * n + k], g[k * d + c]);
                        s[0] -= a[0] * b[0] - a[1] * b[1];
                        s[1] -= a[0] * b[1] + a[1] * b[0];
                    }
                    let dii = l[i * n + i][0];
                    g[i * d + c] = [s[0] / dii, s[1] / dii];
                }
                for i in (0..n).rev() {
                    let mut s = g[i * d + c];
                    for k in i + 1..n {
                        // (Lᴴ)[i][k] = conj(L[k][i])
                        let (a, b) = (l[k * n + i], g[k * d + c]);
                        s[0] -= a[0] * b[0] + a[1] * b[1];
                        s[1] -= a[0] * b[1] - a[1] * b[0];
                    }
                    let dii = l[i * n + i][0];
                    g[i * d + c] = [s[0] / dii, s[1] / dii];
                }
            }
            return g.iter().all(|v| v[0].is_finite() && v[1].is_finite());
        }
        load *= 1000.0;
    }
    false
}

/// Lower-triangular L with L·Lᴴ = R + load·I (R's upper triangle). False when not positive.
fn cholesky(r: &[C64], l: &mut [C64], n: usize, load: f64) -> bool {
    l.iter_mut().for_each(|v| *v = [0.0; 2]);
    for j in 0..n {
        let mut s = r[j * n + j][0] + load;
        for k in 0..j {
            let v = l[j * n + k];
            s -= v[0] * v[0] + v[1] * v[1];
        }
        if !(s.is_finite() && s > 1e-300) {
            return false;
        }
        let djj = s.sqrt();
        l[j * n + j] = [djj, 0.0];
        for i in j + 1..n {
            // A[i][j] = conj(R[j][i])
            let a = r[j * n + i];
            let mut v = [a[0], -a[1]];
            for k in 0..j {
                // L[i][k]·conj(L[j][k])
                let (p, q) = (l[i * n + k], l[j * n + k]);
                v[0] -= p[0] * q[0] + p[1] * q[1];
                v[1] -= p[1] * q[0] - p[0] * q[1];
            }
            l[i * n + j] = [v[0] / djj, v[1] / djj];
        }
    }
    true
}

#[cfg(test)]
#[path = "wpe_tests.rs"]
mod tests;
