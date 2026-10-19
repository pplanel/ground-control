//! The cards of a project's overview: which show, and each one's query
//! over what the world knows.
//!
//! A card is data ([`gc_domain::card`]); here each source becomes a
//! query, run in a [`PageContext`], and its answer a [`Card`] `gc_ui`
//! draws. A card with nothing to show is left out, so what needs you
//! shows only while something does.

use gc_domain::World;
use gc_domain::card::{self, CardSpec, Core, Source, View};
use gc_domain::cost::{DOLLAR, Micros, Prices};
use gc_domain::id::{MemberId, ProjectId, SignalId};
use gc_domain::message::{Content, Source as MessageSource};
use gc_domain::page::{Block as PageBlock, Level, PageContent, Row};
use gc_domain::plug::Plug;
use gc_domain::room::Room;
use gc_domain::signal::{SignalSpec, Subject, SubjectKind, Tone, Value};
use gc_ui::cards::{Card, CardLine, CardPart, Mark};
use gc_ui::state::{StateRow, StateValue};
use gc_ui::text::spark;
use jiff::Timestamp;

use crate::model::Model;

/// What a page's presenter reads: the world, whose page it is, who is
/// looking and when, and what is plugged.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PageContext<'a> {
    /// Everything known.
    pub(crate) world: &'a World,
    /// The project the page is about.
    pub(crate) project: &'a ProjectId,
    /// Who is looking.
    pub(crate) me: &'a MemberId,
    /// Now, for how long ago things happened.
    pub(crate) now: Timestamp,
    /// The plugged connectors, in the order plugged.
    pub(crate) plugged: &'a [Plug],
    /// What tokens cost, as the settings say.
    pub(crate) prices: Prices,
}

impl<'a> PageContext<'a> {
    /// The context of `project`'s pages in `model`.
    pub(crate) fn of(model: &'a Model, project: &'a ProjectId) -> Self {
        Self {
            world: &model.world,
            project,
            me: &model.me,
            now: model.now,
            plugged: &model.plugged,
            prices: model.settings.prices(),
        }
    }

    fn subject(&self) -> Subject {
        Subject::Project(self.project.clone())
    }

    fn room(&self) -> Room {
        Room::Project(self.project.clone())
    }

    /// The plugged signals about projects, in the order plugged.
    fn signals(&self) -> impl Iterator<Item = &'a SignalSpec> {
        self.plugged
            .iter()
            .flat_map(|plug| &plug.signals)
            .filter(|spec| spec.about == SubjectKind::Project)
    }
}

/// The overview's cards, in order: Ground Control's defaults, then those
/// the `plugged` connectors suggest. Settings may pick among them
/// ([`chosen`]).
pub(crate) fn resolved(plugged: &[Plug]) -> Vec<CardSpec> {
    card::defaults()
        .into_iter()
        .chain(plugged.iter().flat_map(|plug| plug.cards.iter().cloned()))
        .collect()
}

/// The cards of `all` the settings pick by title, in `picked`'s order,
/// a title matching regardless of case; all of them when nothing is
/// picked. A title no card has is left out.
pub(crate) fn chosen(all: Vec<CardSpec>, picked: Option<&[String]>) -> Vec<CardSpec> {
    let Some(picked) = picked else {
        return all;
    };
    picked
        .iter()
        .filter_map(|title| {
            all.iter()
                .find(|card| card.title.eq_ignore_ascii_case(title.trim()))
                .cloned()
        })
        .collect()
}

/// The card `spec` declares, as it reads in `context`; `None` when it
/// has nothing to show.
pub(crate) fn card(context: &PageContext, spec: &CardSpec) -> Option<Card> {
    let limit = spec.limit.unwrap_or(usize::MAX);
    let parts = match &spec.source {
        Source::Core(Core::Needs) => lines(needs(context), limit),
        Source::Core(Core::Working) => lines(working(context), limit),
        Source::Core(Core::Code) => code(context, limit),
        Source::Core(Core::Recent) => lines(recent(context, limit), usize::MAX),
        Source::Core(Core::Cost) => cost(context, limit),
        Source::Signal(signal) => signal_card(context, signal, spec.view),
        Source::Page(page) => {
            let content = context.world.page(&context.subject(), page)?;
            page_card(content, spec.view, limit)
        }
    };
    (!parts.is_empty()).then(|| Card {
        title: spec.title.clone(),
        wide: spec.wide,
        parts,
    })
}

