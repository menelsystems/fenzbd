//! The windowed linear-combination engine shared by repair and creation.
//!
//! Every output slice is a GF(2^16) linear combination of input slices:
//! `out[k] = Σ_i coeff[k][i] · in[i]`. Slices can be large and numerous, so
//! the slice byte range is processed in windows: for each window all outputs
//! are held in memory, inputs are streamed through in small batches (read in
//! parallel with positional reads) and the multiply-accumulate is split across
//! rayon tasks by output and by sub-chunk of the window.
//!
//! Memory: window buffers for all outputs and one batch of inputs plus the
//! multiplication tables of a batch are kept within the caller's limit (see
//! [`Plan`]); the floor is `(outputs + 1) * 64 + outputs * ~1 KiB` bytes.

use crate::error::Result;
use crate::gf::MulTable;
use crate::io::{Source, sat_usize};
use crate::progress::{Progress, ProgressEvent, Stage, check_cancel};
use rayon::prelude::*;

/// A slice-sized input: `len` data bytes at `offset` in `source`, zero-padded
/// to the slice size.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Input<'a> {
    pub(crate) source: &'a Source,
    pub(crate) offset: u64,
    pub(crate) len: u64,
}

const SUB_CHUNK: usize = 32 * 1024;
const MAX_BATCH: usize = 16;
/// Smallest window (bytes); windows are multiples of this.
const WINDOW_ALIGN: usize = 64;
/// Memory of one per-(output, input) multiplication table.
const TABLE_BYTES: usize = std::mem::size_of::<Option<MulTable>>();

/// How the slice byte range is split up for a given memory budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    /// Inputs read and multiplied per step.
    pub(crate) batch: usize,
    /// Bytes of each slice processed per window.
    pub(crate) window: usize,
}

impl Plan {
    /// Choose batch and window so that the buffers and tables fit `limit`:
    /// `(outputs + batch) * window + outputs * batch * TABLE_BYTES <= limit`,
    /// unless even the smallest plan (batch 1, 64-byte window) is larger.
    pub(crate) fn new(slice_size: u64, outputs: usize, inputs: usize, limit: usize) -> Self {
        let mut batch = inputs.clamp(1, MAX_BATCH);
        while batch > 1 && outputs.saturating_mul(batch).saturating_mul(TABLE_BYTES) > limit / 2 {
            batch /= 2;
        }
        let tables = outputs.saturating_mul(batch).saturating_mul(TABLE_BYTES);
        let per = limit.saturating_sub(tables) / (outputs + batch);
        let window = (per / WINDOW_ALIGN).max(1) * WINDOW_ALIGN;
        let slice = sat_usize(slice_size);
        Self {
            batch,
            window: if window >= slice { slice } else { window },
        }
    }

    /// Bytes held in buffers and tables while computing.
    pub(crate) fn bytes(&self, outputs: usize) -> usize {
        (outputs + self.batch) * self.window + outputs * self.batch * TABLE_BYTES
    }

    /// The memory upper bound for any limit: `max(limit, minimal plan)`.
    #[cfg(test)]
    pub(crate) fn upper_bound(outputs: usize, limit: usize) -> usize {
        limit.max((outputs + 1) * WINDOW_ALIGN + outputs * TABLE_BYTES)
    }
}

