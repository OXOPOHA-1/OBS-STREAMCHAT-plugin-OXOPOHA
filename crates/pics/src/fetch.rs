//! Downloading one image: whole if possible, in parallel `Range` pieces if the host is slow.
//!
//! Throttled networks often let the first ~16 KB of a connection through and then stall it. The
//! HTTP client returns only complete responses, so a stall shows up as a timeout "after data
//! arrived"; the rest of the file is then fetched as small pieces, each on its own connection and
//! several at once, where the host supports ranges. Every result is sniffed and checked for
//! completeness before it is accepted.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use streamchat_core::net::{NetError, Request, Response};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep, timeout};
use url::Url;

use crate::cache::Inner;
use crate::hosts::{self, host_of};
use crate::kind::{Kind, intact, sniff};

/// Emotes are kilobytes; anything bigger is not an emote.
pub(crate) const MAX_FILE: u64 = 4 * 1024 * 1024;
/// Time to the first byte of an answer (connection and TLS included).
const IDLE_FIRST: Duration = Duration::from_millis(6000);
/// Silence allowed once data flows and the size is unknown.
const IDLE_DATA: Duration = Duration::from_millis(3000);
/// Silence allowed when the size is known: the rest is faster to fetch in pieces.
const IDLE_SIZED: Duration = Duration::from_millis(1500);
/// One request for a whole file: first byte, then some time to receive it.
const WHOLE_ATTEMPT: Duration = IDLE_FIRST.saturating_add(IDLE_DATA).saturating_add(IDLE_DATA);
/// One request for a piece of known size.
const PIECE_ATTEMPT: Duration = IDLE_FIRST.saturating_add(IDLE_SIZED);
/// No request gets less time than this, however little of the budget is left.
const MIN_ATTEMPT: Duration = Duration::from_secs(1);
/// Default budget and tries for one image.
pub(crate) const TOTAL: Duration = Duration::from_secs(90);
pub(crate) const TRIES: u32 = 6;
/// The first piece asked for when the size is unknown: about what a throttled connection passes.
const PROBE: u64 = 16 * 1024;
const MIN_PIECE: u64 = 8 * 1024;
const MAX_PIECE: u64 = 256 * 1024;
const MAX_PIECES: u64 = 400;
const PIECE_WORKERS: u64 = 6;
const PIECE_TRIES: u32 = 6;
const MAX_REDIRECTS: usize = 5;
/// A download slower than this counts as slow in the statistics.
const SLOW: Duration = Duration::from_secs(5);
const ACCEPT: &str = "image/avif,image/webp,image/apng,image/*,*/*;q=0.8";

/// Why an image did not download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Cause {
    /// The server answered 4xx (except 416 and 429): the image does not exist.
    Gone(u16),
    NotImage,
    TooLarge,
    /// A redirect left the allowed hosts.
    ForeignRedirect,
    TooManyRedirects,
    Status(u16),
    Net(NetError),
    /// Not a single byte arrived in time.
    Stalled,
    /// The file arrived damaged or incomplete.
    Truncated,
    /// The transfer stopped and could not be resumed.
    Cut,
    /// The host does not serve byte ranges.
    NoRanges,
    TooManyPieces,
    PieceFailed,
    OutOfTime,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FetchError {
    pub cause: Cause,
    /// Part of the file did arrive before the transfer broke.
    pub partial: bool,
}

impl FetchError {
    /// No point retrying soon: the image does not exist or must not be used.
    pub fn fatal(&self) -> bool {
        matches!(self.cause, Cause::Gone(_) | Cause::NotImage | Cause::TooLarge | Cause::ForeignRedirect)
    }

    /// The server said the image does not exist (stand-ins will not exist either).
    pub fn gone(&self) -> bool {
        matches!(self.cause, Cause::Gone(_))
    }

    /// A transfer that broke off: a sign the host cuts large files.
    pub fn cut_short(&self) -> bool {
        self.partial || self.cause == Cause::Stalled
    }
}

