//! Dependency-free SVG plots of I/Q captures and time series.
//!
//! Every function builds the document as a string with fixed-precision number
//! formatting, so output is byte-identical across runs. Non-finite values never
//! reach the document: degenerate input yields an empty plot instead.

use std::f64::consts::PI;
use std::fmt::Write as _;

use crate::{IqCaptureOut, IqSampleOut, Result, SimError};

/// Largest accepted FFT length (2^20 bins).
const MAX_FFT_LEN: usize = 1 << 20;
/// Power reported for empty bins, in dB.
const DB_FLOOR: f64 = -200.0;
/// Spectrum polylines are peak-decimated to at most this many points.
const MAX_SPECTRUM_POINTS: usize = 2048;

const MARGIN_LEFT: f64 = 70.0;
const MARGIN_RIGHT: f64 = 20.0;
const MARGIN_TOP: f64 = 48.0;
const MARGIN_BOTTOM: f64 = 50.0;
const WIDTH: f64 = 640.0;
const HEIGHT: f64 = 400.0;

/// Escapes text for use in XML character data and double-quoted attributes.
pub(crate) fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // Characters outside the XML 1.0 `Char` production would make the
            // document ill-formed; show the replacement character instead.
            '\u{0}'..='\u{8}'
            | '\u{b}'
            | '\u{c}'
            | '\u{e}'..='\u{1f}'
            | '\u{fffe}'
            | '\u{ffff}' => out.push('\u{fffd}'),
            _ => out.push(c),
        }
    }
    out
}

/// Fixed two-decimal number; non-finite values and negative zero print as `0.00`.
fn f2(value: f64) -> String {
    let text = if value.is_finite() {
        format!("{value:.2}")
    } else {
        "0.00".to_string()
    };
    if text == "-0.00" {
        "0.00".to_string()
    } else {
        text
    }
}

/// Returns a finite, strictly increasing range, widening degenerate input.
fn sane_range(lo: f64, hi: f64) -> (f64, f64) {
    if !lo.is_finite() || !hi.is_finite() {
        return (0.0, 1.0);
    }
    let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    let scale = lo.abs().max(hi.abs()).max(1.0);
    if hi - lo > 1e-12 * scale {
        (lo, hi)
    } else {
        let pad = (scale * 0.05).max(1.0);
        (lo - pad, hi + pad)
    }
}

/// Tick positions and the label format shared by all ticks of one axis.
struct Ticks {
    values: Vec<f64>,
    divisor: f64,
    suffix: &'static str,
    decimals: usize,
}

impl Ticks {
    fn new(lo: f64, hi: f64) -> Self {
        let (lo, hi) = sane_range(lo, hi);
        let raw = (hi - lo) / 5.0;
        let magnitude = 10f64.powf(raw.log10().floor());
        let normalized = raw / magnitude;
        let step = magnitude
            * if normalized <= 1.0 {
                1.0
            } else if normalized <= 2.0 {
                2.0
            } else if normalized <= 5.0 {
                5.0
            } else {
                10.0
            };
        let mut values = Vec::new();
        let mut k = (lo / step).ceil();
        while k * step <= hi + step * 1e-9 && values.len() < 50 {
            values.push(k * step);
            k += 1.0;
        }
        let biggest = lo.abs().max(hi.abs());
        let (divisor, suffix) = if biggest >= 1e9 {
            (1e9, "G")
        } else if biggest >= 1e6 {
            (1e6, "M")
        } else if biggest >= 1e3 {
            (1e3, "k")
        } else {
            (1.0, "")
        };
        let scaled_step = step / divisor;
        let decimals = if scaled_step >= 1.0 {
            0
        } else {
            (-scaled_step.log10()).ceil().clamp(0.0, 9.0) as usize
        };
        Self {
            values,
            divisor,
            suffix,
            decimals,
        }
    }

    fn label(&self, value: f64) -> String {
        let text = format!("{:.*}", self.decimals, value / self.divisor);
        let text = if text
            .trim_start_matches('-')
            .chars()
            .all(|c| c == '0' || c == '.')
        {
            text.trim_start_matches('-').to_string()
        } else {
            text
        };
        format!("{text}{}", self.suffix)
    }
}

/// An SVG document with titled axes; data is added through [`Plot::mark`].
struct Plot {
    out: String,
    left: f64,
    top: f64,
    width: f64,
    height: f64,
    x_range: (f64, f64),
    y_range: (f64, f64),
    y_down: bool,
}

impl Plot {
    #[allow(clippy::too_many_arguments)]
    fn new(
        total_w: f64,
        total_h: f64,
        title: &str,
        x_label: &str,
        y_label: &str,
        x_range: (f64, f64),
        y_range: (f64, f64),
        y_down: bool,
    ) -> Self {
        let x_range = sane_range(x_range.0, x_range.1);
        let y_range = sane_range(y_range.0, y_range.1);
        let plot = Self {
            out: String::new(),
            left: MARGIN_LEFT,
            top: MARGIN_TOP,
            width: total_w - MARGIN_LEFT - MARGIN_RIGHT,
            height: total_h - MARGIN_TOP - MARGIN_BOTTOM,
            x_range,
            y_range,
            y_down,
        };
        plot.start(total_w, total_h, title, x_label, y_label)
    }