/// Compute all outputs window by window; `sink(window_offset, outputs)` is
/// called once per window in increasing offset order, each output holding the
/// bytes `[window_offset, window_offset + len)` of its slice.
pub(crate) fn combine(
    inputs: &[Input<'_>],
    coeffs: &[Vec<u16>],
    slice_size: u64,
    memory_limit: usize,
    progress: &dyn Progress,
    stage: Stage,
    mut sink: impl FnMut(u64, &[Vec<u8>]) -> Result<()>,
) -> Result<()> {
    let outputs = coeffs.len();
    if outputs == 0 {
        return Ok(());
    }
    let plan = Plan::new(slice_size, outputs, inputs.len(), memory_limit);
    let (batch, window) = (plan.batch, plan.window as u64);
    tracing::debug!(
        outputs,
        batch,
        window,
        bytes = plan.bytes(outputs),
        "linear combination plan"
    );
    let mut out_bufs: Vec<Vec<u8>> = vec![Vec::new(); outputs];
    let mut in_bufs: Vec<Vec<u8>> = vec![vec![0u8; plan.window]; batch];
    let total = slice_size * inputs.len().max(1) as u64;
    let mut done = 0u64;

    let mut w = 0u64;
    while w < slice_size {
        let cw = sat_usize(window.min(slice_size - w));
        for o in &mut out_bufs {
            o.clear();
            o.resize(cw, 0);
        }
        for start in (0..inputs.len()).step_by(batch) {
            check_cancel(progress)?;
            let end = (start + batch).min(inputs.len());
            let chunk = &inputs[start..end];
            in_bufs[..chunk.len()]
                .par_iter_mut()
                .zip(chunk.par_iter())
                .try_for_each(|(buf, input)| {
                    input.source.read_padded(
                        &mut buf[..cw],
                        input.offset + w,
                        input.offset + input.len,
                    )
                })?;
            // Multiplication tables for this batch, per output.
            let tables: Vec<Vec<Option<MulTable>>> = coeffs
                .par_iter()
                .map(|row| {
                    row[start..end]
                        .iter()
                        .map(|&c| (c != 0).then(|| MulTable::new(c)))
                        .collect()
                })
                .collect();
            let ins = &in_bufs;
            out_bufs
                .par_iter_mut()
                .zip(tables.par_iter())
                .for_each(|(out, row_tables)| {
                    out.par_chunks_mut(SUB_CHUNK)
                        .enumerate()
                        .for_each(|(ci, dst)| {
                            let from = ci * SUB_CHUNK;
                            for (j, table) in row_tables.iter().enumerate() {
                                if let Some(t) = table {
                                    t.mul_acc(dst, &ins[j][from..from + dst.len()]);
                                }
                            }
                        });
                });
            done += (cw * chunk.len()) as u64;
            progress.event(&ProgressEvent::Advanced { stage, done, total });
        }
        sink(w, &out_bufs)?;
        w += cw as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gf;
    use crate::progress::NoProgress;

    #[test]
    fn plan_respects_the_memory_limit() {
        for outputs in [1usize, 3, 100, 2000] {
            for inputs in [1usize, 5, 16, 30_000] {
                for slice in [4u64, 52, 65_536, 1 << 20, 1 << 32] {
                    for limit in [0usize, 1, 4096, 1 << 20, 64 << 20, 1 << 30] {
                        let plan = Plan::new(slice, outputs, inputs, limit);
                        assert!(plan.batch >= 1 && plan.window >= 4);
                        assert!(plan.window as u64 <= slice.max(64));
                        assert!(
                            plan.bytes(outputs) <= Plan::upper_bound(outputs, limit),
                            "{outputs} {inputs} {slice} {limit}: {plan:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn windows_cover_everything_and_match_scalar() {
        let dir = tempfile::tempdir().unwrap();
        let slice = 200_000u64;
        let n = 5;
        let mut data = vec![0u8; slice as usize * n - 1000];
        let mut x: u32 = 1;
        for b in &mut data {
            x = x.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
            *b = (x >> 24) as u8;
        }
        let path = dir.path().join("in.bin");
        std::fs::write(&path, &data).unwrap();
        let src = Source::open(std::slice::from_ref(&path), None).unwrap();
        let inputs: Vec<Input<'_>> = (0..n)
            .map(|i| {
                let off = i as u64 * slice;
                Input {
                    source: &src,
                    offset: off,
                    len: (data.len() as u64 - off).min(slice),
                }
            })
            .collect();
        let coeffs: Vec<Vec<u16>> = (0..3u32)
            .map(|e| (0..n as u32).map(|i| gf::coefficient(i + 1, e)).collect())
            .collect();
        // Expected via straightforward accumulation.
        let mut expected = vec![vec![0u8; slice as usize]; 3];
        for (k, row) in coeffs.iter().enumerate() {
            for (i, &c) in row.iter().enumerate() {
                let mut s = vec![0u8; slice as usize];
                let off = i * slice as usize;
                let end = (off + slice as usize).min(data.len());
                s[..end - off].copy_from_slice(&data[off..end]);
                gf::mul_acc(&mut expected[k], &s, c);
            }
        }
        for limit in [1usize, 300_000, 64 << 20] {
            let mut got = vec![vec![0u8; slice as usize]; 3];
            combine(
                &inputs,
                &coeffs,
                slice,
                limit,
                &NoProgress,
                Stage::Creating,
                |w, outs| {
                    for (g, o) in got.iter_mut().zip(outs) {
                        g[w as usize..w as usize + o.len()].copy_from_slice(o);
                    }
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(got, expected, "limit {limit}");
        }
    }
}
