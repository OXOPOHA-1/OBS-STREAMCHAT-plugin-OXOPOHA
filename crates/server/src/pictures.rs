//! Pictures of rules that live on somebody else's server.
//!
//! A replacement may name any `https://` address. If the pages loaded it from there, that server
//! would see the streamer's address each time a scene opens, and could swap the picture in the
//! middle of a stream. So the picture is downloaded once, kept with the uploaded ones and shown as
//! `/img/<name>`; the rule then holds that name instead of the address.
//!
//! The address may come from a settings file made by a stranger, and the request is sent from
//! inside the streamer's home network. Hence only `https`, only public network addresses (checked
//! again after every redirect, and the connection goes to the very address that was checked), and
//! limits on time and size. While there is no picture, chat shows the text.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use streamchat_core::net::{Http, NetError, Request, Response};
use streamchat_core::t;
use streamchat_net::{NetClient, NetOptions};
use streamchat_pics::{Kind, film, intact, sniff};
use tokio::runtime::Handle;
use tokio::sync::{Notify, Semaphore};
use tokio::task::AbortHandle;
use tokio::time::Instant;
use url::{Host, Url};

use crate::uploads::{UPLOAD_MAX, content_name, store_image};

/// The time for one picture, all redirects included.
const FETCH_TIME: Duration = Duration::from_secs(30);
const CONNECT_TIME: Duration = Duration::from_secs(5);
const REDIRECTS: usize = 3;
/// Downloads at a time.
const AT_ONCE: usize = 4;
/// Pictures with a longer side only waste memory: chat shows them a few lines high.
const SIDE_MAX: u32 = 4096;
/// All pictures of one run together: a settings file made by a stranger must not fill the disk.
const TOTAL_MAX: usize = 300 * 1024 * 1024;
/// Pauses before the next attempts; the last one repeats.
const RETRY: [Duration; 5] = [
    Duration::from_secs(30),
    Duration::from_secs(2 * 60),
    Duration::from_secs(10 * 60),
    Duration::from_secs(60 * 60),
    Duration::from_secs(6 * 60 * 60),
];
/// At most this many hosts are named in one message.
const HOSTS_SHOWN: usize = 3;

/// Why there is no picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Problem {
    /// No connection, no answer, or an error instead of a picture.
    NoAnswer,
    /// Something else than a picture chat can show, or one that is too large.
    NotAPicture,
    /// The address belongs to a home network or to this computer.
    Private,
    /// The disk refused.
    NotSaved,
    /// The download has not ended yet.
    Slow,
}

/// Called with the address and the `/img/…` name that stands for it now.
type OnReady = Box<dyn Fn(&str, &str) + Send + Sync>;

pub struct Pictures {
    dir: PathBuf,
    net: NetClient,
    rt: Handle,
    on_ready: OnReady,
    jobs: Mutex<Jobs>,
    /// Some job got its first result.
    moved: Notify,
    slots: Semaphore,
    /// Bytes stored so far.
    stored: AtomicUsize,
    /// Tests have their server on this computer, and without TLS.
    #[cfg(test)]
    pub allow_local: AtomicBool,
    /// The port of that server; it answers for every host.
    #[cfg(test)]
    pub stand_in: std::sync::atomic::AtomicU16,
}

#[derive(Default)]
struct Jobs {
    /// Addresses in the rules that have no picture yet.
    wanted: HashMap<String, Job>,
    /// Address → `/img/<name>`. A page that has not heard of the change yet may still send the
    /// address.
    done: HashMap<String, String>,
    stopped: bool,
}

struct Job {
    task: AbortHandle,
    /// `None` until the first attempt is over.
    problem: Option<Problem>,
}

impl Pictures {
    pub fn new(dir: PathBuf, net: NetClient, rt: Handle, on_ready: OnReady) -> Arc<Pictures> {
        Arc::new(Pictures {
            dir,
            net,
            rt,
            on_ready,
            jobs: Mutex::new(Jobs::default()),
            moved: Notify::new(),
            slots: Semaphore::new(AT_ONCE),
            stored: AtomicUsize::new(0),
            #[cfg(test)]
            allow_local: AtomicBool::new(false),
            #[cfg(test)]
            stand_in: Default::default(),
        })
    }

    /// Whether a rule with this address waits for its picture.
    pub fn is_foreign(address: &str) -> bool {
        !address.starts_with("/img/") && !streamchat_pics::allowed(address)
    }

    /// The `/img/…` name of an address whose picture is here already.
    pub fn local_name(&self, address: &str) -> Option<String> {
        let local = self.jobs.lock().done.get(address).cloned()?;
        self.dir.join(local.strip_prefix("/img/")?).is_file().then_some(local)
    }

