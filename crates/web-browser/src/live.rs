//! What a person sees of a conversation's browser and does in it (14.10b3): the active page's screencast, its pages,
//! and the person's input. Nothing here takes the conversation's lock for long, so the page is watched while the agent
//! acts; once the person has acted on a page, the agent's next action on it waits for a new snapshot.

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::Duration;

use tokio::time::{Interval, MissedTickBehavior, interval, timeout};

use super::actions::key;
use super::page::{Screen, Watching};
use super::session::{Conversation, Sessions};
use super::tools::checked_url;

/// How often a watcher looks again at the conversation's pages (which is active, their addresses, whether one is
/// loading). Short, because a navigation must show in the panel at once: a person who clicked a link sees the address and
/// a spinner within a quarter of a second rather than a still page for seconds (14.9d4s). A look sends nothing to the
/// browser: the addresses come from the pages' own navigation events (14.9d4t).
const LOOK: Duration = Duration::from_millis(250);
/// One look in this many reads the active page's title: the only thing a look cannot know without asking (about once a
/// second at [`LOOK`]). An address needs no read: the page's own navigation gives it (14.9d4t).
const TITLE_LOOKS: u32 = 4;
/// How long the person's input waits for the agent to let go of the pages (it may be loading one).
const WAIT: Duration = Duration::from_secs(5);

/// A conversation's pages as a person sees them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct BrowserView {
    /// The open pages, in the order they were opened.
    pub pages: Vec<ViewPage>,
    /// The id of the page the agent acts on by default, and the one whose frames are sent.
    pub active: Option<String>,
    /// The person is the one using these pages: they acted on one since the agent last looked at it. The panel takes
    /// this as the sign to give them a browser of their own (their size, their controls) instead of the agent's view;
    /// the agent takes the pages back -- at its own size -- when it looks at one again.
    pub person: bool,
}

/// One open page.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ViewPage {
    /// Its id in the tools (`p1`, `p2`...).
    pub id: String,
    /// Its address.
    pub url: String,
    /// Its title.
    pub title: String,
    /// It is fetching a document: the panel shows a spinner until the first picture of it comes.
    pub loading: bool,
}

/// One frame of the active page.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ViewFrame {
    /// The picture, a JPEG in base64.
    pub jpeg_base64: String,
    /// The width of the page it shows, in CSS pixels (the unit of [`PersonInput::Click`]).
    pub width: u32,
    /// Its height, in CSS pixels.
    pub height: u32,
}

/// What a watcher receives.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WatchEvent {
    /// The pages changed (one opened or closed, another became active, an address or a title changed).
    View(BrowserView),
    /// A new picture of the active page.
    Frame(ViewFrame),
}

/// One step of the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PointerPhase {
    /// A button goes down.
    Down,
    /// The pointer moves (with the buttons it holds, for a drag).
    Move,
    /// A button comes up.
    Up,
}

/// What the browser tells back of an input that has something to say.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PersonReply {
    /// What is under the pointer: the cursor the page asks for (`pointer`, `text`, `default`...) and the address of the
    /// link, if it is over one.
    Pointer {
        /// A CSS cursor.
        cursor: String,
        /// The address of the link under the pointer.
        link: Option<String>,
    },
    /// The text the person has selected in the page.
    Selection(String),
}

