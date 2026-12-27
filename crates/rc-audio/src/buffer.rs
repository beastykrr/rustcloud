//! A growable, blocking byte buffer that implements Symphonia's [`MediaSource`].
//!
//! HLS playback (and progressive playback before the body completes) streams bytes into the
//! decoder while the decoder is already reading. Symphonia wants a synchronous `Read + Seek`
//! source, so the downloader pushes bytes into a [`GrowingBuffer`] and the decode pump reads
//! from a handle to the same buffer. Reads block on a condition variable until bytes arrive,
//! the producer closes the stream (clean EOF), or the producer cancels it (I/O error, which
//! unwinds the decoder immediately on seek/track change / shutdown).

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::Arc;

use parking_lot::{Condvar, Mutex};
use symphonia::core::io::MediaSource;

struct State {
    data: Vec<u8>,
    closed: bool,
    cancelled: bool,
    error: Option<String>,
    /// Total bytes ever discarded from the front; only used if `discard` is ever enabled.
    offset: u64,
}

struct Inner {
    state: Mutex<State>,
    cv: Condvar,
}

/// Cloneable handle to a growing byte stream. All clones share the same cursor-independent
/// buffer; each handle keeps its own read position.
#[derive(Clone)]
pub struct GrowingBuffer {
    inner: Arc<Inner>,
    pos: u64,
}

impl GrowingBuffer {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(State { data: Vec::new(), closed: false, cancelled: false, error: None, offset: 0 }),
                cv: Condvar::new(),
            }),
            pos: 0,
        }
    }

    /// Number of bytes currently buffered.
    pub fn len(&self) -> u64 {
        self.inner.state.lock().data.len() as u64
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// True once the producer closed the stream.
    pub fn is_closed(&self) -> bool {
        self.inner.state.lock().closed
    }

    /// True if the producer cancelled the stream.
    pub fn is_cancelled(&self) -> bool {
        self.inner.state.lock().cancelled
    }

    /// Current read cursor of this handle.
    pub fn position(&self) -> u64 {
        self.pos
    }

    /// Append bytes and wake any blocked reader.
    pub fn push(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let mut st = self.inner.state.lock();
        if st.closed || st.cancelled {
            return;
        }
        st.data.extend_from_slice(bytes);
        drop(st);
        self.inner.cv.notify_all();
    }

    /// Signal clean end-of-stream. Idempotent.
    pub fn close(&self) {
        let mut st = self.inner.state.lock();
        st.closed = true;
        drop(st);
        self.inner.cv.notify_all();
    }

    /// Abort the stream with an I/O error. Idempotent; the first error message wins.
    pub fn cancel(&self, reason: &str) {
        let mut st = self.inner.state.lock();
        if !st.cancelled {
            st.cancelled = true;
            st.error = Some(reason.to_string());
        }
        drop(st);
        self.inner.cv.notify_all();
    }

    /// Block until at least `min_len` bytes are buffered, the stream is closed, or cancelled.
    /// Returns the number of buffered bytes. `timeout` of `None` waits indefinitely.
    pub fn wait_until(&self, min_len: u64, timeout: Option<std::time::Duration>) -> u64 {
        let mut st = self.inner.state.lock();
        loop {
            let len = st.data.len() as u64;
            if len >= min_len || st.closed || st.cancelled {
                return len;
            }
            if let Some(t) = timeout {
                if self.inner.cv.wait_for(&mut st, t).timed_out() && (st.data.len() as u64) < min_len {
                    return st.data.len() as u64;
                }
            } else {
                self.inner.cv.wait(&mut st);
            }
        }
    }

    /// Wait until the producer signals end-of-stream or cancellation. Returns `true` if the
    /// stream completed cleanly. For tests and the downloader's bookkeeping.
    pub fn wait_closed(&self) -> bool {
        let mut st = self.inner.state.lock();
        loop {
            if st.closed {
                return !st.cancelled;
            }
            if st.cancelled {
                return false;
            }
            self.inner.cv.wait(&mut st);
        }
    }

    /// Total number of bytes that will ever be readable if the stream is closed. `None` while
    /// the producer may still append.
    pub fn total_len_if_closed(&self) -> Option<u64> {
        let st = self.inner.state.lock();
        if st.closed {
            Some(st.data.len() as u64)
        } else {
            None
        }
    }

    /// Read up to `buf.len()` bytes; blocks until data is available, the stream closes (returns
    /// 0), or the stream is cancelled (returns `Err`).
    fn read_blocking(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut st = self.inner.state.lock();
        loop {
            if st.cancelled {
                let msg = st.error.clone().unwrap_or_else(|| "stream cancelled".into());
                return Err(io::Error::new(io::ErrorKind::Other, msg));
            }
            let len = st.data.len() as u64;
            if self.pos < len {
                // `pos` is always within the buffered prefix because we never discard bytes.
                let start = self.pos as usize;
                let end = (start + buf.len()).min(st.data.len());
                let n = end - start;
                buf[..n].copy_from_slice(&st.data[start..end]);
                self.pos += n as u64;
                return Ok(n);
            }
            if st.closed {
                return Ok(0);
            }
            self.inner.cv.wait(&mut st);
        }
    }
}

impl Default for GrowingBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl Read for GrowingBuffer {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.read_blocking(buf)
    }
}