    /// Fetches the pictures of these addresses, and forgets the ones no longer among them.
    pub fn want(self: &Arc<Self>, addresses: &[String]) {
        let mut jobs = self.jobs.lock();
        if jobs.stopped {
            return;
        }
        jobs.wanted.retain(|address, job| {
            let wanted = addresses.contains(address);
            if !wanted {
                job.task.abort();
            }
            wanted
        });
        for address in addresses {
            if jobs.wanted.contains_key(address) {
                continue;
            }
            let task = self.rt.spawn(self.clone().bring(address.clone()));
            jobs.wanted.insert(address.clone(), Job { task: task.abort_handle(), problem: None });
        }
    }

    pub fn stop(&self) {
        let mut jobs = self.jobs.lock();
        jobs.stopped = true;
        for (_, job) in jobs.wanted.drain() {
            job.task.abort();
        }
    }

    /// Waits until the first attempt for each of `addresses` is over, but not longer than `limit`.
    /// Returns those without a picture.
    pub async fn settle(&self, addresses: &[String], limit: Duration) -> Vec<(String, Problem)> {
        let until = Instant::now() + limit;
        loop {
            let moved = self.moved.notified();
            tokio::pin!(moved);
            moved.as_mut().enable();
            let left: Vec<(String, Option<Problem>)> = {
                let jobs = self.jobs.lock();
                addresses.iter().filter_map(|a| jobs.wanted.get(a).map(|job| (a.clone(), job.problem))).collect()
            };
            let over = left.iter().all(|(_, problem)| problem.is_some());
            if over || tokio::time::timeout_at(until, moved).await.is_err() {
                return left.into_iter().map(|(a, problem)| (a, problem.unwrap_or(Problem::Slow))).collect();
            }
        }
    }

    /// Tries until the picture is here.
    async fn bring(self: Arc<Self>, address: String) {
        let host = host_of(&address);
        for attempt in 0.. {
            let result = self.attempt(&address).await;
            let problem = match result {
                Ok(name) => {
                    let local = format!("/img/{name}");
                    log::info!(target: "app", "the picture from {host} is kept as {local}");
                    self.jobs.lock().done.insert(address.clone(), local.clone());
                    // The job stays listed until the rules hold the new name, so whoever waits for
                    // it finds them changed.
                    (self.on_ready)(&address, &local);
                    self.jobs.lock().wanted.remove(&address);
                    self.moved.notify_waiters();
                    return;
                }
                Err(problem) => problem,
            };
            let pause = RETRY[RETRY.len().min(attempt + 1) - 1];
            log::info!(target: "app", "no picture from {host} ({problem:?}); next try in {} s", pause.as_secs());
            if let Some(job) = self.jobs.lock().wanted.get_mut(&address) {
                job.problem = Some(problem);
            }
            self.moved.notify_waiters();
            tokio::time::sleep(pause).await;
        }
    }

    async fn attempt(&self, address: &str) -> Result<String, Problem> {
        let _slot = self.slots.acquire().await.map_err(|_| Problem::NoAnswer)?;
        if self.stored.load(Ordering::Relaxed) > TOTAL_MAX {
            return Err(Problem::NotSaved);
        }
        let fetched = tokio::time::timeout(FETCH_TIME, self.fetch(address)).await;
        let bytes = fetched.unwrap_or(Err(Problem::NoAnswer))?;
        self.stored.fetch_add(bytes.len(), Ordering::Relaxed);
        let dir = self.dir.clone();
        let stored = tokio::task::spawn_blocking(move || {
            let name = content_name(&bytes, picture_kind(&bytes).ok_or(Problem::NotAPicture)?.ext());
            match store_image(&dir, &name, &bytes) {
                Ok(_) => Ok(name),
                Err(e) => {
                    log::warn!(target: "app", "a downloaded picture was not written: {e}");
                    Err(Problem::NotSaved)
                }
            }
        });
        stored.await.unwrap_or(Err(Problem::NotAPicture))
    }

    async fn fetch(&self, address: &str) -> Result<Vec<u8>, Problem> {
        let mut url = Url::parse(address).map_err(|_| Problem::NoAnswer)?;
        #[cfg(test)]
        if let port @ 1.. = self.stand_in.load(Ordering::Relaxed) {
            url = Url::parse(&format!("http://127.0.0.1:{port}{}", url.path())).map_err(|_| Problem::NoAnswer)?;
        }
        for _ in 0..=REDIRECTS {
            let answer = self.ask(&url).await?;
            match answer.status {
                200 => return Ok(answer.body),
                301 | 302 | 303 | 307 | 308 => {
                    let to = answer.header("location").ok_or(Problem::NoAnswer)?;
                    url = url.join(to).map_err(|_| Problem::NoAnswer)?;
                }
                _ => return Err(Problem::NoAnswer),
            }
        }
        Err(Problem::NoAnswer)
    }

