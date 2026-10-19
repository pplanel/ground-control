# Ground Control

A terminal command center shaped like a chat lobby. Every project is a room, its control room: a header says what and where it is (its working copy, repository, branch and what needs you), and tabs under it hold its overview, its agents with their chat, a tab per plugged connector (Linear; GitHub's issues, workflows, environments and secrets) and its settings. One level up, the lobby shows what belongs to no room, such as the machines' own news, and holds direct messages with coordinators and colleagues; what happens in a room stays there.

Status: a working prototype. `cargo run -- --demo` opens it on a scripted mock world; without `--demo` it shows only what is real: this machine, you, and the projects you list with `--project` (or in `~/.config/ground-control/projects`, one a line). The roadmap is the Linear project [Ground Control TUI](https://linear.app/pplanel/project/ground-control-tui-751dcd19e31b) (team Hangar).

```sh
cargo run -- --demo                        # the scripted mock world
cargo run -- --project ground-control      # the real one
```

## How it's built

A Cargo workspace whose crates are its API boundaries:

| Crate | Role | May depend on |
|---|---|---|
| `gc-domain` | Projects, rooms, members, messages and the events that change them. No I/O. | nothing of ours |
| `gc-backend` | The boundary to the world: one stream of domain events in, one channel of commands out. The scripted mock lives here; real adapters get their own crates. | `gc-domain` |
| `gc-ui` | Theme, gradients, the wordmark, and widgets that draw view models. Never sees app state or a backend. | `gc-domain` (semantic enums) |
| `gc-app` | The Elm-style core: `Model`, `update`, `view`, vim modes, navigation and presenters. | `gc-domain`, `gc-ui` |
| `ground-control` | The binary: terminal setup and the event loop. | all of the above |

The look is Crush's charmtone, with gradients blended in CIELAB like lipgloss. It was ported in `crush_ui/experiments/ratatui-sidebar`, where golden tests prove it matches Crush cell by cell.

## Development

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                                # unit, snapshot and doc tests
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
cargo insta review                                    # after a snapshot changes
```

Missing docs and broken doc links are errors in every crate.