/// `all` but the first `limit` left out, as a part; none when empty.
fn lines(all: Vec<CardLine>, limit: usize) -> Vec<CardPart> {
    let shown: Vec<CardLine> = all.into_iter().take(limit).collect();
    if shown.is_empty() {
        Vec::new()
    } else {
        vec![CardPart::Lines(shown)]
    }
}

/// What waits for you in the project, the most pressing first: signals
/// gone bad, then questions and permission requests, oldest first.
fn needs(context: &PageContext) -> Vec<CardLine> {
    let subject = context.subject();
    let bad =
        context
            .signals()
            .filter_map(|spec| match context.world.signal(&subject, &spec.id)? {
                Value::Status {
                    tone: Tone::Bad,
                    text,
                } => Some(CardLine {
                    mark: Some(Mark::Level(Level::Alert)),
                    lead: Some(spec.label.clone()),
                    text: text.clone(),
                    detail: None,
                }),
                _ => None,
            });
    let questions = context
        .world
        .questions()
        .filter(|q| q.project.as_ref() == Some(context.project))
        .map(|q| CardLine {
            mark: Some(Mark::Level(Level::Decision)),
            lead: None,
            text: q.title.clone(),
            detail: None,
        });
    let room = context.room();
    let mut waiting: Vec<_> = context.world.pending(Some(&room)).collect();
    waiting.sort_by_key(|(m, _)| (m.at, m.id.clone()));
    let requests = waiting.into_iter().map(|(message, request)| CardLine {
        mark: Some(Mark::Level(Level::Decision)),
        lead: Some(super::author(context.world, &request.from).name),
        text: format!("{} {}", request.tool, request.summary),
        detail: Some(super::ago(context.now, message.at)),
    });
    bad.chain(questions).chain(requests).collect()
}

/// The project's agents doing something or waiting on you, each with
/// what it is doing.
fn working(context: &PageContext) -> Vec<CardLine> {
    super::working(context.world, &context.room(), context.me)
        .into_iter()
        .map(|row| CardLine {
            mark: row.presence.map(Mark::Presence),
            lead: Some(row.author.name),
            text: row.detail,
            detail: None,
        })
        .collect()
}

/// How the project's code stands: its branch and how it stands against
/// its upstream, what is changed, its worktrees, the status signals
/// cards lead with; then its last `limit` commits.
fn code(context: &PageContext, limit: usize) -> Vec<CardPart> {
    let Some(project) = context.world.project(context.project) else {
        return Vec::new();
    };
    let row = |label: &str, value: StateValue| StateRow {
        label: label.into(),
        value,
    };
    let text = |s: String| StateValue::Text(s);
    let mut rows = Vec::new();
    if let Some(branch) = &project.branch {
        rows.push(row("branch", text(branch.clone())));
    }
    if let Some(git) = project.git {
        let upstream = match git.upstream {
            None => "no upstream".to_string(),
            Some(d) if d.ahead == 0 && d.behind == 0 => "up to date".to_string(),
            Some(d) => [(d.ahead, "ahead"), (d.behind, "behind")]
                .into_iter()
                .filter(|(n, _)| *n > 0)
                .map(|(n, word)| format!("{n} {word}"))
                .collect::<Vec<_>>()
                .join(", "),
        };
        rows.push(row("upstream", text(upstream)));
        let changed = match git.dirty {
            0 => "nothing".to_string(),
            1 => "1 file".to_string(),
            n => format!("{n} files"),
        };
        rows.push(row("changed", text(changed)));
        if git.worktrees > 0 {
            rows.push(row("worktrees", text(git.worktrees.to_string())));
        }
    }
    let subject = context.subject();
    rows.extend(context.signals().filter(|s| s.on_card).filter_map(|spec| {
        let value = context.world.signal(&subject, &spec.id)?;
        Some(row(&spec.label, StateValue::Signal(value.clone())))
    }));
    let commits: Vec<CardLine> = project
        .commits
        .iter()
        .take(limit)
        .map(|commit| CardLine {
            mark: None,
            lead: Some(commit.id.clone()),
            text: commit.subject.clone(),
            detail: Some(super::ago(context.now, commit.at)),
        })
        .collect();
    let mut parts = Vec::new();
    if !rows.is_empty() {
        parts.push(CardPart::Stat(rows));
    }
    if !commits.is_empty() {
        parts.push(CardPart::Lines(commits));
    }
    parts
}