    /// One request, no redirects.
    async fn ask(&self, url: &Url) -> Result<Response, Problem> {
        let secure = url.scheme() == "https" || (url.scheme() == "http" && self.local_allowed());
        if !secure || !url.username().is_empty() || url.password().is_some() {
            return Err(Problem::NoAnswer);
        }
        let host = match url.host() {
            Some(Host::Domain(name)) => name.to_string(),
            Some(Host::Ipv4(ip)) => ip.to_string(),
            Some(Host::Ipv6(ip)) => ip.to_string(),
            None => return Err(Problem::NoAnswer),
        };
        let port = url.port_or_known_default().ok_or(Problem::NoAnswer)?;
        let found = tokio::net::lookup_host((host.as_str(), port)).await.map_err(|_| Problem::NoAnswer)?;
        let public: Vec<SocketAddr> = found.filter(|a| self.local_allowed() || is_public(a.ip())).collect();
        if public.is_empty() {
            return Err(Problem::Private);
        }
        // A client of its own: `resolve` makes it use the addresses that were just checked, so the
        // name cannot point elsewhere a moment later. (A proxy looks the name up itself; there the
        // certificate alone says that the answer comes from that host.)
        let client = NetClient::new(NetOptions {
            route: self.net.route(),
            connect_timeout: CONNECT_TIME,
            max_idle_per_host: 0,
            resolve: public.into_iter().map(|at| (host.clone(), at)).collect(),
            ..NetOptions::default()
        });
        let request = Request::get(url.as_str())
            .header("Accept", "image/webp,image/png,image/jpeg,image/gif")
            .timeout(FETCH_TIME)
            .max_body(UPLOAD_MAX)
            .redirects(0);
        client.send(request).await.map_err(|e| match e {
            NetError::TooLarge => Problem::NotAPicture,
            _ => Problem::NoAnswer,
        })
    }

    #[cfg(test)]
    fn local_allowed(&self) -> bool {
        self.allow_local.load(Ordering::Relaxed)
    }

    #[cfg(not(test))]
    fn local_allowed(&self) -> bool {
        false
    }
}

/// The format of a complete picture of a sensible size that every page can show.
fn picture_kind(bytes: &[u8]) -> Option<Kind> {
    let kind = sniff(bytes).filter(|kind| *kind != Kind::Avif && intact(bytes, *kind))?;
    film::size(bytes)?.into_iter().all(|side| side <= SIDE_MAX).then_some(kind)
}

fn host_of(address: &str) -> String {
    Url::parse(address).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default()
}

/// Tells the person who saved the rules about pictures that are not there: one sentence for each
/// kind of problem.
pub fn warning(missing: &[(String, Problem)]) -> Option<String> {
    let mut kinds: Vec<Problem> = missing.iter().map(|(_, problem)| *problem).collect();
    kinds.sort_unstable();
    kinds.dedup();
    let sentences: Vec<String> = kinds
        .into_iter()
        .map(|kind| {
            let mut seen = HashSet::new();
            let hosts: Vec<String> = missing
                .iter()
                .filter(|(_, problem)| *problem == kind)
                .map(|(address, _)| host_of(address))
                .filter(|host| seen.insert(host.clone()))
                .collect();
            let more = if hosts.len() > HOSTS_SHOWN { ", …" } else { "" };
            let hosts = hosts.iter().take(HOSTS_SHOWN).cloned().collect::<Vec<_>>().join(", ") + more;
            match kind {
                Problem::NoAnswer => t!("Picture.Warn.NoAnswer", hosts = hosts),
                Problem::NotAPicture => t!("Picture.Warn.NotAPicture", hosts = hosts),
                Problem::Private => t!("Picture.Warn.Private", hosts = hosts),
                Problem::NotSaved => t!("Picture.Warn.NotSaved", hosts = hosts),
                Problem::Slow => t!("Picture.Warn.Slow", hosts = hosts),
            }
        })
        .collect();
    (!sentences.is_empty()).then(|| sentences.join(" "))
}

/// Whether `ip` is an address on the open internet, as opposed to this computer, a home or office
/// network and other special uses.
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => is_public_v6(ip),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    // 198.18.0.0/15 is let through although it is no real address either: VPN programs answer every
    // DNS question with one of these and carry the connection to the real server.
    let [a, b, c, _] = ip.octets();
    let carrier_nat = a == 100 && (64..128).contains(&b);
    let special = (a, b, c) == (192, 0, 0) || (a, b, c) == (192, 88, 99);
    !(a == 0
        || ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_documentation()
        || carrier_nat
        || special
        || a >= 224)
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_v4(v4);
    }
    let s = ip.segments();
    let last_v4 = Ipv4Addr::from(((u32::from(s[6])) << 16) | u32::from(s[7]));
    match s {
        // Networks without IPv4 reach IPv4 servers under these.
        [0x64, 0xff9b, 0, 0, 0, 0, _, _] => is_public_v4(last_v4),
        // Tunnels with an IPv4 address inside, protocol assignments, documentation.
        [0x2002, ..] | [0x2001, 0..0x200, ..] | [0x2001, 0xdb8, ..] => false,
        // Everything handed out for the internet so far is in 2000::/3.
        [first, ..] => first & 0xe000 == 0x2000,
    }
}

#[cfg(test)]
mod tests;
