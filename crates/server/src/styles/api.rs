//! What pages can ask and do about styles.
//!
//! | Request | |
//! |---|---|
//! | `GET /api/styles` | `{styles, presets, groups, defaultStyle}`: those of the user (`{id, name, from, design}`; one with CSS of its own has a `look` in place of the design), the ones that come with the plugin (`{id, group, name, about, size, colors, first, themes: [{id, name, colors}]}`; `first` is what the colours it is shown in without a theme are called) in the order they are shown in, their groups (`{id, name}`), and the reference of the style in use |
//! | `GET /api/styles/schema` | everything a design can hold: names, kinds, limits, defaults |
//! | `GET /api/styles/guide` | the same as a text of a few pages, for whoever writes a style without the page: a person or an AI |
//! | `GET /api/styles/design?id=<reference>` | `{id, name, from, design}` of any style. `page: true` and `look` as well if it has CSS of its own, which the design lacks |
//! | `GET /api/styles/on-stream?chat=<id of a source>` | `{chat, style, name, design}`: what this chat on stream looks like, or the first one if there is none with that id (`chat` says which), or the style in use if there are none at all. The design with every setting it leaves as it is: the own chat of the streamer is drawn after it (`web/js/dock-style.js`). `page: true` in place of the design if the style has CSS of its own |
//! | `POST /api/styles` | does something, see below. Answers like `GET`, with the `id` of the style in question |
//! | `POST /api/styles/check {design}` | `{design, problems: [{at, text}], unknown: [path]}`: the design as it is understood, and everything in it that is not taken as it was written. `unknown`: those that are no settings at all |
//! | `POST /api/styles/export {id}` | writes any style to a file in the folder `exports` and opens that: `{file, folder, path, opened}` |
//!
//! `POST /api/styles` takes one of these, and always `origin`, which comes back with the event
//! `styles` that every page gets:
//!
//! * `{design, id, name, from}` saves. With the `id` of a style of the user it changes that one;
//!   with that of a preset, or with none, it makes a new one. Without a `name` a new style is
//!   called after the preset it was made from. `look` in place of `design`: for one with CSS.
//! * `{use: <reference>}`, `{copy: <reference>}`, `{rename: {id, name}}`, `{delete: id}`
//! * `{import: <what is in a file>}`: also files of older versions. `warn` says what was left out.

use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::{Value, json};
use streamchat_core::t;
use streamchat_stage::check::{self, Wanted, Wrong};
use streamchat_stage::design::var::Trouble;
use streamchat_stage::design::{Design, Node};

use super::{Body, Chosen, StyleError, Styles, Wish, files, find, find_or_used};
use crate::app::Shared;
use crate::backup::save_export;
use crate::http::{body_object, fail, ok, origin_of};

pub fn routes() -> Router<Arc<Shared>> {
    Router::new()
        .route("/api/styles", get(list).post(change).layer(DefaultBodyLimit::max(files::FILE_MAX)))
        .route("/api/styles/schema", get(schema))
        .route("/api/styles/guide", get(|| async { check::guide() }))
        .route("/api/styles/design", get(design))
        .route("/api/styles/on-stream", get(on_stream))
        .route("/api/styles/check", post(look_through))
        .route("/api/styles/export", post(export))
}

async fn list(State(shared): State<Arc<Shared>>) -> Response {
    axum::Json(shared.config.read(Styles::listing)).into_response()
}

async fn schema() -> Response {
    axum::Json(check::schema()).into_response()
}

#[derive(Deserialize)]
struct Asked {
    #[serde(default)]
    id: String,
}

async fn design(State(shared): State<Arc<Shared>>, Query(asked): Query<Asked>) -> Response {
    let answer = shared.config.read(|config| {
        let style = find(config, &asked.id)?;
        let mut answer = json!({
            "id": style.reference(), "name": style.name(), "from": style.from(), "design": style.design(config),
        });
        if let Chosen::Own(own) = &style
            && own.is_page()
        {
            answer["page"] = json!(true);
            answer["look"] = own.whole_look(&config.chat);
        }
        Some(answer)
    });
    answer.map_or_else(|| fail(t!("Style.Err.Unknown")), ok)
}

#[derive(Deserialize)]
struct Chat {
    #[serde(default)]
    chat: String,
}

async fn on_stream(State(shared): State<Arc<Shared>>, Query(asked): Query<Chat>) -> Response {
    let (chat, reference) = {
        let sources = shared.chat_sources.lock();
        let source = sources.iter().find(|s| s.id == asked.chat).or_else(|| sources.first());
        source.map(|s| (s.id.clone(), s.style.clone())).unwrap_or_default()
    };
    let answer = shared.config.read(|config| {
        let style = find_or_used(config, &reference)?;
        let mut answer = json!({ "chat": chat, "style": style.reference(), "name": style.name() });
        match &style {
            Chosen::Own(own) if own.is_page() => answer["page"] = json!(true),
            _ => answer["design"] = Design::read(&style.design(config)).write_full(),
        }
        Some(answer)
    });
    answer.map_or_else(|| fail(t!("Style.Err.Unknown")), ok)
}

