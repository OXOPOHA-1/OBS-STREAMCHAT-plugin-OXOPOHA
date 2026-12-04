//! The status rows the supervisor's state gives the dock and the settings page.

use streamchat_core::model::{State, Status};
use streamchat_core::t;

use super::{ProxyOrigin, RouteSource, RouteState};

/// The row's channel for warnings raised by the app itself.
const YOUTUBE: &str = "YouTube";

impl RouteState {
    /// The route status row (the caller files it under key `app:route`), or `None` when YouTube
    /// is reached directly at full speed and there is nothing to say.
    pub fn status(&self) -> Option<Status> {
        let warning =
            |state: State, text: String, detail: String| Some(Status::new("app", YOUTUBE, state, text).detail(detail));
        let fine = |text: String, detail: String| {
            Some(Status::new("youtube", t!("Net.Route.Status.Channel"), State::Ok, text).detail(detail))
        };
        let no_extension = t!("Net.Route.Status.NoExtension");
        if self.warned && self.weak {
            let text = match self.source {
                RouteSource::Bypass => t!("Net.Route.Status.WeakBypass"),
                _ => t!("Net.Route.Status.WeakProxy"),
            };
            return warning(State::Wait, text, t!("Net.Route.Status.WeakDetail", no_extension = no_extension));
        }
        if self.warned {
            return match self.source {
                RouteSource::Bypass => warning(
                    State::Error,
                    t!("Net.Route.Status.BypassFailing"),
                    t!("Net.Route.Status.BypassFailingDetail", no_extension = no_extension),
                ),
                _ => warning(
                    State::Error,
                    t!("Net.Route.Status.ProxyFailing"),
                    t!("Net.Route.Status.ProxyFailingDetail", proxy = self.label),
                ),
            };
        }
        match self.source {
            RouteSource::None => warning(
                State::Error,
                t!("Net.Route.Status.None"),
                t!("Net.Route.Status.NoneDetail", no_extension = no_extension),
            ),
            RouteSource::Bypass => fine(t!("Net.Route.Status.Bypass"), t!("Net.Route.Status.BypassDetail")),
            RouteSource::Proxy => {
                let origin = match self.origin {
                    Some(ProxyOrigin::Setting) => t!("Net.Route.Origin.Setting"),
                    Some(ProxyOrigin::System) => t!("Net.Route.Origin.System"),
                    _ => t!("Net.Route.Origin.Port"),
                };
                fine(
                    t!("Net.Route.Status.Proxy"),
                    t!("Net.Route.Status.ProxyDetail", proxy = self.label, origin = origin),
                )
            }
            RouteSource::Direct if self.slow => warning(
                State::Wait,
                t!("Net.Route.Status.Slow"),
                t!("Net.Route.Status.SlowDetail", no_extension = no_extension),
            ),
            RouteSource::Direct => None,
        }
    }

    /// A row saying the proxy from the settings is not used because it did not work (the caller
    /// files it under key `app:proxy`), or `None`.
    pub fn proxy_status(&self) -> Option<Status> {
        let setting = self.unused_proxy.as_ref()?;
        let row =
            Status::new("app", t!("Net.Route.Status.ProxyChannel"), State::Error, t!("Net.Route.Status.ProxyUnused"));
        Some(row.detail(t!("Net.Route.Status.ProxyUnusedDetail", proxy = setting)))
    }
}
