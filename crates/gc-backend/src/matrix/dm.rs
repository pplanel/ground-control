//! Direct messages to this machine's agents.
//!
//! For each agent Ground Control speaks for here (`liet` on arrakis), the
//! connector also syncs as the agent's own Matrix user. An invite from
//! you is accepted (anyone else's is left alone), and what you write in a
//! room that isn't a project room reaches the agent, whether you wrote it
//! on Matrix or in a group room in Ground Control, which has it said for
//! you (see the [module docs](super)): the session Ground
//! Control holds with that name gets it as yours, a turn of its own;
//! else it goes to the inbox of the terminal session with that name
//! (`claude --name liet`), as from a peer, the way a mention in a room
//! does. While you've written to an agent in
//! the last [`REPLY_WINDOW`], what it says is also said back in that
//! room.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gc_domain::id::{MemberId, ProjectId};
use jiff::{SignedDuration, Timestamp};
use ruma::{OwnedDeviceId, OwnedRoomId, OwnedUserId};
use serde::Deserialize;

use super::api::Api;
use super::{DEVICE, Line, MOST_BACKOFF, shown};
use crate::claude::Held;
use crate::claude::peers;

/// How long after your last direct message an agent's lines are also
/// said back to you there.
pub const REPLY_WINDOW: SignedDuration = SignedDuration::from_mins(10);

/// Where each agent (by Matrix localpart) was last written to directly:
/// the room, and when.
pub type Replies = Arc<Mutex<HashMap<String, (OwnedRoomId, Timestamp)>>>;

/// The room `agent` is being talked to in directly, if you wrote there
/// within [`REPLY_WINDOW`] of `now`.
pub fn reply_room(replies: &Replies, agent: &str, now: Timestamp) -> Option<OwnedRoomId> {
    let replies = replies.lock().unwrap();
    let (room, at) = replies.get(agent)?;
    (now.duration_since(*at) <= REPLY_WINDOW).then(|| room.clone())
}

/// A stripped state event in an invite, as much as is read of it.
#[derive(Deserialize)]
struct Stripped {
    #[serde(rename = "type")]
    kind: String,
    sender: String,
    #[serde(default)]
    state_key: String,
}

