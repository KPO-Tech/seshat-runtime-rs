//! The browser routes (14.10b1, 14.10b2, 14.10b3): where the agent's browser runs, the browsers installed on the
//! machine, what a conversation's browser starts with (its network preset, its downloads folder), and the live panel:
//! the conversation's active page streamed, and the person's input sent back.

// A handler's early return is a whole response; boxing it would only hide that.
#![allow(clippy::result_large_err)]

use axum::Json;
use axum::Router;
use std::convert::Infallible;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::sse::Event;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Value, json};
use seshat_host::{
    AGENT_CHOICES, BrowserPrefs, BrowserView, BrowserWatch, INTERNAL_BROWSER, NetworkPreset, PersonInput, PersonReply,
    PointerPhase, SEARCH_ENGINES, WatchEvent,
};

use crate::app::{Shared, core_error, error, sse_response};

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/settings/browser", get(get_browser).put(put_browser))
        .route("/settings/browser/installed", get(installed))
        .route("/sessions/{id}/browser/live", get(live))
        .route("/sessions/{id}/browser/input", post(input))
}

/// The browsers installed, for the page: id, name, program, and whether it can be chosen.
fn installed_json(app: &Shared) -> Value {
    let all: Vec<Value> = app
        .host
        .browser_settings()
        .installed()
        .iter()
        .map(|browser| {
            json!({
                "id": browser.id,
                "name": browser.name,
                "path": browser.path.display().to_string(),
                "supported": browser.drivable,
            })
        })
        .collect();
    Value::Array(all)
}

/// The choice, whether the internal browser can run, the browsers installed, the network preset, the search engine of
/// the address bar and the downloads folder.
fn browser_json(app: &Shared, prefs: &BrowserPrefs) -> Value {
    let settings = app.host.browser_settings();
    let presets: Vec<&str> = NetworkPreset::ALL.iter().map(|preset| preset.name()).collect();
    json!({
        "choice": prefs.choice,
        "internal": INTERNAL_BROWSER,
        "internal_available": settings.internal_available(),
        "installed": installed_json(app),
        "network": prefs.network,
        "network_presets": presets,
        "search": prefs.search,
        "agent": prefs.agent,
        "agent_choices": AGENT_CHOICES,
        "agent_now": settings.agent_now(),
        "search_engines": SEARCH_ENGINES
            .iter()
            .map(|(id, name, url)| json!({"id": id, "name": name, "url": url}))
            .collect::<Vec<Value>>(),
        "downloads": {
            "folder": settings.downloads_folder().display().to_string(),
            "custom": prefs.downloads.is_some(),
        },
    })
}

async fn get_browser(State(app): State<Shared>) -> Response {
    match app.host.browser_settings().prefs() {
        Ok(prefs) => Json(browser_json(&app, &prefs)).into_response(),
        Err(failure) => core_error(&failure),
    }
}

fn bad_request(message: &str) -> Response {
    error(StatusCode::BAD_REQUEST, message)
}

/// Changes any of `choice`, `network`, `search` and `downloads` (a folder, or `null` for the default), in that order.
async fn put_browser(State(app): State<Shared>, Json(body): Json<Value>) -> Response {
    let Some(body) = body.as_object() else {
        return bad_request("expected an object with `choice`, `network` or `downloads`");
    };
    let settings = app.host.browser_settings();
    if let Some(choice) = body.get("choice") {
        let Some(choice) = choice.as_str() else {
            return bad_request("`choice` must be text");
        };
        if let Err(failure) = settings.choose(choice) {
            return core_error(&failure);
        }
    }
    if let Some(network) = body.get("network") {
        let Some(network) = network.as_str() else {
            return bad_request("`network` must be text");
        };
        if let Err(failure) = settings.set_network(network) {
            return core_error(&failure);
        }
    }
    if let Some(search) = body.get("search") {
        let Some(search) = search.as_str() else {
            return bad_request("`search` must be text");
        };
        if let Err(failure) = settings.set_search(search) {
            return core_error(&failure);
        }
    }
    if let Some(agent) = body.get("agent") {
        let Some(agent) = agent.as_str() else {
            return bad_request("`agent` must be text");
        };
        if let Err(failure) = settings.set_agent(agent) {
            return core_error(&failure);
        }
    }
    if let Some(downloads) = body.get("downloads") {
        let folder = match downloads {
            Value::Null => None,
            Value::String(folder) => Some(std::path::PathBuf::from(folder.trim())),
            _ => return bad_request("`downloads` must be a folder or null"),
        };
        if let Err(failure) = settings.set_downloads(folder) {
            return core_error(&failure);
        }
    }
    get_browser(State(app)).await
}

