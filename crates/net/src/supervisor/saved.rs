//! The chosen route on disk (store document `route`), so the next start uses the last good route
//! at once instead of waiting for a search.
//!
//! ```json
//! {"proxy": null | {"host": "127.0.0.1", "port": 10809, "type": "http|socks", "auth": true},
//!  "source": "config|direct|system|port|bypass|none",
//!  "bypass": "tlsrec-split|split|tlsrec|multi",
//!  "slow": true,
//!  "configured": "<the proxy setting the route was found for, credentials masked>"}
//! ```
//!
//! Proxy credentials are never written. `"auth": true` records that the proxy needs them; on
//! loading they are taken from the proxy setting, and without matching credentials the saved
//! route is not used.

use serde_json::{Map, Value, json};
use streamchat_core::store::Store;

use crate::route::{HostPort, ProxyKind, ProxySpec, Route, Strategy};

use super::search::Chosen;
use super::{ProxyOrigin, RouteSource};

/// The store document name.
pub(crate) const DOC: &str = "route";

/// The form of the proxy setting kept to tell whether it changed: credentials masked.
pub(crate) fn setting_key(configured: Option<&ProxySpec>) -> String {
    configured.map(ProxySpec::to_string).unwrap_or_default()
}

pub(crate) fn save(store: &dyn Store, chosen: &Chosen, configured: Option<&ProxySpec>) {
    let source = match (chosen.source, chosen.origin) {
        (RouteSource::Direct, _) => "direct",
        (RouteSource::Bypass, _) => "bypass",
        (RouteSource::None, _) => "none",
        (RouteSource::Proxy, Some(ProxyOrigin::System)) => "system",
        (RouteSource::Proxy, Some(ProxyOrigin::Port)) => "port",
        (RouteSource::Proxy, _) => "config",
    };
    let mut doc = Map::new();
    let proxy = match &chosen.route {
        Route::Proxy { kind, addr, auth } => json!({
            "host": addr.host,
            "port": addr.port,
            "type": if *kind == ProxyKind::Socks5 { "socks" } else { "http" },
            "auth": auth.is_some(),
        }),
        _ => Value::Null,
    };
    doc.insert("proxy".into(), proxy);
    doc.insert("source".into(), source.into());
    if let Route::Bypass { strategy } = chosen.route {
        doc.insert("bypass".into(), strategy.as_str().into());
    }
    if chosen.slow {
        doc.insert("slow".into(), true.into());
    }
    doc.insert("configured".into(), setting_key(configured).into());
    store.save(DOC, &Value::Object(doc));
}

/// The saved route and the (masked) proxy setting it was found for, if the document is valid and
/// usable with the current proxy setting.
pub(crate) fn load(store: &dyn Store, configured: Option<&ProxySpec>) -> Option<(Chosen, String)> {
    let doc = store.load(DOC)?;
    let doc = doc.as_object()?;
    let found_for = doc.get("configured").and_then(Value::as_str).unwrap_or_default().to_string();
    let slow = doc.get("slow").and_then(Value::as_bool).unwrap_or(false);
    let chosen = match doc.get("source")?.as_str()? {
        "direct" => Chosen { slow, ..Chosen::direct() },
        "none" => Chosen { source: RouteSource::None, ..Chosen::direct() },
        "bypass" => Chosen::bypass(Strategy::parse(doc.get("bypass")?.as_str()?)?),
        "config" => Chosen::proxy(proxy_route(doc.get("proxy")?, configured)?, ProxyOrigin::Setting),
        "system" => Chosen::proxy(proxy_route(doc.get("proxy")?, configured)?, ProxyOrigin::System),
        "port" => Chosen::proxy(proxy_route(doc.get("proxy")?, configured)?, ProxyOrigin::Port),
        _ => return None,
    };
    Some((chosen, found_for))
}

fn proxy_route(value: &Value, configured: Option<&ProxySpec>) -> Option<Route> {
    let host = value.get("host")?.as_str().filter(|h| !h.is_empty())?;
    let port = u16::try_from(value.get("port")?.as_u64()?).ok().filter(|&p| p > 0)?;
    let kind = match value.get("type")?.as_str()? {
        "http" => ProxyKind::HttpConnect,
        "socks" => ProxyKind::Socks5,
        _ => return None,
    };
    let addr = HostPort::new(host, port);
    let auth = if value.get("auth").and_then(Value::as_bool).unwrap_or(false) {
        // the credentials live only in the setting: it must still name this proxy
        let setting = configured.filter(|c| c.addr == addr && c.kind.is_none_or(|k| k == kind))?;
        Some(setting.auth.clone()?)
    } else {
        None
    };
    Some(Route::Proxy { kind, addr, auth })
}