/// The last `limit` messages in the project's room, oldest first:
/// what was said, and what happened. Requests are what needs you.
fn recent(context: &PageContext, limit: usize) -> Vec<CardLine> {
    let room = context.room();
    let mut messages: Vec<_> = context
        .world
        .messages(&room)
        .filter(|m| !matches!(m.content, Content::Permission(_)))
        .collect();
    messages.sort_by_key(|m| (m.at, m.id.clone()));
    let skip = messages.len().saturating_sub(limit);
    messages
        .into_iter()
        .skip(skip)
        .map(|message| {
            let detail = Some(super::ago(context.now, message.at));
            let first = |text: &str| text.lines().next().unwrap_or_default().to_string();
            match &message.content {
                Content::Chat(chat) => CardLine {
                    mark: None,
                    lead: Some(super::author(context.world, &chat.from).name),
                    text: first(&chat.text),
                    detail,
                },
                Content::Event(event) => CardLine {
                    mark: Some(Mark::Source(event.source)),
                    lead: None,
                    text: first(&event.text),
                    detail,
                },
                Content::Permission(request) => CardLine {
                    mark: None,
                    lead: None,
                    text: request.summary.clone(),
                    detail,
                },
                Content::Tool(call) => CardLine {
                    mark: Some(Mark::Source(MessageSource::Process)),
                    lead: None,
                    text: first(&format!("{} · {}", call.tool, call.input)),
                    detail,
                },
            }
        })
        .collect()
}

/// The days the cost card draws, today the last.
const COST_DAYS: usize = 7;

/// What the project's agents have cost on this machine, at API prices:
/// in all with its tokens, then each of the last days, the share of each
/// model family, and the `limit` features that cost the most.
///
/// ```text
/// ≈ $182 API-equivalent · 41M tokens · this Mac
///
/// last 7 days  ▁▂▅▃█▆▂  $23.10 today
/// by model     opus 91% · sonnet 7% · haiku 2%
/// by feature   HGR-274 $12.40 · HGR-263 $4.10 · HGR-264 $3.80 …
/// ```
fn cost(context: &PageContext, limit: usize) -> Vec<CardPart> {
    let Some(spend) = context.world.spend(context.project) else {
        return Vec::new();
    };
    if spend.tokens() == 0 {
        return Vec::new();
    }
    let prices = &context.prices;
    let total = spend.cost(prices);
    let headline = CardLine {
        mark: None,
        lead: Some(format!("≈ {}", dollars(total))),
        text: format!(
            "API-equivalent · {} tokens · this Mac",
            tokens(spend.tokens())
        ),
        detail: None,
    };
    // Lines rather than labelled values: they end in `…` when cut, and a
    // list of features often is.
    let row = |label: &str, text: String| CardLine {
        mark: None,
        lead: Some(format!("{label:<11}")),
        text,
        detail: None,
    };
    let daily = spend.daily(prices, COST_DAYS);
    let today = daily.last().copied().unwrap_or_default();
    let mut rows = vec![row(
        &format!("last {COST_DAYS} days"),
        format!("{}  {} today", spark(&daily), dollars(today)),
    )];
    let families: Vec<String> = spend
        .by_family(prices)
        .into_iter()
        .map(|(family, m)| format!("{} {}", family.name(), share(m, total)))
        .collect();
    if !families.is_empty() {
        rows.push(row("by model", families.join(" · ")));
    }
    let features = spend.by_feature(prices);
    if !features.is_empty() {
        let mut shown: Vec<String> = features
            .iter()
            .take(limit)
            .map(|(feature, m)| format!("{feature} {}", dollars(*m)))
            .collect();
        if features.len() > limit {
            shown.push("…".into());
        }
        rows.push(row("by feature", shown.join(" · ")));
    }
    vec![CardPart::Lines(vec![headline]), CardPart::Lines(rows)]
}

