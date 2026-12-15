# iWM

Control focused windows on macOS. DWM esque window manager because I guess I'm
the only one who can't deal with how awful _Apple magic_ is. Fairly thin logic
wrapped over `objc2` leaning on Public API and accepting / adapting the
limitations that come with that.

## Usage

Install the binary with `cargo install --path crates/cli` or use `cargo run --`
in place of `iwm`.

```sh
iwm bindings                  # List shortcuts, modes, repeat behavior and commands
iwm bindings --json           # Print the binding records in match order
iwm config default > iwm.json
iwm config schema > iwm.schema.json
iwm snapshot                  # Print the current desktop as JSON on macOS
iwm run                       # Start the window manager and its shortcuts on macOS
```

Shell completions:

```sh
iwm completions bash > ~/.local/share/bash-completion/completions/iwm
```

### Control the focused window on macOS

```sh
iwm move left                 # left, down, up or right
iwm move -12.5 200            # Absolute position
iwm resize left               # Shrink by 20 points
iwm resize right --large      # Widen by 25%, at least 40 points
iwm minimize                  # Send the window to the Dock
iwm maximize                  # Fill the usable display area
```

These commands act on the window that has keyboard focus, usually Terminal. They
do not require `iwm run`. Add `-v` to print snapshot timings to stderr.

`iwm maximize` uses the display that contains the largest part of the window. It
leaves room for the menu bar and Dock. It does not enter full screen. If you run
the command again, the window stays maximized.

`iwm move 200 200` moves the window's top-left corner to `(200, 200)` without
resizing it. Coordinates are in points from the primary display's top-left
corner. Positive x goes right and positive y goes down. The command accepts
negative and fractional coordinates.

For keyboard shortcuts, run `iwm run`. Press Control+Option+H, J, K or L to move
left, down, up or right. Each press moves the window by a quarter of its width
or height, with a minimum of 40 points.

To enter move mode, press Control+Option+M. Then use H, J, K or L without
modifiers. Press Escape to return to normal mode.

Press Command+R to enter resize mode. H shrinks the window and L widens it. Hold
either key for repeated 20-point steps. Add Shift for one large step. Press
Escape to return to normal mode.

### Run the window manager on macOS

```sh
iwm run                       # Tile the windows and respond to the shortcuts
iwm -v run                    # Also log each command and the state after it to stderr
```

`iwm run` works like dwm. It tiles the standard windows of each display in a
spiral and keeps them tiled while it runs. A new window becomes the first tile
and takes the left half. The process needs Accessibility permission. It stays in
the foreground of its terminal until you quit it.

| Shortcut | Action |
|----------|--------|
| Command+J, Command+K | Focus the next or the previous window of the spiral |
| Command+Shift+J, Command+Shift+K | Swap the window with the next or the previous one |
| Command+Return | Make the window the first tile. On the first tile, swap with the second |
| Command+H, Command+L | Shrink or grow the first tile by 5% |
| Command+M | Switch between the spiral and monocle, where every window fills the display |
| Command+Shift+Space | Float the window, or tile it again |
| Command+Shift+C | Close the window |
| Command+1 to Command+9 | View one tag |
| Command+Shift+1 to 9 | Move the window to one tag |
| Command+Control+1 to 9 | Add a tag to the view, or remove it |
| Command+Control+Shift+1 to 9 | Add a tag to the window, or remove it |
| Command+0 | View all tags |
| Command+Shift+0 | Put the window on all tags |
| Command+Grave | Return to the previous view |
| Command+Shift+E | Restore the hidden windows and quit |

`iwm bindings` prints the full list. These shortcuts replace the app shortcuts
with the same keys while `iwm run` is active. For example, Command+H does not
hide the app and Command+M does not minimize the window.

**Tags.** Each window has one or more of the tags 1 to 9. A new window gets the
tags in view. iwm starts with tag 1 in view, so all windows start on tag 1. A
window shows if one of its tags is in view. iwm minimizes the other windows to
the Dock and restores them when their tag comes into view. If you restore a
hidden window from the Dock, the view changes to the tags of that window. A
window that you minimize yourself stays minimized.

**Floating windows.** A floating window keeps its own frame when the others
are tiled. The move and resize shortcuts below float a tiled window first.
Dialogs, panels and windows that cannot move or resize are never tiled.

**Quit.** Command+Shift+E, Control+C in the terminal and the signals `HUP`,
`INT` and `TERM` restore every window that iwm minimized before the process
exits. `kill -9` does not. After it, restore the windows from the Dock.

**Limits.**

- macOS plays the minimize animation for each window, one window of an app at
  a time. A view change with several windows of one app takes a few seconds. To
  shorten it, select the Scale effect under System Settings, Desktop & Dock,
  "Minimize windows using".
- iwm polls the desktop once a second. A window that you open, close or drag
  is tiled on the next poll.