/// What the person does in the active page (or, for [`PersonInput::Select`], among the pages).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PersonInput {
    /// A left click at this place of the page, in CSS pixels from its top left corner.
    Click {
        /// Across.
        x: f64,
        /// Down.
        y: f64,
    },
    /// The wheel turned over this place: `dx` and `dy` in pixels, down and right positive.
    Wheel {
        /// Across.
        x: f64,
        /// Down.
        y: f64,
        /// Scroll across.
        dx: f64,
        /// Scroll down.
        dy: f64,
    },
    /// One step of the pointer, for hovering, dragging a selection, a double click, a right click: the panel sends each
    /// step as it happens. A move with no button held answers with what is under the pointer ([`PersonReply::Pointer`])
    /// and does not count as the person using the page.
    Pointer {
        /// What the pointer does.
        phase: PointerPhase,
        /// Across, in CSS pixels from the page's top left corner.
        x: f64,
        /// Down.
        y: f64,
        /// The button that goes down or comes up: 0 left, 1 middle, 2 right.
        button: u8,
        /// Which click of a series this is (2 is a double click, which selects a word).
        count: u32,
        /// The buttons held during a move, as a mask: 1 left, 2 right, 4 middle.
        held: u8,
    },
    /// The text selected in the page, to copy.
    Copy,
    /// A key that types no text, by its name (`Enter`, `Tab`, `Escape`, `Backspace`, `ArrowDown`...).
    Key(String),
    /// Text typed where the focus is.
    Text(String),
    /// Go to an address (`https://` is added when none is given); checked as the agent's are.
    Navigate(String),
    /// Back in the page's history.
    Back,
    /// Forward in the page's history.
    Forward,
    /// Load the page again.
    Reload,
    /// Give the active page this size, in CSS pixels, so it fills the panel that shows it (its pages open at
    /// 1280 x 800). Kept within 320 to 1920 across and 300 to 2000 down; it changes no element, so the agent's
    /// snapshot holds, and its screenshots take the same size.
    Viewport {
        /// Across.
        width: u32,
        /// Down.
        height: u32,
    },
    /// Make this page (`p1`...) the active one.
    Select(String),
    /// Open a new page at this address (`https://` is added when none is given) and make it the active one, the
    /// conversation's browser first if it has none (14.9f5a: a link the person clicked in the chat). Checked as the
    /// agent's addresses are; the agent's next action on the page waits for a snapshot, as after any input.
    Open(String),
    /// Open an empty page and make it the active one, the conversation's browser first if it has none (14.9d4h: the
    /// panel's `+`).
    NewPage,
    /// Close this page (`p1`...); the page that is left becomes the active one if it was (14.9d4h: the `×` of its tab).
    Close(String),
}

/// Follows a conversation's browser for a person: its pages, and the frames of the active one. Made by
/// [`BrowserSessions::watch`](super::BrowserSessions::watch); the screencast stops when it is dropped.
pub struct BrowserWatch {
    sessions: Weak<Sessions>,
    conversation: String,
    look: Interval,
    /// How many looks this watcher has taken, counted to read a title now and then.
    looks: u32,
    view: Option<BrowserView>,
    watching: Option<Watching>,
    /// The last title read for each page, by its id. A look can ask the browser for a title only now and then, and
    /// the page's own record is not kept up to date by a person's navigation: without this, a tab fell back to its
    /// address between two reads and its label changed every second.
    titles: HashMap<String, String>,
}

impl std::fmt::Debug for BrowserWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserWatch")
            .field("conversation", &self.conversation)
            .field("view", &self.view)
            .finish_non_exhaustive()
    }
}

impl BrowserWatch {
    pub(crate) fn new(sessions: &Arc<Sessions>, conversation: &str) -> Self {
        let mut look = interval(LOOK);
        look.set_missed_tick_behavior(MissedTickBehavior::Delay);
        Self {
            sessions: Arc::downgrade(sessions),
            conversation: conversation.to_owned(),
            look,
            looks: 0,
            view: None,
            watching: None,
            titles: HashMap::new(),
        }
    }

