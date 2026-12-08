//! Buffered response framing: status lines and dot-terminated multi-line blocks.
//!
//! The reader owns the stream and a single [`BytesMut`]. Responses are carved out of the
//! buffer with `split_to`, so a multi-line body is returned as a zero-copy [`Bytes`] and
//! any bytes belonging to the *next* (pipelined) response simply stay in the buffer.
//!
//! Terminator search is incremental: `scanned` remembers how much of the buffer has
//! already been searched, and each new read only rescans the last 4 bytes of the old
//! data (the terminator is 5 bytes, so it can straddle at most 4) plus the new data.
//! Total work is therefore linear in the body size however the TCP stream is chopped up.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use bytes::{Buf, Bytes, BytesMut};
use memchr::memmem;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::error::Error;
use crate::rate::RateLimiter;

/// Longest status line we accept (RFC 3977 says 512 bytes; be lenient).
const MAX_LINE: usize = 8 * 1024;
/// Default largest multi-line block we accept. Articles are < 1 MiB in practice.
pub(crate) const DEFAULT_MAX_BLOCK: usize = 8 * 1024 * 1024;
/// Grow the buffer when less than this much spare room is left.
const MIN_SPARE: usize = 16 * 1024;
const READ_CHUNK: usize = 64 * 1024;

const TERMINATOR: &[u8] = b"\r\n.\r\n";

/// A parsed status line: three-digit code plus the rest of the line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Status {
    pub(crate) code: u16,
    pub(crate) message: String,
}

pub(crate) struct FrameReader<S> {
    io: S,
    buf: BytesMut,
    /// Bytes at the front of `buf` already searched without finding what we want.
    scanned: usize,
    timeout: Duration,
    max_block: usize,
    counter: Arc<AtomicU64>,
    limiter: Option<Arc<dyn RateLimiter>>,
    finder: memmem::Finder<'static>,
}

impl<S: AsyncRead + AsyncWrite + Unpin> FrameReader<S> {
    pub(crate) fn new(
        io: S,
        timeout: Duration,
        max_block: usize,
        counter: Arc<AtomicU64>,
        limiter: Option<Arc<dyn RateLimiter>>,
    ) -> Self {
        FrameReader {
            io,
            buf: BytesMut::with_capacity(READ_CHUNK),
            scanned: 0,
            timeout,
            max_block,
            counter,
            limiter,
            finder: memmem::Finder::new(TERMINATOR),
        }
    }

    /// Write all of `data` and flush, subject to the idle timeout.
    pub(crate) async fn write_all(&mut self, data: &[u8]) -> Result<(), Error> {
        let fut = async {
            self.io.write_all(data).await?;
            self.io.flush().await
        };
        match tokio::time::timeout(self.timeout, fut).await {
            Ok(r) => r.map_err(Error::Io),
            Err(_) => Err(Error::Timeout),
        }
    }

    /// Read more bytes from the socket into the buffer.
    async fn fill(&mut self) -> Result<(), Error> {
        if self.buf.capacity() - self.buf.len() < MIN_SPARE {
            self.buf.reserve(READ_CHUNK);
        }
        let n = match tokio::time::timeout(self.timeout, self.io.read_buf(&mut self.buf)).await {
            Ok(r) => r?,
            Err(_) => return Err(Error::Timeout),
        };
        if n == 0 {
            return Err(Error::Closed);
        }
        self.counter.fetch_add(n as u64, Ordering::Relaxed);
        if let Some(limiter) = &self.limiter {
            let pause = limiter.consume(n);
            if !pause.is_zero() {
                tokio::time::sleep(pause).await;
            }
        }
        Ok(())
    }

    /// Read one status line.
    pub(crate) async fn read_status(&mut self) -> Result<Status, Error> {
        loop {
            if let Some(p) = memchr::memchr(b'\n', &self.buf[self.scanned..]) {
                let end = self.scanned + p;
                let line = self.buf.split_to(end + 1);
                self.scanned = 0;
                return parse_status(&line);
            }
            self.scanned = self.buf.len();
            if self.scanned > MAX_LINE {
                return Err(Error::Protocol("status line too long".into()));
            }
            self.fill().await?;
        }
    }