- Tags and the window order are lost when iwm exits.
- iwm manages the current Space only. Windows on other Spaces and windows of
  hidden apps stay where they are.
- An app that enforces a minimum window size can overlap its neighbors.

### Tile all windows on macOS

```sh
iwm layout fibonacci          # Arrange the windows of each display in a spiral
iwm layout next               # Apply the layout after the last one applied
iwm layout previous           # Apply the layout before the last one applied
iwm layout random             # Apply any layout except the last one applied
```

| Layout | Arrangement |
|--------|-------------|
| `fibonacci` | A clockwise spiral. Each window takes half of the remaining space on the left, top, right and bottom in turn. |
| `dwindle` | Each window takes half of the remaining space on the left, then on the top, toward the bottom right corner. |
| `tall` | The focused window on the left half. The others in equal rows on the right. |
| `wide` | The focused window on the top half. The others in equal columns below. |
| `centered` | The focused window in the center half. The others in equal rows on the right and the left in turn. |
| `columns` | Columns of equal width. |
| `rows` | Rows of equal height. |
| `grid` | Rows of equal height with the same number of windows in each. The windows of a last row that is not full are wider. |
| `monocle` | Every window fills the usable area. |

The focused window takes the first tile. The last window of `fibonacci` and
`dwindle` takes the space that remains. One window fills the usable area.

`next` and `previous` follow the order of the table and wrap around. The
command prints the name of the layout that it applies and records it in
`$XDG_STATE_HOME/iwm/layout`, or in `~/.local/state/iwm/layout` if that
variable is not set. Without that file, the last layout is `fibonacci`.

Each window stays on the display that contains the largest part of it. Every
display gets its own arrangement. The command skips minimized windows, windows of
hidden apps, dialogs, panels and windows that cannot move or resize. An app that
enforces a minimum window size can overlap its neighbors.

If a window rejects the change, the other windows still move and the command
exits with an error.

### Replay shortcuts without a desktop

```sh
iwm simulate --frame 100,200,800,400 ctrl+option+m h escape cmd+r shift+l
```

The frame contains x, y, width and height in points. It defaults to
`0,0,800,600`. Each argument represents one press and release. Replay starts in
Normal mode. The JSON trace shows the shortcut, action, mode and destination
after each press. An unbound key has a `null` action. Caps Lock records an
Escape press without sending it to the keyboard. Replay skips animation and
macOS window constraints.

## Layout

| Path                          | Holds                                                                     |
| ----------------------------- | ------------------------------------------------------------------------- |
| `crates/cli/`                 | The `iwm` binary. Parses arguments, calls the library, prints the result. |
| `crates/iwm/`                 | All logic, testable without a process.                                    |
| `crates/workspace_checks/`    | Tests that enforce the workspace rules listed below.                      |
| `.github/workflows/ci.yml`    | Runs `just check` and `just test` on each pull request.                   |
| `docs/workspace-checklist.md` | The conventions this workspace follows.                                   |

Shared versions, dependencies and lint levels live in the root `Cargo.toml`.
Members opt in with `<field>.workspace = true`.

## Development

Requires [just](https://github.com/casey/just),
[cargo-nextest](https://nexte.st),
[cargo-deny](https://github.com/EmbarkStudios/cargo-deny) and, for
`check-delta`, [cargo-delta](https://github.com/tekian/cargo-delta). The
toolchain is pinned in `rust-toolchain.toml`; rustup installs it on first use.

```sh
just check        # fmt, cargo deny, clippy -D warnings, rustdoc -D warnings
just test         # nextest, then doctests
just check-test   # both; run this before every merge
just check-delta  # check-test, scoped to crates changed since main
just fix          # apply cargo fix and clippy --fix, then format
```

## Adding a crate

1. Create `crates/<name>/` with a manifest that inherits `version`, `edition`,
   `rust-version` and `publish` from the workspace, and sets
   `[lints] workspace = true`.
2. Add `tests/architecture.rs` that calls
   `workspace_checks::assert_layers_point_down`.
3. Register it in `[workspace.dependencies]` if other members depend on it.

`crates/workspace_checks/tests/workspace.rs` fails until steps 1 and 2 are done.

## Rules that the tests enforce

`just test` fails when one of these is false:

- The root manifest has no `default-members`, so a plain `cargo test` covers
  every member.
- Every member has `[lints] workspace = true`.
- Every member dependency has `workspace = true`.
- A member uses every entry in `[workspace.dependencies]`.
- The source of a member names every dependency that its manifest declares.
- Every member has `tests/architecture.rs`, and no module imports a higher
  layer.

## Layers

Inside a crate, modules named `domain`, `service`, `adapter` and `app`
(innermost to outermost) may only import their own layer or a lower one. Modules
with other names are not checked. The check reads source text: it sees every
`crate::` and `super::` path, but not a re-export through the crate root or a
macro.
