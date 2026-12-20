# <img src="assets/jot.svg" width="28" align="top"> jot

A terminal emulator with built-in splits and workspaces, for Linux (X11
and Wayland). Built on [libghostty-vt](https://mitchellh.com/writing/libghostty-1-0).

<p align="center"><img src="docs/window.png" width="900" alt="jot: the sidebar with each machine's terminals, three panes, and the bar with the workspace you are in"></p>

```sh
git clone --recurse-submodules git@github.com:jeffjose/jot.git
cd jot && cargo build --release   # needs Rust and Zig 0.17
target/release/jot setup          # add it, with its icon, to your programs
```

### Split it up

Start with one terminal. `Alt V` splits it to the right, `Alt S` down; drag
a pane by its caption to put it somewhere else, or drag the lines between
them. A pane you need not watch shrinks to a single row that keeps
running and shows its last line; a click brings it back.

A set of panes is a workspace, each with a color of its own: `Ctrl N`
makes another, `Alt 1`…`9` goes there.

<p align="center"><img src="docs/layout.png" width="900" alt="An editor, tests, htop and a shell, with a minimized cargo watch row"></p>

### Commands, close at hand

The quick bar (`Ctrl Shift B`) keeps the commands you run often a click
away. `Alt ;` opens the pane's own command line: type while something is
still running and it waits its turn, to run now, edit or take out.

Type `/` at a prompt for jot's own commands: stop or kill what is running,
be told when it ends, write its output to a file, show only the lines that
matter, see the ports it listens on.

<p align="center"><img src="docs/slash.png" width="520" alt="The slash commands, listed at a prompt"></p>

### Close it, keep it

Every terminal runs in a session that outlives the window. Close the window
and the shells, builds and logs carry on; run `jot` and they are back where
you left them. After a reboot, jot brings your layout and scrollback back, and resumes
Claude Code, agy and Codex where they were. With Settings › General › Start
at boot, the machine does this itself as it starts, before anyone logs in, with
no window: a `jot` opened later shows the terminals already running. Settings ›
Workspaces lists the agents running, and the workspaces always open: each has its
agents (Claude Code, agy or both) back after a reboot, in their last conversation,
or a new one. They are in `config.toml`, so adding one there, or syncing it from
your dotfiles, opens it. Open at
login opens a window as you log in.

<p align="center"><img src="docs/restore.png" width="520" alt="jot offering to restore the last session"></p>

Over ssh, `jot start agy` runs a command in jot's session instead of your login, with no
window needed: log out and it runs on, and the next window shows it.

### Other machines

Add a machine and its terminals sit in the sidebar beside this one's, as
close as local ones; `/connect host` turns any pane into a shell over
there. The bar shows one machine's workspaces at a time; its machine button
switches to another's.

<p align="center"><img src="docs/machine-list.png" width="520" alt="The bar's machine list: woodwind, cinderblock, skyfall"></p>

### Quake

Bind a key to `jot --quake` and a terminal drops from the top of the
screen, split as you like and laid out once for this desk. Its bar lists
every terminal of a machine: pick one and the pane you are in shows it.

<p align="center"><img src="docs/quake-window.png" width="900" alt="The quake window: two panes, and its bar with jot's mark and a machine's terminals"></p>

### In a browser

`http://localhost:5680` is jot too: the same terminals, beside the window or
without one, in Chrome on the same machine. It is jot itself, built for wasm;
what it asks of files and programs, the session answers. Maximize puts it over
the whole screen, where Chrome leaves it `Ctrl W`, `Ctrl T` and `Ctrl N`. It
is built in with jot, by the same `cargo build --release`; `JOT_WEB=0` leaves
it out.

What you type shows at once, however far the machine: it is drawn as it is
sent, and put right by what comes back, as mosh does (a password is not shown).
`?lag=80` after the address is a link that slow, to see how it feels.

Off in Settings › Machines, or with `web = false`; another port with `web-port`.

### And the small things

- `Ctrl F` finds in a pane; `Alt P` walks its scrollback from the keyboard.
- Click a link, an address (`192.168.1.20:8080`, `localhost:3000`), a path, a hash, a size, a colour... to copy it; double-click (or Ctrl click) a link or path to open it (a path in your editor, `src/app.rs:42` at its line).
- `Ctrl Shift ↑` `↓` jumps from prompt to prompt; a long command that ends out of sight says so.
- Long commands open in an editor of their own (`/edit`), to break over lines.
- `Alt Shift M` types into every pane at once; `Alt Shift O` moves a pane to a window of its own.
- `` Alt ` `` brings the roamer: terminals that stay put as you change
  workspace, docked at any side (`` Alt Shift ` `` for the next) or floating
  in from the edge, with splits of their own. `Alt Shift R` moves a pane into
  it, and back; or drag it by its header.
- Buttons at the title bar's right open Notes, Clipboard and To-do beside any
  workspace. A to-do or a note is a pane's or global: each pane's Tools
  (`Ctrl Shift I`) has its own, the panel all of them. Start on a to-do opens
  a Claude on it, and the to-do asks to be ticked when it is done.
- `Ctrl K`, Theme: 1,200 and more to search, each shown as you move over it. A Ghostty theme in `~/.config/jot/themes` is listed too.

Keys are listed in Settings (`Ctrl ,`); `jot --help` lists the rest.
