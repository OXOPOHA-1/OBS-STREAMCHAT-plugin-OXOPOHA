//! The proxy setting as people write it: understood, stored in one form, and never shown whole.
//!
//! Sellers print proxies in ways the network client does not read (`host:port:login:password`).
//! Those are turned into the stored form `login:password@host:port`. A text that still cannot be
//! read may be anything, a password included, so every function here treats it as a secret.

use streamchat_net::{HostPort, ProxyAuth, ProxySpec, parse_proxy};

/// What is shown instead of a setting that cannot be read.
const HIDDEN: &str = "***";

/// `host` and `port` as an address with a dot in its name (or `localhost`): tells an address from
/// a login and a password, which may well be a word and a number too.
fn address(host: &str, port: &str) -> Option<HostPort> {
    let named = host == "localhost" || host.contains('.');
    parse_proxy(&format!("{host}:{port}")).ok().flatten().filter(|_| named).map(|spec| spec.addr)
}

/// `host:port:login:password`, `login:password:host:port` and `host:port@login:password`.
fn seller_form(text: &str) -> Option<(HostPort, ProxyAuth)> {
    let auth = |user: &str, pass: &str| {
        (!user.is_empty()).then(|| ProxyAuth { user: user.to_string(), pass: pass.to_string() })
    };
    if let Some((front, creds)) = text.split_once('@') {
        let (host, port) = front.split_once(':')?;
        let (user, pass) = creds.split_once(':')?;
        // `login:password@host:port` is the ordinary form, whatever the login looks like.
        if address(user, pass).is_some() {
            return None;
        }
        return Some((address(host, port)?, auth(user, pass)?));
    }
    // A password may contain ':', so it takes everything that is left.
    let mut parts = text.splitn(4, ':');
    if let (Some(host), Some(port), Some(user), Some(pass)) = (parts.next(), parts.next(), parts.next(), parts.next())
        && let Some(addr) = address(host, port)
    {
        return Some((addr, auth(user, pass)?));
    }
    let mut parts = text.rsplitn(3, ':');
    let (port, host, creds) = (parts.next()?, parts.next()?, parts.next()?);
    let (user, pass) = creds.split_once(':')?;
    Some((address(host, port)?, auth(user, pass)?))
}

/// The setting to store for what was typed, or `None` when it is not a proxy at all. An empty
/// text ("find a route automatically") is a valid setting.
pub fn normalize(text: &str) -> Option<String> {
    let text = text.trim();
    let (scheme, rest) = text.split_once("://").map_or(("", text), |(s, r)| (s, r));
    if let Some((addr, auth)) = seller_form(rest.trim_end_matches('/')) {
        let setting = ProxySpec { kind: None, addr, auth: Some(auth) }.to_setting();
        let setting = if scheme.is_empty() { setting } else { format!("{scheme}://{setting}") };
        return parse_proxy(&setting).is_ok().then_some(setting);
    }
    parse_proxy(text).is_ok().then(|| text.to_string())
}

/// Whether the setting holds a login, or a text that may be one.
pub fn is_secret(setting: &str) -> bool {
    parse_proxy(setting).map_or(true, |spec| spec.is_some_and(|s| s.auth.is_some()))
}

/// The setting as pages show it: `login:***@host:port`, and nothing of what cannot be read.
pub fn mask(setting: &str) -> String {
    if parse_proxy(setting).is_err() {
        return HIDDEN.to_string();
    }
    let Some((creds, host)) = setting.rsplit_once('@') else { return setting.to_string() };
    let (scheme, creds) = creds.split_once("://").map_or(("", creds), |(s, c)| (s, c));
    let user = creds.split(':').next().unwrap_or("");
    let scheme = if scheme.is_empty() { String::new() } else { format!("{scheme}://") };
    format!("{scheme}{user}:{HIDDEN}@{host}")
}

/// Only where the proxy is, without its login: `socks5://host:port`. `None` when the setting is
/// empty, automatic or cannot be read.
pub fn place(setting: &str) -> Option<String> {
    let spec = parse_proxy(setting).ok().flatten()?;
    Some(ProxySpec { auth: None, ..spec }.to_setting())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_forms_sellers_print_are_understood() {
        let wanted = "bob:pa%3Ass@1.2.3.4:8000";
        assert_eq!(normalize(" 1.2.3.4:8000:bob:pa:ss ").as_deref(), Some(wanted));
        assert_eq!(normalize("bob:pa:ss:1.2.3.4:8000").as_deref(), Some(wanted));
        assert_eq!(normalize("1.2.3.4:8000@bob:pa:ss").as_deref(), Some(wanted));
        assert_eq!(
            normalize("socks5://proxy.example:1080:bob:x").as_deref(),
            Some("socks5://bob:x@proxy.example:1080")
        );
        // A numeric password does not turn the login into an address.
        assert_eq!(normalize("1.2.3.4:8000:bob:1234").as_deref(), Some("bob:1234@1.2.3.4:8000"));
        assert_eq!(normalize("1.2.3.4:8000@bob:1234").as_deref(), Some("bob:1234@1.2.3.4:8000"));
    }

    #[test]
    fn ordinary_settings_stay_as_written() {
        for same in ["", "auto", "127.0.0.1:1080", "http://bob:pw@10.0.0.1:8080", "a.b:1@host.example:2", "::1:8080"] {
            assert_eq!(normalize(same).as_deref(), Some(same), "{same}");
        }
        for bad in ["my proxy", "ftp://host:1", "host:0", "bob:pw:word:x"] {
            assert_eq!(normalize(bad), None, "{bad}");
        }
    }

    #[test]
    fn nothing_secret_is_shown() {
        assert_eq!(mask("http://bob:secret@10.0.0.1:8080"), "http://bob:***@10.0.0.1:8080");
        assert_eq!(mask("bob:secret@host:1"), "bob:***@host:1");
        assert_eq!(mask("127.0.0.1:1080"), "127.0.0.1:1080");
        assert_eq!(mask(""), "");
        assert_eq!(mask("1.2.3.4:8000:bob:secret"), "***");
        assert!(is_secret("bob:secret@host:1") && is_secret("1.2.3.4:8000:bob:secret"));
        assert!(!is_secret("127.0.0.1:1080") && !is_secret(""));
        assert_eq!(place("socks5://bob:secret@host:1").as_deref(), Some("socks5://host:1"));
        assert_eq!(place("1.2.3.4:8000:bob:secret"), None);
    }
}