    /// What comes next: the pages when they changed (always first), else the next frame. `None` once the
    /// conversations' browsers are gone (the browser was changed in the settings, or the host stopped).
    pub async fn next(&mut self) -> Option<WatchEvent> {
        loop {
            let frame = {
                let watching = self.watching.as_mut();
                let frame = async {
                    match watching {
                        Some(watching) => watching.next().await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    Some(frame) = frame => Some(frame),
                    _ = self.look.tick() => None,
                }
            };
            if let Some(frame) = frame {
                return Some(WatchEvent::Frame(frame));
            }
            let sessions = self.sessions.upgrade()?;
            if let Some(view) = self.look_again(&sessions).await {
                return Some(WatchEvent::View(view));
            }
        }
    }

    /// Reads the pages again, follows the active one, and gives the view if it changed. While the agent holds the
    /// pages (it is acting), the view is left as it was and the frames keep coming.
    async fn look_again(&mut self, sessions: &Sessions) -> Option<BrowserView> {
        // The first look reads a title, then one look in TITLE_LOOKS: the address comes from the page itself.
        let read_title = self.looks.is_multiple_of(TITLE_LOOKS);
        self.looks = self.looks.wrapping_add(1);
        let read = match sessions.existing(&self.conversation) {
            None => Some((BrowserView::default(), None)),
            Some(conversation) => {
                // A panel is watching the pages: the conversation is in use, even when its person is only reading.
                // Without this, the reaper took it for an idle one and closed its pages after ten minutes, which the
                // panel showed as its home with the closed page's address still in the bar.
                conversation.touch();
                read_view(&conversation)
            }
        };
        let (mut view, active) = read?;
        // A page whose title has not been read yet keeps the name it last had, instead of showing its address for
        // the look in between (the page's own record is only refreshed by the agent's actions).
        for page in &mut view.pages {
            if page.title.is_empty()
                && let Some(title) = self.titles.get(&page.id)
            {
                title.clone_into(&mut page.title);
            }
        }
        // The names of pages that closed are no longer worth keeping.
        self.titles.retain(|id, _| view.pages.iter().any(|page| &page.id == id));
        match active {
            None => self.watching = None,
            Some(screen) => {
                if !self
                    .watching
                    .as_ref()
                    .is_some_and(|watching| watching.screen().is(&screen))
                {
                    // The new page's watcher first, so a page watched twice does not stop its screencast in between.
                    let watching = screen.watch().await;
                    self.watching = Some(watching);
                }
                // The title the person sees may have changed since the agent last looked (a page sets its own), and no
                // event carries it: it is read on its own look, and never while a document is loading.
                if read_title
                    && let Some(watching) = &self.watching
                    && let Some(page) = view
                        .pages
                        .iter_mut()
                        .find(|page| view.active.as_deref() == Some(page.id.as_str()))
                    && !page.loading
                    && let Ok(value) = watching.screen().evaluate("document.title").await
                    && let Some(title) = value.as_str()
                    && title != page.title
                {
                    title.clone_into(&mut page.title);
                    // Kept for the looks that do not ask the browser, and in the host's own record so the tools
                    // list the same name the panel shows.
                    self.titles.insert(page.id.clone(), page.title.clone());
                    remember_title(sessions, &self.conversation, &page.id, &page.title);
                }
            }
        }
        if self.view.as_ref() == Some(&view) {
            return None;
        }
        self.view = Some(view.clone());
        Some(view)
    }
}

/// The pages and the active one's screen, if the agent does not hold them now.
fn read_view(conversation: &Conversation) -> Option<(BrowserView, Option<Screen>)> {
    let mut state = conversation.state.try_lock().ok()?;
    state.forget_gone();
    let pages = state
        .tabs
        .iter()
        .map(|tab| ViewPage {
            id: tab.id.clone(),
            url: tab.page.url().unwrap_or_else(|| tab.url.clone()),
            title: tab.title.clone(),
            loading: tab.page.loading(),
        })
        .collect();
    let screen = state
        .active
        .as_ref()
        .and_then(|active| state.tabs.iter().find(|tab| &tab.id == active))
        .map(|tab| tab.page.screen());
    // Any page, not only the active one: the person opening a page of their own and going back to the agent's is still
    // the one using the browser (the agent's next snapshot of a page they touched is what hands it back).
    let person = state.tabs.iter().any(|tab| tab.page.touched());
    Some((
        BrowserView {
            pages,
            active: state.active.clone(),
            person,
        },
        screen,
    ))
}

/// Keeps the host's record of a page's title in step with the name the panel shows, so `browser_list_pages` and
/// the tools answer with it too.
fn remember_title(sessions: &Sessions, conversation: &str, id: &str, title: &str) {
    let Some(conversation) = sessions.existing(conversation) else {
        return;
    };
    let Ok(mut state) = conversation.state.try_lock() else {
        return;
    };
    if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.id == id) {
        title.clone_into(&mut tab.title);
    }
}

/// The address the person typed, `https://` added when it names no scheme.
fn typed_address(address: &str) -> String {
    let address = address.trim();
    if address.contains("://") {
        address.to_owned()
    } else {
        format!("https://{address}")
    }
}

/// The inputs that act on the page being looked at, and so can go on while the agent holds the pages.
fn on_the_page(input: &PersonInput) -> bool {
    matches!(
        input,
        PersonInput::Click { .. }
            | PersonInput::Pointer { .. }
            | PersonInput::Copy
            | PersonInput::Wheel { .. }
            | PersonInput::Key(_)
            | PersonInput::Text(_)
            | PersonInput::Navigate(_)
            | PersonInput::Back
            | PersonInput::Forward
            | PersonInput::Reload
    )
}