    fn start(
        mut self,
        total_w: f64,
        total_h: f64,
        title: &str,
        x_label: &str,
        y_label: &str,
    ) -> Self {
        let _ = write!(
            self.out,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" \
             viewBox=\"0 0 {w} {h}\" font-family=\"sans-serif\" font-size=\"11\">\n\
             <rect width=\"{w}\" height=\"{h}\" fill=\"#ffffff\"/>\n\
             <text x=\"{tx}\" y=\"22\" font-size=\"14\" text-anchor=\"middle\" fill=\"#111111\">{title}</text>\n",
            w = f2(total_w),
            h = f2(total_h),
            tx = f2(total_w / 2.0),
            title = escape_xml(title),
        );
        let x_ticks = Ticks::new(self.x_range.0, self.x_range.1);
        let y_ticks = Ticks::new(self.y_range.0, self.y_range.1);
        for &value in &x_ticks.values {
            let x = self.px(value);
            let _ = write!(
                self.out,
                "<line x1=\"{x}\" y1=\"{t}\" x2=\"{x}\" y2=\"{b}\" stroke=\"#e0e0e0\"/>\n\
                 <text x=\"{x}\" y=\"{ly}\" text-anchor=\"middle\" fill=\"#333333\">{label}</text>\n",
                x = f2(x),
                t = f2(self.top),
                b = f2(self.top + self.height),
                ly = f2(self.top + self.height + 16.0),
                label = x_ticks.label(value),
            );
        }
        for &value in &y_ticks.values {
            let y = self.py(value);
            let _ = write!(
                self.out,
                "<line x1=\"{l}\" y1=\"{y}\" x2=\"{r}\" y2=\"{y}\" stroke=\"#e0e0e0\"/>\n\
                 <text x=\"{lx}\" y=\"{ty}\" text-anchor=\"end\" fill=\"#333333\">{label}</text>\n",
                l = f2(self.left),
                r = f2(self.left + self.width),
                y = f2(y),
                lx = f2(self.left - 6.0),
                ty = f2(y + 4.0),
                label = y_ticks.label(value),
            );
        }
        let _ = write!(
            self.out,
            "<text x=\"{cx}\" y=\"{by}\" text-anchor=\"middle\" fill=\"#111111\">{xl}</text>\n\
             <text x=\"14\" y=\"{cy}\" text-anchor=\"middle\" fill=\"#111111\" \
             transform=\"rotate(-90 14 {cy})\">{yl}</text>\n",
            cx = f2(self.left + self.width / 2.0),
            by = f2(total_h - 10.0),
            cy = f2(self.top + self.height / 2.0),
            xl = escape_xml(x_label),
            yl = escape_xml(y_label),
        );
        self
    }

    fn px(&self, x: f64) -> f64 {
        self.left + (x - self.x_range.0) / (self.x_range.1 - self.x_range.0) * self.width
    }

    fn py(&self, y: f64) -> f64 {
        let fraction = (y - self.y_range.0) / (self.y_range.1 - self.y_range.0);
        if self.y_down {
            self.top + fraction * self.height
        } else {
            self.top + (1.0 - fraction) * self.height
        }
    }

    /// Appends raw, already-escaped SVG markup.
    fn mark(&mut self, markup: &str) {
        self.out.push_str(markup);
    }

    fn note(&mut self, text: &str) {
        let _ = writeln!(
            self.out,
            "<text x=\"{x}\" y=\"{y}\" text-anchor=\"end\" fill=\"#666666\">{t}</text>",
            x = f2(self.left + self.width),
            y = f2(self.top - 6.0),
            t = escape_xml(text),
        );
    }

    fn no_data(&mut self) {
        let _ = writeln!(
            self.out,
            "<text x=\"{x}\" y=\"{y}\" text-anchor=\"middle\" fill=\"#888888\">no data</text>",
            x = f2(self.left + self.width / 2.0),
            y = f2(self.top + self.height / 2.0),
        );
    }

    fn finish(mut self) -> String {
        let _ = writeln!(
            self.out,
            "<rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" fill=\"none\" stroke=\"#444444\"/>\n</svg>",
            x = f2(self.left),
            y = f2(self.top),
            w = f2(self.width),
            h = f2(self.height),
        );
        self.out
    }
}

