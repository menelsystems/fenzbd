//! The windowed linear-combination engine shared by repair and creation.
//!
//! Every output slice is a GF(2^16) linear combination of input slices:
//! `out[k] = Σ_i coeff[k][i] · in[i]`. Slices can be large and numerous, so
//! the slice byte range is processed in windows: for each window all outputs
//! are held in memory, inputs are streamed through in small batches (read in
//! parallel with positional reads) and the multiply-accumulate is split across
//! rayon tasks by output and by sub-chunk of the window.

use crate::error::Result;
use crate::gf::MulTable;
use crate::io::Source;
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
const MIN_WINDOW: u64 = 64 * 1024;

/// Pick the window size for `outputs` output buffers plus a batch of inputs.
fn window_size(slice_size: u64, outputs: usize, batch: usize, memory_limit: usize) -> u64 {
    let per = (memory_limit / (outputs + batch).max(1)) as u64;
    let w = per.max(MIN_WINDOW).min(slice_size);
    if w >= slice_size {
        slice_size
    } else {
        // keep windows a multiple of 64 bytes (and hence of 4)
        (w / 64).max(1) * 64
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
    let batch = inputs.len().clamp(1, MAX_BATCH);
    let window = window_size(slice_size, outputs, batch, memory_limit);
    let mut out_bufs: Vec<Vec<u8>> = vec![Vec::new(); outputs];
    let mut in_bufs: Vec<Vec<u8>> = vec![vec![0u8; window as usize]; batch];
    let total = slice_size * inputs.len().max(1) as u64;
    let mut done = 0u64;

    let mut w = 0u64;
    while w < slice_size {
        let cw = window.min(slice_size - w) as usize;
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