async fn change(State(shared): State<Arc<Shared>>, bytes: Bytes) -> Response {
    let mut body = body_object(&bytes);
    let origin = origin_of(&body);
    let mut warn = None;
    let done = if let Some(file) = body.remove("import") {
        let job = shared.clone();
        let taken = tokio::task::spawn_blocking(move || files::take(&job.config, &job.paths.images, file)).await;
        taken.unwrap_or_else(|_| Err(StyleError(t!("Style.Err.NotAStyle")))).map(|(id, left_out)| {
            warn = left_out;
            id
        })
    } else {
        let text = |key: &str| body.get(key).and_then(Value::as_str);
        let store = &shared.config;
        let object = |key: &str| body.get(key).filter(|v| v.is_object());
        let content = object("design").map(Body::Design).or_else(|| object("look").map(Body::Look));
        if let Some(reference) = text("use") {
            Styles::set_in_use(store, reference).map(|()| reference.to_string())
        } else if let Some(reference) = text("copy") {
            Styles::copy(store, reference)
        } else if let Some(id) = text("delete") {
            let gone = Styles::delete(store, id).map(|()| id.to_string());
            // The sources that had it are listed with the style in use from now on.
            shared.sources_poke.notify_one();
            gone
        } else if let Some(rename) = object("rename") {
            let text = |key: &str| rename.get(key).and_then(Value::as_str).unwrap_or_default();
            Styles::rename(store, text("id"), text("name"))
        } else if let Some(content) = content {
            Styles::save(store, Wish { id: text("id"), name: text("name"), from: text("from"), body: content })
        } else {
            return fail(t!("Api.Err.BadRequest"));
        }
    };
    match done {
        Ok(id) => {
            shared.publish_styles(origin.as_deref());
            let mut answer = shared.config.read(Styles::listing);
            answer["id"] = json!(id);
            if let Some(warn) = warn {
                answer["warn"] = json!(warn);
            }
            ok(answer)
        }
        Err(e) => fail(e.0),
    }
}

async fn export(State(shared): State<Arc<Shared>>, bytes: Bytes) -> Response {
    let body = body_object(&bytes);
    let id = body.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
    let job = shared.clone();
    let packed = tokio::task::spawn_blocking(move || files::pack(&job.config.get(), &job.paths.images, &id)).await;
    let (name, text) = match packed {
        Ok(Ok(packed)) => packed,
        Ok(Err(e)) => return fail(e.0),
        Err(_) => return fail(t!("Style.Err.Export")),
    };
    let stem = files::file_stem(&name);
    save_export(&shared, text, t!("Style.Err.Export"), move |dir| {
        let first = dir.join(format!("{stem}.json"));
        if !first.exists() {
            return first;
        }
        (2u32..).map(|n| dir.join(format!("{stem} ({n}).json"))).find(|p| !p.exists()).unwrap_or(first)
    })
    .await
}

async fn look_through(bytes: Bytes) -> Response {
    let given = body_object(&bytes).remove("design").unwrap_or(Value::Null);
    let found = check::check(&given);
    let unknown = found.iter().filter(|p| matches!(p.what, Wrong::Unknown(_))).map(|p| &p.at);
    ok(json!({
        "design": Design::read(&given).write(),
        "unknown": unknown.collect::<Vec<_>>(),
        "problems": found.iter().map(|p| json!({ "at": p.at, "text": in_words(&p.what) })).collect::<Vec<_>>(),
    }))
}

fn in_words(wrong: &Wrong) -> String {
    match wrong {
        Wrong::Unknown(None) => t!("Style.Wrong.Unknown"),
        Wrong::Unknown(Some(like)) => t!("Style.Wrong.UnknownLike", name = like),
        Wrong::Kind(wanted) => match wanted {
            Wanted::Object => t!("Style.Wrong.Object"),
            Wanted::List => t!("Style.Wrong.List"),
            Wanted::Number => t!("Style.Wrong.Number"),
            Wanted::Switch => t!("Style.Wrong.Switch"),
            Wanted::Text => t!("Style.Wrong.Text"),
            Wanted::Colour => t!("Style.Wrong.Colour"),
            Wanted::Paint => t!("Style.Wrong.Paint"),
            Wanted::Moving => t!("Style.Wrong.Moving"),
        },
        Wrong::Beyond([min, max]) => t!("Style.Wrong.Beyond", min = min, max = max),
        Wrong::Name { given, options } => t!("Style.Wrong.Name", name = given, list = options.join(", ")),
        Wrong::Twice(name) => t!("Style.Wrong.Twice", name = name),
        Wrong::Long(n) => t!("Style.Wrong.Long", n = n),
        Wrong::Many(n) => t!("Style.Wrong.Many", n = n),
        Wrong::Breaks => t!("Style.Wrong.Breaks"),
        Wrong::Colour(given) => t!("Style.Wrong.NoColour", name = given),
        Wrong::Formula(trouble) => match trouble {
            Trouble::Empty => t!("Style.Wrong.Formula.Empty"),
            Trouble::TooLong => t!("Style.Wrong.Formula.TooLong"),
            Trouble::TooDeep => t!("Style.Wrong.Formula.TooDeep"),
            Trouble::Unexpected(at) => t!("Style.Wrong.Formula.Unexpected", n = at + 1),
            Trouble::Unknown(at) => t!("Style.Wrong.Formula.Unknown", n = at + 1),
        },
    }
}