/// I/Q scatter plot with equal axes, drawn from at most `max_points` samples
/// picked at a uniform stride. `max_points == 0` yields an empty plot.
pub fn constellation_svg(capture: &IqCaptureOut, max_points: usize) -> String {
    let step = capture.samples.len().div_ceil(max_points.max(1)).max(1);
    let points: Vec<(f64, f64)> = if max_points == 0 {
        Vec::new()
    } else {
        capture
            .samples
            .iter()
            .step_by(step)
            .map(|s| (f64::from(s.i), f64::from(s.q)))
            .filter(|(i, q)| i.is_finite() && q.is_finite())
            .collect()
    };
    let extent = points
        .iter()
        .fold(0.0_f64, |acc, (i, q)| acc.max(i.abs()).max(q.abs()));
    let extent = if extent > 0.0 { extent * 1.1 } else { 1.0 };
    // Square plot area (410 x 410) so the I and Q axes have equal scale.
    let side = 410.0;
    let mut plot = Plot::new(
        side + MARGIN_LEFT + MARGIN_RIGHT,
        side + MARGIN_TOP + MARGIN_BOTTOM,
        &format!("Constellation - {}", capture.id),
        "I",
        "Q",
        (-extent, extent),
        (-extent, extent),
        false,
    );
    if points.is_empty() {
        plot.no_data();
    }
    for (i, q) in points {
        let markup = format!(
            "<circle cx=\"{}\" cy=\"{}\" r=\"1.5\" fill=\"#1f77b4\" fill-opacity=\"0.6\"/>\n",
            f2(plot.px(i)),
            f2(plot.py(q)),
        );
        plot.mark(&markup);
    }
    plot.finish()
}

/// Precomputed radix-2 FFT plan.
struct Fft {
    n: usize,
    twiddle_re: Vec<f64>,
    twiddle_im: Vec<f64>,
    reverse: Vec<usize>,
}

impl Fft {
    /// `n` must be a power of two.
    fn new(n: usize) -> Self {
        let bits = n.trailing_zeros();
        let reverse = (0..n)
            .map(|k| {
                if bits == 0 {
                    0
                } else {
                    k.reverse_bits() >> (usize::BITS - bits)
                }
            })
            .collect();
        let angle = |k: usize| -2.0 * PI * k as f64 / n as f64;
        Self {
            n,
            twiddle_re: (0..n / 2).map(|k| angle(k).cos()).collect(),
            twiddle_im: (0..n / 2).map(|k| angle(k).sin()).collect(),
            reverse,
        }
    }

    fn process(&self, re: &mut [f64], im: &mut [f64]) {
        for k in 0..self.n {
            let j = self.reverse[k];
            if j > k {
                re.swap(k, j);
                im.swap(k, j);
            }
        }
        let mut len = 2;
        while len <= self.n {
            let half = len / 2;
            let stride = self.n / len;
            for start in (0..self.n).step_by(len) {
                for k in 0..half {
                    let (wr, wi) = (self.twiddle_re[k * stride], self.twiddle_im[k * stride]);
                    let (a, b) = (start + k, start + k + half);
                    let tr = re[b] * wr - im[b] * wi;
                    let ti = re[b] * wi + im[b] * wr;
                    re[b] = re[a] - tr;
                    im[b] = im[a] - ti;
                    re[a] += tr;
                    im[a] += ti;
                }
            }
            len *= 2;
        }
    }
}

/// Hann-windowed periodogram engine for one FFT length.
struct Periodogram {
    fft: Fft,
    window: Vec<f64>,
    /// Sum of squared window weights, the power normalisation.
    window_power: f64,
    re: Vec<f64>,
    im: Vec<f64>,
}

impl Periodogram {
    fn new(fft_len: usize) -> Self {
        let window: Vec<f64> = (0..fft_len)
            .map(|k| 0.5 - 0.5 * (2.0 * PI * k as f64 / fft_len as f64).cos())
            .collect();
        let window_power = window.iter().map(|w| w * w).sum();
        Self {
            fft: Fft::new(fft_len),
            window,
            window_power,
            re: vec![0.0; fft_len],
            im: vec![0.0; fft_len],
        }
    }

    /// Adds the windowed power spectrum of the frame starting at `start`
    /// (zero-padded past the end of `samples`) to `acc`, in natural FFT order.
    fn accumulate(&mut self, samples: &[IqSampleOut], start: usize, acc: &mut [f64]) {
        for k in 0..self.window.len() {
            let (i, q) = match samples.get(start.saturating_add(k)) {
                Some(s) if s.i.is_finite() && s.q.is_finite() => (f64::from(s.i), f64::from(s.q)),
                _ => (0.0, 0.0),
            };
            self.re[k] = i * self.window[k];
            self.im[k] = q * self.window[k];
        }
        self.fft.process(&mut self.re, &mut self.im);
        for (k, slot) in acc.iter_mut().enumerate() {
            *slot += self.re[k] * self.re[k] + self.im[k] * self.im[k];
        }
    }

    /// Converts accumulated power (summed over `frames` frames) to dB.
    fn to_db(&self, power: f64, frames: usize) -> f64 {
        let mean = power / (self.window_power * frames as f64);
        if mean.is_finite() && mean > 0.0 {
            (10.0 * mean.log10()).max(DB_FLOOR)
        } else {
            DB_FLOOR
        }
    }
}

