//! Scaling (8.6.3), transform skip and inverse transforms (8.6.4): DCT 4..32 and DST 4x4.

use crate::tables::{DST_MATRIX, TRANS_MATRIX};

/// Inverse transform of an n x n block of scaled coefficients `c` (row-major, `c[y * n + x]`) in place,
/// producing residuals after the final `bd_shift` rounding (8-299). `max_x` / `max_y` bound the
/// non-zero coefficients (inclusive). `dst`: DST-VII (intra 4x4 luma).
///
/// Evaluated as sums of basis rows scaled by the non-zero coefficients (zero coefficients, which
/// are most of them, cost nothing), with the size a compile-time constant so the inner loops over
/// contiguous basis rows vectorise. Integer sums are exact (|sum| < 2^27), so the result equals the
/// direct matrix product of 8.6.4.2 in any summation order.
pub fn inverse_transform(c: &mut [i32], n: usize, dst: bool, max_x: usize, max_y: usize, bd_shift: u32) {
    match n {
        4 => inverse::<4>(c, dst, max_x, max_y, bd_shift),
        8 => inverse::<8>(c, false, max_x, max_y, bd_shift),
        16 => inverse::<16>(c, false, max_x, max_y, bd_shift),
        _ => inverse::<32>(c, false, max_x, max_y, bd_shift),
    }
}

#[inline(always)]
fn inverse<const N: usize>(c: &mut [i32], dst: bool, max_x: usize, max_y: usize, bd_shift: u32) {
    let step = 32 / N;
    // basis function of coefficient index j (row j of the transform matrix, N samples)
    let basis = |j: usize| -> &[i8] { if dst { &DST_MATRIX[j][..N] } else { &TRANS_MATRIX[j * step][..N] } };
    // 1. columns (8-297 ... first stage): e[x][y] = sum_j M[j][y] * d[x][j], stored transposed
    //    (col[x][y]) so each coefficient adds one contiguous basis row.
    let mut col = [[0i32; N]; N];
    for x in 0..=max_x.min(N - 1) {
        let acc = &mut col[x];
        for j in 0..=max_y.min(N - 1) {
            let d = c[j * N + x];
            if d != 0 {
                for (a, &m) in acc.iter_mut().zip(basis(j)) {
                    *a += m as i32 * d;
                }
            }
        }
        for a in acc.iter_mut() {
            *a = ((*a + 64) >> 7).clamp(-32768, 32767);
        }
    }
    // 2. rows: r[x][y] = sum_j M[j][x] * g[j][y], g[j][y] = col[j][y]
    let round = 1 << (bd_shift - 1);
    for y in 0..N {
        let mut out = [round; N];
        for (j, g) in col.iter().enumerate().take(max_x.min(N - 1) + 1) {
            let g = g[y];
            if g != 0 {
                for (o, &m) in out.iter_mut().zip(basis(j)) {
                    *o += m as i32 * g;
                }
            }
        }
        for (r, o) in c[y * N..y * N + N].iter_mut().zip(out) {
            *r = o >> bd_shift;
        }
    }
}

/// [`inverse_transform`] with extended precision processing (log2TransformRange `range` above
/// 15): the intermediate values are clipped to CoeffMin..CoeffMax (-2^range..2^range - 1, 8.6.4.2)
/// instead of 16 bits, and the sums of up to 32 products of such values need 64 bits.
pub fn inverse_transform_wide(c: &mut [i32], n: usize, dst: bool, max_x: usize, max_y: usize, bd_shift: u32, range: u32) {
    let n = match n {
        4 | 8 | 16 => n,
        _ => 32,
    };
    let step = 32 / n;
    let m = |j: usize, k: usize| -> i64 {
        let v = if dst { DST_MATRIX.get(j).and_then(|r| r.get(k)) } else { TRANS_MATRIX.get(j * step).and_then(|r| r.get(k)) };
        v.map_or(0, |&v| v as i64)
    };
    let (lo, hi) = coeff_range(range);
    let (mx, my) = (max_x.min(n - 1), max_y.min(n - 1));
    // 1. columns: g[x][y] = Clip3(coeffMin, coeffMax, (sum_j M[j][y] * d[x][j] + 64) >> 7)
    let mut g = [0i64; 32 * 32];
    for x in 0..=mx {
        for y in 0..n {
            let s: i64 = (0..=my).map(|j| m(j, y) * c.get(j * n + x).map_or(0, |&d| d as i64)).sum();
            if let Some(slot) = g.get_mut(y * n + x) {
                *slot = ((s + 64) >> 7).clamp(lo, hi);
            }
        }
    }
    // 2. rows: r[x][y] = (sum_j M[j][x] * g[j][y] + round) >> bdShift
    let round = 1i64 << bd_shift.saturating_sub(1);
    for y in 0..n {
        for x in 0..n {
            let s: i64 = (0..=mx).map(|j| m(j, x) * g.get(y * n + j).copied().unwrap_or(0)).sum();
            if let Some(r) = c.get_mut(y * n + x) {
                *r = ((s + round) >> bd_shift).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
            }
        }
    }
}