async fn installed(State(app): State<Shared>) -> Response {
    Json(json!({"browsers": installed_json(&app)})).into_response()
}

/// The pages of a conversation, for the panel.
fn view_json(view: &BrowserView) -> Value {
    let pages: Vec<Value> = view
        .pages
        .iter()
        .map(|page| json!({"id": page.id, "url": page.url, "title": page.title, "loading": page.loading}))
        .collect();
    // `person`: the person took the pages over (they acted on one since the agent last looked), so the panel gives them
    // a browser of their own instead of the agent's view (14.9d4j).
    json!({"pages": pages, "active": view.active, "person": view.person})
}

/// How often the stream looks for the browsers while none runs.
const NO_BROWSER: Duration = Duration::from_secs(1);

/// What the live stream keeps between two events.
struct Live {
    app: Shared,
    session: String,
    watch: Option<BrowserWatch>,
    /// Whether the empty view was sent since the browsers went (or before they came).
    told_empty: bool,
}

impl Live {
    /// The next event: `view` when the pages change (an empty one while there is no browser), `frame` for each picture
    /// of the active page. The browsers may come later (the agent opens its first page) or be replaced (the choice
    /// changed): the stream follows them.
    async fn next(&mut self) -> Event {
        loop {
            let Some(watch) = self.watch.as_mut() else {
                if let Some(browsers) = self.app.host.browsers() {
                    self.watch = Some(browsers.watch(&self.session));
                    continue;
                }
                if !self.told_empty {
                    self.told_empty = true;
                    return view_event(&BrowserView::default());
                }
                tokio::time::sleep(NO_BROWSER).await;
                continue;
            };
            match watch.next().await {
                Some(WatchEvent::View(view)) => return view_event(&view),
                Some(WatchEvent::Frame(frame)) => {
                    return Event::default()
                        .event("frame")
                        .json_data(json!({"data": frame.jpeg_base64, "width": frame.width, "height": frame.height}))
                        .unwrap_or_else(|_| Event::default().data("{}"));
                }
                Some(_) => {}
                None => {
                    self.watch = None;
                    self.told_empty = false;
                }
            }
        }
    }
}

fn view_event(view: &BrowserView) -> Event {
    Event::default()
        .event("view")
        .json_data(view_json(view))
        .unwrap_or_else(|_| Event::default().data("{}"))
}

/// `GET /sessions/{id}/browser/live`: the conversation's pages and the active one's frames, as Server-Sent Events.
async fn live(State(app): State<Shared>, Path(session): Path<String>) -> Response {
    let state = Live {
        app,
        session,
        watch: None,
        told_empty: false,
    };
    let events = futures_util::stream::unfold(state, |mut state| async move {
        let event = state.next().await;
        Some((Ok::<_, Infallible>(event), state))
    });
    sse_response(events)
}