fn check_fft_len(fft_len: usize) -> Result<()> {
    if fft_len < 2 || !fft_len.is_power_of_two() || fft_len > MAX_FFT_LEN {
        return Err(SimError::InvalidArgument(format!(
            "fft length must be a power of two between 2 and {MAX_FFT_LEN}, got {fft_len}"
        )));
    }
    Ok(())
}

/// Checks that the capture's sample rate is positive and finite and its centre
/// frequency is finite, the preconditions of the spectral plots.
pub fn check_rates(capture: &IqCaptureOut) -> Result<()> {
    if !(capture.sample_rate_hz.is_finite() && capture.sample_rate_hz > 0.0) {
        return Err(SimError::InvalidArgument(format!(
            "sample_rate_hz must be positive and finite, got {}",
            capture.sample_rate_hz
        )));
    }
    if !capture.center_frequency_hz.is_finite() {
        return Err(SimError::InvalidArgument(
            "center_frequency_hz must be finite".into(),
        ));
    }
    Ok(())
}

/// Averaged Hann periodogram in dB, natural FFT bin order (bin 0 is DC).
/// Averages over non-overlapping frames of `fft_len` (at least one, zero-padded).
/// Returns an empty vector for no samples or an invalid `fft_len`.
pub(crate) fn power_spectrum_db(samples: &[IqSampleOut], fft_len: usize) -> Vec<f64> {
    if samples.is_empty() || check_fft_len(fft_len).is_err() {
        return Vec::new();
    }
    let frames = (samples.len() / fft_len).max(1);
    let mut engine = Periodogram::new(fft_len);
    let mut acc = vec![0.0; fft_len];
    for frame in 0..frames {
        engine.accumulate(samples, frame * fft_len, &mut acc);
    }
    acc.iter().map(|&p| engine.to_db(p, frames)).collect()
}

/// Index into natural-order bins for position `j` of the FFT-shifted layout.
fn shifted(j: usize, n: usize) -> usize {
    (j + n / 2) % n
}

/// Averaged-periodogram power spectrum (dB) over the capture's bandwidth.
///
/// `fft_len` must be a power of two in `2..=2^20`. Peaks are preserved when the
/// line is decimated for very long FFTs.
pub fn spectrum_svg(capture: &IqCaptureOut, fft_len: usize) -> Result<String> {
    check_fft_len(fft_len)?;
    check_rates(capture)?;
    let fs = capture.sample_rate_hz;
    let center = capture.center_frequency_hz;
    let x_range = (center - fs / 2.0, center + fs / 2.0);
    let db = power_spectrum_db(&capture.samples, fft_len);
    let title = format!("Spectrum - {}", capture.id);
    if db.is_empty() {
        let mut plot = Plot::new(
            WIDTH,
            HEIGHT,
            &title,
            "frequency (Hz)",
            "power (dB)",
            x_range,
            (DB_FLOOR, 0.0),
            false,
        );
        plot.no_data();
        return Ok(plot.finish());
    }
    let bin_hz = fs / fft_len as f64;
    let freq = |j: usize| center + (j as f64 - (fft_len / 2) as f64) * bin_hz;
    let shifted_db: Vec<f64> = (0..fft_len).map(|j| db[shifted(j, fft_len)]).collect();
    let group = fft_len.div_ceil(MAX_SPECTRUM_POINTS);
    let mut line: Vec<(f64, f64)> = Vec::new();
    for (g, chunk) in shifted_db.chunks(group).enumerate() {
        let peak = chunk.iter().copied().fold(DB_FLOOR, f64::max);
        line.push((freq(g * group + chunk.len() / 2), peak));
    }
    let lo = line.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let hi = line.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
    let mut plot = Plot::new(
        WIDTH,
        HEIGHT,
        &title,
        "frequency (Hz)",
        "power (dB)",
        x_range,
        (lo, hi + (hi - lo) * 0.05),
        false,
    );
    let points: Vec<String> = line
        .iter()
        .map(|&(x, y)| format!("{},{}", f2(plot.px(x)), f2(plot.py(y))))
        .collect();
    let markup = format!(
        "<polyline fill=\"none\" stroke=\"#1f77b4\" stroke-width=\"1\" points=\"{}\"/>\n",
        points.join(" ")
    );
    plot.mark(&markup);
    Ok(plot.finish())
}

/// Viridis-like colour ramp for `t` in `[0, 1]`, as `#rrggbb`.
fn ramp_color(t: f64) -> String {
    const STOPS: [(f64, f64, f64); 5] = [
        (68.0, 1.0, 84.0),
        (59.0, 82.0, 139.0),
        (33.0, 145.0, 140.0),
        (94.0, 201.0, 98.0),
        (253.0, 231.0, 37.0),
    ];
    let t = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let scaled = t * (STOPS.len() - 1) as f64;
    let lower = (scaled.floor() as usize).min(STOPS.len() - 2);
    let frac = scaled - lower as f64;
    let (a, b) = (STOPS[lower], STOPS[lower + 1]);
    let channel = |x: f64, y: f64| (x + (y - x) * frac).round().clamp(0.0, 255.0) as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        channel(a.0, b.0),
        channel(a.1, b.1),
        channel(a.2, b.2)
    )
}

