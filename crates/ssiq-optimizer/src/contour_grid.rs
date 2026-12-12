//! Slip-centre Factor-of-Safety contour grid, banded RGBA rasterization, and marching-squares
//! isoline extraction (`slipsurface.ui.cad.fs_contour`).

use ssiq_core::BBox;

use crate::TrialCircleSample;

/// 24-band sequential FS palette (dark brown/red -> yellow-olive -> green).
pub const PALETTE_HEX: [&str; 24] = [
    "#6c6546", "#635037", "#5a3b29", "#50261a", "#47110c", "#450703", "#5f2b11", "#784f1f",
    "#92732d", "#ac963c", "#b6a83e", "#aa9f30", "#9e9622", "#918d14", "#858406", "#708000",
    "#558000", "#3b8000", "#208000", "#058000", "#007500", "#006800", "#005b00", "#004d00",
];

pub const PALETTE_RGB: [[u8; 3]; 24] = [
    [0x6c, 0x65, 0x46],
    [0x63, 0x50, 0x37],
    [0x5a, 0x3b, 0x29],
    [0x50, 0x26, 0x1a],
    [0x47, 0x11, 0x0c],
    [0x45, 0x07, 0x03],
    [0x5f, 0x2b, 0x11],
    [0x78, 0x4f, 0x1f],
    [0x92, 0x73, 0x2d],
    [0xac, 0x96, 0x3c],
    [0xb6, 0xa8, 0x3e],
    [0xaa, 0x9f, 0x30],
    [0x9e, 0x96, 0x22],
    [0x91, 0x8d, 0x14],
    [0x85, 0x84, 0x06],
    [0x70, 0x80, 0x00],
    [0x55, 0x80, 0x00],
    [0x3b, 0x80, 0x00],
    [0x20, 0x80, 0x00],
    [0x05, 0x80, 0x00],
    [0x00, 0x75, 0x00],
    [0x00, 0x68, 0x00],
    [0x00, 0x5b, 0x00],
    [0x00, 0x4d, 0x00],
];

pub const N_BANDS: usize = 24;
pub const CONTOUR_LINE_RGB: [u8; 3] = [230, 30, 30];

const SMOOTH_SIGMA: f64 = 1.05;
const VISIBLE_WEIGHT: f64 = 0.22;

/// Interpolated 2D grid of minimum slip-centre FS values above the slope profile.
#[derive(Debug, Clone)]
pub struct FsContourGrid {
    pub bounds: BBox,
    pub x0: f64,
    pub y0: f64,
    pub side: f64,
    pub nx: usize,
    pub ny: usize,
    /// Row-major `(ny * nx)` minimum FS values (`f64::NAN` for unsampled cells).
    pub values: Vec<f64>,
    pub mask: Vec<bool>,
    pub vmax: f64,
    pub crit: (f64, f64, f64),
}

fn nice_max(v: f64) -> f64 {
    if !v.is_finite() || v <= 0.0 {
        return 1.0;
    }
    let e = 10.0_f64.powf(v.log10().floor());
    for &m in &[1.0, 1.2, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0] {
        if m * e >= v {
            return m * e;
        }
    }
    10.0 * e
}