impl From<Cause> for FetchError {
    fn from(cause: Cause) -> FetchError {
        FetchError { cause, partial: false }
    }
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.cause {
            Cause::Gone(s) | Cause::Status(s) => write!(f, "HTTP {s}"),
            Cause::NotImage => f.write_str("not an image"),
            Cause::TooLarge => f.write_str("too large"),
            Cause::ForeignRedirect => f.write_str("redirected to a foreign host"),
            Cause::TooManyRedirects => f.write_str("too many redirects"),
            Cause::Net(e) => write!(f, "{e}"),
            Cause::Stalled => f.write_str("stalled"),
            Cause::Truncated => f.write_str("incomplete file"),
            Cause::Cut => f.write_str("transfer cut off"),
            Cause::NoRanges => f.write_str("host does not serve ranges"),
            Cause::TooManyPieces => f.write_str("too many pieces"),
            Cause::PieceFailed => f.write_str("a piece would not download"),
            Cause::OutOfTime => f.write_str("out of time"),
        }
    }
}

/// A checked, complete image.
#[derive(Clone, Debug)]
pub(crate) struct Fetched {
    pub bytes: Vec<u8>,
    pub kind: Kind,
    /// Set for a stand-in: until then it is shown as is, after that it is replaced when used.
    pub degraded: Option<Instant>,
}

/// What one request brought.
#[derive(Debug, Default)]
struct Got {
    buf: Vec<u8>,
    /// Everything that was asked for arrived.
    complete: bool,
    /// Size of the whole file, when the server said.
    total: Option<u64>,
    /// The rest can probably be asked for in pieces.
    ranges: bool,
    /// Data started arriving, then the time ran out.
    slow: bool,
}

impl Got {
    fn not_ranged() -> Got {
        Got::default()
    }

    fn slow() -> Got {
        Got { slow: true, ranges: true, ..Got::default() }
    }
}

/// One piece of the file still to fetch: bytes `a..=b`.
#[derive(Clone, Copy, Debug)]
struct Piece {
    a: u64,
    b: u64,
    tries: u32,
}

#[derive(Default)]
struct Pieces {
    todo: VecDeque<Piece>,
    done: BTreeMap<u64, Vec<u8>>,
}

impl Inner {
    /// Downloads `url` within `budget`, trying up to `tries` times.
    pub(crate) async fn download(
        self: &Arc<Self>,
        url: &str,
        budget: Duration,
        tries: u32,
    ) -> Result<Fetched, FetchError> {
        let started = Instant::now();
        let deadline = started + budget;
        let host = host_of(url);
        let mut last: Option<FetchError> = None;
        let mut partial = false;
        let mut attempt = 0;
        while attempt < tries && Instant::now() < deadline {
            attempt += 1;
            let limit = deadline.saturating_duration_since(Instant::now()).min(WHOLE_ATTEMPT);
            match self.fetch(url, None, limit).await {
                Err(e) if e.fatal() => return Err(FetchError { partial: partial || e.partial, ..e }),
                Err(e) => last = Some(e),
                Ok(got) => {
                    partial |= !got.buf.is_empty() || got.slow;
                    let resumable = got.slow || (got.ranges && got.total.is_some());
                    if got.complete && !got.slow {
                        match self.finish(got.buf, started, attempt > 1)? {
                            Some(done) => return Ok(done),
                            None => last = Some(Cause::Truncated.into()),
                        }
                    } else if resumable && !self.no_ranges(&host) && Instant::now() < deadline {
                        match self.resume(url, got.buf, got.total, deadline).await {
                            Ok(buf) => match self.finish(buf, started, true)? {
                                Some(done) => return Ok(done),
                                None => last = Some(Cause::Truncated.into()),
                            },
                            Err(e) => {
                                if e.cause == Cause::NoRanges {
                                    self.mark_no_ranges(&host);
                                }
                                if e.fatal() {
                                    return Err(e);
                                }
                                last = Some(e);
                            }
                        }
                    } else {
                        last = Some(Cause::Cut.into());
                    }
                }
            }
            if attempt < tries && Instant::now() < deadline {
                sleep(Duration::from_millis(u64::from(attempt.min(5)) * 400)).await;
            }
        }
        let e = last.unwrap_or_else(|| Cause::OutOfTime.into());
        Err(FetchError { partial: partial || e.partial, ..e })
    }