/// Smallest decimation factors (frames, bins) that bring the cell count to at
/// most `max_cells`, always coarsening the currently larger dimension.
fn decimation(frames: usize, bins: usize, max_cells: usize) -> (usize, usize) {
    let (mut frame_step, mut bin_step) = (1, 1);
    loop {
        let rows = frames.div_ceil(frame_step);
        let cols = bins.div_ceil(bin_step);
        if rows.saturating_mul(cols) <= max_cells {
            return (frame_step, bin_step);
        }
        if rows > cols {
            frame_step += 1;
        } else {
            bin_step += 1;
        }
    }
}

/// Power spectral density over time: Hann-windowed short-time Fourier
/// transform.
#[derive(Debug, Clone, PartialEq)]
pub struct Spectrogram {
    /// Centre time of each frame, from the first sample.
    pub times_s: Vec<f64>,
    /// Frequency of each bin relative to the capture centre, increasing.
    pub offsets_hz: Vec<f64>,
    /// `psd_dbfs_per_hz[frame][bin]`, two-sided density of the complex samples
    /// in dB relative to full scale squared per hertz.
    pub psd_dbfs_per_hz: Vec<Vec<f64>>,
    /// Frequency and time resolution of the window (its equivalent noise
    /// bandwidth and duration).
    pub noise_bandwidth_hz: f64,
    pub window_s: f64,
}

/// Largest number of values returned by one spectrogram. The plots stream
/// their frames and have no such limit.
const MAX_STFT_VALUES: usize = 1 << 22;

/// Number of whole frames; a capture shorter than the window gives one frame,
/// padded with zeros.
fn frame_count(capture: &IqCaptureOut, fft_len: usize, hop: usize) -> Result<usize> {
    check_fft_len(fft_len)?;
    check_rates(capture)?;
    if hop == 0 {
        return Err(SimError::InvalidArgument("hop must be at least 1".into()));
    }
    Ok(match capture.samples.len() {
        0 => 0,
        samples => samples.saturating_sub(fft_len) / hop + 1,
    })
}

fn check_values(values: usize) -> Result<()> {
    if values > MAX_STFT_VALUES {
        return Err(SimError::DimensionLimit {
            actual: values,
            max: MAX_STFT_VALUES,
        });
    }
    Ok(())
}

/// Equivalent noise bandwidth of the Hann window.
fn noise_bandwidth_hz(engine: &Periodogram, sample_rate_hz: f64) -> f64 {
    let weight_sum: f64 = engine.window.iter().sum();
    sample_rate_hz * engine.window_power / (weight_sum * weight_sum)
}

/// Power spectral density in dB of one frame, bins in increasing frequency.
fn frame_psd(
    engine: &mut Periodogram,
    capture: &IqCaptureOut,
    start: usize,
    power: &mut [f64],
    db: &mut [f64],
) {
    power.iter_mut().for_each(|p| *p = 0.0);
    engine.accumulate(&capture.samples, start, power);
    let scale = capture.sample_rate_hz * engine.window_power;
    let n = power.len();
    for (j, slot) in db.iter_mut().enumerate() {
        let value = power[shifted(j, n)] / scale;
        *slot = if value > 0.0 {
            (10.0 * value.log10()).max(DB_FLOOR)
        } else {
            DB_FLOOR
        };
    }
}

/// Computes the spectrogram of a capture.
pub fn spectrogram(capture: &IqCaptureOut, fft_len: usize, hop: usize) -> Result<Spectrogram> {
    let frames = frame_count(capture, fft_len, hop)?;
    check_values(frames.saturating_mul(fft_len))?;
    let fs = capture.sample_rate_hz;
    let mut engine = Periodogram::new(fft_len);
    let noise_bandwidth_hz = noise_bandwidth_hz(&engine, fs);
    let mut power = vec![0.0; fft_len];
    let mut times_s = Vec::with_capacity(frames);
    let mut psd = Vec::with_capacity(frames);
    for frame in 0..frames {
        let mut db = vec![0.0; fft_len];
        frame_psd(&mut engine, capture, frame * hop, &mut power, &mut db);
        times_s.push((frame * hop) as f64 / fs + 0.5 * fft_len as f64 / fs);
        psd.push(db);
    }
    Ok(Spectrogram {
        times_s,
        offsets_hz: (0..fft_len)
            .map(|j| (j as f64 - (fft_len / 2) as f64) * fs / fft_len as f64)
            .collect(),
        psd_dbfs_per_hz: psd,
        noise_bandwidth_hz,
        window_s: fft_len as f64 / fs,
    })
}

/// Colour range of the heat maps, below the strongest cell.
const DYNAMIC_RANGE_DB: f64 = 80.0;