/// Talks to `localpart` (an agent's Matrix user) directly, for good:
/// accepts your invites and brings your lines to the agent's session.
/// `projects` are the project rooms, left to the main sync; `me` is how
/// your lines are signed to the agent; `held` are the sessions Ground
/// Control holds, tried first; `claude` is Claude Code's config directory,
/// where terminal sessions are listed.
#[allow(clippy::too_many_arguments)]
pub async fn direct(
    api: Api,
    agent: OwnedUserId,
    localpart: String,
    you: OwnedUserId,
    me: MemberId,
    projects: Arc<Mutex<HashMap<OwnedRoomId, ProjectId>>>,
    held: Option<Held>,
    claude: Option<PathBuf>,
    replies: Replies,
) {
    let device: OwnedDeviceId = DEVICE.into();
    let mut backoff = Duration::from_secs(2);
    // The agent's user, named, with a device to sync from.
    loop {
        let ready = async {
            api.register(&localpart).await?;
            api.display_name(&agent, &shown(&localpart)).await?;
            api.device_for(&agent, &device).await
        };
        match ready.await {
            Ok(()) => break,
            Err(e) => {
                tracing::warn!(%agent, error = %e, "matrix: couldn't set up direct messages");
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(MOST_BACKOFF);
            }
        }
    }
    backoff = Duration::from_secs(2);
    let mut since = None;
    loop {
        let response = match api.sync_as(&agent, &device, since.clone()).await {
            Ok(response) => response,
            Err(e) => {
                tracing::warn!(%agent, error = %e, "matrix: direct sync failed");
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(MOST_BACKOFF);
                continue;
            }
        };
        backoff = Duration::from_secs(2);
        // Your invites, even ones from before Ground Control started.
        for (room, invited) in &response.rooms.invite {
            let yours = invited.invite_state.events.iter().any(|raw| {
                serde_json::from_str::<Stripped>(raw.json().get()).is_ok_and(|e| {
                    e.kind == "m.room.member"
                        && e.state_key == agent.as_str()
                        && e.sender == you.as_str()
                })
            });
            if yours {
                match api.join(room.clone(), Some(&agent)).await {
                    Ok(()) => tracing::info!(%agent, %room, "matrix: joined your direct room"),
                    Err(e) => tracing::warn!(%agent, %room, error = %e, "matrix: couldn't join"),
                }
            }
        }
        // What you wrote since: not the first sync's backlog.
        if since.is_some() {
            let rooms = projects.lock().unwrap().clone();
            for (room, joined) in &response.rooms.join {
                if rooms.contains_key(room) {
                    continue;
                }
                for raw in &joined.timeline.events {
                    let Ok(line) = serde_json::from_str::<Line>(raw.json().get()) else {
                        continue;
                    };
                    let for_you = line.is_new_text_for(&you, api.sender());
                    if !for_you && !line.is_new_text_from(&you) {
                        continue;
                    }
                    replies
                        .lock()
                        .unwrap()
                        .insert(localpart.clone(), (room.clone(), Timestamp::now()));
                    let text = if for_you {
                        format!(
                            "{me}, in a group room on Matrix, where others hear it too: {}",
                            line.content.body
                        )
                    } else {
                        format!("{me}, by direct message on Matrix: {}", line.content.body)
                    };
                    // Held here, it's yours, as a turn; else the terminal
                    // session's inbox, as from a peer.
                    if held.as_ref().is_some_and(|h| h.tell(&localpart, &text)) {
                        tracing::info!(%agent, "matrix: told the held session");
                        continue;
                    }
                    match deliver(&localpart, &text, claude.as_ref()).await {
                        Ok(()) => {
                            tracing::info!(%agent, "matrix: delivered to the terminal session")
                        }
                        Err(e) => {
                            tracing::warn!(%agent, error = %e, "matrix: couldn't reach the agent");
                        }
                    }
                }
            }
        }
        since = Some(response.next_batch);
    }
}

/// Puts `text` in the inbox of the terminal session named `name`.
async fn deliver(name: &str, text: &str, claude: Option<&PathBuf>) -> Result<(), String> {
    let mut command = peers::agents_command();
    if let Some(dir) = claude {
        command.env("CLAUDE_CONFIG_DIR", dir);
    }
    let out = command.output().await.map_err(|e| e.to_string())?;
    // Any kind: you wrote to this name, and a session resumed from
    // elsewhere (Remote Control) is listed as `background`.
    let listed = peers::sessions(&String::from_utf8_lossy(&out.stdout));
    let session = listed
        .iter()
        .find(|s| s.name.as_deref() == Some(name))
        .ok_or_else(|| {
            let names: Vec<&str> = listed.iter().filter_map(|s| s.name.as_deref()).collect();
            format!(
                "no session named {name} (listed: {names:?}; exit {}; {})",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            )
        })?;
    let socket = peers::inbox(session.pid).ok_or("the session has no inbox")?;
    peers::deliver(&socket, text, "ground-control").map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_go_to_the_direct_room_only_for_a_while() {
        let replies = Replies::default();
        let room = OwnedRoomId::try_from("!dm:pplanel.dev").unwrap();
        let then = Timestamp::from_second(1_000_000).unwrap();
        replies
            .lock()
            .unwrap()
            .insert("liet".into(), (room.clone(), then));
        assert_eq!(reply_room(&replies, "liet", then), Some(room));
        assert_eq!(reply_room(&replies, "duncan", then), None);
        let later = then + SignedDuration::from_mins(11);
        assert_eq!(reply_room(&replies, "liet", later), None);
    }
}