fn percentile_sorted(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    if sorted.len() == 1 {
        return sorted[0];
    }
    let idx = (p / 100.0) * ((sorted.len() - 1) as f64);
    let lo = (idx.floor() as usize).min(sorted.len() - 1);
    let hi = (idx.ceil() as usize).min(sorted.len() - 1);
    let frac = idx - (lo as f64);
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

fn gaussian_kernel_1d(sigma: f64) -> Vec<f64> {
    let radius = (4.0 * sigma).ceil() as isize;
    let mut k = Vec::with_capacity((2 * radius + 1) as usize);
    let mut sum = 0.0;
    for i in -radius..=radius {
        let x = i as f64;
        let v = (-0.5 * (x / sigma).powi(2)).exp();
        k.push(v);
        sum += v;
    }
    for v in &mut k {
        *v /= sum;
    }
    k
}

fn gaussian_filter_2d(src: &[f64], nx: usize, ny: usize, sigma: f64) -> Vec<f64> {
    let k = gaussian_kernel_1d(sigma);
    let r = (k.len() / 2) as isize;

    // Horizontal pass (zero-padded outside bounds, matching scipy mode="constant", cval=0.0)
    let mut tmp = vec![0.0; nx * ny];
    for iy in 0..ny {
        let row = iy * nx;
        for ix in 0..nx {
            let mut acc = 0.0;
            for (ki, &kv) in k.iter().enumerate() {
                let jx = (ix as isize) + (ki as isize) - r;
                if jx >= 0 && (jx as usize) < nx {
                    acc += src[row + (jx as usize)] * kv;
                }
            }
            tmp[row + ix] = acc;
        }
    }

    // Vertical pass
    let mut out = vec![0.0; nx * ny];
    for iy in 0..ny {
        for ix in 0..nx {
            let mut acc = 0.0;
            for (ki, &kv) in k.iter().enumerate() {
                let jy = (iy as isize) + (ki as isize) - r;
                if jy >= 0 && (jy as usize) < ny {
                    acc += tmp[(jy as usize) * nx + ix] * kv;
                }
            }
            out[iy * nx + ix] = acc;
        }
    }
    out
}

fn bilinear_resample(field: &[f64], nx: usize, ny: usize, upsample: usize) -> Vec<f64> {
    let w = nx * upsample;
    let h = ny * upsample;
    let mut out = vec![0.0; w * h];
    let u = upsample as f64;

    for fi in 0..h {
        let fy = ((fi as f64) + 0.5) / u - 0.5;
        let fy_c = fy.clamp(0.0, (ny - 1) as f64);
        let y0 = (fy_c.floor() as usize).min(ny - 1);
        let y1 = (y0 + 1).min(ny - 1);
        let ty = fy_c - (y0 as f64);

        for fj in 0..w {
            let fx = ((fj as f64) + 0.5) / u - 0.5;
            let fx_c = fx.clamp(0.0, (nx - 1) as f64);
            let x0 = (fx_c.floor() as usize).min(nx - 1);
            let x1 = (x0 + 1).min(nx - 1);
            let tx = fx_c - (x0 as f64);

            let v00 = field[y0 * nx + x0];
            let v01 = field[y0 * nx + x1];
            let v10 = field[y1 * nx + x0];
            let v11 = field[y1 * nx + x1];
            let top = v00 * (1.0 - tx) + v01 * tx;
            let bot = v10 * (1.0 - tx) + v11 * tx;
            out[fi * w + fj] = top * (1.0 - ty) + bot * ty;
        }
    }
    out
}

impl FsContourGrid {
    /// Build a binned minimum-FS grid around the central 90% of the trial centre cloud
    /// (`slipsurface.ui.cad.fs_contour.build_grid`).
    pub fn build(centres: &[TrialCircleSample], n: usize) -> Option<Self> {
        let valid: Vec<&TrialCircleSample> = centres
            .iter()
            .filter(|c| c.xc.is_finite() && c.yc.is_finite() && c.fos.is_finite())
            .collect();
        if valid.len() < 20 {
            return None;
        }
        let crit = *valid
            .iter()
            .min_by(|a, b| a.fos.total_cmp(&b.fos))?;

        let mut xs: Vec<f64> = valid.iter().map(|c| c.xc).collect();
        let mut ys: Vec<f64> = valid.iter().map(|c| c.yc).collect();
        xs.sort_by(|a, b| a.total_cmp(b));
        ys.sort_by(|a, b| a.total_cmp(b));

        let x0 = percentile_sorted(&xs, 5.0).min(crit.xc);
        let x1 = percentile_sorted(&xs, 95.0).max(crit.xc);
        let y0 = percentile_sorted(&ys, 5.0).min(crit.yc);
        let y1 = percentile_sorted(&ys, 95.0).max(crit.yc);
        if x1 - x0 < 1e-6 || y1 - y0 < 1e-6 {
            return None;
        }

        let side = (x1 - x0).max(y1 - y0) / (n.max(4) as f64);
        let nx = ((x1 - x0) / side).ceil().max(4.0) as usize;
        let ny = ((y1 - y0) / side).ceil().max(4.0) as usize;

        let mut grid = vec![f64::INFINITY; nx * ny];
        for c in &valid {
            if c.xc >= x0 && c.xc <= x1 && c.yc >= y0 && c.yc <= y1 {
                let ix = (((c.xc - x0) / side).floor() as isize).clamp(0, (nx - 1) as isize) as usize;
                let iy = (((c.yc - y0) / side).floor() as isize).clamp(0, (ny - 1) as isize) as usize;
                let idx = iy * nx + ix;
                if c.fos < grid[idx] {
                    grid[idx] = c.fos;
                }
            }
        }

        let mask: Vec<bool> = grid.iter().map(|v| v.is_finite()).collect();
        let filled_count = mask.iter().filter(|&&m| m).count();
        if filled_count < 4 {
            return None;
        }

        let fmin = crit.fos.max(1e-3);
        let vmax = nice_max(6.4 * fmin);
        let values: Vec<f64> = grid
            .iter()
            .zip(mask.iter())
            .map(|(&v, &m)| if m { v.min(1.2 * vmax) } else { f64::NAN })
            .collect();

        Some(Self {
            bounds: BBox {
                min_x: x0,
                min_y: y0,
                max_x: x0 + (nx as f64) * side,
                max_y: y0 + (ny as f64) * side,
            },
            x0,
            y0,
            side,
            nx,
            ny,
            values,
            mask,
            vmax,
            crit: (crit.xc, crit.yc, crit.fos),
        })
    }

    fn display_field(&self) -> (Vec<f64>, Vec<f64>, f64, f64) {
        let mask_f: Vec<f64> = self.mask.iter().map(|&m| if m { 1.0 } else { 0.0 }).collect();
        let sampled: Vec<f64> = self
            .values
            .iter()
            .zip(self.mask.iter())
            .map(|(&v, &m)| if m { v } else { 0.0 })
            .collect();

        let weight = gaussian_filter_2d(&mask_f, self.nx, self.ny, SMOOTH_SIGMA);
        let total = gaussian_filter_2d(&sampled, self.nx, self.ny, SMOOTH_SIGMA);

        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for (&v, &m) in self.values.iter().zip(self.mask.iter()) {
            if m {
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
        let field: Vec<f64> = total
            .iter()
            .zip(weight.iter())
            .map(|(&t, &w)| {
                if w > 1e-8 {
                    (t / w).clamp(lo, hi)
                } else {
                    self.crit.2
                }
            })
            .collect();
        (field, weight, lo, hi)
    }

    /// Render the banded FS map to an RGBA8 pixel buffer (row 0 = top, matching screen coordinates).
    /// Returns `(width, height, rgba_bytes)`.
    pub fn render_rgba(&self, upsample: usize) -> (usize, usize, Vec<u8>) {
        let up = upsample.max(1);
        let (field, weight, lo, hi) = self.display_field();
        let vf = bilinear_resample(&field, self.nx, self.ny, up);
        let wf = bilinear_resample(&weight, self.nx, self.ny, up);
        let w = self.nx * up;
        let h = self.ny * up;

        let mut rgba = vec![0u8; w * h * 4];
        for row in 0..h {
            // Flip vertically so image row 0 corresponds to max_y (top)
            let src_row = h - 1 - row;
            for col in 0..w {
                let sidx = src_row * w + col;
                let v = vf[sidx].clamp(lo, hi);
                let m = wf[sidx].clamp(0.0, 1.0);
                let band = ((v / self.vmax * (N_BANDS as f64)).floor() as isize)
                    .clamp(0, (N_BANDS - 1) as isize) as usize;
                let rgb = PALETTE_RGB[band];
                let alpha = (((m - VISIBLE_WEIGHT) / 0.35).clamp(0.0, 1.0) * 255.0) as u8;
                let didx = (row * w + col) * 4;
                rgba[didx] = rgb[0];
                rgba[didx + 1] = rgb[1];
                rgba[didx + 2] = rgb[2];
                rgba[didx + 3] = alpha;
            }
        }
        (w, h, rgba)
    }

    /// Marching-squares world-coordinate iso-line segments `[x0, y0, x1, y1]` for band boundaries
    /// and the outer outline of the mapped region (`slipsurface.ui.cad.fs_contour.contour_segments`).
    pub fn contour_segments(&self, upsample: usize) -> Vec<[f64; 4]> {
        let up = upsample.max(1);
        let (field, weight, lo, hi) = self.display_field();
        let vf: Vec<f64> = bilinear_resample(&field, self.nx, self.ny, up)
            .into_iter()
            .map(|v| v.clamp(lo, hi))
            .collect();
        let wf: Vec<f64> = bilinear_resample(&weight, self.nx, self.ny, up)
            .into_iter()
            .map(|v| v.clamp(0.0, 1.0))
            .collect();
        let w = self.nx * up;
        let h = self.ny * up;

        let thresh = VISIBLE_WEIGHT + 0.08;
        let inside: Vec<bool> = wf.iter().map(|&m| m >= thresh).collect();

        let mut raw_segs = march_squares(&wf, w, h, thresh, None);
        let step = self.vmax / (N_BANDS as f64);
        for k in 1..N_BANDS {
            let level = (k as f64) * step;
            if lo < level && level < hi {
                raw_segs.extend(march_squares(&vf, w, h, level, Some(&inside)));
            }
        }

        let f = up as f64;
        let s = self.side;
        raw_segs
            .into_iter()
            .map(|[i0, j0, i1, j1]| {
                [
                    self.x0 + (j0 + 0.5) / f * s,
                    self.y0 + (i0 + 0.5) / f * s,
                    self.x0 + (j1 + 0.5) / f * s,
                    self.y0 + (i1 + 0.5) / f * s,
                ]
            })
            .collect()
    }
}

fn march_squares(
    f: &[f64],
    w: usize,
    h: usize,
    level: f64,
    valid: Option<&[bool]>,
) -> Vec<[f64; 4]> {
    let mut segs = Vec::new();
    if w < 2 || h < 2 {
        return segs;
    }
    let interp = |p: f64, q: f64| -> f64 {
        let d = q - p;
        if d.abs() < 1e-12 {
            0.5
        } else {
            (level - p) / d
        }
    };

    for i in 0..h - 1 {
        for j in 0..w - 1 {
            let idx_a = i * w + j;
            let idx_b = i * w + (j + 1);
            let idx_c = (i + 1) * w + (j + 1);
            let idx_d = (i + 1) * w + j;
            if let Some(val) = valid {
                if !(val[idx_a] && val[idx_b] && val[idx_c] && val[idx_d]) {
                    continue;
                }
            }
            let a = f[idx_a];
            let b = f[idx_b];
            let c = f[idx_c];
            let d = f[idx_d];
            let fi = i as f64;
            let fj = j as f64;

            let mut pts = [(0.0f64, 0.0f64); 4];
            let mut count = 0usize;
            if (a - level) * (b - level) < 0.0 {
                pts[count] = (fi, fj + interp(a, b));
                count += 1;
            }
            if (b - level) * (c - level) < 0.0 {
                pts[count] = (fi + interp(b, c), fj + 1.0);
                count += 1;
            }
            if (d - level) * (c - level) < 0.0 {
                pts[count] = (fi + 1.0, fj + interp(d, c));
                count += 1;
            }
            if (a - level) * (d - level) < 0.0 {
                pts[count] = (fi + interp(a, d), fj);
                count += 1;
            }

            if count == 2 {
                segs.push([pts[0].0, pts[0].1, pts[1].0, pts[1].1]);
            } else if count == 4 {
                segs.push([pts[0].0, pts[0].1, pts[1].0, pts[1].1]);
                segs.push([pts[2].0, pts[2].1, pts[3].0, pts[3].1]);
            }
        }
    }
    segs
}

/// Legend labels at every second band boundary, the last one ending with `'+'`.
pub fn legend_labels(vmax: f64) -> Vec<String> {
    let n = N_BANDS / 2;
    let mut out = Vec::with_capacity(n + 1);
    for k in 0..=n {
        let val = vmax * (k as f64) / (n as f64);
        let s = format!("{val:.3}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        out.push(if trimmed.is_empty() {
            "0".to_string()
        } else {
            trimmed.to_string()
        });
    }
    if let Some(last) = out.last_mut() {
        last.push('+');
    }
    out
}
