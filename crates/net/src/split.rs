//! A stream wrapper that sends the first TLS record of a connection in pieces.
//!
//! It sits between TCP and TLS. Outgoing bytes are held back until the first TLS record (the
//! ClientHello) is complete, however many writes the TLS library uses for it. The record is then
//! cut by [`split_hello`] and the pieces are written one by one, each flushed and followed by a
//! short pause, so that with `TCP_NODELAY` each leaves as its own TCP segment. After that the
//! wrapper passes everything through untouched.
//!
//! The held-back bytes are sent when the TLS library flushes, reads (some libraries wait for the
//! server without flushing) or writes again. If the record does not complete within
//! [`HELLO_WAIT`], or the first byte is not a TLS handshake record, the bytes go out unchanged.

use std::collections::VecDeque;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::{Sleep, sleep};

use crate::hello::{RECORD_HEADER, record_len, split_hello};
use crate::route::Strategy;

/// How long to wait for the rest of an incomplete first record.
pub(crate) const HELLO_WAIT: Duration = Duration::from_secs(3);
/// The pause between pieces. Windows timers make it about 15 ms; only the separation matters.
pub(crate) const PART_GAP: Duration = Duration::from_millis(10);
/// The largest possible TLS record: nothing more is held back.
const MAX_HELD: usize = RECORD_HEADER + u16::MAX as usize;

enum State {
    /// Holding back the first bytes until the first record is complete.
    Collecting {
        held: Vec<u8>,
        wait: Option<Pin<Box<Sleep>>>,
    },
    /// Writing the pieces.
    Sending {
        parts: VecDeque<Vec<u8>>,
        offset: usize,
        flushing: bool,
        gap: Option<Pin<Box<Sleep>>>,
    },
    Passthrough,
}

pub(crate) struct SplitHello<S> {
    inner: S,
    strategy: Strategy,
    state: State,
}

impl<S> SplitHello<S> {
    pub(crate) fn new(inner: S, strategy: Strategy) -> SplitHello<S> {
        SplitHello { inner, strategy, state: State::Collecting { held: Vec::new(), wait: None } }
    }
}

/// Is the held-back data ready to be cut (or to be sent as is)?
fn first_record_complete(held: &[u8]) -> bool {
    match held.first() {
        None => false,
        Some(_) if held.len() >= MAX_HELD => true,
        Some(_) => match record_len(held) {
            Some(len) => held.len() >= len,
            // not a handshake record: nothing to cut; a handshake record still missing its header
            None => held.len() >= RECORD_HEADER || held.first() != Some(&0x16),
        },
    }
}