/// Frequency with a unit prefix.
fn hertz(value: f64) -> String {
    let (scale, unit) = if value.abs() >= 1e9 {
        (1e9, "GHz")
    } else if value.abs() >= 1e6 {
        (1e6, "MHz")
    } else if value.abs() >= 1e3 {
        (1e3, "kHz")
    } else {
        (1.0, "Hz")
    };
    let text = format!("{:.6}", value / scale);
    format!(
        "{} {unit}",
        text.trim_end_matches('0').trim_end_matches('.')
    )
}

/// Draws rows of dB values (first row at the top, earliest time).
fn heat_map(plot: &mut Plot, grid: &[f64], rows: usize, cols: usize, hi: f64, lo: f64) {
    let (cell_w, cell_h) = (plot.width / cols as f64, plot.height / rows as f64);
    let span = hi - lo;
    let mut markup = String::new();
    for row in 0..rows {
        for col in 0..cols {
            let t = if span > 1e-9 {
                (grid[row * cols + col] - lo) / span
            } else {
                0.0
            };
            // A slight overlap avoids hairline gaps between rounded cells.
            let _ = writeln!(
                markup,
                "<rect class=\"cell\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\" shape-rendering=\"crispEdges\"/>",
                f2(plot.left + col as f64 * cell_w),
                f2(plot.top + row as f64 * cell_h),
                f2(cell_w + 0.05),
                f2(cell_h + 0.05),
                ramp_color(t),
            );
        }
    }
    plot.mark(&markup);
}

/// Time-frequency axes whose limits are the outer edges of the cells.
fn time_frequency_plot(
    capture: &IqCaptureOut,
    title: &str,
    bin_hz: f64,
    time_range: (f64, f64),
) -> Plot {
    let half = 0.5 * capture.sample_rate_hz;
    Plot::new(
        WIDTH,
        HEIGHT,
        title,
        &format!(
            "frequency offset from {} (Hz)",
            hertz(capture.center_frequency_hz)
        ),
        "time (s)",
        (-half - 0.5 * bin_hz, half - 0.5 * bin_hz),
        time_range,
        true,
    )
}

/// Spectrogram heat map: one `<rect class="cell">` per (time, frequency) cell,
/// coloured by power spectral density over 80 dB below the strongest cell.
///
/// Frames are whole windows of `fft_len` samples every `hop` samples. When
/// there would be more than `max_cells` cells, neighbouring frames and bins are
/// merged, keeping the peak, so short or narrow signals do not vanish.
pub fn spectrogram_svg(
    capture: &IqCaptureOut,
    fft_len: usize,
    hop: usize,
    max_cells: usize,
) -> Result<String> {
    if max_cells == 0 {
        return Err(SimError::InvalidArgument(
            "max_cells must be at least 1".into(),
        ));
    }
    let frames = frame_count(capture, fft_len, hop)?;
    let fs = capture.sample_rate_hz;
    let bin_hz = fs / fft_len as f64;
    let title = format!("Spectrogram - {}", capture.id);
    if frames == 0 {
        let mut plot = time_frequency_plot(capture, &title, bin_hz, (0.0, 1.0));
        plot.no_data();
        return Ok(plot.finish());
    }
    let (frame_step, bin_step) = decimation(frames, fft_len, max_cells);
    let rows = frames.div_ceil(frame_step);
    let cols = fft_len.div_ceil(bin_step);
    let mut grid = vec![DB_FLOOR; rows * cols];
    let mut engine = Periodogram::new(fft_len);
    let mut power = vec![0.0; fft_len];
    let mut values = vec![0.0; fft_len];
    for frame in 0..frames {
        frame_psd(&mut engine, capture, frame * hop, &mut power, &mut values);
        for (bin, &value) in values.iter().enumerate() {
            let cell = &mut grid[(frame / frame_step) * cols + bin / bin_step];
            *cell = cell.max(value);
        }
    }
    let hi = grid.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let lowest = grid.iter().copied().fold(f64::INFINITY, f64::min);
    let lo = lowest.max(hi - DYNAMIC_RANGE_DB);
    // Each row covers its frames' hop intervals, centred on their window centres.
    let start = 0.5 * (fft_len as f64 - hop as f64) / fs;
    let end = start + (rows * frame_step * hop) as f64 / fs;
    let mut plot = time_frequency_plot(capture, &title, bin_hz, (start, end));
    plot.note(&format!(
        "Hann {fft_len}: {} x {} s | {} to {} dBFS/Hz",
        hertz(noise_bandwidth_hz(&engine, fs)),
        format_args!("{:.3e}", fft_len as f64 / fs),
        f2(lo),
        f2(hi)
    ));
    heat_map(&mut plot, &grid, rows, cols, hi, lo);
    Ok(plot.finish())
}

/// Energy of a capture moved to the time and frequency it comes from
/// (reassignment method of Auger and Flandrin).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReassignedPoint {
    pub time_s: f64,
    /// Relative to the capture centre.
    pub offset_hz: f64,
    /// Squared magnitude of the transform, divided by the window energy.
    pub power: f64,
}

