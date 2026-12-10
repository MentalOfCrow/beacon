# Beacon

A terminal for Windows and Linux, built on
[libghostty](https://github.com/ghostty-org/ghostty) with an interface of
its own drawn on winit and wgpu. It keeps your shells running in sessions,
gives AI agents a workspace of their own, and can be dressed up with
shader effects.

**Website:** <https://ulaas.github.io/beacon/>

![Beacon with the aurora effect](assets/screenshots/aurora.png)

Beacon is developed fully with AI, with a hint of human taste.

Beacon is in development (version 0.4). Windows is where it is used and
tested most. Linux builds and runs, with parts still to come; macOS has
not been started. There are no packaged releases yet: you build it from
source.

## What it does

- **Terminal.** Tabs and split panes, scrollback search, links opened with
  Ctrl+click, and going from one prompt to the next. Bash, zsh, fish,
  nushell, PowerShell and cmd tell Beacon where they are, so a new pane
  opens in the directory of the one you are in.
- **Sessions.** With "Keep shells running" on, a small daemon holds your
  shells when the window closes, and the next window brings them back.
  Sessions are named, listed, switched by key, and can start from a
  layout of tabs.
- **Agents.** Start a coding agent in a git worktree and branch of its
  own, see what each one is doing, read what it has changed, and merge
  its branch or remove it. An MCP server lets agents list sessions and
  open panes.
- **Look.** Eight themes, every colour changeable, translucent windows
  with Mica or acrylic behind them, and thirty built-in shader effects,
  with Ghostty and Shadertoy style GLSL files of your own beside them.
- **Settings.** A settings window that writes a plain TOML file as you
  go and keeps your comments, profiles of whole sets of settings, and
  importing the look and shortcuts of Windows Terminal, Alacritty,
  Ghostty or kitty.

`ROADMAP.md` lists what is done, what is next and what is known not to
work yet.

## Building

You need:

- Rust 1.96 or later
- Zig 0.17, which builds libghostty-vt

The source of libghostty-vt comes with the repository as two archives.
Unpack them once, where they are:

```sh
cd vendor/libghostty-vt
tar -xzf libghostty-vt-1.0.2.tar.gz
tar -xzf libghostty-vt-1.0.2-deps.tar.gz
```

Then, from the top of the repository:

```sh
cargo run --release              # build and start Beacon
cargo xtask install              # or build it and copy it to ~/.local/bin
cargo test --workspace           # the tests
```

The first build runs Zig on libghostty-vt, which takes a minute or two.

## Settings

Ctrl+, or the gear in the title bar opens the settings window, and
Ctrl+Shift+P the command palette. The settings are kept in one file:

| System | File |
|---|---|
| Windows | `%APPDATA%\Beacon\config.toml` |
| Linux | `~/.config/beacon/config.toml` |

`config.example.toml` describes every setting and every shortcut.

## Security

To report a security problem, see `SECURITY.md`.

## Licence

Beacon is under the MIT licence, in `LICENSE`.
`THIRD-PARTY-NOTICES.md` lists the work of others it contains.
