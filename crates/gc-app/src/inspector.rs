//! The inspector: what is selected, in detail, on the right.
//!
//! There is no fixed column for it. It opens when what is selected has
//! details (an agent in the members list, a tool call or a permission
//! request in the feed, a row of a connector's table, an agent, its
//! work or a worktree on the Runtime page) and goes when the selection
//! does:
//!
//! - from [`WIDE`] columns on, it follows the selection beside the page,
//!   under what the page's right sidebar shows (a connector's actions);
//!   Esc puts it away until the selection moves;
//! - Enter on a member or a row, or `o` on anything with details, opens
//!   it over the page, at any width, as the reader opens a message: the
//!   only way to see it on a narrower screen, and to scroll a long
//!   output. Esc, `q` or `o` close it.
//!
//! What it shows is the presenter's ([`crate::present::inspector`]); here
//! is only what is selected, whether it shows, and the keys while it is
//! open over the page.

use gc_domain::Command;
use gc_domain::id::{MemberId, MessageId, PageId};
use gc_domain::message::{Content, Decision, PermissionState};
use gc_ui::{overlay, verbatim};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::model::{Model, Status};
use crate::nav::Panel;
use crate::present::inspector::{Details, Place, details};

/// From this terminal width on, the inspector shows beside the page;
/// below it, only over it.
pub(crate) const WIDE: u16 = 110;

/// Something selected that may have details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Selected {
    /// A member, in the members list.
    Member(MemberId),
    /// A message, in the feed.
    Message(MessageId),
    /// A row of the Agents tab's Runtime page, by what it shows.
    Runtime(crate::present::runtime::Row),
    /// A row of a connector's table, by its place.
    Row {
        /// The page it is on.
        page: PageId,
        /// Its index among the table's rows.
        row: usize,
    },
}

/// Whether the inspector shows, and how.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Inspector {
    /// The selection Esc put the inspector away for, beside the page; it
    /// shows again once the selection moves.
    pub(crate) dismissed: Option<Selected>,
    /// The details open over the page, if they are.
    pub(crate) open: Option<Open>,
}

/// Details open over the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Open {
    /// What they are of.
    pub(crate) of: Selected,
    /// How many lines up from its end a long output is scrolled.
    pub(crate) scroll: usize,
}

/// What is selected in the panel with focus: the member in the members
/// list, the row of a connector's table (which stays selected while its
/// buttons have focus, as they may act on it) or of the Runtime page,
/// or the message in the feed.
pub(crate) fn selected(model: &Model) -> Option<Selected> {
    match model.focus() {
        Panel::Members => model.selected_member.clone().map(Selected::Member),
        Panel::Feed | Panel::Buttons => match model.page() {
            Some(page) => model.selected_row.map(|row| Selected::Row {
                page: page.clone(),
                row,
            }),
            None if model.on_runtime() => model
                .selected_row
                .and_then(|row| crate::present::runtime::rows(model).into_iter().nth(row))
                .map(Selected::Runtime),
            None if model.shows_feed() => model.selected_message.clone().map(Selected::Message),
            None => None,
        },
        Panel::Navigator => None,
    }
}

/// The details to show beside the page: those of the selection, on a
/// wide screen, unless put away or open over the page.
pub(crate) fn beside(model: &Model) -> Option<Details> {
    if model.terminal.width < WIDE || model.inspector.open.is_some() {
        return None;
    }
    let selected = selected(model)?;
    if model.inspector.dismissed.as_ref() == Some(&selected) {
        return None;
    }
    details(model, &selected, Place::Beside)
}

/// The details open over the page, if they still are: what they are of
/// may have gone.
pub(crate) fn over(model: &Model) -> Option<Details> {
    let open = model.inspector.open.as_ref()?;
    details(
        model,
        &open.of,
        Place::Over {
            scroll: open.scroll,
        },
    )
}

/// Puts away the details beside the page until the selection moves.
pub(crate) fn dismiss(model: &mut Model) {
    model.inspector.dismissed = selected(model);
}

