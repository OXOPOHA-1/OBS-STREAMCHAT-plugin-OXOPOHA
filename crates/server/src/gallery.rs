//! Brings emotes, badges and pictures of people to the chats that the plugin draws itself. The
//! pages in a browser get theirs from the same places: `/pic`, `/avatar`, `/img` and `/sample`.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use streamchat_pics::{HOLD_PANEL, PicReply, Pics};
use streamchat_show::{Fetched, Gallery, Wish};

use crate::avatars::{self, Avatars};
use crate::{samples, uploads};

pub struct ChatPictures {
    pics: Arc<Pics>,
    avatars: Arc<Avatars>,
    /// Where uploaded pictures lie.
    images: PathBuf,
}

impl ChatPictures {
    pub fn new(pics: &Arc<Pics>, avatars: &Arc<Avatars>, images: &Path) -> ChatPictures {
        ChatPictures { pics: pics.clone(), avatars: avatars.clone(), images: images.to_path_buf() }
    }

    async fn bring(&self, wish: Wish) -> Fetched {
        if let Some(name) = wish.address.strip_prefix("/img/") {
            return self.uploaded(name).await;
        }
        if let Some(name) = wish.address.strip_prefix("/sample/") {
            return samples::file(name)
                .map_or(Fetched::Never, |file| Fetched::Ready { bytes: file.into(), poor: false });
        }
        let Some(query) = wish.address.strip_prefix("/avatar?") else {
            return self.download(&wish.address, &wish).await;
        };
        let Some(who) = person(query) else { return Fetched::Never };
        match self.avatars.get(&who).await {
            Some(address) => self.download(&address, &wish).await,
            None if self.avatars.has_none(&who) => Fetched::Never,
            None => Fetched::Failed,
        }
    }

    async fn uploaded(&self, name: &str) -> Fetched {
        if !uploads::is_image_name(name) {
            return Fetched::Never;
        }
        let file = self.images.join(name);
        match tokio::task::spawn_blocking(move || std::fs::read(file)).await {
            Ok(Ok(bytes)) => Fetched::Ready { bytes: bytes.into(), poor: false },
            Ok(Err(e)) if e.kind() == ErrorKind::NotFound => Fetched::Never,
            _ => Fetched::Failed,
        }
    }

    /// Emotes and badges are known by the addresses of small files, which most likely are here
    /// already. Where they will be shown larger than those are, the small one comes first and the
    /// larger one replaces it.
    async fn download(&self, address: &str, wish: &Wish) -> Fetched {
        let larger = larger(address, wish.height).filter(|a| !self.pics.is_slow(a));
        if wish.again
            && let Some(larger) = &larger
        {
            return self.get(larger, false).await;
        }
        self.get(address, larger.is_some()).await
    }

    async fn get(&self, address: &str, poor: bool) -> Fetched {
        match self.pics.get(address, HOLD_PANEL).await {
            PicReply::Ready(pic) => Fetched::Ready { poor: poor || pic.degraded, bytes: pic.bytes },
            PicReply::Pending => Fetched::Later,
            PicReply::Failed { fatal: false } => Fetched::Failed,
            PicReply::Failed { fatal: true } | PicReply::NotAllowed => Fetched::Never,
        }
    }
}

impl Gallery for ChatPictures {
    fn fetch(&self, wish: Wish) -> Pin<Box<dyn Future<Output = Fetched> + Send + '_>> {
        Box::pin(self.bring(wish))
    }
}

/// The person of an `/avatar?…` address, as [`avatars::key`] names them.
fn person(query: &str) -> Option<String> {
    let (mut platform, mut id, mut name) = Default::default();
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match &*key {
            "p" => platform = value,
            "id" => id = value,
            "n" => name = value,
            _ => {}
        }
    }
    avatars::key(&platform, &id, &name)
}

/// Being drawn this much larger than it is does a picture no visible harm.
const ENOUGH: f32 = 1.15;