/// An amount in dollars: whole dollars from a hundred on, with thousands
/// apart, else to the cent; less than a cent as such.
fn dollars(m: Micros) -> String {
    if m == 0 {
        return "$0".into();
    }
    if m < DOLLAR / 100 {
        return "<$0.01".into();
    }
    let cents = (m + DOLLAR / 200) / (DOLLAR / 100);
    if cents < 100 * 100 {
        return format!("${}.{:02}", cents / 100, cents % 100);
    }
    let whole = (m + DOLLAR / 2) / DOLLAR;
    let digits = whole.to_string();
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    format!("${grouped}")
}

/// A count of tokens, short: `950`, `12k`, `4.2M`, `41M`, `1.3B`.
fn tokens(n: u64) -> String {
    let short = |n: u64, unit: u64, suffix: &str| {
        if n < 10 * unit {
            let tenths = (n * 10 + unit / 2) / unit;
            if tenths.is_multiple_of(10) {
                format!("{}{suffix}", tenths / 10)
            } else {
                format!("{}.{}{suffix}", tenths / 10, tenths % 10)
            }
        } else {
            format!("{}{suffix}", (n + unit / 2) / unit)
        }
    };
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => short(n, 1_000, "k"),
        1_000_000..1_000_000_000 => short(n, 1_000_000, "M"),
        _ => short(n, 1_000_000_000, "B"),
    }
}

/// `part`'s share of `whole`, in whole percent; under one as such.
fn share(part: Micros, whole: Micros) -> String {
    let percent = (u128::from(part) * 100 + u128::from(whole) / 2) / u128::from(whole.max(1));
    if percent == 0 {
        "<1%".into()
    } else {
        format!("{percent}%")
    }
}

/// A signal about the project: as a labelled value, or with its mark as
/// a line.
fn signal_card(context: &PageContext, signal: &SignalId, view: View) -> Vec<CardPart> {
    let Some(value) = context.world.signal(&context.subject(), signal) else {
        return Vec::new();
    };
    let label = context
        .signals()
        .find(|spec| spec.id == *signal)
        .map_or_else(|| signal.to_string(), |spec| spec.label.clone());
    match view {
        View::List => vec![CardPart::Lines(vec![CardLine {
            mark: tone(value).map(Mark::Tone),
            lead: Some(label),
            text: words(value),
            detail: None,
        }])],
        View::Stat | View::Table | View::Text => vec![CardPart::Stat(vec![StateRow {
            label,
            value: StateValue::Signal(value.clone()),
        }])],
    }
}