/// Opens a page at the address the person gave (or an empty one) and makes it the active one.
async fn open_page(
    sessions: &Arc<Sessions>,
    conversation: &str,
    input: &PersonInput,
) -> Result<Option<PersonReply>, String> {
    let url = match input {
        PersonInput::Open(address) => Some(typed_address(address)),
        _ => None,
    };
    if let Some(url) = &url {
        checked_url(sessions, url)?;
    }
    let conversation = sessions.conversation(conversation);
    let mut state = timeout(WAIT, conversation.state.lock())
        .await
        .map_err(|_| "the agent is using the browser: try again in a moment".to_owned())?;
    // The tab first, empty, and the lock let go before the document is asked for: a watcher reads the pages only
    // when the lock is free, so the agent's way of opening (waiting under the lock for the page to settle) kept the
    // new tab, its address and its spinner from the panel until the whole page had loaded (14.9d4v).
    let index = state.open_page(sessions, None, true, false).await?;
    let screen = state.tabs[index].page.screen();
    screen.touch();
    if let Some(url) = &url {
        // The host's record of the address, which a Firefox page shows until the agent looks at it.
        url.clone_into(&mut state.tabs[index].url);
    }
    drop(state);
    if let Some(url) = &url {
        screen.navigate(url).await?;
    }
    Ok(None)
}

/// Carries out the person's input in a conversation's browser.
pub(crate) async fn act(
    sessions: &Arc<Sessions>,
    conversation: &str,
    input: PersonInput,
) -> Result<Option<PersonReply>, String> {
    if matches!(input, PersonInput::Open(_) | PersonInput::NewPage) {
        return open_page(sessions, conversation, &input).await;
    }
    let Some(conversation) = sessions.existing(conversation) else {
        return Err("no browser page is open in this conversation".to_owned());
    };
    conversation.touch();
    // What the person does in the page (a gesture, a key, an address) does not wait for the agent to let go of the pages. The
    // agent holds them for as long as a tool call runs, which on a page that never goes quiet (a search with an answer
    // streaming in) is many seconds, and a wheel that was answered "the agent is using the browser" left the page stuck
    // under the person's hand. It acts on the page as it was last seen instead; changing the pages themselves (select,
    // close) still waits.
    let busy_screen = if on_the_page(&input) && conversation.state.try_lock().is_err() {
        conversation.last_screen()
    } else {
        None
    };
    let screen = if let Some(screen) = busy_screen {
        screen
    } else {
        let mut state = timeout(WAIT, conversation.state.lock())
            .await
            .map_err(|_| "the agent is using the browser: try again in a moment".to_owned())?;
        if let PersonInput::Select(id) = &input {
            let index = state.find(Some(id))?;
            state.activate(index);
            return Ok(None);
        }
        if let PersonInput::Close(id) = &input {
            let index = state.find(Some(id))?;
            state.close_page(index).await;
            return Ok(None);
        }
        let index = state.find(None)?;
        let screen = state.tabs[index].page.screen();
        // The page is acted on without the lock: the agent may go on reading the other pages meanwhile.
        screen
    };
    match input {
        PersonInput::Click { x, y } => {
            screen.click(x, y).await?;
        }
        PersonInput::Pointer {
            phase,
            x,
            y,
            button,
            count,
            held,
        } => {
            screen.pointer(phase, x, y, button, count, held).await?;
            if phase == PointerPhase::Move && held == 0 {
                // Hovering is not using the page: the agent's snapshot stays good, and what is under the pointer is told.
                return Ok(Some(under_pointer(&screen, x, y).await));
            }
        }
        PersonInput::Copy => {
            let selected = screen
                .evaluate("String(window.getSelection ? window.getSelection() : '')")
                .await?;
            return Ok(Some(PersonReply::Selection(selected.as_str().unwrap_or("").to_owned())));
        }
        PersonInput::Wheel { x, y, dx, dy } => {
            // The person scrolling is the person using the page, as the panel's note says: the page is theirs from here.
            // A wheel input event (`mouseWheel`) waits for the browser's compositor and did not come back in a headless
            // page; the element under the pointer that scrolls is scrolled instead (a list, a pane), else the page, as
            // the agent's `browser_scroll` does.
            let script = scroll_script(&x.to_string(), &y.to_string(), dx, dy);
            screen.evaluate(&script).await?;
        }
        PersonInput::Viewport { width, height } => {
            let (width, height) = (width.clamp(320, 1920), height.clamp(300, 2000));
            // The person drives the page: their size is theirs. Otherwise it is the agent's view: kept, so the page goes
            // back to it when the agent takes the page over again (14.9d4l).
            if screen.touched() {
                screen.resize(width, height).await?;
            } else {
                screen.resize_for_agent(width, height).await?;
            }
            return Ok(None);
        }
        PersonInput::Key(name) => {
            let Some(pressed) = key(&name) else {
                return Err(format!("`{name}` is not a key the panel sends"));
            };
            screen.press(pressed).await?;
        }
        PersonInput::Text(text) => {
            screen.insert_text(&text).await?;
        }
        PersonInput::Navigate(address) => {
            let url = typed_address(&address);
            checked_url(sessions, &url)?;
            screen.navigate(&url).await?;
        }
        PersonInput::Back => screen.history(-1).await?,
        PersonInput::Forward => screen.history(1).await?,
        PersonInput::Reload => screen.reload().await?,
        // Carried out above.
        PersonInput::Select(_) | PersonInput::Open(_) | PersonInput::NewPage | PersonInput::Close(_) => {}
    }
    screen.touch();
    Ok(None)
}

