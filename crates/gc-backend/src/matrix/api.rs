//! The few client-server calls the Matrix connector makes, as the
//! appservice.
//!
//! Requests are ruma's types, so paths, bodies and responses come from
//! the spec; reqwest carries them. Every request has the appservice's
//! token, and those made for an agent assert who it is with `?user_id=`
//! ([identity assertion]): agents have no passwords and no tokens of
//! their own.
//!
//! [identity assertion]: https://spec.matrix.org/v1.15/application-service-api/#identity-assertion

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::time::Duration;

use pulldown_cmark::{CowStr, Event, Options, Parser, Tag, TagEnd};
use ruma::api::auth_scheme::{AuthScheme, SendAccessToken};
use ruma::api::client::account::register::{LoginType, RegistrationKind, v3 as register};
use ruma::api::client::alias::get_alias::v3 as get_alias;
use ruma::api::client::filter::{FilterDefinition, RoomEventFilter, RoomFilter};
use ruma::api::client::membership::invite_user::v3::{self as invite_user, InviteUserId};
use ruma::api::client::membership::join_room_by_id::v3 as join_room;
use ruma::api::client::message::send_message_event::v3 as send_message;
use ruma::api::client::profile::set_display_name::v3 as set_display_name;
use ruma::api::client::room::Visibility;
use ruma::api::client::room::create_room::v3::{self as create_room, RoomPreset};
use ruma::api::client::session::login::v3 as login;
use ruma::api::client::sync::sync_events::v3 as sync_events;
use ruma::api::client::typing::create_typing_event::v3::{self as typing, Typing, TypingInfo};
use ruma::api::client::uiaa::UserIdentifier;
use ruma::api::path_builder::VersionHistory;
use ruma::api::{
    AppserviceUserIdentity, IncomingResponse, MatrixVersion, OutgoingRequest, OutgoingRequestExt,
    SupportedVersions,
};
use ruma::events::room::message::{ReplacementMetadata, RoomMessageEventContent};
use ruma::events::{AnyMessageLikeEventContent, MessageLikeEventType};
use ruma::serde::Raw;
use ruma::{
    DeviceId, OwnedEventId, OwnedRoomAliasId, OwnedRoomId, OwnedTransactionId, OwnedUserId, UserId,
};
use serde::Deserialize;

/// How long a request may take. The homeserver is across the tailnet,
/// where a request can take a few seconds.
const REQUEST: Duration = Duration::from_secs(30);
/// How long the server holds a sync open when nothing happens.
pub const SYNC_HOLD: Duration = Duration::from_secs(25);

/// Why a call failed.
#[derive(Debug)]
pub enum Error {
    /// The server said no, with Matrix's error code (`M_NOT_FOUND`).
    Matrix {
        /// The HTTP status.
        status: u16,
        /// The Matrix error code, such as `M_USER_IN_USE`.
        code: String,
        /// The server's explanation.
        message: String,
    },
    /// The request couldn't be made or its answer read.
    Http(String),
}

