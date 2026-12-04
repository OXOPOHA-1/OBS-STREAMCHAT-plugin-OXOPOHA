//! Which URLs make up each emote set, and how their answers are read.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;

use crate::live::stv::{StvIds, ids_of_set, ids_of_user};
use crate::map::{EmoteMap, parse_7tv_set, parse_7tv_user, parse_bttv_channel, parse_bttv_global, parse_ffz};

/// A provider. The declaration order is the merge order: a later service overrides an earlier one
/// when two sets use the same code, so 7TV wins over BetterTTV over FrankerFaceZ.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Service {
    Ffz,
    Bttv,
    Stv,
}

impl Service {
    /// The name used in cache file names.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Service::Ffz => "ffz",
            Service::Bttv => "bttv",
            Service::Stv => "stv",
        }
    }
}

/// What has been loaded so far for one set, per service. A failure of one service never erases
/// what another delivered.
pub(crate) type Got = HashMap<Service, Arc<EmoteMap>>;

/// The services' lists merged in precedence order.
pub(crate) fn merge(got: &Got) -> EmoteMap {
    let mut services: Vec<&Service> = got.keys().collect();
    services.sort();
    let mut map = EmoteMap::new();
    for service in services {
        if let Some(list) = got.get(service) {
            for (name, url) in list.iter() {
                map.insert(name.to_string(), url.to_string());
            }
        }
    }
    map
}

type Parse = fn(&Value) -> Option<EmoteMap>;
type Ids = fn(&Value) -> StvIds;

/// One list to download.
#[derive(Clone)]
pub(crate) struct Source {
    pub service: Service,
    pub url: String,
    pub parse: Parse,
    /// For 7TV channel sets: reads which emote set and user the answer belongs to, so that
    /// changes can be followed live.
    pub ids: Option<Ids>,
}

impl Source {
    fn new(service: Service, url: String, parse: Parse) -> Source {
        Source { service, url, parse, ids: None }
    }

    fn with_ids(self, ids: Ids) -> Source {
        Source { ids: Some(ids), ..self }
    }
}

const BTTV: &str = "https://api.betterttv.net/3/cached";
const SEVENTV: &str = "https://7tv.io/v3";

pub(crate) fn global_sources() -> Vec<Source> {
    vec![
        Source::new(Service::Ffz, format!("{BTTV}/frankerfacez/emotes/global"), parse_ffz),
        Source::new(Service::Bttv, format!("{BTTV}/emotes/global"), parse_bttv_global),
        Source::new(Service::Stv, format!("{SEVENTV}/emote-sets/global"), parse_7tv_set),
    ]
}

/// A channel-like set: what to download and under which key it lives.
#[derive(Clone)]
pub(crate) struct SetSpec {
    pub key: String,
    /// Said in the log: "twitch 123: channel emotes".
    pub label: String,
    pub sources: Vec<Source>,
}

/// Ids end up in URLs and file names: only plain identifiers are accepted.
pub(crate) fn is_plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

impl SetSpec {
    pub(crate) fn twitch(room_id: &str) -> SetSpec {
        SetSpec {
            key: format!("twitch:{room_id}"),
            label: format!("twitch {room_id}: channel emotes"),
            sources: vec![
                Source::new(Service::Ffz, format!("{BTTV}/frankerfacez/users/twitch/{room_id}"), parse_ffz),
                Source::new(Service::Bttv, format!("{BTTV}/users/twitch/{room_id}"), parse_bttv_channel),
                Source::new(Service::Stv, format!("{SEVENTV}/users/twitch/{room_id}"), parse_7tv_user)
                    .with_ids(ids_of_user),
            ],
        }
    }

    pub(crate) fn kick(user_id: &str) -> SetSpec {
        SetSpec {
            key: format!("kick:{user_id}"),
            label: format!("kick {user_id}: channel 7TV emotes"),
            sources: vec![
                Source::new(Service::Stv, format!("{SEVENTV}/users/kick/{user_id}"), parse_7tv_user)
                    .with_ids(ids_of_user),
            ],
        }
    }

    /// The emote set named in the settings.
    pub(crate) fn linked(set_id: &str) -> SetSpec {
        SetSpec {
            key: linked_key(set_id),
            label: format!("7TV set {set_id}: emotes"),
            sources: vec![
                Source::new(Service::Stv, format!("{SEVENTV}/emote-sets/{set_id}"), parse_7tv_set).with_ids(ids_of_set),
            ],
        }
    }
}

pub(crate) fn linked_key(set_id: &str) -> String {
    format!("stv-set:{set_id}")
}

pub(crate) fn profile_url(user: &str) -> String {
    format!("{SEVENTV}/users/{user}")
}