    /// The image in `buf`, `Ok(None)` if it is incomplete, or a fatal error if it is no image.
    fn finish(&self, buf: Vec<u8>, started: Instant, retried: bool) -> Result<Option<Fetched>, FetchError> {
        let Some(kind) = sniff(&buf) else { return Err(Cause::NotImage.into()) };
        if !intact(&buf, kind) {
            return Ok(None);
        }
        self.count_download(retried || started.elapsed() > SLOW);
        Ok(Some(Fetched { bytes: buf, kind, degraded: None }))
    }

    /// Fetches the rest of a file whose beginning (`head`, possibly empty) arrived.
    async fn resume(
        self: &Arc<Self>,
        url: &str,
        mut buf: Vec<u8>,
        total: Option<u64>,
        deadline: Instant,
    ) -> Result<Vec<u8>, FetchError> {
        let (total, chunk) = match total {
            Some(total) => (total, buf.len() as u64),
            None => {
                // Size unknown: a first small piece tells it (and whether ranges work at all).
                let from = buf.len() as u64;
                let limit = deadline.saturating_duration_since(Instant::now()).min(PIECE_ATTEMPT);
                let got = self.fetch(url, Some((from, from + PROBE - 1)), limit).await?;
                if got.slow {
                    return Err(FetchError { cause: Cause::Cut, partial: true });
                }
                let Some(total) = got.total.filter(|_| got.ranges) else { return Err(Cause::NoRanges.into()) };
                let n = got.buf.len() as u64;
                buf.extend_from_slice(&got.buf);
                (total, n)
            }
        };
        if total > MAX_FILE {
            return Err(Cause::TooLarge.into());
        }
        let have = buf.len() as u64;
        if have >= total {
            buf.truncate(usize::try_from(total).unwrap_or(usize::MAX));
            return Ok(buf);
        }
        let rest = self.parallel(url, have, total, chunk, deadline).await?;
        buf.extend_from_slice(&rest);
        Ok(buf)
    }

    /// Bytes `from..total` in pieces about as large as what passes in one go (`chunk`), several
    /// at once. A piece that stalls is split in two and asked for again on a new connection.
    async fn parallel(
        self: &Arc<Self>,
        url: &str,
        from: u64,
        total: u64,
        chunk: u64,
        deadline: Instant,
    ) -> Result<Vec<u8>, FetchError> {
        let size = (chunk * 9 / 10).clamp(MIN_PIECE, MAX_PIECE);
        let count = (total - from).div_ceil(size);
        if count > MAX_PIECES {
            return Err(Cause::TooManyPieces.into());
        }
        let mut pieces = Pieces::default();
        let mut a = from;
        while a < total {
            let b = (a + size).min(total) - 1;
            pieces.todo.push_back(Piece { a, b, tries: 0 });
            a = b + 1;
        }
        let pieces = Arc::new(Mutex::new(pieces));
        let mut workers = JoinSet::new();
        for _ in 0..count.min(PIECE_WORKERS) {
            let job = piece_worker(Arc::clone(self), url.to_string(), Arc::clone(&pieces), deadline);
            workers.spawn_on(job, &self.rt);
        }
        // An error in one piece stops the others: the file cannot be completed anyway.
        while let Some(joined) = workers.join_next().await {
            let result = joined.unwrap_or_else(|_| Err(Cause::PieceFailed.into()));
            if let Err(e) = result {
                workers.abort_all();
                return Err(FetchError { partial: true, ..e });
            }
        }
        let pieces = std::mem::take(&mut pieces.lock().done);
        let mut out = Vec::with_capacity(usize::try_from(total - from).unwrap_or(0));
        for (start, bytes) in pieces {
            if start != from + out.len() as u64 {
                return Err(Cause::Truncated.into());
            }
            out.extend_from_slice(&bytes);
        }
        if from + out.len() as u64 != total {
            return Err(Cause::Truncated.into());
        }
        Ok(out)
    }