/// CoeffMinY / CoeffMaxY (or C) of log2TransformRange `range` (7-27 .. 7-30).
#[inline]
pub fn coeff_range(range: u32) -> (i64, i64) {
    let r = range.min(32);
    (-(1i64 << r), (1i64 << r) - 1)
}

/// DC-only inverse DCT: every residual sample gets the same value (`range`: log2TransformRange,
/// 15 unless extended precision processing widens the intermediate values).
pub fn inverse_dc(dc: i32, bd_shift: u32, range: u32) -> i32 {
    let (lo, hi) = coeff_range(range);
    let e = ((64 * dc as i64 + 64) >> 7).clamp(lo, hi);
    ((64 * e + (1i64 << bd_shift.saturating_sub(1))) >> bd_shift).clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

/// Transform skip residual (8-298, 8-299): r = (d << tsShift + round) >> bdShift, with
/// tsShift = 5 + Log2(nTbS), or Min(5, bdShift - 2) + Log2(nTbS) with extended precision
/// processing (whose coefficients reach 2^22, so the shifted value needs 64 bits).
pub fn transform_skip(c: &mut [i32], n: usize, bd_shift: u32, extended: bool) {
    let ts_shift = if extended { 5.min(bd_shift.saturating_sub(2)) } else { 5 } + n.trailing_zeros();
    let round = 1i64 << bd_shift.saturating_sub(1);
    for v in c.iter_mut().take(n * n) {
        *v = ((((*v as i64) << ts_shift) + round) >> bd_shift).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The direct matrix product of 8.6.4.2 (the original implementation), as the reference.
    fn reference(c: &mut [i32], n: usize, dst: bool, max_x: usize, max_y: usize, bd_shift: u32) {
        let mut tmp = [0i32; 32 * 32];
        let step = 32 / n;
        for x in 0..=max_x {
            for y in 0..n {
                let mut s = 0i32;
                for j in 0..=max_y {
                    let m = if dst { DST_MATRIX[j][y] as i32 } else { TRANS_MATRIX[j * step][y] as i32 };
                    s += m * c[j * n + x];
                }
                tmp[y * n + x] = ((s + 64) >> 7).clamp(-32768, 32767);
            }
        }
        let round = 1 << (bd_shift - 1);
        for y in 0..n {
            for x in 0..n {
                let mut s = 0i32;
                for j in 0..=max_x {
                    let m = if dst { DST_MATRIX[j][x] as i32 } else { TRANS_MATRIX[j * step][x] as i32 };
                    s += m * tmp[y * n + j];
                }
                c[y * n + x] = (s + round) >> bd_shift;
            }
        }
    }

    #[test]
    fn matches_the_direct_matrix_product() {
        // sparse and dense blocks, extreme coefficients, every size, DST, 8- and 10-bit shifts
        let mut rng = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        for &(n, dst) in &[(4usize, true), (4, false), (8, false), (16, false), (32, false)] {
            for case in 0..400 {
                let (max_x, max_y) = ((next() as usize) % n, (next() as usize) % n);
                let density = [2u64, 8, 50, 100][case % 4];
                let mut c = vec![0i32; n * n];
                for y in 0..=max_y {
                    for x in 0..=max_x {
                        if next() % 100 < density {
                            c[y * n + x] = match next() % 8 {
                                0 => 32767,
                                1 => -32768,
                                _ => (next() % 2001) as i32 - 1000,
                            };
                        }
                    }
                }
                for bd_shift in [12u32, 10] {
                    let (mut a, mut b) = (c.clone(), c.clone());
                    inverse_transform(&mut a, n, dst, max_x, max_y, bd_shift);
                    reference(&mut b, n, dst, max_x, max_y, bd_shift);
                    assert_eq!(a, b, "n {n} dst {dst} max ({max_x}, {max_y}) shift {bd_shift}");
                }
            }
        }
    }

    /// The extended-precision transform: the reference matrix product with the intermediate
    /// clip at 2^range and 64-bit sums; at range 15 it is the 16-bit transform.
    #[test]
    fn wide_transform_matches_the_matrix_product() {
        fn reference_wide(c: &mut [i32], n: usize, dst: bool, bd_shift: u32, range: u32) {
            let step = 32 / n;
            let m = |j: usize, k: usize| if dst { DST_MATRIX[j][k] as i64 } else { TRANS_MATRIX[j * step][k] as i64 };
            let (lo, hi) = (-(1i64 << range), (1i64 << range) - 1);
            let mut g = vec![0i64; n * n];
            for x in 0..n {
                for y in 0..n {
                    let s: i64 = (0..n).map(|j| m(j, y) * c[j * n + x] as i64).sum();
                    g[y * n + x] = ((s + 64) >> 7).clamp(lo, hi);
                }
            }
            for y in 0..n {
                for x in 0..n {
                    let s: i64 = (0..n).map(|j| m(j, x) * g[y * n + j]).sum();
                    c[y * n + x] = ((s + (1 << (bd_shift - 1))) >> bd_shift) as i32;
                }
            }
        }
        let mut rng = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        for &(n, dst) in &[(4usize, true), (4, false), (8, false), (16, false), (32, false)] {
            for case in 0..60 {
                let range = [15u32, 16, 18, 22][case % 4];
                let lim = 1i64 << range;
                let mut c = vec![0i32; n * n];
                for v in c.iter_mut() {
                    if next() % 3 == 0 {
                        *v = match next() % 6 {
                            0 => (lim - 1) as i32,
                            1 => -lim as i32,
                            _ => ((next() % (2 * lim as u64)) as i64 - lim) as i32,
                        };
                    }
                }
                let bd_shift = [11u32, 12][case % 2];
                let (mut a, mut b) = (c.clone(), c.clone());
                inverse_transform_wide(&mut a, n, dst, n - 1, n - 1, bd_shift, range);
                reference_wide(&mut b, n, dst, bd_shift, range);
                assert_eq!(a, b, "n {n} dst {dst} range {range}");
                if range == 15 {
                    let mut d = c.clone();
                    inverse_transform(&mut d, n, dst, n - 1, n - 1, bd_shift);
                    assert_eq!(a, d, "n {n} dst {dst}: wide at range 15");
                }
            }
        }
    }

    #[test]
    fn dc_only_matches_full_transform() {
        for &n in &[4usize, 8, 16, 32] {
            for dc in [-300, -1, 1, 7, 64, 1000] {
                let mut c = vec![0i32; n * n];
                c[0] = dc;
                inverse_transform(&mut c, n, false, 0, 0, 12);
                let v = inverse_dc(dc, 12, 15);
                assert!(c.iter().all(|&x| x == v), "n {n} dc {dc}");
            }
        }
    }

    #[test]
    fn bounded_region_matches_full() {
        let n = 16;
        let mut c = vec![0i32; n * n];
        c[0] = 50;
        c[1] = -20;
        c[2 * n + 3] = 9;
        let mut a = c.clone();
        inverse_transform(&mut a, n, false, 3, 2, 12);
        let mut b = c.clone();
        inverse_transform(&mut b, n, false, n - 1, n - 1, 12);
        assert_eq!(a, b);
    }
}