/// The person's input from its JSON: `{"type": "click", "x": .., "y": ..}`, `wheel` (`x`, `y`, `dx`, `dy`), `key`
/// (`key`), `text` (`text`), `navigate` (`url`), `back`, `forward`, `reload`, `select` (`page_id`), `viewport`
/// (`width`, `height`), `pointer` (`phase`: `down`, `move`, `up`; `x`, `y`, `button`, `count`, `held`), `copy`, `open` (`url`: a new page, 14.9f5a), `new_page` (an empty one), `close` (`page_id`, 14.9d4h).
fn person_input(body: &Value) -> Result<PersonInput, String> {
    let number = |name: &str| {
        body[name]
            .as_f64()
            .filter(|value| value.is_finite())
            .ok_or_else(|| format!("`{name}` must be a number"))
    };
    let size = |name: &str| {
        body[name]
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .ok_or_else(|| format!("`{name}` must be a whole number of pixels"))
    };
    let text = |name: &str| {
        body[name]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("`{name}` must be text"))
    };
    Ok(match body["type"].as_str().unwrap_or("") {
        "click" => PersonInput::Click {
            x: number("x")?,
            y: number("y")?,
        },
        "pointer" => PersonInput::Pointer {
            phase: match body["phase"].as_str().unwrap_or("") {
                "down" => PointerPhase::Down,
                "move" => PointerPhase::Move,
                "up" => PointerPhase::Up,
                other => return Err(format!("unknown pointer phase `{other}`: down, move or up")),
            },
            x: number("x")?,
            y: number("y")?,
            button: u8::try_from(body["button"].as_u64().unwrap_or(0)).unwrap_or(0).min(2),
            count: u32::try_from(body["count"].as_u64().unwrap_or(1))
                .unwrap_or(1)
                .clamp(1, 3),
            held: u8::try_from(body["held"].as_u64().unwrap_or(0)).unwrap_or(0) & 7,
        },
        "copy" => PersonInput::Copy,
        "wheel" => PersonInput::Wheel {
            x: number("x")?,
            y: number("y")?,
            dx: body["dx"].as_f64().unwrap_or(0.0),
            dy: body["dy"].as_f64().unwrap_or(0.0),
        },
        "key" => PersonInput::Key(text("key")?),
        "text" => PersonInput::Text(text("text")?),
        "navigate" => PersonInput::Navigate(text("url")?),
        "open" => PersonInput::Open(text("url")?),
        "new_page" => PersonInput::NewPage,
        "close" => PersonInput::Close(text("page_id")?),
        "back" => PersonInput::Back,
        "forward" => PersonInput::Forward,
        "reload" => PersonInput::Reload,
        "select" => PersonInput::Select(text("page_id")?),
        "viewport" => PersonInput::Viewport {
            width: size("width")?,
            height: size("height")?,
        },
        other => {
            return Err(format!(
                "unknown input `{other}`: click, pointer, copy, wheel, key, text, navigate, open, new_page, close, back, forward, \
                 reload, select or viewport"
            ));
        }
    })
}

/// `POST /sessions/{id}/browser/input`: the person's input in the conversation's active page, or a new page (`open`).
async fn input(State(app): State<Shared>, Path(session): Path<String>, Json(body): Json<Value>) -> Response {
    let input = match person_input(&body) {
        Ok(input) => input,
        Err(message) => return bad_request(&message),
    };
    // A link the person opens, and a new tab, start the browser; the other inputs act on a page that is open.
    let opening = matches!(input, PersonInput::Open(_) | PersonInput::NewPage);
    let browsers = if opening {
        app.host.browsers_started()
    } else {
        app.host.browsers()
    };
    let Some(browsers) = browsers else {
        let message = if opening {
            "this host has no browser"
        } else {
            "no browser page is open in this conversation"
        };
        return error(StatusCode::NOT_FOUND, message);
    };
    match browsers.act(&session, input).await {
        Ok(Some(PersonReply::Pointer { cursor, link })) => {
            axum::Json(json!({"cursor": cursor, "link": link})).into_response()
        }
        Ok(Some(PersonReply::Selection(text))) => axum::Json(json!({"selection": text})).into_response(),
        // Nothing to say back (or something this route does not know yet).
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(message) if message.starts_with("no browser page") => error(StatusCode::NOT_FOUND, message),
        Err(message) if message.starts_with("the agent is using") => error(StatusCode::CONFLICT, message),
        Err(message) => bad_request(&message),
    }
}