/// Reassigned spectrogram: every short-time Fourier value is moved to the local
/// centre of gravity of its energy. An isolated tone, pulse edge or chirp is
/// located far more sharply than the window resolution; components closer than
/// that resolution are still not separated.
pub fn reassigned_spectrogram(
    capture: &IqCaptureOut,
    fft_len: usize,
    hop: usize,
) -> Result<Vec<ReassignedPoint>> {
    let frames = frame_count(capture, fft_len, hop)?;
    check_values(frames.saturating_mul(fft_len))?;
    let mut points = Vec::new();
    reassign(capture, fft_len, hop, frames, |p| points.push(p));
    Ok(points)
}

/// Passes every reassigned value of the first `frames` frames to `visit`.
fn reassign(
    capture: &IqCaptureOut,
    fft_len: usize,
    hop: usize,
    frames: usize,
    mut visit: impl FnMut(ReassignedPoint),
) {
    let fs = capture.sample_rate_hz;
    let n = fft_len as f64;
    let fft = Fft::new(fft_len);
    // Hann window, the window times time from its centre, and its derivative.
    let mut windows = vec![[0.0; 3]; fft_len];
    for (k, w) in windows.iter_mut().enumerate() {
        let angle = 2.0 * PI * k as f64 / n;
        let h = 0.5 - 0.5 * angle.cos();
        *w = [h, (k as f64 - n / 2.0) * h, PI / n * angle.sin()];
    }
    let energy: f64 = windows.iter().map(|w| w[0] * w[0]).sum();
    let mut re = vec![vec![0.0; fft_len]; 3];
    let mut im = vec![vec![0.0; fft_len]; 3];
    for frame in 0..frames {
        for k in 0..fft_len {
            let (i, q) = match capture.samples.get(frame * hop + k) {
                Some(s) if s.i.is_finite() && s.q.is_finite() => (f64::from(s.i), f64::from(s.q)),
                _ => (0.0, 0.0),
            };
            for (w, (re, im)) in windows[k].iter().zip(re.iter_mut().zip(im.iter_mut())) {
                re[k] = i * w;
                im[k] = q * w;
            }
        }
        for (re, im) in re.iter_mut().zip(im.iter_mut()) {
            fft.process(re, im);
        }
        let centre = (frame * hop) as f64 + n / 2.0;
        for bin in 0..fft_len {
            let (a, b) = (re[0][bin], im[0][bin]);
            let power = a * a + b * b;
            if power <= 1e-20 {
                continue;
            }
            // Re(X_th / X_h) and Im(X_dh / X_h).
            let delay = (re[1][bin] * a + im[1][bin] * b) / power;
            let drift = (im[2][bin] * a - re[2][bin] * b) / power;
            // Values far from their frame or bin are numerical noise.
            if delay.abs() > n / 2.0 {
                continue;
            }
            let signed = if bin < fft_len / 2 {
                bin as f64
            } else {
                bin as f64 - n
            };
            let cycles = signed / n - drift / (2.0 * PI);
            visit(ReassignedPoint {
                time_s: (centre + delay) / fs,
                offset_hz: (cycles - (cycles + 0.5).floor()) * fs,
                power: power / energy,
            });
        }
    }
}

/// Heat map of [`reassigned_spectrogram`], on a grid four times finer in
/// frequency than the transform, in dB below the strongest cell.
pub fn reassigned_spectrogram_svg(
    capture: &IqCaptureOut,
    fft_len: usize,
    hop: usize,
    max_cells: usize,
) -> Result<String> {
    if max_cells == 0 {
        return Err(SimError::InvalidArgument(
            "max_cells must be at least 1".into(),
        ));
    }
    let frames = frame_count(capture, fft_len, hop)?;
    let fs = capture.sample_rate_hz;
    let title = format!("Reassigned spectrogram - {}", capture.id);
    let duration = capture.samples.len().max(fft_len) as f64 / fs;
    let fine = fft_len.saturating_mul(4);
    let (frame_step, bin_step) = decimation(frames.max(1), fine, max_cells);
    let cols = fine.div_ceil(bin_step);
    let rows = ((duration * fs) as usize)
        .div_ceil(frame_step.saturating_mul(hop))
        .min(max_cells / cols)
        .max(1);
    let bin_hz = fs / cols as f64;
    let mut plot = time_frequency_plot(capture, &title, bin_hz, (0.0, duration));
    if frames == 0 {
        plot.no_data();
        return Ok(plot.finish());
    }
    let mut energy = vec![0.0; rows * cols];
    reassign(capture, fft_len, hop, frames, |p| {
        let row = ((p.time_s / duration * rows as f64).max(0.0) as usize).min(rows - 1);
        // Cell centres sit at multiples of the cell width from the lower edge.
        let col = ((p.offset_hz / fs + 0.5) * cols as f64).round() as usize % cols;
        energy[row * cols + col] += p.power;
    });
    let peak = energy.iter().copied().fold(0.0_f64, f64::max);
    let grid: Vec<f64> = energy
        .iter()
        .map(|&e| {
            if e > 0.0 && peak > 0.0 {
                (10.0 * (e / peak).log10()).max(-DYNAMIC_RANGE_DB)
            } else {
                -DYNAMIC_RANGE_DB
            }
        })
        .collect();
    plot.note(&format!(
        "Hann {fft_len}, reassigned | -{DYNAMIC_RANGE_DB} to 0 dB below peak"
    ));
    heat_map(&mut plot, &grid, rows, cols, 0.0, -DYNAMIC_RANGE_DB);
    Ok(plot.finish())
}

