//! Dense matrices over GF(2^16): independent-row selection and Gauss-Jordan
//! inversion, used to solve for missing input slices.

use crate::gf;
use rayon::prelude::*;

/// Row-major dense matrix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Matrix {
    rows: usize,
    cols: usize,
    data: Vec<u16>,
}

impl Matrix {
    pub(crate) fn zeros(rows: usize, cols: usize) -> Self {
        Self {
            rows,
            cols,
            data: vec![0; rows * cols],
        }
    }

    pub(crate) fn from_rows(rows: &[Vec<u16>]) -> Self {
        let cols = rows.first().map_or(0, Vec::len);
        let mut m = Self::zeros(rows.len(), cols);
        for (r, row) in rows.iter().enumerate() {
            m.row_mut(r).copy_from_slice(row);
        }
        m
    }

    pub(crate) fn identity(n: usize) -> Self {
        let mut m = Self::zeros(n, n);
        for i in 0..n {
            m.set(i, i, 1);
        }
        m
    }

    pub(crate) fn rows(&self) -> usize {
        self.rows
    }

    pub(crate) fn get(&self, r: usize, c: usize) -> u16 {
        self.data[r * self.cols + c]
    }

    pub(crate) fn set(&mut self, r: usize, c: usize, v: u16) {
        self.data[r * self.cols + c] = v;
    }

    pub(crate) fn row(&self, r: usize) -> &[u16] {
        &self.data[r * self.cols..(r + 1) * self.cols]
    }

    fn row_mut(&mut self, r: usize) -> &mut [u16] {
        &mut self.data[r * self.cols..(r + 1) * self.cols]
    }

    #[cfg(test)]
    pub(crate) fn mul(&self, other: &Self) -> Self {
        assert_eq!(self.cols, other.rows);
        let mut out = Self::zeros(self.rows, other.cols);
        for r in 0..self.rows {
            for c in 0..other.cols {
                let mut acc = 0u16;
                for k in 0..self.cols {
                    acc ^= gf::mul(self.get(r, k), other.get(k, c));
                }
                out.set(r, c, acc);
            }
        }
        out
    }

    /// Invert a square matrix by Gauss-Jordan elimination. `None` if singular.
    pub(crate) fn invert(&self) -> Option<Self> {
        assert_eq!(self.rows, self.cols, "only square matrices invert");
        let n = self.rows;
        let mut a = self.clone();
        let mut inv = Self::identity(n);
        for col in 0..n {
            let pivot = (col..n).find(|&r| a.get(r, col) != 0)?;
            if pivot != col {
                a.swap_rows(pivot, col);
                inv.swap_rows(pivot, col);
            }
            let scale = gf::inv(a.get(col, col));
            scale_row(a.row_mut(col), scale);
            scale_row(inv.row_mut(col), scale);

            let pivot_a = a.row(col).to_vec();
            let pivot_i = inv.row(col).to_vec();
            let cols = n;
            let eliminate = |(r, (row_a, row_i)): (usize, (&mut [u16], &mut [u16]))| {
                if r == col {
                    return;
                }
                let factor = row_a[col];
                if factor != 0 {
                    axpy(row_a, &pivot_a, factor);
                    axpy(row_i, &pivot_i, factor);
                }
            };
            if n >= 128 {
                a.data
                    .par_chunks_mut(cols)
                    .zip(inv.data.par_chunks_mut(cols))
                    .enumerate()
                    .for_each(eliminate);
            } else {
                a.data
                    .chunks_mut(cols)
                    .zip(inv.data.chunks_mut(cols))
                    .enumerate()
                    .for_each(eliminate);
            }
        }
        Some(inv)
    }

    fn swap_rows(&mut self, a: usize, b: usize) {
        if a == b {
            return;
        }
        for c in 0..self.cols {
            self.data.swap(a * self.cols + c, b * self.cols + c);
        }
    }
}