impl Error {
    /// The Matrix error code, if the server gave one.
    pub fn code(&self) -> Option<&str> {
        match self {
            Self::Matrix { code, .. } => Some(code),
            Self::Http(_) => None,
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Matrix {
                status,
                code,
                message,
            } => write!(f, "{status} {code}: {message}"),
            Self::Http(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

/// A Matrix error body.
#[derive(Deserialize)]
struct ErrorBody {
    #[serde(default)]
    errcode: String,
    #[serde(default)]
    error: String,
}

/// The homeserver, as the appservice reaches it.
#[derive(Clone)]
pub struct Api {
    http: reqwest::Client,
    homeserver: String,
    token: String,
    /// The appservice's own user: who a request is made as when it isn't
    /// for an agent.
    sender: OwnedUserId,
    versions: SupportedVersions,
}

impl std::fmt::Debug for Api {
    /// Without the token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Api")
            .field("homeserver", &self.homeserver)
            .finish_non_exhaustive()
    }
}

impl Api {
    /// The homeserver at `homeserver` (`https://…`), with the appservice's
    /// `token` and its own user, `sender`.
    pub fn new(homeserver: &str, token: String, sender: OwnedUserId) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(REQUEST)
            .build()
            .unwrap_or_default();
        Self {
            http,
            homeserver: homeserver.trim_end_matches('/').to_string(),
            token,
            sender,
            // Every path the connector uses is stable since v1.1.
            versions: SupportedVersions {
                versions: BTreeSet::from([MatrixVersion::V1_1]),
                features: BTreeSet::new(),
            },
        }
    }

    /// Sends `request` as the appservice's own user, or as `user` when
    /// given, waiting up to `wait` for the answer.
    async fn send<R>(
        &self,
        request: R,
        user: Option<&UserId>,
        wait: Duration,
    ) -> Result<R::IncomingResponse, Error>
    where
        R: OutgoingRequest<PathBuilder = VersionHistory>,
        for<'a> R::Authentication: AuthScheme<Input<'a> = SendAccessToken<'a>>,
    {
        self.send_from(request, user, None, wait).await
    }

    /// [`Api::send`], also from `device` of that user when given.
    async fn send_from<R>(
        &self,
        request: R,
        user: Option<&UserId>,
        device: Option<&DeviceId>,
        wait: Duration,
    ) -> Result<R::IncomingResponse, Error>
    where
        R: OutgoingRequest<PathBuilder = VersionHistory>,
        for<'a> R::Authentication: AuthScheme<Input<'a> = SendAccessToken<'a>>,
    {
        let mut request: http::Request<Vec<u8>> = request
            .try_into_http_request(
                &self.homeserver,
                SendAccessToken::Always(&self.token),
                Cow::Borrowed(&self.versions),
            )
            .map_err(|e| Error::Http(e.to_string()))?;
        // Always say who: continuwuity refuses some endpoints (sync) to an
        // appservice that doesn't, even as its own user.
        let mut identity = AppserviceUserIdentity::new(user.unwrap_or(&self.sender));
        identity.device_id = device;
        identity
            .maybe_add_to_uri(request.uri_mut())
            .map_err(|e| Error::Http(e.to_string()))?;
        let mut request =
            reqwest::Request::try_from(request).map_err(|e| Error::Http(e.to_string()))?;
        *request.timeout_mut() = Some(wait);
        let response = self
            .http
            .execute(request)
            .await
            .map_err(|e| Error::Http(e.without_url().to_string()))?;
        let status = response.status();
        let body = response
            .bytes()
            .await
            .map_err(|e| Error::Http(e.without_url().to_string()))?;
        if status.as_u16() >= 400 {
            let parsed: Option<ErrorBody> = serde_json::from_slice(&body).ok();
            let (code, message) = parsed
                .map(|b| (b.errcode, b.error))
                .unwrap_or_else(|| (String::new(), String::from_utf8_lossy(&body).into()));
            return Err(Error::Matrix {
                status: status.as_u16(),
                code,
                message,
            });
        }
        let response = http::Response::builder()
            .status(status)
            .body(body.as_ref())
            .map_err(|e| Error::Http(e.to_string()))?;
        R::IncomingResponse::try_from_http_response_inner(response)
            .map_err(|e| Error::Http(e.to_string()))
    }

    /// The room `alias` points to, or `None` if it points nowhere.
    pub async fn resolve(&self, alias: OwnedRoomAliasId) -> Result<Option<OwnedRoomId>, Error> {
        match self
            .send(get_alias::Request::new(alias), None, REQUEST)
            .await
        {
            Ok(found) => Ok(Some(found.room_id)),
            Err(e) if e.code() == Some("M_NOT_FOUND") => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Creates a private room named `name` with alias `#<alias>:server`,
    /// inviting `invite`, as the appservice's own user.
    pub async fn create_room(
        &self,
        alias: &str,
        name: &str,
        invite: Vec<OwnedUserId>,
    ) -> Result<OwnedRoomId, Error> {
        let mut request = create_room::Request::new();
        request.room_alias_name = Some(alias.to_string());
        request.name = Some(name.to_string());
        request.topic = Some(format!("Ground Control: the {name} room"));
        request.preset = Some(RoomPreset::PrivateChat);
        request.visibility = Visibility::Private;
        request.invite = invite;
        Ok(self.send(request, None, REQUEST).await?.room_id)
    }

    /// Creates a private group room named `name`, marked as Ground
    /// Control's ([`GROUP`] in its creation), inviting `invite`, as the
    /// appservice's own user. It has no alias: the appservice may only
    /// make `#gc-` ones, which are the projects'.
    pub async fn create_group(
        &self,
        name: &str,
        invite: Vec<OwnedUserId>,
    ) -> Result<OwnedRoomId, Error> {
        let mut request = create_room::Request::new();
        request.name = Some(name.to_string());
        request.topic = Some(format!("Ground Control: the {name} room"));
        request.preset = Some(RoomPreset::PrivateChat);
        request.visibility = Visibility::Private;
        request.invite = invite;
        let mark = serde_json::json!({ GROUP: true }).to_string();
        request.creation_content =
            Some(Raw::from_json_string(mark).map_err(|e| Error::Http(e.to_string()))?);
        Ok(self.send(request, None, REQUEST).await?.room_id)
    }

    /// The appservice's own user.
    pub fn sender(&self) -> &UserId {
        &self.sender
    }

    /// Joins `room` as `user`, or as the appservice's own user.
    pub async fn join(&self, room: OwnedRoomId, user: Option<&UserId>) -> Result<(), Error> {
        self.send(join_room::Request::new(room), user, REQUEST)
            .await
            .map(drop)
    }

    /// Invites `user` to `room`, as the appservice's own user.
    pub async fn invite(&self, room: OwnedRoomId, user: OwnedUserId) -> Result<(), Error> {
        let request = invite_user::Request::new(room, InviteUserId::new(user).into());
        self.send(request, None, REQUEST).await.map(drop)
    }

    /// Registers the agent `localpart` in the appservice's namespace. An
    /// agent already registered is fine.
    pub async fn register(&self, localpart: &str) -> Result<(), Error> {
        let mut request = register::Request::new();
        request.username = Some(localpart.to_string());
        request.login_type = Some(LoginType::ApplicationService);
        request.kind = RegistrationKind::User;
        request.inhibit_login = true;
        match self.send(request, None, REQUEST).await {
            Ok(_) => Ok(()),
            Err(e) if e.code() == Some("M_USER_IN_USE") => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Names `user`, an agent: only the user itself may, so the
    /// appservice asks as it.
    pub async fn display_name(&self, user: &UserId, name: &str) -> Result<(), Error> {
        // Deprecated for set_profile_field, which is v1.16; this one works
        // on every server, as the v1.1 this client speaks.
        #[allow(deprecated)]
        let request = set_display_name::Request::new(user.to_owned(), Some(name.to_string()));
        self.send(request, Some(user), REQUEST).await.map(drop)
    }

    /// Says `text` in `room` as `user`; `txn` makes a retry harmless.
    ///
    /// `text` is markdown: it goes out as is, and, when it has any, with
    /// the HTML it renders to, any HTML written in it shown as text.
    pub async fn say(
        &self,
        room: OwnedRoomId,
        user: &UserId,
        txn: OwnedTransactionId,
        text: &str,
    ) -> Result<(), Error> {
        let content = match markdown(text) {
            Some(html) => RoomMessageEventContent::text_html(text, html),
            None => RoomMessageEventContent::text_plain(text),
        };
        self.send_content(room, Some(user), txn, &content)
            .await
            .map(drop)
    }

    /// Says `text` in `room` as the appservice's own user, on behalf of
    /// `by` ([`BY`] in the message): what you write in a group room in
    /// Ground Control, which can't speak as you. `txn` goes in the
    /// message too ([`TXN`]), for the Ground Control that said it to know
    /// it when it comes back. The event it makes.
    pub async fn say_for(
        &self,
        room: OwnedRoomId,
        txn: OwnedTransactionId,
        text: &str,
        by: &UserId,
    ) -> Result<OwnedEventId, Error> {
        let mut content = serde_json::json!({
            "msgtype": "m.text",
            "body": text,
            BY: by.as_str(),
            TXN: txn.as_str(),
        });
        if let Some(html) = markdown(text) {
            content["format"] = "org.matrix.custom.html".into();
            content["formatted_body"] = html.into();
        }
        let body = Raw::<AnyMessageLikeEventContent>::from_json_string(content.to_string())
            .map_err(|e| Error::Http(e.to_string()))?;
        let request =
            send_message::Request::new_raw(room, txn, MessageLikeEventType::RoomMessage, body);
        Ok(self.send(request, None, REQUEST).await?.event_id)
    }

    /// Says `text` in `room` as the appservice's own user; the event it
    /// makes, to edit or be reacted to later.
    pub async fn announce(
        &self,
        room: OwnedRoomId,
        txn: OwnedTransactionId,
        text: &str,
    ) -> Result<OwnedEventId, Error> {
        let content = RoomMessageEventContent::text_plain(text);
        self.send_content(room, None, txn, &content).await
    }

    /// Edits `event`, which the appservice's own user said in `room`, to
    /// say `text` instead (`m.replace`).
    pub async fn edit(
        &self,
        room: OwnedRoomId,
        txn: OwnedTransactionId,
        event: OwnedEventId,
        text: &str,
    ) -> Result<(), Error> {
        let content = RoomMessageEventContent::text_plain(text)
            .make_replacement(ReplacementMetadata::new(event, None));
        self.send_content(room, None, txn, &content).await.map(drop)
    }

    /// Sends `content` to `room` as `user`, or as the appservice's own
    /// user; the event it makes.
    async fn send_content(
        &self,
        room: OwnedRoomId,
        user: Option<&UserId>,
        txn: OwnedTransactionId,
        content: &RoomMessageEventContent,
    ) -> Result<OwnedEventId, Error> {
        let request = send_message::Request::new(room, txn, content)
            .map_err(|e| Error::Http(e.to_string()))?;
        Ok(self.send(request, user, REQUEST).await?.event_id)
    }

    /// Shows `user` typing in `room` for up to `timeout`, or, with `None`,
    /// no longer.
    pub async fn typing(
        &self,
        room: OwnedRoomId,
        user: &UserId,
        timeout: Option<Duration>,
    ) -> Result<(), Error> {
        let state = timeout.map_or(Typing::No, |t| Typing::Yes(TypingInfo::new(t)));
        let request = typing::Request::new(user.to_owned(), room, state);
        self.send(request, Some(user), REQUEST).await.map(drop)
    }

    /// What happened since `since` (everything, the first time), as the
    /// appservice's own user: room messages and reactions, and the rooms'
    /// creation, names and members, to find the group rooms; held open up
    /// to [`SYNC_HOLD`].
    pub async fn sync(
        &self,
        device: &DeviceId,
        since: Option<String>,
    ) -> Result<sync_events::Response, Error> {
        let state = ["m.room.create", "m.room.name", "m.room.member"];
        self.sync_filtered(&self.sender.clone(), device, since, &state)
            .await
    }

    /// What happened since `since` as `user`, one of the appservice's,
    /// from its `device`: room messages and reactions, and its invites.
    pub async fn sync_as(
        &self,
        user: &UserId,
        device: &DeviceId,
        since: Option<String>,
    ) -> Result<sync_events::Response, Error> {
        self.sync_filtered(user, device, since, &[]).await
    }

    /// [`Api::sync_as`], with the rooms' state events of the `state`
    /// types too.
    async fn sync_filtered(
        &self,
        user: &UserId,
        device: &DeviceId,
        since: Option<String>,
        state: &[&str],
    ) -> Result<sync_events::Response, Error> {
        let mut timeline = RoomEventFilter::empty();
        // State changes during the timeline come in it, not in the state.
        let types = ["m.room.message", "m.reaction"].iter().chain(state);
        timeline.types = Some(types.map(ToString::to_string).collect());
        let mut room = RoomFilter::empty();
        room.timeline = timeline;
        room.state = if state.is_empty() {
            RoomEventFilter::ignore_all()
        } else {
            let mut wanted = RoomEventFilter::empty();
            wanted.types = Some(state.iter().map(ToString::to_string).collect());
            wanted
        };
        room.ephemeral = RoomEventFilter::ignore_all();
        room.account_data = RoomEventFilter::ignore_all();
        let mut filter = FilterDefinition::empty();
        filter.room = room;
        filter.presence = ruma::api::client::filter::Filter::ignore_all();
        filter.account_data = ruma::api::client::filter::Filter::ignore_all();
        let mut request = sync_events::Request::new();
        request.filter = Some(sync_events::Filter::FilterDefinition(filter));
        request.timeout = since.is_some().then_some(SYNC_HOLD);
        request.since = since;
        // continuwuity syncs an appservice only from one of its devices
        // (MSC3202 device masquerading); see [`Api::device`].
        self.send_from(request, Some(user), Some(device), SYNC_HOLD + REQUEST)
            .await
    }

    /// Makes sure the appservice's own user has `device`, to sync from:
    /// an appservice login with a new device id creates it, with a known
    /// one only renews its token, which nothing here uses.
    pub async fn device(&self, device: &DeviceId) -> Result<(), Error> {
        self.device_for(&self.sender.clone(), device).await
    }

    /// [`Api::device`] for `user`, one of the appservice's.
    pub async fn device_for(&self, user: &UserId, device: &DeviceId) -> Result<(), Error> {
        let login = login::ApplicationService::new(UserIdentifier::from(user.to_owned()));
        let mut request = login::Request::new(login::LoginInfo::ApplicationService(login));
        request.device_id = Some(device.to_owned());
        request.initial_device_display_name = Some("Ground Control".into());
        self.send(request, Some(user), REQUEST).await.map(drop)
    }
}

/// What marks a group room as Ground Control's, in its creation.
pub const GROUP: &str = "dev.pplanel.gc.group";

/// Who a line the appservice says on someone's behalf is by: the Matrix
/// user, in the message.
pub const BY: &str = "dev.pplanel.gc.by";

/// The transaction a line the appservice says on someone's behalf was
/// sent in, in the message.
pub const TXN: &str = "dev.pplanel.gc.txn";

/// `text`'s markdown as HTML, or `None` when it has none: the same text
/// plain, so it goes out without a `formatted_body`.
///
/// As ruma's `text_markdown` renders it (tables and strikethrough, every
/// newline a break, a lone paragraph unwrapped), except that HTML written
/// in the text shows as text: a line carries only the markup markdown
/// makes.
fn markdown(text: &str) -> Option<String> {
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    let mut events = Vec::new();
    for event in Parser::new_ext(text, options) {
        match event {
            Event::SoftBreak => events.push(Event::HardBreak),
            Event::Html(html) | Event::InlineHtml(html) => match html.strip_suffix('\n') {
                // An HTML block comes a line at a time.
                Some(line) => {
                    events.push(Event::Text(CowStr::from(line.to_owned())));
                    events.push(Event::HardBreak);
                }
                None => events.push(Event::Text(html)),
            },
            // An HTML block is then a paragraph of its lines.
            Event::Start(Tag::HtmlBlock) => events.push(Event::Start(Tag::Paragraph)),
            Event::End(TagEnd::HtmlBlock) => {
                if matches!(events.last(), Some(Event::HardBreak)) {
                    events.pop();
                }
                events.push(Event::End(TagEnd::Paragraph));
            }
            event => events.push(event),
        }
    }
    // One paragraph whose text is all of `text`, newlines aside, is plain.
    let [Event::Start(Tag::Paragraph), inner @ .., last] = events.as_slice() else {
        return Some(html(events));
    };
    let mut rest = text.trim();
    let plain = inner.iter().all(|event| {
        let after = match event {
            Event::Text(t) => rest.strip_prefix(t.as_ref()),
            Event::HardBreak => rest
                .strip_prefix("\r\n")
                .or_else(|| rest.strip_prefix(['\r', '\n'])),
            _ => None,
        };
        after.map(|after| rest = after).is_some()
    }) && rest.is_empty()
        && matches!(last, Event::End(TagEnd::Paragraph));
    if plain {
        return None;
    }
    // A paragraph can't hold another block, so one that ends last is the
    // only one: its text goes out unwrapped, as the spec asks.
    let first_end = events
        .iter()
        .position(|e| matches!(e, Event::End(TagEnd::Paragraph)));
    if first_end == Some(events.len() - 1) {
        events.pop();
        events.remove(0);
    }
    Some(html(events))
}

/// `events` as HTML, without the trailing newline.
fn html(events: Vec<Event<'_>>) -> String {
    let mut out = String::new();
    pulldown_cmark::html::push_html(&mut out, events.into_iter());
    out.truncate(out.trim_end().len());
    out
}

#[cfg(test)]
mod tests {
    use super::markdown;

    #[test]
    fn plain_text_has_no_html() {
        assert_eq!(markdown("tests pass"), None);
        assert_eq!(markdown("two\nlines"), None);
        assert_eq!(markdown("a < b && c > d"), None);
    }

    #[test]
    fn markdown_renders() {
        assert_eq!(
            markdown("pushing **main**").as_deref(),
            Some("pushing <strong>main</strong>")
        );
        assert_eq!(
            markdown("- one\n- two").as_deref(),
            Some("<ul>\n<li>one</li>\n<li>two</li>\n</ul>")
        );
        assert_eq!(
            markdown("```rust\nfn main() {}\n```").as_deref(),
            Some("<pre><code class=\"language-rust\">fn main() {}\n</code></pre>")
        );
        assert_eq!(
            markdown("see [docs](https://spec.matrix.org)").as_deref(),
            Some("see <a href=\"https://spec.matrix.org\">docs</a>")
        );
    }

    #[test]
    fn html_in_the_text_shows_as_text() {
        // Only HTML: nothing for markdown to format.
        assert_eq!(markdown("<b>hi</b>"), None);
        assert_eq!(markdown("<div>\nhi\n</div>"), None);
        // With markdown, the HTML is escaped, not passed through.
        assert_eq!(
            markdown("**bold** <script>alert(1)</script>").as_deref(),
            Some("<strong>bold</strong> &lt;script&gt;alert(1)&lt;/script&gt;")
        );
        assert_eq!(
            markdown("<div>\nhi\n</div>\n\n*then*").as_deref(),
            Some("<p>&lt;div&gt;<br />\nhi<br />\n&lt;/div&gt;</p>\n<p><em>then</em></p>")
        );
    }
}