/// The address of the smallest file of the same picture that is high enough, if the one at
/// `address` is not.
fn larger(address: &str, height: u32) -> Option<String> {
    /// `(end of the address, height)`, the smallest first.
    type Sizes = [(&'static str, u32)];
    const KNOWN: [(&str, &Sizes); 5] = [
        ("https://cdn.7tv.app/emote/", &[("/1x.webp", 32), ("/2x.webp", 64), ("/3x.webp", 96), ("/4x.webp", 128)]),
        ("https://cdn.betterttv.net/emote/", &[("/1x", 28), ("/2x", 56), ("/3x", 112)]),
        ("https://cdn.frankerfacez.com/emote/", &[("/1", 28), ("/2", 56), ("/4", 112)]),
        ("https://static-cdn.jtvnw.net/emoticons/v2/", &[("/1.0", 28), ("/2.0", 56), ("/3.0", 112)]),
        ("https://static-cdn.jtvnw.net/badges/v1/", &[("/1", 18), ("/2", 36), ("/3", 72)]),
    ];
    let enough = |size: u32| size as f32 * ENOUGH >= height as f32;
    if let Some((_, sizes)) = KNOWN.iter().find(|(host, _)| address.starts_with(host)) {
        let (at, (end, size)) = sizes.iter().enumerate().find(|(_, (end, _))| address.ends_with(end))?;
        let next = sizes[at + 1..].iter().find(|s| enough(s.1)).or(sizes.last())?;
        return (!enough(*size) && next.1 > *size)
            .then(|| format!("{}{}", &address[..address.len() - end.len()], next.0));
    }
    // Twitch has the pictures of people in a few sizes.
    if let Some(start) = address.strip_suffix("-70x70.png").filter(|_| !enough(70)) {
        return Some(format!("{start}-150x150.png"));
    }
    google(address, height, enough)
}

/// Google's servers make any size: `…=w48-h48-c-k-nd` (emoji of YouTube), `…=s64-c-k-…` (people).
fn google(address: &str, height: u32, enough: impl Fn(u32) -> bool) -> Option<String> {
    let host = address.strip_prefix("https://")?.split('/').next()?;
    if !(host.ends_with(".ggpht.com") || host.ends_with(".googleusercontent.com")) {
        return None;
    }
    let (start, sizes) = address.rsplit_once('=')?;
    let mut options = sizes.split('-');
    let first = options.next()?;
    let (square, size) = match first.split_at_checked(1)? {
        ("s", size) => (true, size),
        ("w", size) => (false, size),
        _ => return None,
    };
    if enough(size.parse().ok()?) || (!square && options.next()?.strip_prefix('h') != Some(size)) {
        return None;
    }
    // A few sizes, not every one: whatever has come can be used again.
    let size = height.next_power_of_two().clamp(64, 512);
    let rest: String = options.flat_map(|o| ["-", o]).collect();
    Some(if square { format!("{start}=s{size}{rest}") } else { format!("{start}=w{size}-h{size}{rest}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_are_found_as_the_pages_find_them() {
        assert_eq!(person("p=twitch&id=123").as_deref(), Some("t:123"));
        assert_eq!(person("p=kick&n=Ice_Finger").as_deref(), Some("k:ice-finger"));
        assert_eq!(person("p=kick&n=a%2Fb"), None);
        assert_eq!(person("id=123"), None);
    }

    #[test]
    fn large_letters_get_large_pictures() {
        let cases = [
            ("https://cdn.7tv.app/emote/01ABC/2x.webp", 50, None),
            ("https://cdn.7tv.app/emote/01ABC/2x.webp", 72, None),
            ("https://cdn.7tv.app/emote/01ABC/2x.webp", 90, Some("https://cdn.7tv.app/emote/01ABC/3x.webp")),
            ("https://cdn.7tv.app/emote/01ABC/2x.webp", 400, Some("https://cdn.7tv.app/emote/01ABC/4x.webp")),
            ("https://cdn.7tv.app/emote/01ABC/4x.webp", 400, None),
            ("https://cdn.7tv.app/emote/01ABC/2x.gif", 400, None),
            ("https://cdn.betterttv.net/emote/5f/2x", 70, Some("https://cdn.betterttv.net/emote/5f/3x")),
            ("https://cdn.frankerfacez.com/emote/9/2", 70, Some("https://cdn.frankerfacez.com/emote/9/4")),
            (
                "https://static-cdn.jtvnw.net/emoticons/v2/25/default/dark/2.0",
                70,
                Some("https://static-cdn.jtvnw.net/emoticons/v2/25/default/dark/3.0"),
            ),
            ("https://static-cdn.jtvnw.net/badges/v1/a-b/2", 60, Some("https://static-cdn.jtvnw.net/badges/v1/a-b/3")),
            (
                "https://static-cdn.jtvnw.net/jtv_user_pictures/x-profile_image-70x70.png",
                100,
                Some("https://static-cdn.jtvnw.net/jtv_user_pictures/x-profile_image-150x150.png"),
            ),
            ("https://yt3.ggpht.com/ab-c=w48-h48-c-k-nd", 70, Some("https://yt3.ggpht.com/ab-c=w128-h128-c-k-nd")),
            ("https://yt4.ggpht.com/ab-c=s64-c-k-no-rj", 80, Some("https://yt4.ggpht.com/ab-c=s128-c-k-no-rj")),
            ("https://yt4.ggpht.com/ab-c=s64", 80, Some("https://yt4.ggpht.com/ab-c=s128")),
            ("https://yt4.ggpht.com/ab-c=w48-h30", 80, None),
            ("https://yt4.ggpht.com/ab-c=я48", 80, None),
            ("https://files.kick.com/emotes/1/fullsize", 400, None),
            ("https://example.com/a=s64", 400, None),
        ];
        for (address, height, want) in cases {
            assert_eq!(larger(address, height).as_deref(), want, "{address} {height}");
        }
    }
}