    /// One request, on a new connection; `range` is inclusive. Redirects are followed here so
    /// that every hop can be checked against the allowed hosts.
    async fn fetch(&self, url: &str, range: Option<(u64, u64)>, limit: Duration) -> Result<Got, FetchError> {
        let deadline = Instant::now() + limit.max(MIN_ATTEMPT);
        let mut current = url.to_string();
        for _ in 0..=MAX_REDIRECTS {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Cause::Stalled.into());
            }
            let mut req = Request::get(current.clone())
                .redirects(0)
                .timeout(left)
                .max_body(MAX_FILE as usize)
                .header("Accept", ACCEPT)
                .header("Accept-Encoding", "identity")
                .header("Connection", "close");
            if let Some((a, b)) = range {
                req = req.header("Range", format!("bytes={a}-{b}"));
            }
            // The client enforces the timeout too; this guard only makes sure a request can never
            // outlive its share of the budget.
            let res = match timeout(left, self.http.send(req)).await {
                Err(_) | Ok(Err(NetError::Timeout { received: false })) => return Err(Cause::Stalled.into()),
                Ok(Err(NetError::Timeout { received: true })) => return Ok(Got::slow()),
                Ok(Err(NetError::TooLarge)) => return Err(Cause::TooLarge.into()),
                Ok(Err(e)) => return Err(Cause::Net(e).into()),
                Ok(Ok(res)) => res,
            };
            if (300..400).contains(&res.status) && res.status != 304 {
                current = redirect_target(&current, &res)?;
                continue;
            }
            return self.read_response(&current, res, range);
        }
        Err(Cause::TooManyRedirects.into())
    }

    fn read_response(&self, url: &str, res: Response, range: Option<(u64, u64)>) -> Result<Got, FetchError> {
        let final_host = host_of(if res.url.is_empty() { url } else { &res.url });
        if !hosts::host_allowed(&final_host) {
            return Err(Cause::ForeignRedirect.into());
        }
        if !res.ok() {
            let gone = (400..500).contains(&res.status) && res.status != 429 && res.status != 416;
            return Err(if gone { Cause::Gone(res.status) } else { Cause::Status(res.status) }.into());
        }
        if res.status == 204 || res.status == 205 {
            return Err(Cause::NotImage.into());
        }
        let encoded = res.header("content-encoding").is_some_and(|v| {
            let v = v.trim();
            !v.is_empty() && !v.eq_ignore_ascii_case("identity")
        });
        let content_range = res.header("content-range").and_then(parse_content_range);
        if let Some((a, _)) = range {
            // A piece was asked for and the whole file (or another piece) came back.
            if res.status != 206 || content_range.is_none_or(|c| c.0 != a) {
                return Ok(Got::not_ranged());
            }
        }
        let length = res.header("content-length").and_then(|v| v.trim().parse::<u64>().ok()).filter(|&n| n > 0);
        let total = if encoded { None } else { content_range.map(|c| c.2).or(length) };
        if total.is_some_and(|t| t > MAX_FILE) {
            return Err(Cause::TooLarge.into());
        }
        let advertises = res.header("accept-ranges").is_some_and(|v| v.to_ascii_lowercase().contains("bytes"));
        let ranges = !encoded && !self.no_ranges(&final_host) && (res.status == 206 || advertises || total.is_some());
        let want = match range {
            Some((a, b)) => Some(b.saturating_sub(a) + 1),
            None => total,
        };
        let mut buf = res.body;
        if let Some(w) = want {
            buf.truncate(usize::try_from(w).unwrap_or(usize::MAX));
        }
        if buf.len() as u64 > MAX_FILE {
            return Err(Cause::TooLarge.into());
        }
        let complete = want.is_none_or(|w| buf.len() as u64 >= w);
        Ok(Got { buf, complete, total, ranges, slow: false })
    }
}