    /// Read a dot-terminated block (the part after a `222`/`220`/... status line).
    ///
    /// Returns everything before the terminating `.\r\n` line **including** the CRLF of
    /// the last data line, still dot-stuffed. An empty block yields empty `Bytes`.
    pub(crate) async fn read_block(&mut self) -> Result<Bytes, Error> {
        loop {
            if self.buf.starts_with(b".\r\n") {
                self.buf.advance(3);
                self.scanned = 0;
                return Ok(Bytes::new());
            }
            let from = self.scanned.saturating_sub(TERMINATOR.len() - 1);
            if let Some(p) = self.finder.find(&self.buf[from..]) {
                let end = from + p + 2; // keep the CRLF that ends the last data line
                let data = self.buf.split_to(end).freeze();
                self.buf.advance(3); // the ".\r\n"
                self.scanned = 0;
                return Ok(data);
            }
            self.scanned = self.buf.len();
            // Checked before reading more, so the buffer never grows past the limit
            // plus one read chunk.
            if self.scanned > self.max_block {
                return Err(Error::Protocol(format!(
                    "multi-line block exceeds {} bytes",
                    self.max_block
                )));
            }
            self.fill().await?;
        }
    }
}

fn parse_status(line: &[u8]) -> Result<Status, Error> {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let bad = || {
        Error::Protocol(format!(
            "malformed status line: {:?}",
            String::from_utf8_lossy(&line[..line.len().min(80)])
        ))
    };
    if line.len() < 3 || !line[..3].iter().all(u8::is_ascii_digit) {
        return Err(bad());
    }
    if line.len() > 3 && line[3] != b' ' {
        return Err(bad());
    }
    let code = u16::from(line[0] - b'0') * 100
        + u16::from(line[1] - b'0') * 10
        + u16::from(line[2] - b'0');
    let message = String::from_utf8_lossy(line.get(4..).unwrap_or_default()).into_owned();
    Ok(Status { code, message })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use tokio::io::ReadBuf;

    /// Yields the given chunks one per `poll_read`, then EOF. Writes are discarded.
    struct Chunks(VecDeque<Vec<u8>>);

    impl AsyncRead for Chunks {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<std::io::Result<()>> {
            if let Some(mut c) = self.0.pop_front() {
                let n = c.len().min(buf.remaining());
                buf.put_slice(&c[..n]);
                if n < c.len() {
                    self.0.push_front(c.split_off(n));
                }
            }
            Poll::Ready(Ok(()))
        }
    }
    impl AsyncWrite for Chunks {
        fn poll_write(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            b: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            Poll::Ready(Ok(b.len()))
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    fn reader(chunks: Vec<Vec<u8>>) -> FrameReader<Chunks> {
        FrameReader::new(
            Chunks(chunks.into()),
            Duration::from_secs(5),
            DEFAULT_MAX_BLOCK,
            Arc::new(AtomicU64::new(0)),
            None,
        )
    }

    fn split_at_points(data: &[u8], points: &[usize]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let mut prev = 0;
        for &p in points {
            out.push(data[prev..p].to_vec());
            prev = p;
        }
        out.push(data[prev..].to_vec());
        out.retain(|c| !c.is_empty());
        out
    }

    #[tokio::test]
    async fn status_line_parsing() {
        let mut r = reader(vec![b"200 hello there\r\n".to_vec()]);
        let s = r.read_status().await.unwrap();
        assert_eq!(
            s,
            Status {
                code: 200,
                message: "hello there".into()
            }
        );

        let mut r = reader(vec![b"205\r\n".to_vec()]);
        assert_eq!(r.read_status().await.unwrap().message, "");

        for bad in [&b"hello\r\n"[..], b"20 x\r\n", b"2000 x\r\n", b"\r\n"] {
            let mut r = reader(vec![bad.to_vec()]);
            assert!(
                matches!(r.read_status().await, Err(Error::Protocol(_))),
                "{bad:?}"
            );
        }
    }

    #[tokio::test]
    async fn status_line_split_everywhere() {
        let data = b"222 0 <a@b>\r\n";
        for p in 1..data.len() {
            let mut r = reader(split_at_points(data, &[p]));
            let s = r.read_status().await.unwrap();
            assert_eq!(s.code, 222);
            assert_eq!(s.message, "0 <a@b>");
        }
    }

    #[tokio::test]
    async fn block_split_at_every_single_point() {
        let data = b"222 0 <a@b>\r\nline one\r\n..stuffed\r\nlast\r\n.\r\n205 bye\r\n";
        for p in 1..data.len() {
            let mut r = reader(split_at_points(data, &[p]));
            assert_eq!(r.read_status().await.unwrap().code, 222);
            let b = r.read_block().await.unwrap();
            assert_eq!(&b[..], b"line one\r\n..stuffed\r\nlast\r\n", "split at {p}");
            assert_eq!(r.read_status().await.unwrap().code, 205, "split at {p}");
        }
    }

    #[tokio::test]
    async fn block_split_at_every_pair_of_points_and_bytewise() {
        let data = b"222 x\r\nab\r\n.\r\n";
        let n = data.len();
        for p in 1..n {
            for q in p + 1..n {
                let mut r = reader(split_at_points(data, &[p, q]));
                r.read_status().await.unwrap();
                assert_eq!(&r.read_block().await.unwrap()[..], b"ab\r\n");
            }
        }
        let singles: Vec<Vec<u8>> = data.iter().map(|b| vec![*b]).collect();
        let mut r = reader(singles);
        r.read_status().await.unwrap();
        assert_eq!(&r.read_block().await.unwrap()[..], b"ab\r\n");
    }

    #[tokio::test]
    async fn empty_block_with_dot_right_after_status() {
        for chunks in [
            vec![b"222 x\r\n.\r\nNEXT\r\n".to_vec()],
            vec![
                b"222 x\r\n".to_vec(),
                b".".to_vec(),
                b"\r".to_vec(),
                b"\n".to_vec(),
                b"NEXT\r\n".to_vec(),
            ],
            vec![b"222 x\r\n.\r".to_vec(), b"\nNEXT\r\n".to_vec()],
        ] {
            let mut r = reader(chunks);
            r.read_status().await.unwrap();
            assert!(r.read_block().await.unwrap().is_empty());
            assert!(matches!(r.read_status().await, Err(Error::Protocol(_)))); // "NEXT" is not a status
        }
    }

    #[tokio::test]
    async fn block_that_is_only_a_blank_line() {
        let mut r = reader(vec![b"222 x\r\n\r\n.\r\n".to_vec()]);
        r.read_status().await.unwrap();
        assert_eq!(&r.read_block().await.unwrap()[..], b"\r\n");
    }

    #[tokio::test]
    async fn dot_stuffed_terminator_lookalike_is_not_terminator() {
        // "..\r\n" inside a body must not end it.
        let mut r = reader(vec![b"222 x\r\na\r\n..\r\nb\r\n.\r\n".to_vec()]);
        r.read_status().await.unwrap();
        assert_eq!(&r.read_block().await.unwrap()[..], b"a\r\n..\r\nb\r\n");
    }

    #[tokio::test]
    async fn pipelined_responses_share_one_buffer() {
        let mut r = reader(vec![
            b"222 0 <1>\r\nA\r\n.\r\n430 no\r\n222 0 <3>\r\nC\r\n.\r\n".to_vec(),
        ]);
        r.read_status().await.unwrap();
        assert_eq!(&r.read_block().await.unwrap()[..], b"A\r\n");
        assert_eq!(r.read_status().await.unwrap().code, 430);
        r.read_status().await.unwrap();
        assert_eq!(&r.read_block().await.unwrap()[..], b"C\r\n");
    }

    #[tokio::test]
    async fn eof_mid_block_is_closed() {
        let mut r = reader(vec![b"222 x\r\npartial".to_vec()]);
        r.read_status().await.unwrap();
        assert!(matches!(r.read_block().await, Err(Error::Closed)));
    }

    #[tokio::test]
    async fn large_block_in_small_chunks_is_linear() {
        let mut body = Vec::new();
        for i in 0..20_000 {
            body.extend_from_slice(format!("line {i}\r\n").as_bytes());
        }
        let mut data = b"222 x\r\n".to_vec();
        data.extend_from_slice(&body);
        data.extend_from_slice(b".\r\n");
        let chunks: Vec<Vec<u8>> = data.chunks(7).map(<[u8]>::to_vec).collect();
        let mut r = reader(chunks);
        r.read_status().await.unwrap();
        let b = r.read_block().await.unwrap();
        assert_eq!(&b[..], &body[..]);
    }
}