impl Seek for GrowingBuffer {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let st = self.inner.state.lock();
        let len = st.data.len() as u64;
        let target: i64 = match style {
            SeekFrom::Start(n) => n as i64,
            SeekFrom::Current(d) => self.pos as i64 + d,
            SeekFrom::End(d) => {
                if !st.closed {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "cannot seek from end of an open growing buffer",
                    ));
                }
                len as i64 + d
            }
        };
        if target < 0 || target as u64 > len {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "seek out of range"));
        }
        self.pos = target as u64;
        Ok(self.pos)
    }
}

impl MediaSource for GrowingBuffer {
    fn is_seekable(&self) -> bool {
        // Seeking is only meaningful inside already-buffered bytes. We report false so Symphonia
        // never tries to seek the stream behind the pump's back; the pump handles seeking by
        // restarting the decoder at the chosen segment.
        false
    }

    fn byte_len(&self) -> Option<u64> {
        self.total_len_if_closed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Seek, SeekFrom};
    use std::thread;
    use std::time::{Duration, Instant};

    #[test]
    fn blocking_read_wakes_on_push_and_returns_eof_on_close() {
        let mut reader = GrowingBuffer::new();
        let writer = reader.clone();
        let t = thread::spawn(move || {
            thread::sleep(Duration::from_millis(30));
            writer.push(b"hello ");
            thread::sleep(Duration::from_millis(30));
            writer.push(b"world");
            thread::sleep(Duration::from_millis(20));
            writer.close();
        });
        let mut out = Vec::new();
        let started = Instant::now();
        reader.read_to_end(&mut out).unwrap();
        assert_eq!(out, b"hello world");
        t.join().unwrap();
        assert!(started.elapsed() >= Duration::from_millis(70));
        assert!(reader.is_closed());
        // Further reads return 0 immediately.
        let mut b = [0u8; 4];
        assert_eq!(reader.read(&mut b).unwrap(), 0);
    }

    #[test]
    fn cancel_unblocks_reader_with_error() {
        let mut reader = GrowingBuffer::new();
        let writer = reader.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(25));
            writer.cancel("seek superseded");
        });
        let mut b = [0u8; 16];
        let err = reader.read(&mut b).unwrap_err();
        assert!(err.to_string().contains("seek superseded"));
        assert!(reader.is_cancelled());
        // Cancel is sticky; a second call keeps the first reason.
        reader.cancel("second");
        let err2 = reader.read(&mut b).unwrap_err();
        assert!(err2.to_string().contains("seek superseded"));
        // Pushes after cancel are ignored.
        reader.push(b"ignored");
        assert_eq!(reader.len(), 0);
    }

    #[test]
    fn partial_reads_advance_cursor_and_seek_within_buffer() {
        let mut buf = GrowingBuffer::new();
        buf.push(b"0123456789");
        buf.close();
        let mut small = [0u8; 3];
        assert_eq!(buf.read(&mut small).unwrap(), 3);
        assert_eq!(&small, b"012");
        assert_eq!(buf.position(), 3);
        assert_eq!(buf.seek(SeekFrom::Current(-1)).unwrap(), 2);
        let mut one = [0u8; 1];
        buf.read_exact(&mut one).unwrap();
        assert_eq!(&one, b"2");
        assert_eq!(buf.seek(SeekFrom::End(-2)).unwrap(), 8);
        let mut rest = Vec::new();
        buf.read_to_end(&mut rest).unwrap();
        assert_eq!(rest, b"89");
        assert!(buf.seek(SeekFrom::Start(11)).is_err());
    }

    #[test]
    fn seek_from_end_requires_closed_stream() {
        let mut buf = GrowingBuffer::new();
        buf.push(b"abcd");
        assert!(buf.seek(SeekFrom::End(-1)).is_err());
        buf.close();
        assert_eq!(buf.seek(SeekFrom::End(-1)).unwrap(), 3);
    }

    #[test]
    fn byte_len_is_none_until_closed() {
        let buf = GrowingBuffer::new();
        assert_eq!(buf.byte_len(), None);
        buf.push(b"abc");
        assert_eq!(buf.byte_len(), None);
        buf.close();
        assert_eq!(buf.byte_len(), Some(3));
        assert!(!buf.is_seekable());
    }

    #[test]
    fn push_after_close_is_ignored() {
        let buf = GrowingBuffer::new();
        buf.push(b"ab");
        buf.close();
        buf.push(b"cd");
        assert_eq!(buf.len(), 2);
        assert_eq!(buf.wait_until(2, Some(Duration::from_millis(10))), 2);
    }

    #[test]
    fn wait_until_times_out_when_data_is_short() {
        let buf = GrowingBuffer::new();
        buf.push(b"ab");
        let started = Instant::now();
        let n = buf.wait_until(10, Some(Duration::from_millis(20)));
        assert_eq!(n, 2);
        assert!(started.elapsed() >= Duration::from_millis(15));
        buf.close();
        assert_eq!(buf.wait_until(10, None), 2);
    }

    #[test]
    fn multi_megabyte_stream_transfers_intact() {
        let mut reader = GrowingBuffer::new();
        let writer = reader.clone();
        let payload: Vec<u8> = (0..2_000_000u32).map(|i| (i.wrapping_mul(31) >> 3) as u8).collect();
        let expected = payload.clone();
        let t = thread::spawn(move || {
            for chunk in payload.chunks(16_384) {
                writer.push(chunk);
                thread::yield_now();
            }
            writer.close();
        });
        let mut got = Vec::new();
        reader.read_to_end(&mut got).unwrap();
        t.join().unwrap();
        assert_eq!(got.len(), expected.len());
        assert_eq!(got, expected);
    }
}