/// Opens the selection's details over the page, or says there are none.
pub(crate) fn open(model: &mut Model) {
    let Some(selected) = selected(model) else {
        model.status = Some(Status::Info("select something to see its details".into()));
        return;
    };
    if details(model, &selected, Place::Over { scroll: 0 }).is_none() {
        model.status = Some(Status::Info("no more to see about this".into()));
        return;
    }
    model.close_overlays();
    model.inspector.open = Some(Open {
        of: selected,
        scroll: 0,
    });
}

/// What a key does while the details are open over the page: j/k and the
/// arrows scroll a long output a line, ctrl-d/ctrl-u half a page, g/G and
/// Home/End to its ends; y, a and n answer a request waiting, as its
/// popup does (yes, always, no); Esc, q or o close it. Other keys do
/// nothing, so nothing acts behind it. The command to send, if any.
pub(crate) fn key(model: &mut Model, key: KeyEvent) -> Option<Command> {
    let open = model.inspector.open.as_ref()?;
    let decision = match key.code {
        KeyCode::Char('y') => Some(Decision::Approve),
        KeyCode::Char('a') => Some(Decision::Always),
        KeyCode::Char('n') => Some(Decision::Deny),
        _ => None,
    };
    if let Some(decision) = decision
        && let Some(command) = decide(model, &open.of.clone(), decision)
    {
        model.inspector.open = None;
        return Some(command);
    }
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let half = usize::from(model.terminal.height / 4).max(1);
    let open = model.inspector.open.as_mut()?;
    let scroll = open.scroll;
    open.scroll = match key.code {
        KeyCode::Esc | KeyCode::Char('q' | 'o') => {
            model.inspector.open = None;
            return None;
        }
        KeyCode::Char('u') if ctrl => scroll + half,
        KeyCode::Char('d') if ctrl => scroll.saturating_sub(half),
        KeyCode::PageUp => scroll + 2 * half,
        KeyCode::PageDown => scroll.saturating_sub(2 * half),
        KeyCode::Char('k') | KeyCode::Up => scroll + 1,
        KeyCode::Char('j') | KeyCode::Down => scroll.saturating_sub(1),
        KeyCode::Char('g') | KeyCode::Home => usize::MAX,
        KeyCode::Char('G') | KeyCode::End => 0,
        _ => scroll,
    };
    // Never further up than the output goes, so coming down starts at
    // once.
    let lines = output_lines(model);
    if let Some(open) = model.inspector.open.as_mut() {
        open.scroll = open.scroll.min(lines);
    }
    None
}

/// How many lines the output of the tool call open over the page takes,
/// wrapped as it is shown; none for anything else.
fn output_lines(model: &Model) -> usize {
    let Some(Open {
        of: Selected::Message(id),
        ..
    }) = &model.inspector.open
    else {
        return 0;
    };
    model
        .world
        .all_messages()
        .find(|m| m.id == *id)
        .and_then(|m| match &m.content {
            Content::Tool(call) => call.output.as_ref(),
            _ => None,
        })
        .map_or(0, |output| {
            let width = overlay::inner(model.terminal).width;
            verbatim::lines(&output.text, width).len()
        })
}

/// The command deciding the request `selected` is, if it is one waiting
/// and something passes decisions on.
fn decide(model: &mut Model, selected: &Selected, decision: Decision) -> Option<Command> {
    let Selected::Message(id) = selected else {
        return None;
    };
    let permission = model
        .world
        .all_messages()
        .find(|m| m.id == *id)
        .and_then(|m| match &m.content {
            Content::Permission(request) if request.state == PermissionState::Pending => {
                Some(request.id.clone())
            }
            _ => None,
        })?;
    if !model.capabilities.agents {
        model.status = Some(Status::Info(
            "no agent connector plugged: nothing passes the decision on".into(),
        ));
        return None;
    }
    Some(Command::Resolve {
        permission,
        decision,
    })
}