fn scale_row(row: &mut [u16], factor: u16) {
    for v in row {
        *v = gf::mul(*v, factor);
    }
}

/// `row ^= factor * pivot`.
fn axpy(row: &mut [u16], pivot: &[u16], factor: u16) {
    for (v, p) in row.iter_mut().zip(pivot) {
        *v ^= gf::mul(*p, factor);
    }
}

/// Greedily picks candidate rows that are linearly independent until `want`
/// have been found. Returns the indices of the chosen candidates (in the order
/// they were accepted); fewer than `want` if the candidates do not span.
pub(crate) fn select_independent_rows<I>(candidates: I, want: usize) -> Vec<usize>
where
    I: IntoIterator<Item = Vec<u16>>,
{
    // Echelon basis: (pivot column, row normalised so row[pivot] == 1).
    let mut basis: Vec<(usize, Vec<u16>)> = Vec::with_capacity(want);
    let mut chosen = Vec::with_capacity(want);
    if want == 0 {
        return chosen;
    }
    for (index, mut row) in candidates.into_iter().enumerate() {
        for (pivot, b) in &basis {
            let f = row[*pivot];
            if f != 0 {
                axpy(&mut row, b, f);
            }
        }
        if let Some(pivot) = row.iter().position(|&v| v != 0) {
            let scale = gf::inv(row[pivot]);
            scale_row(&mut row, scale);
            // Keep the basis fully reduced on the new pivot column.
            for (_, b) in &mut basis {
                let f = b[pivot];
                if f != 0 {
                    axpy(b, &row, f);
                }
            }
            basis.push((pivot, row));
            chosen.push(index);
            if chosen.len() == want {
                break;
            }
        }
    }
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vandermonde(exponents: &[u32], logs: &[u32]) -> Matrix {
        let rows: Vec<Vec<u16>> = exponents
            .iter()
            .map(|&e| logs.iter().map(|&l| gf::coefficient(l, e)).collect())
            .collect();
        Matrix::from_rows(&rows)
    }

    #[test]
    fn inverse_times_matrix_is_identity() {
        let logs = gf::input_logs(40).unwrap();
        for n in [1usize, 2, 5, 17, 40] {
            let exps: Vec<u32> = (0..n as u32).map(|e| e * 3 + 1).collect();
            let m = vandermonde(&exps, &logs[..n]);
            let inv = m.invert().expect("par2 submatrix is invertible");
            assert_eq!(m.mul(&inv), Matrix::identity(n));
            assert_eq!(inv.mul(&m), Matrix::identity(n));
        }
    }

    #[test]
    fn large_inverse_uses_parallel_path() {
        let logs = gf::input_logs(150).unwrap();
        let exps: Vec<u32> = (0..150).collect();
        let m = vandermonde(&exps, &logs);
        let inv = m.invert().unwrap();
        assert_eq!(m.mul(&inv), Matrix::identity(150));
    }

    #[test]
    fn singular_matrix_is_detected() {
        let m = Matrix::from_rows(&[vec![1, 2], vec![2, 4]]);
        // Row 2 = 2 * row 1 in GF(2^16) as well (2*1=2, 2*2=4).
        assert!(m.invert().is_none());
        assert!(Matrix::zeros(3, 3).invert().is_none());
    }

    #[test]
    fn selection_skips_dependent_rows() {
        // The sabnzbd "unsolvable" case: input slices 0 and 2 (logs 1 and 4) missing,
        // recovery exponents 0, 21845, 21846.
        let logs = [1u32, 4];
        let row = |e: u32| {
            logs.iter()
                .map(|&l| gf::coefficient(l, e))
                .collect::<Vec<_>>()
        };
        assert_eq!(row(21845)[0], row(21845)[1]);
        let chosen = select_independent_rows([row(0), row(21845), row(21846)], 2);
        assert_eq!(chosen, vec![0, 2]);
        let chosen = select_independent_rows([row(0), row(21845)], 2);
        assert_eq!(chosen, vec![0]);
    }
}