/// A connector's page about the project, drawn as `view`: a table its
/// first table's first `limit` rows; a list its list, or those rows as
/// lines; labelled values its pairs, or each row's first and last cells;
/// a text its text.
fn page_card(content: &PageContent, view: View, limit: usize) -> Vec<CardPart> {
    let table = content.main.iter().find_map(|block| match block {
        PageBlock::Table { columns, rows } => Some((columns, rows)),
        _ => None,
    });
    let rows = |rows: &[Row]| -> Vec<Row> { rows.iter().take(limit).cloned().collect() };
    let part = match view {
        View::Table => table
            .filter(|(_, r)| !r.is_empty())
            .map(|(columns, r)| CardPart::Table {
                columns: columns.clone(),
                rows: rows(r),
            }),
        View::List => {
            let list = content.main.iter().find_map(|block| match block {
                PageBlock::List { items, .. } => Some(
                    items
                        .iter()
                        .take(limit)
                        .map(|item| CardLine {
                            mark: Some(Mark::Level(item.level)),
                            text: item.text.clone(),
                            ..CardLine::default()
                        })
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            });
            let lines = list.or_else(|| table.map(|(_, r)| rows(r).iter().map(row_line).collect()));
            lines.filter(|l| !l.is_empty()).map(CardPart::Lines)
        }
        View::Stat => {
            let pairs = content.main.iter().find_map(|block| match block {
                PageBlock::Pairs { pairs, .. } => Some(
                    pairs
                        .iter()
                        .take(limit)
                        .map(|pair| StateRow {
                            label: pair.label.clone(),
                            value: StateValue::Signal(pair.value.clone()),
                        })
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            });
            let stats = pairs.or_else(|| {
                table.map(|(_, r)| {
                    rows(r)
                        .iter()
                        .filter_map(|row| {
                            Some(StateRow {
                                label: words(row.first()?),
                                value: StateValue::Signal(row.last()?.clone()),
                            })
                        })
                        .collect()
                })
            });
            stats.filter(|s| !s.is_empty()).map(CardPart::Stat)
        }
        View::Text => content.main.iter().find_map(|block| match block {
            PageBlock::Text { markdown, .. } if !markdown.is_empty() => {
                Some(CardPart::Text(markdown.clone()))
            }
            _ => None,
        }),
    };
    part.into_iter().collect()
}

/// A table's row as a line: marked by its first status, led by its first
/// cell, then its other cells but that status.
fn row_line(row: &Row) -> CardLine {
    let status = row.iter().position(|v| tone(v).is_some());
    let mut cells = row
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != status)
        .map(|(_, v)| words(v));
    CardLine {
        mark: status.and_then(|i| tone(&row[i])).map(Mark::Tone),
        lead: cells.next(),
        text: cells.collect::<Vec<_>>().join(" · "),
        detail: None,
    }
}

/// A value's tone, if it is a status.
fn tone(value: &Value) -> Option<Tone> {
    match value {
        Value::Status { tone, .. } => Some(*tone),
        Value::Count(_) | Value::Text(_) => None,
    }
}

/// A value in words.
fn words(value: &Value) -> String {
    match value {
        Value::Status { text, .. } | Value::Text(text) => text.clone(),
        Value::Count(n) => n.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use gc_domain::DomainEvent;
    use gc_domain::form::{FormSpec, Question};
    use gc_domain::id::{HostId, MessageId, PageId, PermissionId, QuestionId};
    use gc_domain::member::{Agent, AgentRole, Member, MemberKind, Presence};
    use gc_domain::message::{About, Chat, Message, PermissionRequest, PermissionState};
    use gc_domain::page::{Item, PageSpec, Pair};
    use gc_domain::project::{Commit, Divergence, Project, WorkingCopy};

    use super::*;

    fn now() -> Timestamp {
        "2026-10-16T12:00:00Z".parse().unwrap()
    }

    fn mins(n: i64) -> Timestamp {
        now() - jiff::SignedDuration::from_mins(n)
    }

    fn gc() -> ProjectId {
        ProjectId::new("ground-control")
    }

    fn me() -> MemberId {
        MemberId::new("pedro")
    }

    #[test]
    fn settings_pick_cards_by_title_in_their_order() {
        let titles = |cards: Vec<CardSpec>| cards.into_iter().map(|c| c.title).collect::<Vec<_>>();
        let all = resolved(&[]);
        assert_eq!(titles(chosen(all.clone(), None)), titles(all.clone()));
        let picked = ["recent".to_string(), "Nope".into(), " Needs you ".into()];
        assert_eq!(titles(chosen(all, Some(&picked))), ["Recent", "Needs you"]);
    }

    /// GitHub as it plugs: CI, which cards lead with, and an issues page
    /// it suggests a card for.
    fn github() -> Plug {
        Plug {
            name: "github".into(),
            signals: vec![SignalSpec {
                id: SignalId::new("github.ci"),
                label: "ci".into(),
                about: SubjectKind::Project,
                on_card: true,
            }],
            pages: vec![PageSpec {
                id: PageId::new("github.issues"),
                label: "Issues".into(),
                about: SubjectKind::Project,
                keys: None,
                left: None,
                right: None,
            }],
            cards: vec![
                CardSpec::new(
                    "Issues",
                    Source::Page(PageId::new("github.issues")),
                    View::Table,
                )
                .limit(2),
            ],
            ..Plug::default()
        }
    }

    fn ci(text: &str, tone: Tone) -> DomainEvent {
        DomainEvent::Signal {
            subject: Subject::Project(gc()),
            signal: SignalId::new("github.ci"),
            value: Value::Status {
                tone,
                text: text.into(),
            },
            at: mins(30),
        }
    }

    fn post(id: u64, minutes: i64, content: Content) -> DomainEvent {
        DomainEvent::Posted(Message {
            id: MessageId::new(id),
            at: mins(minutes),
            about: About::Project(gc()),
            content,
        })
    }

    fn chat(id: u64, minutes: i64, text: &str) -> DomainEvent {
        post(
            id,
            minutes,
            Content::Chat(Chat {
                from: me(),
                text: text.into(),
                mentions: vec![],
            }),
        )
    }

    fn request(id: u64, minutes: i64) -> DomainEvent {
        post(
            id,
            minutes,
            Content::Permission(PermissionRequest {
                id: PermissionId::new(id),
                from: MemberId::new("rooms"),
                tool: "Edit".into(),
                summary: "view.rs".into(),
                state: PermissionState::Pending,
            }),
        )
    }

    fn agent(id: &str, presence: Presence) -> [DomainEvent; 2] {
        [
            DomainEvent::MemberUpserted {
                member: Member {
                    id: MemberId::new(id),
                    name: id.into(),
                    kind: MemberKind::Agent(Agent {
                        host: HostId::new("arrakis"),
                        role: AgentRole::Worker,
                        presence,
                        provider: None,
                    }),
                },
                at: mins(60),
            },
            DomainEvent::Joined {
                project: gc(),
                member: MemberId::new(id),
            },
        ]
    }

    fn issues(rows: usize) -> DomainEvent {
        let row = |n: usize| {
            vec![
                Value::Text(format!("#{n}")),
                Value::Text(format!("issue {n}")),
                Value::Status {
                    tone: Tone::Good,
                    text: "open".into(),
                },
            ]
        };
        let mut content =
            PageContent::table(&["#", "title", "state"], (1..=rows).map(row).collect());
        content.main.push(PageBlock::List {
            title: None,
            items: vec![Item {
                level: Level::Alert,
                text: "stale".into(),
            }],
        });
        content.main.push(PageBlock::Pairs {
            title: None,
            pairs: vec![Pair {
                label: "open".into(),
                value: Value::Count(3),
            }],
        });
        DomainEvent::Page {
            subject: Subject::Project(gc()),
            page: PageId::new("github.issues"),
            content,
            at: mins(1),
        }
    }

    fn project() -> DomainEvent {
        DomainEvent::ProjectUpserted {
            project: Project {
                branch: Some("main".into()),
                git: Some(WorkingCopy {
                    upstream: Some(Divergence {
                        ahead: 2,
                        behind: 1,
                    }),
                    dirty: 1,
                    worktrees: 0,
                }),
                commits: (1..=4)
                    .map(|n| Commit {
                        id: format!("c{n}"),
                        subject: format!("commit {n}"),
                        at: mins(n * 60),
                    })
                    .collect(),
                ..Project::new(gc())
            },
            at: mins(60),
        }
    }

    /// The cards that show for `world`, with GitHub plugged.
    fn shown(world: &World) -> Vec<Card> {
        let plugged = [github()];
        let context = PageContext {
            world,
            project: &gc(),
            me: &me(),
            now: now(),
            plugged: &plugged,
            prices: Prices::PUBLISHED,
        };
        resolved(&plugged)
            .iter()
            .filter_map(|spec| card(&context, spec))
            .collect()
    }

    fn titles(cards: &[Card]) -> Vec<&str> {
        cards.iter().map(|c| c.title.as_str()).collect()
    }

    fn lines_of(card: &Card) -> Vec<String> {
        card.parts
            .iter()
            .flat_map(|part| match part {
                CardPart::Lines(lines) => lines
                    .iter()
                    .map(|l| format!("{} {}", l.lead.clone().unwrap_or_default(), l.text))
                    .collect(),
                _ => Vec::new(),
            })
            .collect()
    }

    #[test]
    fn defaults_come_first_then_what_connectors_suggest() {
        let specs = resolved(&[github()]);
        let titles: Vec<&str> = specs.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Needs you",
                "Working now",
                "Code",
                "Recent",
                "Cost",
                "Issues"
            ]
        );
        assert_eq!(resolved(&[]).len(), 5, "unplugged, its cards go");
    }

    #[test]
    fn a_card_with_nothing_to_show_is_left_out() {
        let world: World = [project()].into_iter().collect();
        assert_eq!(
            titles(&shown(&world)),
            ["Code"],
            "nothing waits, works, was said, cost or is open"
        );
    }

    /// What ground-control's agents spent: Opus for HGR-274 today,
    /// Sonnet for no feature two days ago, and older Haiku work.
    fn spent() -> DomainEvent {
        use gc_domain::cost::{Bucket, Family, Spend, Usage};
        let today: jiff::civil::Date = "2026-10-16".parse().unwrap();
        let mut spend = Spend::new(today);
        let million = |output| Usage {
            output,
            ..Usage::default()
        };
        let at = |days: i64, family, feature: Option<&str>| Bucket {
            day: today - jiff::Span::new().days(days),
            family,
            feature: feature.map(String::from),
        };
        spend.add(at(0, Family::Opus, Some("HGR-274")), million(9_000_000));
        spend.add(at(2, Family::Sonnet, None), million(1_500_000));
        spend.add(at(30, Family::Haiku, Some("HGR-263")), million(4_000));
        DomainEvent::SpendChanged {
            project: gc(),
            spend: Box::new(spend),
            at: now(),
        }
    }

    #[test]
    fn cost_says_the_api_equivalent_by_day_model_and_feature() {
        let world: World = [project(), spent()].into_iter().collect();
        let cards = shown(&world);
        let cost = cards.iter().find(|c| c.title == "Cost").unwrap();
        assert_eq!(
            lines_of(cost),
            [
                "≈ $195 API-equivalent · 11M tokens · this Mac",
                "last 7 days ▁▁▁▁▂▁█  $180 today",
                "by model    opus 92% · sonnet 8% · haiku <1%",
                "by feature  HGR-274 $180 · HGR-263 <$0.01",
            ]
        );
        let other = DomainEvent::SpendChanged {
            project: ProjectId::new("airshell"),
            spend: Box::new(gc_domain::cost::Spend::new("2026-10-16".parse().unwrap())),
            at: now(),
        };
        let world: World = [project(), other].into_iter().collect();
        assert!(
            !titles(&shown(&world)).contains(&"Cost"),
            "nothing spent here"
        );
    }

    #[test]
    fn amounts_and_counts_read_short() {
        let m = |dollars: f64| (dollars * 1e6) as Micros;
        let said: Vec<String> = [0.0, 0.004, 0.01, 4.1, 12.4, 99.999, 182.4, 12_345.6]
            .into_iter()
            .map(|d| dollars(m(d)))
            .collect();
        assert_eq!(
            said,
            [
                "$0", "<$0.01", "$0.01", "$4.10", "$12.40", "$100", "$182", "$12,346"
            ]
        );
        let said: Vec<String> = [950, 12_400, 4_200_000, 41_000_000, 1_250_000_000]
            .into_iter()
            .map(tokens)
            .collect();
        assert_eq!(said, ["950", "12k", "4.2M", "41M", "1.3B"]);
        assert_eq!(
            (share(91, 100), share(4, 1_000), share(0, 0)),
            ("91%".into(), "<1%".into(), "<1%".into())
        );
    }

    #[test]
    fn needs_you_lists_bad_signals_then_questions_then_requests() {
        let world: World = [
            ci("failing", Tone::Bad),
            request(2, 1),
            request(1, 5),
            DomainEvent::Asked(Question {
                id: QuestionId::new("github.deploy"),
                connector: "github".into(),
                title: "Deploy?".into(),
                project: Some(gc()),
                form: FormSpec::default(),
            }),
            DomainEvent::Asked(Question {
                id: QuestionId::new("github.elsewhere"),
                connector: "github".into(),
                title: "Not here".into(),
                project: Some(ProjectId::new("airshell")),
                form: FormSpec::default(),
            }),
        ]
        .into_iter()
        .collect();
        let cards = shown(&world);
        let needs = &cards[0];
        assert_eq!((needs.title.as_str(), needs.wide), ("Needs you", true));
        assert_eq!(
            lines_of(needs),
            [
                "ci failing",
                " Deploy?",
                "rooms Edit view.rs",
                "rooms Edit view.rs"
            ]
        );
        let CardPart::Lines(lines) = &needs.parts[0] else {
            panic!("lines");
        };
        assert_eq!(lines[0].mark, Some(Mark::Level(Level::Alert)));
        assert_eq!(lines[2].detail.as_deref(), Some("5m"), "the oldest first");
    }

    #[test]
    fn working_now_lists_agents_busy_or_waiting_with_what_they_do() {
        let world: World = [
            agent("liet", Presence::Working),
            agent("rooms", Presence::Waiting),
            agent("thufir", Presence::Idle),
        ]
        .into_iter()
        .flatten()
        .collect();
        let cards = shown(&world);
        assert_eq!(titles(&cards), ["Working now"]);
        assert_eq!(
            lines_of(&cards[0]),
            ["liet working", "rooms waiting for you"]
        );
    }

    #[test]
    fn code_says_how_the_copy_stands_and_its_last_commits() {
        let world: World = [project(), ci("passing", Tone::Good)].into_iter().collect();
        let cards = shown(&world);
        let code = &cards[0];
        let CardPart::Stat(rows) = &code.parts[0] else {
            panic!("labelled values first");
        };
        let shown: Vec<(&str, &StateValue)> =
            rows.iter().map(|r| (r.label.as_str(), &r.value)).collect();
        assert_eq!(
            shown[..3],
            [
                ("branch", &StateValue::Text("main".into())),
                ("upstream", &StateValue::Text("2 ahead, 1 behind".into())),
                ("changed", &StateValue::Text("1 file".into())),
            ]
        );
        assert_eq!(shown[3].0, "ci");
        assert_eq!(
            lines_of(code),
            ["c1 commit 1", "c2 commit 2", "c3 commit 3"],
            "three commits, newest first"
        );
    }

    #[test]
    fn recent_shows_the_last_messages_but_requests() {
        let world: World = (1..=7)
            .map(|n| {
                chat(
                    n,
                    20 - i64::try_from(n).unwrap(),
                    &format!("line {n}\nmore"),
                )
            })
            .chain([request(8, 1)])
            .collect();
        let cards = shown(&world);
        let recent = cards.iter().find(|c| c.title == "Recent").expect("recent");
        assert_eq!(
            lines_of(recent),
            [
                "pedro line 3",
                "pedro line 4",
                "pedro line 5",
                "pedro line 6",
                "pedro line 7"
            ]
        );
    }

    #[test]
    fn a_connectors_page_shows_as_its_view_says() {
        let world: World = [issues(4)].into_iter().collect();
        let content = world
            .page(&Subject::Project(gc()), &PageId::new("github.issues"))
            .expect("reported");
        let card = shown(&world).pop().expect("the issues card");
        assert_eq!(card.title, "Issues");
        assert!(
            matches!(&card.parts[..], [CardPart::Table { rows, .. }] if rows.len() == 2),
            "its first two rows"
        );
        let list = page_card(content, View::List, 2);
        assert!(
            matches!(&list[..], [CardPart::Lines(l)] if l[0].text == "stale"),
            "its list"
        );
        let stat = page_card(content, View::Stat, 2);
        assert!(
            matches!(&stat[..], [CardPart::Stat(s)] if s[0].label == "open"),
            "its pairs"
        );
        assert!(
            page_card(content, View::Text, 2).is_empty(),
            "it has no text"
        );
        assert!(
            shown(&World::default()).is_empty(),
            "a page not reported has no card"
        );
    }

    #[test]
    fn a_tables_rows_read_as_lines_marked_by_their_status() {
        let row = vec![
            Value::Text("#4".into()),
            Value::Text("room screen".into()),
            Value::Status {
                tone: Tone::Good,
                text: "open".into(),
            },
        ];
        let line = row_line(&row);
        assert_eq!(line.mark, Some(Mark::Tone(Tone::Good)));
        assert_eq!(line.lead.as_deref(), Some("#4"));
        assert_eq!(line.text, "room screen");
    }

    #[test]
    fn a_signal_shows_as_a_value_or_a_marked_line() {
        let world: World = [ci("failing", Tone::Bad)].into_iter().collect();
        let plugged = [github()];
        let context = PageContext {
            world: &world,
            project: &gc(),
            me: &me(),
            now: now(),
            plugged: &plugged,
            prices: Prices::PUBLISHED,
        };
        let signal = SignalId::new("github.ci");
        let stat = signal_card(&context, &signal, View::Stat);
        assert!(matches!(&stat[..], [CardPart::Stat(rows)] if rows[0].label == "ci"));
        let list = signal_card(&context, &signal, View::List);
        assert!(
            matches!(&list[..], [CardPart::Lines(l)] if l[0].mark == Some(Mark::Tone(Tone::Bad)))
        );
        assert!(signal_card(&context, &SignalId::new("x.y"), View::Stat).is_empty());
    }
}