/// The script that scrolls what is under a place of the page (`at_x`, `at_y`: JavaScript expressions), as a browser's wheel
/// does: the nearest element under the point that can still move in the direction asked (a list, a pane; one at the end of
/// its travel, or with a pixel to spare, passes the wheel on to the next one out), the `body` too when the page scrolls in
/// it (some pages give the `body` a fixed height and `overflow: auto`, so that the window has nothing to scroll), else the
/// page itself. It gives where the thing it scrolled now is: `{x, y, height, view}`.
pub(super) fn scroll_script(at_x: &str, at_y: &str, dx: impl std::fmt::Display, dy: impl std::fmt::Display) -> String {
    format!(
        "(() => {{ const dx = {dx}, dy = {dy}; \
         const room = (scrolls, more, less) => /(auto|scroll|overlay)/.test(scrolls) && (more || less); \
         const can = (el) => {{ const style = getComputedStyle(el); \
           const down = dy > 0 && el.scrollTop + el.clientHeight < el.scrollHeight - 1; \
           const up = dy < 0 && el.scrollTop > 0; \
           const right = dx > 0 && el.scrollLeft + el.clientWidth < el.scrollWidth - 1; \
           const left = dx < 0 && el.scrollLeft > 0; \
           return room(style.overflowY, down, up) || room(style.overflowX, right, left); }}; \
         let node = document.elementFromPoint({at_x}, {at_y}); \
         while (node && node !== document.documentElement) {{ \
           if (can(node)) break; \
           node = node.parentElement; }} \
         const target = node && node !== document.documentElement ? node : (document.scrollingElement || document.documentElement); \
         target.scrollBy(dx, dy); \
         return {{ x: Math.round(target.scrollLeft), y: Math.round(target.scrollTop), \
           height: target.scrollHeight, view: target.clientHeight }}; }})()"
    )
}

/// The cursor and the link under a place of the page. What the page cannot say (a frame from another site, a page that is
/// gone) is the default arrow and no link.
async fn under_pointer(screen: &Screen, x: f64, y: f64) -> PersonReply {
    let script = format!(
        "(() => {{ const node = document.elementFromPoint({x}, {y}); \
         if (!node) return {{cursor: 'default', link: null}}; \
         let cursor = getComputedStyle(node).cursor || 'default'; \
         if (cursor === 'auto') {{ \
           const field = node.isContentEditable || /^(INPUT|TEXTAREA)$/.test(node.tagName); \
           const words = [...node.childNodes].some((child) => child.nodeType === 3 && child.textContent.trim()); \
           cursor = field || words ? 'text' : 'default'; }} \
         const anchor = node.closest('a[href]'); \
         return {{cursor, link: anchor ? anchor.href : null}}; }})()"
    );
    let answer = screen.evaluate(&script).await.unwrap_or(serde_json::Value::Null);
    PersonReply::Pointer {
        cursor: answer["cursor"].as_str().unwrap_or("default").to_owned(),
        link: answer["link"].as_str().map(str::to_owned),
    }
}