impl<S: AsyncWrite + Unpin> SplitHello<S> {
    /// Moves held-back data out. `Ready(Ok)` once nothing is pending.
    fn poll_drive(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let SplitHello { inner, strategy, state } = self;
        loop {
            match state {
                State::Passthrough => return Poll::Ready(Ok(())),
                State::Collecting { held, wait } => {
                    if held.is_empty() {
                        return Poll::Ready(Ok(()));
                    }
                    let parts = if first_record_complete(held) {
                        split_hello(held, *strategy)
                    } else {
                        let timer = wait.get_or_insert_with(|| Box::pin(sleep(HELLO_WAIT)));
                        ready!(timer.as_mut().poll(cx));
                        vec![std::mem::take(held)]
                    };
                    *state = State::Sending { parts: parts.into(), offset: 0, flushing: false, gap: None };
                }
                State::Sending { parts, offset, flushing, gap } => {
                    if let Some(timer) = gap {
                        ready!(timer.as_mut().poll(cx));
                        *gap = None;
                    }
                    let Some(part) = parts.front() else {
                        *state = State::Passthrough;
                        continue;
                    };
                    while !*flushing && *offset < part.len() {
                        let n = ready!(Pin::new(&mut *inner).poll_write(cx, &part[*offset..]))?;
                        if n == 0 {
                            return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
                        }
                        *offset += n;
                    }
                    *flushing = true;
                    ready!(Pin::new(&mut *inner).poll_flush(cx))?;
                    parts.pop_front();
                    *offset = 0;
                    *flushing = false;
                    if !parts.is_empty() {
                        *gap = Some(Box::pin(sleep(PART_GAP)));
                    }
                }
            }
        }
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncRead for SplitHello<S> {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_drive(cx))?;
        Pin::new(&mut this.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for SplitHello<S> {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        if let State::Collecting { held, .. } = &mut this.state {
            let n = data.len().min(MAX_HELD.saturating_sub(held.len()));
            held.extend_from_slice(&data[..n]);
            // Start sending at once if the record is complete. A pending send is resumed by the
            // next flush, read or write; the bytes are already accepted either way.
            if let Poll::Ready(Err(e)) = this.poll_drive(cx) {
                return Poll::Ready(Err(e));
            }
            return Poll::Ready(Ok(n));
        }
        ready!(this.poll_drive(cx))?;
        Pin::new(&mut this.inner).poll_write(cx, data)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_drive(cx))?;
        Pin::new(&mut this.inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_drive(cx))?;
        Pin::new(&mut this.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use parking_lot::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::time::Instant;

    use super::*;
    use crate::hello::tests::hello;

    #[derive(Debug, PartialEq)]
    enum Op {
        Write(Vec<u8>),
        Flush,
    }

    /// Records every write and flush with its time; reads return end of stream.
    #[derive(Clone, Default)]
    struct Recorder(Arc<Mutex<Vec<(Instant, Op)>>>);

    impl Recorder {
        fn ops(&self) -> Vec<Op> {
            std::mem::take(&mut *self.0.lock()).into_iter().map(|(_, op)| op).collect()
        }
        fn write_times(&self) -> Vec<Instant> {
            self.0.lock().iter().filter(|(_, op)| matches!(op, Op::Write(_))).map(|(t, _)| *t).collect()
        }
    }

    impl AsyncWrite for Recorder {
        fn poll_write(self: Pin<&mut Self>, _: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
            self.0.lock().push((Instant::now(), Op::Write(buf.to_vec())));
            Poll::Ready(Ok(buf.len()))
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            self.0.lock().push((Instant::now(), Op::Flush));
            Poll::Ready(Ok(()))
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    impl AsyncRead for Recorder {
        fn poll_read(self: Pin<&mut Self>, _: &mut Context<'_>, _: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    fn expected(parts: Vec<Vec<u8>>) -> Vec<Op> {
        parts.into_iter().flat_map(|p| [Op::Write(p), Op::Flush]).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn record_written_in_pieces_is_split_with_pauses() {
        let rec = hello("www.youtube.com");
        for strategy in Strategy::ALL {
            let rx = Recorder::default();
            let mut s = SplitHello::new(rx.clone(), strategy);
            // a TLS library may hand over the record in several writes
            for chunk in rec.chunks(40) {
                s.write_all(chunk).await.unwrap();
            }
            let start = Instant::now();
            s.flush().await.unwrap();
            let times = rx.write_times();
            let mut ops = rx.ops();
            assert_eq!(ops.pop(), Some(Op::Flush), "the caller's own flush is passed on");
            assert_eq!(ops, expected(split_hello(&rec, strategy)), "{strategy}");
            for pair in times.windows(2) {
                assert!(pair[1] - pair[0] >= PART_GAP, "{strategy}: pieces too close");
            }
            assert!(Instant::now() - start >= PART_GAP * (times.len() as u32 - 1));
            s.write_all(b"application data").await.unwrap();
            assert_eq!(rx.ops(), vec![Op::Write(b"application data".to_vec())]);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_read_without_flush_sends_the_record() {
        let rec = hello("i.ytimg.com");
        let rx = Recorder::default();
        let mut s = SplitHello::new(rx.clone(), Strategy::Split);
        s.write_all(&rec).await.unwrap();
        let mut buf = [0u8; 8];
        assert_eq!(s.read(&mut buf).await.unwrap(), 0);
        assert_eq!(rx.ops(), expected(split_hello(&rec, Strategy::Split)));
    }

    #[tokio::test(start_paused = true)]
    async fn incomplete_record_goes_out_unchanged_after_the_wait() {
        let rec = hello("www.youtube.com");
        let rx = Recorder::default();
        let mut s = SplitHello::new(rx.clone(), Strategy::TlsrecSplit);
        s.write_all(&rec[..60]).await.unwrap();
        let start = Instant::now();
        s.flush().await.unwrap();
        assert!(Instant::now() - start >= HELLO_WAIT);
        assert_eq!(rx.ops(), vec![Op::Write(rec[..60].to_vec()), Op::Flush, Op::Flush]);
    }

    #[tokio::test(start_paused = true)]
    async fn other_protocols_pass_unchanged() {
        let rx = Recorder::default();
        let mut s = SplitHello::new(rx.clone(), Strategy::Multi);
        s.write_all(b"GET / HTTP/1.1\r\n\r\n").await.unwrap();
        s.flush().await.unwrap();
        assert_eq!(rx.ops(), vec![Op::Write(b"GET / HTTP/1.1\r\n\r\n".to_vec()), Op::Flush, Op::Flush]);
    }
}