/// Line plot of `(time_s, value)` pairs; points with a non-finite coordinate
/// are skipped. Intended for Doppler, elevation and similar series.
pub fn timeline_svg(title: &str, y_label: &str, series: &[(f64, f64)]) -> String {
    let points: Vec<(f64, f64)> = series
        .iter()
        .copied()
        .filter(|(x, y)| x.is_finite() && y.is_finite())
        .collect();
    let fold = |pick: fn((f64, f64)) -> f64, init: f64, op: fn(f64, f64) -> f64| {
        points.iter().fold(init, |acc, &p| op(acc, pick(p)))
    };
    let x_range = (
        fold(|p| p.0, f64::INFINITY, f64::min),
        fold(|p| p.0, f64::NEG_INFINITY, f64::max),
    );
    let y_range = (
        fold(|p| p.1, f64::INFINITY, f64::min),
        fold(|p| p.1, f64::NEG_INFINITY, f64::max),
    );
    let mut plot = Plot::new(
        WIDTH, HEIGHT, title, "time (s)", y_label, x_range, y_range, false,
    );
    match points.len() {
        0 => plot.no_data(),
        1 => {
            let markup = format!(
                "<circle cx=\"{}\" cy=\"{}\" r=\"3\" fill=\"#1f77b4\"/>\n",
                f2(plot.px(points[0].0)),
                f2(plot.py(points[0].1)),
            );
            plot.mark(&markup);
        }
        _ => {
            let coords: Vec<String> = points
                .iter()
                .map(|&(x, y)| format!("{},{}", f2(plot.px(x)), f2(plot.py(y))))
                .collect();
            let markup = format!(
                "<polyline fill=\"none\" stroke=\"#1f77b4\" stroke-width=\"1.5\" points=\"{}\"/>\n",
                coords.join(" ")
            );
            plot.mark(&markup);
        }
    }
    plot.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spectrum_peak_at_tone() {
        // Complex tone at fs/8 with a 64-point FFT lands exactly in bin 8.
        let samples: Vec<IqSampleOut> = (0..256)
            .map(|k| {
                let phase = 2.0 * PI * k as f64 / 8.0;
                IqSampleOut {
                    i: phase.cos() as f32,
                    q: phase.sin() as f32,
                }
            })
            .collect();
        let db = power_spectrum_db(&samples, 64);
        assert_eq!(db.len(), 64);
        let peak = db
            .iter()
            .enumerate()
            .fold((0, f64::NEG_INFINITY), |best, (k, &v)| {
                if v > best.1 {
                    (k, v)
                } else {
                    best
                }
            });
        assert_eq!(peak.0, 8);
    }

    #[test]
    fn power_spectrum_handles_short_and_empty_input() {
        assert!(power_spectrum_db(&[], 64).is_empty());
        assert!(power_spectrum_db(&[IqSampleOut { i: 1.0, q: 0.0 }], 100).is_empty());
        let one = power_spectrum_db(&[IqSampleOut { i: 1.0, q: 0.0 }], 64);
        assert_eq!(one.len(), 64);
        assert!(one.iter().all(|v| v.is_finite() && *v >= DB_FLOOR));
    }

    #[test]
    fn escape_xml_replaces_xml_illegal_characters() {
        assert_eq!(
            escape_xml("a\u{1}b\u{fffe}c\u{ffff}d"),
            "a\u{fffd}b\u{fffd}c\u{fffd}d"
        );
        // Tab, newline and carriage return are legal XML and kept.
        assert_eq!(escape_xml("a\tb\nc\rd"), "a\tb\nc\rd");
    }

    #[test]
    fn escape_xml_escapes_all_special_characters() {
        assert_eq!(
            escape_xml("a&b<c>d\"e'f"),
            "a&amp;b&lt;c&gt;d&quot;e&apos;f"
        );
        assert_eq!(escape_xml("plain"), "plain");
        assert_eq!(escape_xml(""), "");
    }

    #[test]
    fn ramp_and_decimation_are_total() {
        assert_eq!(ramp_color(f64::NAN), ramp_color(0.0));
        assert_ne!(ramp_color(0.0), ramp_color(1.0));
        assert_eq!(ramp_color(7.0), ramp_color(1.0));
        let (fs, bs) = decimation(1000, 1024, 4096);
        assert!(1000usize.div_ceil(fs) * 1024usize.div_ceil(bs) <= 4096);
        assert_eq!(decimation(3, 4, 12), (1, 1));
    }
}