/// Fetches pieces until none are left; see [`Inner::parallel`].
async fn piece_worker(
    inner: Arc<Inner>,
    url: String,
    pieces: Arc<Mutex<Pieces>>,
    deadline: Instant,
) -> Result<(), FetchError> {
    loop {
        let Some(mut piece) = pieces.lock().todo.pop_front() else { return Ok(()) };
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Cause::OutOfTime.into());
        }
        piece.tries += 1;
        if piece.tries > PIECE_TRIES {
            return Err(Cause::PieceFailed.into());
        }
        let got = match inner.fetch(&url, Some((piece.a, piece.b)), left.min(PIECE_ATTEMPT)).await {
            Err(e) if e.fatal() => return Err(e),
            Err(_) => {
                pieces.lock().todo.push_front(piece);
                sleep(Duration::from_millis(300)).await;
                continue;
            }
            Ok(got) => got,
        };
        if got.slow {
            // The piece was too big to pass in one go: ask for its halves separately.
            let mut p = pieces.lock();
            let len = piece.b - piece.a + 1;
            if len >= 2 * MIN_PIECE {
                let mid = piece.a + len / 2;
                p.todo.push_front(Piece { a: mid, b: piece.b, tries: piece.tries });
                p.todo.push_front(Piece { a: piece.a, b: mid - 1, tries: piece.tries });
            } else {
                p.todo.push_front(piece);
            }
            continue;
        }
        if !got.ranges {
            return Err(Cause::NoRanges.into());
        }
        let n = got.buf.len() as u64;
        let mut p = pieces.lock();
        if n > 0 {
            p.done.insert(piece.a, got.buf);
        }
        if piece.a + n <= piece.b {
            p.todo.push_front(Piece { a: piece.a + n, ..piece });
        }
    }
}

/// Where a redirect points, if that is an allowed image URL.
fn redirect_target(from: &str, res: &Response) -> Result<String, FetchError> {
    let location = res.header("location").ok_or(Cause::Status(res.status))?;
    let target = Url::parse(from).and_then(|base| base.join(location)).map_err(|_| Cause::Status(res.status))?;
    hosts::normalize(target.as_str()).ok_or_else(|| Cause::ForeignRedirect.into())
}

/// `bytes <first>-<last>/<total>` → (first, last, total).
fn parse_content_range(v: &str) -> Option<(u64, u64, u64)> {
    let v = v.trim();
    let unit = v.get(..5)?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (span, total) = v.get(5..)?.trim_start().split_once('/')?;
    let (a, b) = span.split_once('-')?;
    let (a, b, total) = (a.trim().parse().ok()?, b.trim().parse().ok()?, total.trim().parse().ok()?);
    (a <= b && b < total).then_some((a, b, total))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_ranges() {
        assert_eq!(parse_content_range("bytes 0-99/1000"), Some((0, 99, 1000)));
        assert_eq!(parse_content_range("Bytes  5-5/6"), Some((5, 5, 6)));
        assert_eq!(parse_content_range("bytes 0-99/*"), None);
        assert_eq!(parse_content_range("bytes */1000"), None);
        assert_eq!(parse_content_range("bytes 9-3/10"), None);
        assert_eq!(parse_content_range("items 0-1/2"), None);
        assert_eq!(parse_content_range("by"), None);
    }

    #[test]
    fn fatal_errors() {
        assert!(FetchError::from(Cause::Gone(404)).fatal());
        assert!(FetchError::from(Cause::Gone(404)).gone());
        assert!(FetchError::from(Cause::NotImage).fatal());
        assert!(!FetchError::from(Cause::NotImage).gone());
        assert!(!FetchError::from(Cause::Status(429)).fatal());
        assert!(FetchError::from(Cause::Stalled).cut_short());
        assert!(FetchError { cause: Cause::Status(500), partial: true }.cut_short());
    }
}
